//! A pretend device for the shared-playback harness (DesktopApp's SyncTest.kt, FakeDevice):
//! a queue and a position with the same rules as the apps, and the real Rust [QueueSync] and
//! link. The Kotlin harness starts it and drives it over stdin, so the same test sections run
//! with Kotlin and Rust devices in any pairing (the phone runs the Kotlin side).
//!
//! `sync_device LABEL CLIENT_NAME listen|dial DIR [--wrong-password] [--no-server]`
//! Commands, one per line, fields separated by tabs; one JSON answer line each on stdout
//! (logs go to stderr):
//!   start | watched B | pull | reset | play | pause | next | seek MS | move A B | remove P
//!   shuffle B | list SONGS INDEX SHUFFLE | restore SONGS INDEX POS HISTORY
//!   library LIKES PLAYLISTS SONG|- LIKED | listen B | heard | clearheard
//!   state | items | linkclose | disconnectall | close | kill

use std::cell::{Cell, RefCell};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use serde_json::{Value, json};
use zotify_core::data::api::{self, Api};
use zotify_core::data::models::Song;
use zotify_core::data::repository::MusicRepository;
use zotify_core::data::session_store::SessionStore;
use zotify_core::playback::shuffle;
use zotify_core::playback::source::QueueSource;
use zotify_core::sync::link::LibraryChange;
use zotify_core::sync::queue_sync::{self, QueueSnapshot, QueueSync, QueueSyncHost, RemoteQueue};
use zrt::rt::{self, Deferred};

fn elapsed() -> i64 {
    rt::elapsed_ms()
}

struct Device {
    sync: RefCell<Option<Rc<QueueSync>>>,
    items: RefCell<Vec<Song>>,
    current: Cell<i32>,
    shuffle: Cell<bool>,
    order: RefCell<Vec<i32>>,
    history: RefCell<Vec<Song>>,
    source: RefCell<QueueSource>,
    playing: Cell<bool>,
    pos_base: Cell<i64>,
    pos_at: Cell<i64>,
    loads: Cell<i64>,
    applies: Cell<i64>,
    paused_for_other: Cell<i64>,
    heard: RefCell<Vec<LibraryChange>>,
    listening: Cell<bool>,
}

impl Device {
    fn sync(&self) -> Rc<QueueSync> {
        self.sync.borrow().clone().expect("set at start")
    }

    fn position(&self) -> i64 {
        self.pos_base.get() + if self.playing.get() { elapsed() - self.pos_at.get() } else { 0 }
    }

    fn set_position(&self, ms: i64) {
        self.pos_base.set(ms);
        self.pos_at.set(elapsed());
    }

    fn current_id(&self) -> Option<String> {
        let current = self.current.get();
        if current < 0 {
            return None;
        }
        self.items.borrow().get(current as usize).map(|s| s.id.clone())
    }

    fn play_order(&self) -> Vec<i32> {
        if self.shuffle.get() { self.order.borrow().clone() } else { (0..self.items.borrow().len() as i32).collect() }
    }

    /// Queue indices of Up next, in play order.
    fn up_next_places(&self) -> Vec<i32> {
        let play_order = self.play_order();
        match play_order.iter().position(|&i| i == self.current.get()) {
            Some(at) => play_order[at + 1..].to_vec(),
            None => Vec::new(),
        }
    }

    fn up_next_ids(&self) -> Vec<String> {
        let items = self.items.borrow();
        self.up_next_places().iter().map(|&i| items[i as usize].id.clone()).collect()
    }

    fn play_list(&self, songs: Vec<Song>, index: i32, shuffle_on: bool) {
        let n = songs.len();
        *self.items.borrow_mut() = songs;
        self.current.set(index);
        self.shuffle.set(shuffle_on);
        *self.order.borrow_mut() = if shuffle_on { shuffle::create(n, index) } else { Vec::new() };
        self.history.borrow_mut().clear();
        *self.source.borrow_mut() = QueueSource::whole_list(Some("test".into()));
        self.playing.set(true);
        self.set_position(0);
        self.loads.set(self.loads.get() + 1);
        self.sync().changed(false);
    }

    fn restore_queue(&self, songs: Vec<Song>, index: i32, position_ms: i64, history: Vec<Song>) {
        *self.items.borrow_mut() = songs;
        self.current.set(index);
        self.shuffle.set(false);
        self.order.borrow_mut().clear();
        *self.history.borrow_mut() = history;
        *self.source.borrow_mut() = QueueSource::whole_list(Some("test".into()));
        self.playing.set(false);
        self.set_position(position_ms);
    }

    async fn play(&self) {
        self.sync().before_play(2_000).await;
        if self.current.get() < 0 {
            return;
        }
        let at = self.position();
        self.playing.set(true);
        self.set_position(at);
        self.loads.set(self.loads.get() + 1);
        self.sync().changed(false);
    }

    fn pause(&self) {
        self.set_position(self.position());
        self.playing.set(false);
        self.sync().changed(false);
    }

    /// Next in play order (keeps playing or paused as it was, like the phone's next).
    fn next(&self) {
        let play_order = self.play_order();
        if play_order.is_empty() {
            return;
        }
        let at = play_order.iter().position(|&i| i == self.current.get()).map_or(-1, |a| a as i64);
        let to = play_order[((at + 1) as usize) % play_order.len()];
        let current = self.items.borrow()[self.current.get() as usize].clone();
        {
            let mut history = self.history.borrow_mut();
            history.push(current);
            while history.len() > 100 {
                history.remove(0);
            }
        }
        self.current.set(to);
        self.set_position(0);
        if self.playing.get() {
            self.loads.set(self.loads.get() + 1);
        }
        self.sync().changed(false);
    }

    fn seek(&self, ms: i64) {
        self.set_position(ms);
        self.sync().changed(true);
    }

    /// Moves Up next's [from] to [to] (positions in Up next, kept in range).
    fn move_up_next(&self, from: i32, to: i32) {
        let size = self.up_next_ids().len() as i32;
        if size < 2 {
            return;
        }
        let a = from.clamp(0, size - 1) as usize;
        let b = to.clamp(0, size - 1) as usize;
        if a == b {
            return;
        }
        if !self.shuffle.get() {
            // In order, Up next is the songs after the current one (then round from the top).
            let places = self.up_next_places();
            let mut items = self.items.borrow_mut();
            let mut rotated: Vec<Song> = places.iter().map(|&i| items[i as usize].clone()).collect();
            let moved = rotated.remove(a);
            rotated.insert(b, moved);
            for (i, &place) in places.iter().enumerate() {
                items[place as usize] = rotated[i].clone();
            }
        } else {
            let mut list = self.order.borrow_mut();
            let start = list.iter().position(|&i| i == self.current.get()).map_or(0, |p| p + 1);
            let mut upcoming: Vec<i32> = list[start..].to_vec();
            let moved = upcoming.remove(a);
            upcoming.insert(b, moved);
            list.truncate(start);
            list.extend(upcoming);
        }
        self.sync().changed(false);
    }

    fn remove_up_next(&self, position: i32) {
        let places = self.up_next_places();
        if places.is_empty() {
            return;
        }
        let index = places[position.clamp(0, places.len() as i32 - 1) as usize];
        self.items.borrow_mut().remove(index as usize);
        if index < self.current.get() {
            self.current.set(self.current.get() - 1);
        }
        if self.shuffle.get() {
            let order: Vec<i32> = self.order.borrow().iter().filter(|&&i| i != index).map(|&i| if i > index { i - 1 } else { i }).collect();
            *self.order.borrow_mut() = order;
        }
        self.sync().changed(false);
    }

    fn turn_shuffle(&self, on: bool) {
        self.shuffle.set(on);
        let n = self.items.borrow().len();
        *self.order.borrow_mut() = if on { shuffle::create(n, self.current.get()) } else { Vec::new() };
        self.sync().changed(false);
    }

    fn state(&self) -> Value {
        let sync = self.sync();
        json!({
            "currentId": self.current_id(),
            "current": self.current.get(),
            "upNext": self.up_next_ids(),
            "history": self.history.borrow().iter().map(|s| s.id.clone()).collect::<Vec<_>>(),
            "shuffle": self.shuffle.get(),
            "source": serde_json::to_value(&*self.source.borrow()).unwrap_or(Value::Null),
            "playing": self.playing.get(),
            "position": self.position(),
            "loads": self.loads.get(),
            "applies": self.applies.get(),
            "pausedForOther": self.paused_for_other.get(),
            "live": sync.link().live(),
            "otherPlays": sync.other_device_plays(),
        })
    }
}

impl QueueSyncHost for Device {
    fn sync_snapshot(&self) -> Option<QueueSnapshot> {
        let items = self.items.borrow();
        let current = self.current.get();
        if items.is_empty() || current < 0 || current as usize >= items.len() {
            return None;
        }
        Some(QueueSnapshot {
            history_ids: self.history.borrow().iter().map(|s| s.id.clone()).collect(),
            item_ids: items.iter().map(|s| s.id.clone()).collect(),
            current_index: current,
            play_order: if self.shuffle.get() { Some(self.order.borrow().clone()) } else { None },
            shuffle: self.shuffle.get(),
            source: self.source.borrow().clone(),
            position_ms: self.position(),
            playing: self.playing.get(),
        })
    }

    fn sync_songs(&self) -> Vec<Song> {
        let mut songs = self.items.borrow().clone();
        songs.extend(self.history.borrow().iter().cloned());
        songs
    }

    fn apply_queue(&self, remote: RemoteQueue, keep_playing: bool) -> bool {
        if remote.items.is_empty() {
            return false;
        }
        if !keep_playing && self.playing.get() {
            return false;
        }
        let target = remote.items[remote.current_index as usize].id.clone();
        let same_song = self.current_id().as_deref() == Some(target.as_str());
        let n = remote.items.len();
        *self.items.borrow_mut() = remote.items;
        self.current.set(remote.current_index);
        self.shuffle.set(remote.shuffle);
        *self.order.borrow_mut() = match remote.play_order {
            Some(order) => order,
            None if remote.shuffle => shuffle::create(n, remote.current_index),
            None => Vec::new(),
        };
        *self.history.borrow_mut() = remote.history;
        *self.source.borrow_mut() = remote.source;
        let position = remote.position_ms;
        if !keep_playing {
            self.playing.set(false);
            self.set_position(position.unwrap_or_else(|| self.position()));
        } else if !same_song {
            self.set_position(position.unwrap_or(0));
            self.loads.set(self.loads.get() + 1);
        } else if let Some(p) = position {
            self.set_position(p);
        }
        self.applies.set(self.applies.get() + 1);
        true
    }

    fn follow_position(&self, position_ms: i64) {
        if !self.playing.get() {
            self.set_position(position_ms);
        }
    }

    fn pause_for_other_device(&self) {
        if !self.playing.get() {
            return;
        }
        self.set_position(self.position());
        self.playing.set(false);
        self.paused_for_other.set(self.paused_for_other.get() + 1);
    }
}

thread_local! {
    static DEVICE: RefCell<Option<Rc<Device>>> = const { RefCell::new(None) };
    static DONE: RefCell<Option<Deferred>> = const { RefCell::new(None) };
}

fn device() -> Rc<Device> {
    DEVICE.with(|d| d.borrow().clone().expect("made in main"))
}

fn answer(value: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn songs(text: &str) -> Vec<Song> {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("bad songs: {e}"))
}

fn flag(text: &str) -> bool {
    text == "true"
}

fn num(text: &str) -> i64 {
    text.parse().unwrap_or_else(|_| panic!("bad number: {text}"))
}

fn command(line: String) {
    let d = device();
    let f: Vec<&str> = line.split('\t').collect();
    let ok = || answer(json!({"ok": true}));
    match f[0] {
        "start" => {
            d.sync().start();
            ok()
        }
        "watched" => {
            d.sync().set_watched(flag(f[1]));
            ok()
        }
        "pull" => {
            d.sync().pull();
            ok()
        }
        "reset" => {
            d.sync().reset();
            ok()
        }
        "play" => {
            // The harness's launchPlay: started, not waited for.
            let dd = d.clone();
            rt::spawn(async move { dd.play().await });
            ok()
        }
        "pause" => {
            d.pause();
            ok()
        }
        "next" => {
            d.next();
            ok()
        }
        "seek" => {
            d.seek(num(f[1]));
            ok()
        }
        "move" => {
            d.move_up_next(num(f[1]) as i32, num(f[2]) as i32);
            ok()
        }
        "remove" => {
            d.remove_up_next(num(f[1]) as i32);
            ok()
        }
        "shuffle" => {
            d.turn_shuffle(flag(f[1]));
            ok()
        }
        "list" => {
            d.play_list(songs(f[1]), num(f[2]) as i32, flag(f[3]));
            ok()
        }
        "restore" => {
            d.restore_queue(songs(f[1]), num(f[2]) as i32, num(f[3]), songs(f[4]));
            ok()
        }
        "library" => {
            let song = (f[3] != "-").then(|| f[3].to_string());
            d.sync().library_changed(flag(f[1]), flag(f[2]), song, flag(f[4]));
            ok()
        }
        "listen" => {
            d.listening.set(flag(f[1]));
            ok()
        }
        "heard" => {
            let heard: Vec<Value> =
                d.heard.borrow().iter().map(|c| json!({"likes": c.likes, "playlists": c.playlists, "song": c.song, "liked": c.liked})).collect();
            answer(Value::Array(heard))
        }
        "clearheard" => {
            d.heard.borrow_mut().clear();
            ok()
        }
        "state" => answer(d.state()),
        "items" => answer(serde_json::to_value(&*d.items.borrow()).unwrap_or(Value::Null)),
        "linkclose" => {
            d.sync().link().close();
            ok()
        }
        "disconnectall" => {
            d.sync().link().disconnect_all();
            ok()
        }
        "close" => {
            let dd = d.clone();
            rt::spawn(async move {
                dd.sync().finish(3_000).await;
                answer(json!({"ok": true}));
                DONE.with(|done| done.borrow().as_ref().map(Deferred::complete));
            });
        }
        // Killed: no goodbye, no saving (the process just ends; its sockets close with it).
        "kill" => {
            ok();
            std::process::exit(0);
        }
        other => panic!("unknown command {other}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("usage: sync_device LABEL CLIENT_NAME listen|dial DIR [--wrong-password] [--no-server]");
        std::process::exit(2);
    }
    let label = args[1].clone();
    let client_name = args[2].clone();
    let listens = args[3] == "listen";
    let dir = PathBuf::from(&args[4]);
    let wrong_password = args.iter().any(|a| a == "--wrong-password");
    let no_server = args.iter().any(|a| a == "--no-server");

    rt::block_on(async move {
        let session = Rc::new(SessionStore::new(""));
        // The server always gets the real login (as SyncTest's shared repository does); only
        // the link sees a wrong one, so this device can't link but still syncs via the server
        // (and never trips the server's failed-login limits).
        let server_session = session.clone();
        let server_credentials = move || server_session.current_credentials();
        let credentials = move || {
            let mut c = session.current_credentials()?;
            if wrong_password {
                c.password = "not-the-password".into();
            }
            Some(c)
        };
        if credentials().is_none() {
            eprintln!("Sign in to the desktop app first");
            std::process::exit(2);
        }
        // No server: every call fails at once as if there were no connection (a dead proxy),
        // while the login (and so the link key) stays right.
        let agent = if no_server {
            ureq::Agent::config_builder().proxy(ureq::Proxy::new("http://127.0.0.1:9").ok()).tls_config(api::tls_config()).build().new_agent()
        } else {
            api::http_agent()
        };
        let repository = Rc::new(MusicRepository::new(Api::new(agent, server_credentials)));
        let log_label = label.clone();
        let sync = QueueSync::new(repository, &client_name, dir, credentials, listens, queue_sync::link_port(), true, move |line| {
            eprintln!("    [{log_label}] {line}")
        });
        let device = Rc::new(Device {
            sync: RefCell::new(Some(sync.clone())),
            items: RefCell::new(Vec::new()),
            current: Cell::new(-1),
            shuffle: Cell::new(false),
            order: RefCell::new(Vec::new()),
            history: RefCell::new(Vec::new()),
            source: RefCell::new(QueueSource::default()),
            playing: Cell::new(false),
            pos_base: Cell::new(0),
            pos_at: Cell::new(0),
            loads: Cell::new(0),
            applies: Cell::new(0),
            paused_for_other: Cell::new(0),
            heard: RefCell::new(Vec::new()),
            listening: Cell::new(false),
        });
        let host: Rc<dyn QueueSyncHost> = device.clone();
        let weak: Weak<dyn QueueSyncHost> = Rc::downgrade(&host);
        sync.set_host(weak);
        let heard_by = Rc::downgrade(&device);
        sync.set_on_library_changed(move |change| {
            if let Some(d) = heard_by.upgrade()
                && d.listening.get()
            {
                d.heard.borrow_mut().push(change);
            }
        });
        DEVICE.with(|d| *d.borrow_mut() = Some(device));
        let done = Deferred::new();
        DONE.with(|d| *d.borrow_mut() = Some(done.clone()));
        let main = rt::main_handle();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                main.post(move || command(line));
            }
            // The harness went away: end like a kill.
            std::process::exit(0);
        });
        answer(json!({"ready": true}));
        done.wait().await;
    });
}
