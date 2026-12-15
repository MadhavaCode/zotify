//! A direct connection between your devices over Tailscale, so a change on one shows on the
//! other at once (the server only answers; it can't tell a device that something changed).
//! A port of the Kotlin DeviceLink, wire-exact with the phone's.
//!
//! - The laptop listens ([DeviceLink::listen]) on its Tailscale address; the phone connects
//!   while it's open or playing ([DeviceLink::set_wanted], to the addresses in
//!   [DeviceLink::set_peers]). Then either side sends its queue whenever it changes
//!   ([DeviceLink::send]); [on_state] gets the other side's.
//! - Each side proves it knows your login (an HMAC over random challenges, keyed from the
//!   server, username and password) before anything else is read; nothing else gets in.
//!   Tailscale encrypts the traffic.
//! - One JSON message per line. A song's details travel once per connection: each message
//!   carries only the songs that weren't in the one before.
//!
//! Sockets live on their own threads; every callback runs on the main thread.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::data::api::{hex, random_bytes};
use crate::data::credentials::Credentials;
use crate::data::models::Song;
use crate::data::network::{Address, for_each_address};
use crate::rt::{self, MainHandle};

pub const PORT: u16 = 47653;
const FINISH_MS: u64 = 2_000;
const CONNECT_TIMEOUT_MS: u64 = 2_500;
const READ_TIMEOUT_MS: u64 = 35_000;
const PING_MS: u64 = 10_000;
const LIVE_NS: i64 = 25_000_000_000;
const FIRST_RETRY_MS: u64 = 1_000;
const MAX_RETRY_MS: u64 = 15_000;
const RETRY_LISTEN_MS: u64 = 15_000;
const MAX_HELLO: usize = 4_096;
const MAX_LINE: usize = 16 * 1024 * 1024;

/// Likes and/or playlists changed (saved on the server) at [at] on one device; [song]: a
/// single like ([liked]) or unlike.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryChange {
    pub at: i64,
    pub likes: bool,
    pub playlists: bool,
    pub song: Option<String>,
    pub liked: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// The messages on the wire (kotlinx JSON, class discriminator "t", defaults omitted).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Frame {
    #[serde(rename = "hello")]
    Hello { nonce: String, device: String, name: String },
    #[serde(rename = "proof")]
    Proof { proof: String },
    #[serde(rename = "state", rename_all = "camelCase")]
    State {
        note: String,
        ids: Vec<String>,
        current_index: i32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        songs: Vec<Song>,
        /// How far the song has moved on (ms) since the note's position, when sent.
        #[serde(default, skip_serializing_if = "is_zero")]
        age: i64,
    },
    /// Likes or playlists were changed on the server by the sender.
    #[serde(rename = "library")]
    Library {
        /// When the sender last changed them (its clock); only compared with its own earlier ones.
        at: i64,
        #[serde(default, skip_serializing_if = "is_false")]
        likes: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        playlists: bool,
        /// A single like or unlike: the song, and whether it's liked now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        song: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        liked: bool,
    },
    #[serde(rename = "ping")]
    Ping,
}

/// A key only your devices can make: from the server, username and password.
pub fn key_of(credentials: &Credentials) -> Vec<u8> {
    let text = format!("zotify-link/1\n{}\n{}\n{}", credentials.server_url, credentials.username, credentials.password);
    Sha256::digest(text.as_bytes()).to_vec()
}

pub fn hmac_hex(key: &[u8], text: &str) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(text.as_bytes());
    hex(&mac.finalize().into_bytes())
}

/// This device's Tailscale IPv4 address (100.64.0.0/10), if Tailscale is up.
pub fn tailscale_address() -> Option<Ipv4Addr> {
    let mut found = None;
    for_each_address(|_, flags, address| {
        // NetworkInterface.isUp: up and running.
        let up_and_running = (libc::IFF_UP | libc::IFF_RUNNING) as u32;
        if found.is_some() || flags & up_and_running != up_and_running {
            return;
        }
        if let Address::V4(bytes) = address
            && bytes[0] == 100
            && bytes[1] & 0xc0 == 64
        {
            found = Some(Ipv4Addr::from(bytes));
        }
    })?;
    found
}

/// ZOTIFY_TRACE_LINK=1: every message in and out, on stderr (songs and ids left out: only
/// their count), for testing.
fn trace(way: &str, text: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("ZOTIFY_TRACE_LINK").is_some()) {
        return;
    }
    for line in text.lines() {
        let shown = match serde_json::from_str::<serde_json::Value>(line) {
            Ok(serde_json::Value::Object(mut map)) => {
                if let Some(serde_json::Value::Array(songs)) = map.get("songs") {
                    let count = songs.len();
                    map.insert("songs".into(), serde_json::Value::from(count));
                }
                if let Some(serde_json::Value::Array(ids)) = map.get("ids") {
                    let count = ids.len();
                    map.insert("ids".into(), serde_json::Value::from(count));
                }
                serde_json::Value::Object(map).to_string()
            }
            _ => line.to_string(),
        };
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() % 100_000);
        eprintln!("link {way} {ms:05}: {shown}");
    }
}

/// One line (without its end), or None at the end of the stream. Longer than [max]: an error.
fn read_line(input: &mut impl BufRead, max: usize) -> std::io::Result<Option<String>> {
    let mut buffer = Vec::new();
    loop {
        let available = match input.fill_buf() {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            return Ok(if buffer.is_empty() { None } else { Some(String::from_utf8_lossy(&buffer).into_owned()) });
        }
        if let Some(end) = available.iter().position(|b| *b == b'\n') {
            buffer.extend_from_slice(&available[..end]);
            input.consume(end + 1);
            if buffer.len() > max {
                return Err(std::io::Error::other("Line too long"));
            }
            return Ok(Some(String::from_utf8_lossy(&buffer).into_owned()));
        }
        let len = available.len();
        buffer.extend_from_slice(available);
        input.consume(len);
        if buffer.len() > max {
            return Err(std::io::Error::other("Line too long"));
        }
    }
}

fn now_ns() -> i64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

type StateCallback = Rc<dyn Fn(String, String, Option<Vec<Song>>, i32, i64)>;
type PeerCallback = Rc<dyn Fn(String)>;
type LibraryCallback = Rc<dyn Fn(String, LibraryChange)>;

thread_local! {
    /// Links by id, for events posted from socket threads (they can't carry an Rc).
    static LINKS: RefCell<HashMap<u64, Weak<DeviceLink>>> = RefCell::new(HashMap::new());
}

static NEXT_LINK: AtomicU64 = AtomicU64::new(1);

/// What the socket threads share.
struct Shared {
    id: u64,
    device: String,
    name: String,
    main: MainHandle,
    log: Arc<dyn Fn(String) + Send + Sync>,
    connections: Mutex<Vec<Arc<Connection>>>,
    /// The key from the current login (None when signed out), kept fresh by the main thread.
    key: Mutex<Option<Vec<u8>>>,
    listen_address: Mutex<Option<String>>,
    /// The listening socket, so [DeviceLink::close] can wake its accept. Cleared (under the
    /// lock) before the socket is closed, so a stale descriptor is never shut down.
    listener_fd: Mutex<i32>,
    listening: AtomicBool,
    wanted: AtomicBool,
    peers: Mutex<Vec<String>>,
    wake: (Mutex<bool>, Condvar),
    dialing: AtomicBool,
}

impl Shared {
    fn log(&self, text: String) {
        (self.log)(text);
    }

    /// Runs [f] with the link on the main thread.
    fn post(&self, f: impl FnOnce(&Rc<DeviceLink>) + Send + 'static) {
        let id = self.id;
        self.main.post(move || {
            let link = LINKS.with(|links| links.borrow().get(&id).and_then(Weak::upgrade));
            if let Some(link) = link {
                f(&link);
            }
        });
    }

    fn wake(&self) {
        if let Ok(mut flag) = self.wake.0.lock() {
            *flag = true;
        }
        self.wake.1.notify_all();
    }

    /// Waits for a wake (or [timeout]); true if woken.
    fn wait_wake(&self, timeout: Option<Duration>) -> bool {
        let Ok(mut flag) = self.wake.0.lock() else {
            return false;
        };
        let deadline = timeout.map(|t| Instant::now() + t);
        while !*flag {
            match deadline {
                Some(deadline) => {
                    let now = Instant::now();
                    if now >= deadline {
                        return false;
                    }
                    flag = match self.wake.1.wait_timeout(flag, deadline - now) {
                        Ok((f, _)) => f,
                        Err(_) => return false,
                    };
                }
                None => {
                    flag = match self.wake.1.wait(flag) {
                        Ok(f) => f,
                        Err(_) => return false,
                    };
                }
            }
        }
        *flag = false;
        true
    }

    fn connections(&self) -> Vec<Arc<Connection>> {
        self.connections.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

pub struct DeviceLink {
    shared: Arc<Shared>,
    credentials: Box<dyn Fn() -> Option<Credentials>>,
    /// Another device's queue: its note (opaque here), the server layout and its songs (None
    /// if some are missing).
    pub on_state: RefCell<Option<StateCallback>>,
    /// A device connected (send it where things are).
    pub on_connected: RefCell<Option<PeerCallback>>,
    /// Likes or playlists changed on a linked device.
    pub on_library: RefCell<Option<LibraryCallback>>,
    /// The link to a device closed (and no other link to it is open).
    pub on_disconnected: RefCell<Option<PeerCallback>>,
}

impl Drop for DeviceLink {
    fn drop(&mut self) {
        let id = self.shared.id;
        let _ = LINKS.try_with(|links| links.borrow_mut().remove(&id));
    }
}

impl DeviceLink {
    pub fn new(device: &str, name: &str, credentials: impl Fn() -> Option<Credentials> + 'static, log: Arc<dyn Fn(String) + Send + Sync>) -> Rc<Self> {
        let id = NEXT_LINK.fetch_add(1, Ordering::Relaxed);
        let link = Rc::new(DeviceLink {
            shared: Arc::new(Shared {
                id,
                device: device.to_string(),
                name: name.to_string(),
                main: rt::main_handle(),
                log,
                connections: Mutex::new(Vec::new()),
                key: Mutex::new(None),
                listen_address: Mutex::new(None),
                listener_fd: Mutex::new(-1),
                listening: AtomicBool::new(false),
                wanted: AtomicBool::new(false),
                peers: Mutex::new(Vec::new()),
                wake: (Mutex::new(false), Condvar::new()),
                dialing: AtomicBool::new(false),
            }),
            credentials: Box::new(credentials),
            on_state: RefCell::new(None),
            on_connected: RefCell::new(None),
            on_library: RefCell::new(None),
            on_disconnected: RefCell::new(None),
        });
        LINKS.with(|links| links.borrow_mut().insert(id, Rc::downgrade(&link)));
        link
    }

    /// The socket threads read the key, not the login: refreshed from the main thread.
    pub fn refresh_key(&self) -> Option<Vec<u8>> {
        let key = (self.credentials)().map(|c| key_of(&c));
        if let Ok(mut slot) = self.shared.key.lock() {
            slot.clone_from(&key);
        }
        key
    }

    /// Whether a device is connected right now.
    pub fn connected(&self) -> bool {
        self.shared.connections().iter().any(|c| c.peer().is_some())
    }

    /// Whether a device is connected and was heard from lately (both sides ping every [PING_MS]).
    pub fn live(&self) -> bool {
        self.shared.connections().iter().any(|c| c.peer().is_some() && c.fresh())
    }

    /// Whether [peer] is connected and was heard from lately.
    pub fn is_live(&self, peer: &str) -> bool {
        self.shared.connections().iter().any(|c| c.peer().as_deref() == Some(peer) && c.fresh())
    }

    /// Tells linked devices that likes or playlists changed here (already saved on the server).
    pub fn send_library(&self, change: &LibraryChange) {
        let frame = Frame::Library { at: change.at, likes: change.likes, playlists: change.playlists, song: change.song.clone(), liked: change.liked };
        for connection in self.shared.connections() {
            connection.send_frame(frame.clone());
        }
    }

    // Listening (the laptop)

    /// Where this device listens ("100.x.y.z:port"), or None.
    pub fn address(&self) -> Option<String> {
        self.shared.listen_address.lock().ok().and_then(|a| a.clone())
    }

    /// Listens on this device's Tailscale address (found again if Tailscale wasn't up yet).
    pub fn listen(&self, port: u16) {
        self.refresh_key();
        if self.shared.listening.swap(true, Ordering::AcqRel) {
            return;
        }
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new().name("link-listen".into()).stack_size(256 * 1024).spawn(move || listen_loop(shared, port));
    }

    // Connecting (the phone)

    /// The addresses of devices that listen.
    pub fn set_peers<'a>(&self, addresses: impl IntoIterator<Item = &'a String>) {
        // A set in the order given (Kotlin's toSet()), compared as a set.
        let mut new: Vec<String> = Vec::new();
        for address in addresses {
            if !new.contains(address) {
                new.push(address.clone());
            }
        }
        let changed = match self.shared.peers.lock() {
            Ok(mut peers) => {
                let same = peers.len() == new.len() && new.iter().all(|a| peers.contains(a));
                if same {
                    false
                } else {
                    *peers = new;
                    true
                }
            }
            Err(_) => false,
        };
        if changed {
            self.shared.wake();
        }
    }

    /// Connect (while the app is open or playing) or not.
    pub fn set_wanted(&self, wanted: bool) {
        self.refresh_key();
        if self.shared.wanted.swap(wanted, Ordering::AcqRel) == wanted {
            return;
        }
        if !wanted {
            // Not needed any more: what's waiting (e.g. "paused") still goes out first.
            for connection in self.shared.connections() {
                if connection.dialer {
                    connection.finish();
                }
            }
            return;
        }
        self.shared.wake();
        if self.shared.dialing.swap(true, Ordering::AcqRel) {
            return;
        }
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new().name("link-dial".into()).stack_size(256 * 1024).spawn(move || {
            loop {
                dial_loop(&shared);
                shared.dialing.store(false, Ordering::Release);
                // Wanted again just as the loop ended: carry on (unless another thread did).
                if !shared.wanted.load(Ordering::Acquire) || shared.dialing.swap(true, Ordering::AcqRel) {
                    break;
                }
            }
        });
    }

    /// Try at once (e.g. the other device just showed up on the server).
    pub fn retry_now(&self) {
        self.refresh_key();
        self.shared.wake();
    }

    // Sending

    /// Sends this device's queue to every connected device: its [note], the server layout
    /// [ids] with its [current_index], and the songs for those ids ([songs], by id).
    pub fn send(&self, note: &str, ids: &[String], current_index: i32, songs: &HashMap<String, Song>, age_ms: i64) {
        for connection in self.shared.connections() {
            connection.send_state(note, ids, current_index, songs, age_ms);
        }
    }

    /// Closes every connection (listening goes on).
    pub fn disconnect_all(&self) {
        self.refresh_key();
        for connection in self.shared.connections() {
            connection.close();
        }
    }

    /// Closes every connection and stops listening (quitting).
    pub fn close(&self) {
        self.shared.wanted.store(false, Ordering::Release);
        self.shared.listening.store(false, Ordering::Release);
        if let Ok(mut fd) = self.shared.listener_fd.lock() {
            if *fd >= 0 {
                // SAFETY: *fd is the open listening socket (the listen thread clears it under
                // this lock before closing it); shutdown only wakes its accept.
                unsafe { libc::shutdown(*fd, libc::SHUT_RDWR) };
            }
            *fd = -1;
        }
        for connection in self.shared.connections() {
            connection.close();
        }
        self.shared.wake();
    }
}

fn listen_loop(shared: Arc<Shared>, port: u16) {
    while shared.listening.load(Ordering::Acquire) {
        let Some(host) = tailscale_address() else {
            std::thread::sleep(Duration::from_millis(RETRY_LISTEN_MS));
            continue;
        };
        let server = match TcpListener::bind(SocketAddr::from((host, port))) {
            Ok(server) => server,
            Err(e) => {
                shared.log(format!("Couldn't listen on {host}:{port}: {e}"));
                std::thread::sleep(Duration::from_millis(RETRY_LISTEN_MS));
                continue;
            }
        };
        if let Ok(mut fd) = shared.listener_fd.lock() {
            *fd = server.as_raw_fd();
        }
        if let Ok(mut address) = shared.listen_address.lock() {
            *address = Some(format!("{host}:{port}"));
        }
        while shared.listening.load(Ordering::Acquire) {
            match server.accept() {
                Ok((socket, _)) => {
                    let shared = shared.clone();
                    let _ = std::thread::Builder::new().name("link-conn".into()).stack_size(256 * 1024).spawn(move || {
                        run_connection(&shared, socket, false);
                    });
                }
                Err(_) => break,
            }
        }
        if let Ok(mut fd) = shared.listener_fd.lock() {
            *fd = -1;
        }
        if let Ok(mut address) = shared.listen_address.lock() {
            *address = None;
        }
        drop(server);
    }
}

fn dial_loop(shared: &Arc<Shared>) {
    let mut backoff = FIRST_RETRY_MS;
    while shared.wanted.load(Ordering::Acquire) {
        let targets = shared.peers.lock().map(|p| p.clone()).unwrap_or_default();
        let has_key = shared.key.lock().map(|k| k.is_some()).unwrap_or(false);
        if targets.is_empty() || !has_key {
            shared.wait_wake(None);
            continue;
        }
        let mut reached = false;
        for target in targets {
            if !shared.wanted.load(Ordering::Acquire) {
                break;
            }
            let Some(socket) = connect(&target) else {
                continue;
            };
            // Linked until it closes; a link that never got going counts as not reached.
            if run_connection(shared, socket, true) {
                reached = true;
                backoff = FIRST_RETRY_MS;
            }
        }
        if !reached && shared.wanted.load(Ordering::Acquire) {
            shared.wait_wake(Some(Duration::from_millis(backoff)));
            backoff = (backoff * 2).min(MAX_RETRY_MS);
        }
    }
}

fn connect(target: &str) -> Option<TcpStream> {
    let (host, port) = target.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    let address = (host, port).to_socket_addrs().ok()?.next()?;
    let socket = TcpStream::connect_timeout(&address, Duration::from_millis(CONNECT_TIMEOUT_MS)).ok()?;
    let _ = socket.set_nodelay(true);
    Some(socket)
}

/// The frames waiting to go out on one connection.
struct Outbox {
    frames: std::collections::VecDeque<Frame>,
    closed: bool,
}

struct Connection {
    socket: TcpStream,
    dialer: bool,
    /// The other device, once it has proved who it is.
    peer: Mutex<Option<String>>,
    heard_at: AtomicI64,
    outbox: Mutex<Outbox>,
    ready: Condvar,
    /// The ids of the last state sent: the other side has those songs.
    sent_ids: Mutex<HashSet<String>>,
}

impl Connection {
    fn peer(&self) -> Option<String> {
        self.peer.lock().ok().and_then(|p| p.clone())
    }

    fn fresh(&self) -> bool {
        now_ns() - self.heard_at.load(Ordering::Acquire) < LIVE_NS
    }

    fn push(&self, frame: Frame) {
        if let Ok(mut outbox) = self.outbox.lock() {
            if outbox.closed {
                return;
            }
            outbox.frames.push_back(frame);
        }
        self.ready.notify_all();
    }

    fn send_state(&self, note: &str, ids: &[String], current_index: i32, songs: &HashMap<String, Song>, age_ms: i64) {
        if self.peer().is_none() {
            return;
        }
        let Ok(mut sent) = self.sent_ids.lock() else {
            return;
        };
        let mut fresh = Vec::new();
        let mut added = HashSet::new();
        for id in ids {
            if !sent.contains(id)
                && added.insert(id.clone())
                && let Some(song) = songs.get(id)
            {
                fresh.push(song.clone());
            }
        }
        *sent = ids.iter().cloned().collect();
        drop(sent);
        self.push(Frame::State { note: note.to_string(), ids: ids.to_vec(), current_index, songs: fresh, age: age_ms });
    }

    fn send_frame(&self, frame: Frame) {
        if self.peer().is_none() {
            return;
        }
        self.push(frame);
    }

    /// Sends what's waiting, then closes (at most [FINISH_MS] later).
    fn finish(self: &Arc<Self>) {
        if let Ok(mut outbox) = self.outbox.lock() {
            outbox.closed = true;
        }
        self.ready.notify_all();
        let me = self.clone();
        let _ = std::thread::Builder::new().name("link-finish".into()).stack_size(64 * 1024).spawn(move || {
            std::thread::sleep(Duration::from_millis(FINISH_MS));
            let _ = me.socket.shutdown(Shutdown::Both);
        });
    }

    fn close(&self) {
        if let Ok(mut outbox) = self.outbox.lock() {
            outbox.closed = true;
            outbox.frames.clear();
        }
        self.ready.notify_all();
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

/// The writer: sends frames as they come (everything waiting goes out together), and a ping
/// every [PING_MS]. Ends when the outbox is closed and drained.
fn write_loop(connection: Arc<Connection>, mut output: TcpStream) {
    let mut next_ping = Instant::now() + Duration::from_millis(PING_MS);
    loop {
        let batch: Vec<Frame> = {
            let Ok(mut outbox) = connection.outbox.lock() else {
                return;
            };
            loop {
                if !outbox.frames.is_empty() {
                    break outbox.frames.drain(..).collect();
                }
                if outbox.closed {
                    drop(outbox);
                    // Finished: the other side reads the end and closes too.
                    let _ = output.shutdown(Shutdown::Write);
                    return;
                }
                let now = Instant::now();
                if now >= next_ping {
                    next_ping = now + Duration::from_millis(PING_MS);
                    break vec![Frame::Ping];
                }
                outbox = match connection.ready.wait_timeout(outbox, next_ping - now) {
                    Ok((o, _)) => o,
                    Err(_) => return,
                };
            }
        };
        let mut text = String::new();
        for frame in &batch {
            if let Ok(line) = serde_json::to_string(frame) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        trace("out", &text);
        if output.write_all(text.as_bytes()).and_then(|_| output.flush()).is_err() {
            return;
        }
    }
}

/// Runs a connection until it closes. Returns whether the other side proved who it is.
fn run_connection(shared: &Arc<Shared>, socket: TcpStream, dialer: bool) -> bool {
    let key = shared.key.lock().ok().and_then(|k| k.clone());
    let Some(key) = key else {
        let _ = socket.shutdown(Shutdown::Both);
        return false;
    };
    let _ = socket.set_nodelay(true);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));
    let (Ok(reader), Ok(writer)) = (socket.try_clone(), socket.try_clone()) else {
        let _ = socket.shutdown(Shutdown::Both);
        return false;
    };
    let connection = Arc::new(Connection {
        socket,
        dialer,
        peer: Mutex::new(None),
        heard_at: AtomicI64::new(now_ns()),
        outbox: Mutex::new(Outbox { frames: Default::default(), closed: false }),
        ready: Condvar::new(),
        sent_ids: Mutex::new(HashSet::new()),
    });
    if let Ok(mut connections) = shared.connections.lock() {
        connections.push(connection.clone());
    }
    let writer_connection = connection.clone();
    let writer_thread = std::thread::Builder::new().name("link-write".into()).stack_size(256 * 1024).spawn(move || write_loop(writer_connection, writer));
    let mut input = BufReader::with_capacity(64 * 1024, reader);
    if let Some(peer) = handshake(shared, &connection, &mut input, &key) {
        let connected_peer = peer.clone();
        shared.post(move |link| {
            let callback = link.on_connected.borrow().clone();
            if let Some(callback) = callback {
                callback(connected_peer);
            }
        });
        let mut received_songs: HashMap<String, Song> = HashMap::new();
        while let Ok(Some(line)) = read_line(&mut input, MAX_LINE) {
            connection.heard_at.store(now_ns(), Ordering::Release);
            trace("in", &line);
            // Something newer than this app understands is skipped.
            let Ok(frame) = serde_json::from_str::<Frame>(&line) else {
                continue;
            };
            match frame {
                Frame::State { note, ids, current_index, songs, age } => {
                    let mut known = received_songs.clone();
                    for song in songs {
                        known.insert(song.id.clone(), song);
                    }
                    let list: Option<Vec<Song>> = ids.iter().map(|id| known.get(id).cloned()).collect();
                    received_songs = match &list {
                        Some(list) => ids.iter().cloned().zip(list.iter().cloned()).collect(),
                        None => known,
                    };
                    let peer = peer.clone();
                    shared.post(move |link| {
                        let callback = link.on_state.borrow().clone();
                        if let Some(callback) = callback {
                            callback(peer, note, list, current_index, age);
                        }
                    });
                }
                Frame::Library { at, likes, playlists, song, liked } => {
                    let peer = peer.clone();
                    shared.post(move |link| {
                        let callback = link.on_library.borrow().clone();
                        if let Some(callback) = callback {
                            callback(peer, LibraryChange { at, likes, playlists, song, liked });
                        }
                    });
                }
                _ => {}
            }
        }
    }
    // The writer stops with the outbox; the socket closes.
    if let Ok(mut outbox) = connection.outbox.lock() {
        outbox.closed = true;
        outbox.frames.clear();
    }
    connection.ready.notify_all();
    let _ = connection.socket.shutdown(Shutdown::Both);
    if let Ok(thread) = writer_thread {
        let _ = thread.join();
    }
    if let Ok(mut connections) = shared.connections.lock() {
        connections.retain(|c| !Arc::ptr_eq(c, &connection));
    }
    let peer = connection.peer();
    if let Some(peer) = &peer {
        shared.log(format!("Link to {peer} closed"));
        let others = shared.connections().iter().any(|c| c.peer().as_deref() == Some(peer.as_str()));
        if !others {
            let gone = peer.clone();
            shared.post(move |link| {
                let callback = link.on_disconnected.borrow().clone();
                if let Some(callback) = callback {
                    callback(gone);
                }
            });
        }
    }
    peer.is_some()
}

/// Both sides say hello with a random challenge, then answer the other's.
fn handshake(shared: &Shared, connection: &Connection, input: &mut impl BufRead, key: &[u8]) -> Option<String> {
    let mut nonce = [0u8; 16];
    random_bytes(&mut nonce);
    let mine = hex(&nonce);
    connection.push(Frame::Hello { nonce: mine.clone(), device: shared.device.clone(), name: shared.name.clone() });
    let hello = read_line(input, MAX_HELLO).ok()??;
    let Ok(Frame::Hello { nonce: theirs, device, name }) = serde_json::from_str::<Frame>(&hello) else {
        return None;
    };
    if device == shared.device || theirs.chars().count() < 16 {
        return None;
    }
    let (my_role, their_role) = if connection.dialer { ("dial", "listen") } else { ("listen", "dial") };
    connection.push(Frame::Proof { proof: hmac_hex(key, &format!("{my_role}|{theirs}|{mine}")) });
    let proof = read_line(input, MAX_HELLO).ok()??;
    let Ok(Frame::Proof { proof }) = serde_json::from_str::<Frame>(&proof) else {
        return None;
    };
    let expected = hmac_hex(key, &format!("{their_role}|{mine}|{theirs}"));
    if !constant_time_eq(expected.as_bytes(), proof.as_bytes()) {
        shared.log("A device that doesn't know your login tried to connect".into());
        return None;
    }
    if let Ok(mut peer) = connection.peer.lock() {
        *peer = Some(device.clone());
    }
    shared.log(format!("Linked with {name}"));
    Some(device)
}

/// MessageDigest.isEqual: compares without stopping at the first difference.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_match_kotlinx() {
        let hello = Frame::Hello { nonce: "ab".into(), device: "d".into(), name: "n".into() };
        assert_eq!(serde_json::to_string(&hello).unwrap(), r#"{"t":"hello","nonce":"ab","device":"d","name":"n"}"#);
        assert_eq!(serde_json::to_string(&Frame::Ping).unwrap(), r#"{"t":"ping"}"#);
        let state = Frame::State { note: "{}".into(), ids: vec!["a".into()], current_index: 0, songs: vec![], age: 0 };
        assert_eq!(serde_json::to_string(&state).unwrap(), r#"{"t":"state","note":"{}","ids":["a"],"currentIndex":0}"#);
        let library = Frame::Library { at: 5, likes: true, playlists: false, song: None, liked: false };
        assert_eq!(serde_json::to_string(&library).unwrap(), r#"{"t":"library","at":5,"likes":true}"#);
        let parsed: Frame = serde_json::from_str(r#"{"t":"state","note":"x","ids":[],"currentIndex":2,"age":7,"new":1}"#).unwrap();
        assert!(matches!(parsed, Frame::State { current_index: 2, age: 7, .. }));
        assert!(serde_json::from_str::<Frame>(r#"{"t":"future"}"#).is_err());
    }

    #[test]
    fn hmac_matches_rfc4231() {
        // RFC 4231 test case 2.
        assert_eq!(hmac_hex(b"Jefe", "what do ya want for nothing?"), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn reads_lines_with_limits() {
        let mut input = BufReader::new(&b"one\ntwo"[..]);
        assert_eq!(read_line(&mut input, 10).unwrap().as_deref(), Some("one"));
        assert_eq!(read_line(&mut input, 10).unwrap().as_deref(), Some("two"));
        assert_eq!(read_line(&mut input, 10).unwrap(), None);
        let mut long = BufReader::new(&b"0123456789abc\n"[..]);
        assert!(read_line(&mut long, 10).is_err());
    }
}
