//! One queue for all your devices (handoff): what you play, Up next, shuffle and the position
//! are the same everywhere; one device plays at a time. A function-by-function port of the
//! Kotlin QueueSync (the phone runs that one): same notes, same rules, same timing.
//!
//! - **Live**: devices linked over Tailscale ([DeviceLink]) send each other every change at
//!   once. A device that isn't playing follows the one that is (its song and position), and
//!   any change made on it (Up next, next, a seek) goes to the device that plays. Pressing
//!   play takes the music over; the other device pauses.
//! - **Kept on the server** too, for devices that start later or can't link: the queue goes
//!   into the server's play queue (savePlayQueueByIndex: the songs played before, up to
//!   [HISTORY_SIZE], the current one, then the rest in play order), and a bookmark on the
//!   current song carries the rest as a note: [PREFIX] + JSON (a [Note]).
//! - Every change is a new revision ([Note::rev]): the newest wins, whichever way it arrives.
//! - Only online listening is shared.
//! - Players also tell the server their state (reportPlayback); that never counts as a play.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::data::api::{hex, random_bytes};
use crate::data::credentials::Credentials;
use crate::data::error::AppError;
use crate::data::models::Song;
use crate::data::repository::MusicRepository;
use crate::dirs;
use crate::playback::source::QueueSource;
use crate::rt::{self, AsyncMutex, Deferred, Job, JobExt};
use crate::sync::link::{DeviceLink, LibraryChange, PORT};

pub const PREFIX: &str = "zotify-queue/2 ";
const OLD_PREFIX: &str = "zotify-queue/1 ";
const HISTORY_SIZE: usize = 100;
const MAX_SONGS: usize = 1500;
const TICK_MS: i64 = 1_000;
const SLOW_TICK_MS: i64 = 5_000;
const CHECK_MS: i64 = 5_000;
const SERVER_CHECK_PLAYING_MS: i64 = 10_000;
const SERVER_CHECK_WATCHED_MS: i64 = 2_000;
const VERIFY_MS: i64 = 1_500;
const REFRESH_MS: i64 = 60_000;
const STALE_GRACE_MS: i64 = 30_000;
const LINK_GONE_GRACE_MS: i64 = 3_000;
const RECOVER_MS: i64 = 2_000;
const RACE_WINDOW_MS: i64 = 10_000;
const FRESH_MS: i64 = 3_000;
const START_PULL_MS: i64 = 4_000;
const POSITION_SLACK_MS: i64 = 1_500;
const SEEK_SLACK_MS: i64 = 3_000;
const END_MARGIN_MS: i64 = 2_000;
const MAX_NOTE_AGE_MS: i64 = 24 * 60 * 60_000;
const QUEUE_TRIES: usize = 4;
const QUEUE_RETRY_MS: i64 = 300;
const RETRY_MS: [i64; 4] = [2_000, 5_000, 15_000, 30_000];

/// The queue as this device has it, for [QueueSync]. Indices point into [item_ids].
#[derive(Clone, Debug)]
pub struct QueueSnapshot {
    /// Songs played before the current one, oldest first ("previous" goes back through them).
    pub history_ids: Vec<String>,
    /// The queue in its own (unshuffled) order.
    pub item_ids: Vec<String>,
    pub current_index: i32,
    /// With shuffle on, the order songs play in; None plays [item_ids] in order.
    pub play_order: Option<Vec<i32>>,
    pub shuffle: bool,
    pub source: QueueSource,
    pub position_ms: i64,
    /// Playing, or about to (play was pressed).
    pub playing: bool,
}

/// A queue from another device, to be put in place here.
#[derive(Clone, Debug)]
pub struct RemoteQueue {
    pub history: Vec<Song>,
    pub items: Vec<Song>,
    pub current_index: i32,
    pub play_order: Option<Vec<i32>>,
    pub shuffle: bool,
    pub source: QueueSource,
    /// Where to be in the current song; None: stay where you are (the same song, playing here).
    pub position_ms: Option<i64>,
}

/// What [QueueSync] needs from the device's queue. Called on the main thread.
pub trait QueueSyncHost {
    /// The queue now, or None if it's empty (or there's no player yet).
    fn sync_snapshot(&self) -> Option<QueueSnapshot>;
    /// The songs in the queue and its history, to send to another device.
    fn sync_songs(&self) -> Vec<Song>;
    /// Puts [remote] in place. [keep_playing]: music plays here and carries on (the current
    /// song isn't interrupted if it stays the same). Otherwise it's put in place paused, with
    /// no audio loaded. Returns false (changing nothing) if it can't be now.
    fn apply_queue(&self, remote: RemoteQueue, keep_playing: bool) -> bool;
    /// Shows where another device is in the current song (this one is paused).
    fn follow_position(&self, position_ms: i64);
    /// Another of your devices started playing: pause here, and let go of the audio.
    fn pause_for_other_device(&self);
}

/// A map that keeps its insertion order (kotlinx's LinkedHashMap) and compares like a map.
#[derive(Clone, Debug, Default)]
pub struct OrderedMap<V>(pub Vec<(String, V)>);

impl<V: PartialEq> PartialEq for OrderedMap<V> {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}

impl<V> OrderedMap<V> {
    pub fn get(&self, key: &str) -> Option<&V> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }

    /// Kotlin's `map + (key to value)`: replaced in place, or added at the end.
    pub fn plus(&self, key: &str, value: V) -> Self
    where
        V: Clone,
    {
        let mut out = self.clone();
        match out.0.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value,
            None => out.0.push((key.to_string(), value)),
        }
        out
    }
}

impl<V: Serialize> Serialize for OrderedMap<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for OrderedMap<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor<V>(std::marker::PhantomData<V>);
        impl<'de, V: Deserialize<'de>> Visitor<'de> for MapVisitor<V> {
            type Value = OrderedMap<V>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut out: Vec<(String, V)> = Vec::new();
                while let Some((k, v)) = access.next_entry::<String, V>()? {
                    match out.iter_mut().find(|(key, _)| *key == k) {
                        Some(entry) => entry.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(OrderedMap(out))
            }
        }
        deserializer.deserialize_map(MapVisitor(std::marker::PhantomData))
    }
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

fn is_zero_i32(n: &i32) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_empty_str(s: &str) -> bool {
    s.is_empty()
}

/// The shared state, as one device saved it (on the server, a note on the current song).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    /// Each change is the next revision; the highest wins (then the latest, then [by]).
    pub rev: i64,
    /// The device that made this revision (a random id per install) and its client name.
    pub by: String,
    pub name: String,
    /// When it was made (ms since 1970).
    pub at: i64,
    /// Where in the current song, at [at].
    pub pos: i64,
    /// The device playing it, if one is, and since when (its clock).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_name: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub since: i64,
    /// Which queue on the server this belongs to (a hash of its ids and current index).
    pub stamp: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub shuffle: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<QueueSource>,
    /// For each queue item, in the queue's own order, its place in the server's list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<Vec<i32>>,
    /// How many songs after the current one are Up next (the rest come round after).
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub up: i32,
    /// Where devices listen for links (device id → "address:port").
    #[serde(default, skip_serializing_if = "OrderedMap::is_empty")]
    pub links: OrderedMap<String>,
}

/// NOTE_ORDER: rev, then at, then by.
pub fn note_order(a: &Note, b: &Note) -> Ordering {
    a.rev.cmp(&b.rev).then(a.at.cmp(&b.at)).then_with(|| a.by.cmp(&b.by))
}

impl Note {
    pub fn is_newer_than(&self, other: Option<&Note>) -> bool {
        match other {
            None => true,
            Some(other) => note_order(self, other) == Ordering::Greater,
        }
    }
}

/// Kotlin's maxWithOrNull: the first of the greatest.
fn newest<'a>(notes: impl Iterator<Item = &'a Note>) -> Option<&'a Note> {
    let mut best: Option<&Note> = None;
    for note in notes {
        if best.is_none_or(|b| note_order(b, note) == Ordering::Less) {
            best = Some(note);
        }
    }
    best
}

/// The newest shared state this device knows of, and how it stands here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Known {
    pub note: Note,
    /// This device's queue key once [note] was in place.
    pub key: String,
    /// False if [note] is still to be put in place here.
    pub applied: bool,
    /// The position (ms) at [at] (wall clock).
    pub pos: i64,
    pub at: i64,
    /// The current song once [note] was in place here.
    #[serde(default, skip_serializing_if = "is_empty_str")]
    pub song_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncState {
    pub device: String,
    /// The highest revision seen.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rev: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<Known>,
    /// Other devices' link addresses (device id → "address:port").
    #[serde(default, skip_serializing_if = "OrderedMap::is_empty")]
    pub links: OrderedMap<String>,
    /// When likes or playlists were last changed here (wall clock).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub library_at: i64,
    /// The newest such change heard of from each other device (its own clock).
    #[serde(default, skip_serializing_if = "OrderedMap::is_empty")]
    pub library_seen: OrderedMap<i64>,
}

impl SyncState {
    fn new(device: String) -> Self {
        SyncState { device, rev: 0, known: None, links: OrderedMap::default(), library_at: 0, library_seen: OrderedMap::default() }
    }
}

#[derive(Clone)]
struct Layout {
    ids: Vec<String>,
    current_index: i32,
    up_next: i32,
    list: Option<Vec<i32>>,
    stamp: String,
}

struct Mark {
    song_id: String,
    note: Option<Note>,
}

struct Outgoing {
    note: Note,
    layout: Layout,
}

#[derive(Clone)]
struct Reported {
    song_id: String,
    playing: bool,
    position_ms: i64,
    at: i64,
}

/// A random version-4 UUID, as `UUID.randomUUID().toString()` writes it.
pub fn random_uuid() -> String {
    let mut b = [0u8; 16];
    random_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    hex(&digest[..12])
}

pub fn stamp_of(ids: &[String], current_index: i32) -> String {
    hash(&format!("{}@{}", ids.join(","), current_index))
}

fn elapsed() -> i64 {
    rt::elapsed_ms()
}

fn now() -> i64 {
    rt::now_ms()
}

pub struct QueueSync {
    this: Weak<QueueSync>,
    repository: Rc<MusicRepository>,
    /// This app's client name ("c" on every request): the name other devices see it by.
    client_name: String,
    state_file: PathBuf,
    /// Listens for your other devices (the laptop); otherwise connects to them (the phone).
    listens: bool,
    /// Off in builds that must not touch the shared queue (sharing never starts then).
    enabled: bool,
    log: Arc<dyn Fn(String) + Send + Sync>,
    host: RefCell<Option<Weak<dyn QueueSyncHost>>>,
    state: RefCell<SyncState>,
    link: Rc<DeviceLink>,

    /// One server conversation at a time.
    mutex: AsyncMutex,

    /// The device's own queue is back and the server has been asked: changes are shared.
    started: Cell<bool>,
    /// Another device's state is being put in place: what that changes here isn't new.
    applying: Cell<bool>,
    /// Someone is looking (the app is open).
    watched: Cell<bool>,

    /// Where the shared song is: [anchor_pos] at [anchor_at] (elapsed ms); it moves while someone plays.
    anchor_pos: Cell<i64>,
    anchor_at: Cell<i64>,
    /// The shared song's length (ms), for following it.
    current_length_ms: Cell<i64>,

    /// When playing started here (wall clock), to tell which device started last.
    playing_since: Cell<i64>,
    was_playing: Cell<bool>,

    /// Restarted after stopping while it played (killed): a linked device may know how far
    /// it got. Completed when one says, or given up after [RECOVER_MS].
    recovering: RefCell<Option<Deferred>>,

    /// When (elapsed ms) another device's state last came in (see [verify_now]).
    other_note_at: Cell<i64>,
    /// When (elapsed ms) the link to the device playing the shared song closed, since its last state.
    player_lost_at: Cell<Option<i64>>,

    /// The last time the server answered (elapsed ms).
    confirmed_at: Cell<i64>,
    reported: RefCell<Option<Reported>>,

    /// This device's newest note that the server doesn't have yet.
    outbox: RefCell<Option<Rc<Outgoing>>>,
    write_job: RefCell<Option<Job>>,
    write_again: Cell<bool>,
    write_failures: Cell<usize>,

    start_job: RefCell<Option<Job>>,
    verify_job: RefCell<Option<Job>>,
    evaluate_job: RefCell<Option<Job>>,
    evaluate_seek: Cell<bool>,
    loop_job: RefCell<Option<Job>>,

    /// A state from a linked device that came before this device was ready for it.
    waiting_link_state: RefCell<Option<Box<dyn FnOnce()>>>,

    /// Likes or playlists changed on another device: reload them ([LibraryChange::song]: a
    /// single like or unlike, which can be shown at once).
    on_library_changed: RefCell<Option<Rc<dyn Fn(LibraryChange)>>>,
}

impl QueueSync {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        repository: Rc<MusicRepository>,
        client_name: &str,
        directory: PathBuf,
        credentials: impl Fn() -> Option<Credentials> + 'static,
        listens: bool,
        listen_port: u16,
        enabled: bool,
        log: impl Fn(String) + Send + Sync + 'static,
    ) -> Rc<Self> {
        let log: Arc<dyn Fn(String) + Send + Sync> = Arc::new(log);
        let state_file = directory.join("sync.json");
        let state = match load(&state_file) {
            Some(state) => state,
            None => {
                let state = SyncState::new(random_uuid());
                write(&state_file, &state, &log);
                state
            }
        };
        let link = DeviceLink::new(&state.device, client_name, credentials, log.clone());
        let sync = Rc::new_cyclic(|this: &Weak<QueueSync>| QueueSync {
            this: this.clone(),
            repository,
            client_name: client_name.to_string(),
            state_file,
            listens,
            enabled,
            log,
            host: RefCell::new(None),
            state: RefCell::new(state),
            link,
            mutex: AsyncMutex::new(),
            started: Cell::new(false),
            applying: Cell::new(false),
            watched: Cell::new(false),
            anchor_pos: Cell::new(0),
            anchor_at: Cell::new(0),
            current_length_ms: Cell::new(0),
            playing_since: Cell::new(0),
            was_playing: Cell::new(false),
            recovering: RefCell::new(None),
            other_note_at: Cell::new(i64::MIN / 2),
            player_lost_at: Cell::new(None),
            confirmed_at: Cell::new(i64::MIN / 2),
            reported: RefCell::new(None),
            outbox: RefCell::new(None),
            write_job: RefCell::new(None),
            write_again: Cell::new(false),
            write_failures: Cell::new(0),
            start_job: RefCell::new(None),
            verify_job: RefCell::new(None),
            evaluate_job: RefCell::new(None),
            evaluate_seek: Cell::new(false),
            loop_job: RefCell::new(None),
            waiting_link_state: RefCell::new(None),
            on_library_changed: RefCell::new(None),
        });
        sync.init(listen_port);
        sync
    }

    fn init(&self, listen_port: u16) {
        if let Some(known) = &self.state.borrow().known {
            self.anchor_pos.set(known.pos);
            self.anchor_at.set(elapsed() - (now() - known.at).max(0));
        }
        let me = self.this.clone();
        *self.link.on_state.borrow_mut() = Some(Rc::new(move |peer, text, songs, current_index, age| {
            if let Some(me) = me.upgrade() {
                me.link_state(peer, text, songs, current_index, age);
            }
        }));
        let me = self.this.clone();
        *self.link.on_connected.borrow_mut() = Some(Rc::new(move |_peer| {
            let Some(me) = me.upgrade() else { return };
            me.send_to_link();
            // So a device that wasn't linked when something changed here catches up.
            let library_at = me.state.borrow().library_at;
            if library_at > 0 {
                me.link.send_library(&LibraryChange { at: library_at, likes: true, playlists: true, song: None, liked: false });
            }
        }));
        let me = self.this.clone();
        *self.link.on_library.borrow_mut() = Some(Rc::new(move |peer, change| {
            if let Some(me) = me.upgrade() {
                me.library_from_link(&peer, change);
            }
        }));
        let me = self.this.clone();
        *self.link.on_disconnected.borrow_mut() = Some(Rc::new(move |peer| {
            let Some(me) = me.upgrade() else { return };
            rt::spawn(async move {
                let player = me.state.borrow().known.as_ref().and_then(|k| k.note.player.clone());
                if !me.was_playing.get() && player.as_deref() == Some(peer.as_str()) && me.player_lost_at.get().is_none() {
                    me.player_lost_at.set(Some(elapsed()));
                }
            });
        }));
        let peers: Vec<String> = self.state.borrow().links.values().cloned().collect();
        self.link.set_peers(peers.iter());
        if self.listens && self.enabled {
            self.link.listen(listen_port);
        }
    }

    fn me(&self) -> Rc<QueueSync> {
        self.this.upgrade().expect("QueueSync lives as long as the app")
    }

    pub fn set_host(&self, host: Weak<dyn QueueSyncHost>) {
        *self.host.borrow_mut() = Some(host);
    }

    fn host(&self) -> Option<Rc<dyn QueueSyncHost>> {
        self.host.borrow().as_ref().and_then(Weak::upgrade)
    }

    fn snapshot(&self) -> Option<QueueSnapshot> {
        self.host()?.sync_snapshot()
    }

    pub fn set_on_library_changed(&self, f: impl Fn(LibraryChange) + 'static) {
        *self.on_library_changed.borrow_mut() = Some(Rc::new(f));
    }

    /// This device's id (kept in sync.json; your other devices know it).
    pub fn device(&self) -> String {
        self.state.borrow().device.clone()
    }

    /// The link to your other devices (tests read it).
    pub fn link(&self) -> &Rc<DeviceLink> {
        &self.link
    }

    fn log(&self, text: String) {
        (self.log)(text);
    }

    // What the device calls

    /// The device's queue is back (the app started, or the player came back): catch up with
    /// your other devices, then share changes made here.
    pub fn start(&self) {
        if !self.enabled {
            return;
        }
        self.link.refresh_key();
        self.started.set(false);
        self.start_job.cancel();
        let me = self.me();
        let job = rt::spawn(async move {
            rt::with_timeout_ms(START_PULL_MS, me.pull_now()).await;
            me.started.set(true);
            me.absorb_restore();
            let waiting = me.waiting_link_state.borrow_mut().take();
            if let Some(waiting) = waiting {
                waiting();
            }
            me.update();
            me.evaluate(false);
        });
        *self.start_job.borrow_mut() = Some(job);
    }

    /// Likes ([likes]) or playlists ([playlists]) were changed here and saved: tells linked devices.
    pub fn library_changed(&self, likes: bool, playlists: bool, song: Option<String>, liked: bool) {
        let at = now().max(self.state.borrow().library_at + 1);
        let mut next = self.state.borrow().clone();
        next.library_at = at;
        self.set_state(next);
        self.link.send_library(&LibraryChange { at, likes, playlists, song, liked });
    }

    fn library_from_link(&self, peer: &str, change: LibraryChange) {
        let seen = self.state.borrow().library_seen.get(peer).copied().unwrap_or(0);
        if peer == self.state.borrow().device || change.at <= seen {
            return;
        }
        let mut next = self.state.borrow().clone();
        next.library_seen = next.library_seen.plus(peer, change.at);
        self.set_state(next);
        let callback = self.on_library_changed.borrow().clone();
        if let Some(callback) = callback {
            callback(change);
        }
    }

    /// Another device plays and this one follows it: next and previous here skip there (play
    /// still moves the music here).
    pub fn other_device_plays(&self) -> bool {
        self.following_player()
    }

    /// Coming to the front: catch up with your other devices.
    pub fn pull(&self) {
        if !self.enabled {
            return;
        }
        let me = self.me();
        rt::spawn(async move { me.pull_now().await });
    }

    /// Whether someone is looking at this device (the app is open).
    pub fn set_watched(&self, watched: bool) {
        if self.watched.get() == watched {
            return;
        }
        self.watched.set(watched);
        self.update();
        if watched {
            self.link.retry_now();
            self.follow_now();
        }
    }

    /// Something may have changed here (the queue, the song, play/pause, a [seek]): shares it
    /// if it's new. Cheap when nothing changed. Changes made together are shared together.
    pub fn changed(&self, seek: bool) {
        if !self.started.get() || self.applying.get() {
            return;
        }
        self.evaluate_seek.set(self.evaluate_seek.get() || seek);
        if self.evaluate_job.is_active() {
            return;
        }
        // On the next turn of the main thread, so a skip and a play count as one change.
        let me = self.me();
        let job = rt::spawn_later(async move {
            let was_seek = me.evaluate_seek.replace(false);
            me.evaluate(was_seek);
        });
        *self.evaluate_job.borrow_mut() = Some(job);
    }

    /// Sends anything waiting now (the app is going to the background or closing).
    pub fn flush(&self) {
        if !self.started.get() || self.applying.get() {
            return;
        }
        self.evaluate(false);
    }

    /// Play was pressed: first catch up with your other devices (waits at most [timeout_ms]).
    pub async fn before_play(&self, timeout_ms: i64) {
        if !self.enabled {
            return;
        }
        // A live link keeps this device up to date; otherwise ask the server.
        if !self.link.live() && elapsed() - self.confirmed_at.get() >= FRESH_MS {
            rt::with_timeout_ms(timeout_ms, self.pull_now()).await;
        }
        self.follow_now();
    }

    /// The player went away (the phone's player service stopped).
    pub fn stopped(&self) {
        self.start_job.cancel();
        *self.recovering.borrow_mut() = None;
        self.started.set(false);
        self.was_playing.set(false);
        self.report_stopped();
        self.update();
    }

    /// The app is quitting: sends what's still waiting and says playback stopped, waiting at
    /// most [timeout_ms] for the server.
    pub async fn finish(&self, timeout_ms: i64) {
        self.flush();
        self.start_job.cancel();
        *self.recovering.borrow_mut() = None;
        self.started.set(false);
        self.was_playing.set(false);
        self.update();
        rt::with_timeout_ms(timeout_ms, async {
            let job = self.write_job.borrow().clone();
            if let Some(job) = job {
                job.join().await;
            }
            if self.outbox.borrow().is_some() {
                let _guard = self.mutex.lock().await;
                self.write_now().await;
            }
            if let Some(job) = self.report_stopped() {
                job.join().await;
            }
        })
        .await;
        self.link.close();
    }

    /// Signed out: forget what was shared (this device's id stays).
    pub fn reset(&self) {
        self.report_stopped();
        self.start_job.cancel();
        self.started.set(false);
        self.was_playing.set(false);
        *self.outbox.borrow_mut() = None;
        self.write_job.cancel();
        self.verify_job.cancel();
        *self.waiting_link_state.borrow_mut() = None;
        *self.recovering.borrow_mut() = None;
        self.player_lost_at.set(None);
        let device = self.state.borrow().device.clone();
        self.set_state(SyncState::new(device));
        // Linked devices proved they knew the old login, not necessarily the next one.
        self.link.disconnect_all();
        self.update();
    }

    // Deciding what's new here

    fn evaluate(&self, seek: bool) {
        if !self.started.get() || self.applying.get() {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        if snapshot.playing && !self.was_playing.get() {
            self.playing_since.set(now());
        }
        let playing_changed = snapshot.playing != self.was_playing.get();
        self.was_playing.set(snapshot.playing);
        self.report(&snapshot);
        let waiting = self.recovering.borrow().clone();
        if let Some(waiting) = waiting {
            // Restarted, finding out where it stopped: that comes first, unless it plays again.
            if !snapshot.playing {
                if playing_changed {
                    self.update();
                }
                return;
            }
            *self.recovering.borrow_mut() = None;
            waiting.complete();
        }
        if self.differs(&snapshot, seek) {
            self.publish(&snapshot, seek);
        }
        // After sending: pausing with the app closed ends the link, and "paused" goes out first.
        if playing_changed {
            self.update();
        }
    }

    /// Whether [snapshot] is something the other devices don't have yet.
    fn differs(&self, snapshot: &QueueSnapshot, seek: bool) -> bool {
        let Some(known) = self.state.borrow().known.clone() else {
            return true;
        };
        // Another device's queue that couldn't be put in place here: only playing replaces it.
        if !known.applied {
            return snapshot.playing;
        }
        if key_of(snapshot) != known.key {
            return true;
        }
        let device = self.state.borrow().device.clone();
        if snapshot.playing != (known.note.player.as_deref() == Some(device.as_str())) {
            return true;
        }
        let expected = self.expected_position(false);
        if snapshot.playing {
            return elapsed() - self.anchor_at.get() >= REFRESH_MS || (snapshot.position_ms - expected).abs() > SEEK_SLACK_MS;
        }
        seek && (snapshot.position_ms - expected).abs() > POSITION_SLACK_MS
    }

    /// Sends this device's state as the newest: to linked devices at once, and to the server.
    fn publish(&self, snapshot: &QueueSnapshot, seek: bool) {
        let state = self.state.borrow().clone();
        let known_state = state.known.as_ref().filter(|k| k.applied);
        let known = known_state.map(|k| &k.note);
        let song_id = snapshot.item_ids[snapshot.current_index as usize].clone();
        // Not playing here while another device plays: a change made here goes to that one.
        let other_player = known.filter(|n| !snapshot.playing && n.player.is_some() && n.player.as_deref() != Some(state.device.as_str()));
        // On the song the other device plays, that device's position stands (unless you moved
        // it); another song starts where it is here.
        let position = if other_player.is_some() && !seek && known_state.is_some_and(|k| k.song_id == song_id) {
            self.expected_position(false)
        } else {
            snapshot.position_ms
        };
        let layout = layout_of(snapshot);
        let wall = now();
        let note = Note {
            rev: state.rev + 1,
            by: state.device.clone(),
            name: self.client_name.clone(),
            at: wall,
            pos: position,
            player: if snapshot.playing { Some(state.device.clone()) } else { other_player.and_then(|n| n.player.clone()) },
            player_name: if snapshot.playing { Some(self.client_name.clone()) } else { other_player.and_then(|n| n.player_name.clone()) },
            since: if snapshot.playing { self.playing_since.get() } else { other_player.map(|n| n.since).unwrap_or(0) },
            stamp: layout.stamp.clone(),
            shuffle: snapshot.shuffle,
            source: Some(snapshot.source.clone()),
            list: layout.list.clone(),
            up: layout.up_next,
            links: self.links_to_share(),
        };
        self.anchor_pos.set(position);
        self.anchor_at.set(elapsed());
        self.player_lost_at.set(None);
        let mut next = state.clone();
        next.rev = note.rev;
        next.known = Some(Known { note: note.clone(), key: key_of(snapshot), applied: true, pos: position, at: wall, song_id });
        self.set_state(next);
        *self.outbox.borrow_mut() = Some(Rc::new(Outgoing { note, layout }));
        self.send_to_link();
        self.request_write();
        self.update();
    }

    /// Right after the device's own queue came back: whatever restoring it changed (it can't
    /// be quite the same) is not news. Only what's done from now on is shared.
    fn absorb_restore(&self) {
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let Some(known) = self.state.borrow().known.clone() else {
            self.publish(&snapshot, false);
            return;
        };
        if !known.applied || snapshot.playing {
            return;
        }
        let device = self.state.borrow().device.clone();
        let was_player = known.note.player.as_deref() == Some(device.as_str());
        let key = key_of(&snapshot);
        if key == known.key && !was_player {
            return;
        }
        if was_player {
            // This device was playing when it stopped (killed, or the player went away): it
            // isn't any more. A linked device may know how far it got; ask it briefly, then
            // say so.
            if !self.state.borrow().links.0.iter().any(|(k, _)| *k != device) {
                self.publish(&snapshot, false);
                return;
            }
            let waiting = Deferred::new();
            *self.recovering.borrow_mut() = Some(waiting.clone());
            self.update();
            self.link.retry_now();
            let me = self.me();
            rt::spawn(async move {
                rt::with_timeout_ms(RECOVER_MS, waiting.wait()).await;
                if me.recovering.borrow().as_ref().is_some_and(|r| r.same(&waiting)) {
                    *me.recovering.borrow_mut() = None;
                }
                me.update();
                let Some(now_snapshot) = me.snapshot() else {
                    return;
                };
                // Still the note from before (no newer state came in), and not playing again.
                let still_player = me.state.borrow().known.as_ref().is_some_and(|k| k.note.player.as_deref() == Some(me.state.borrow().device.as_str()));
                if still_player && !now_snapshot.playing && !me.was_playing.get() {
                    me.publish(&now_snapshot, false);
                }
            });
            return;
        }
        if layout_of(&snapshot).stamp != known.note.stamp {
            // The queue saved here isn't the shared one it last had (closed before saving it):
            // take the shared one again, rather than show something the other devices don't.
            let mut next = self.state.borrow().clone();
            if let Some(k) = next.known.as_mut() {
                k.applied = false;
            }
            self.set_state(next);
            let note = known.note.clone();
            let me = self.me();
            rt::spawn(async move {
                let received_at = server_received_at(&note);
                me.receive(&note, received_at, me.server_queue(&note)).await;
            });
            return;
        }
        let mut next = self.state.borrow().clone();
        if let Some(k) = next.known.as_mut() {
            k.key = key;
        }
        self.set_state(next);
    }

    // Taking in another device's state

    /// A state from a linked device (songs None: some are missing, so the server's are used).
    fn link_state(&self, peer: String, text: String, songs: Option<Vec<Song>>, current_index: i32, age_ms: i64) {
        let Some(note) = parse(&text) else { return };
        self.learn_links(&note);
        if note.by != self.state.borrow().device {
            self.other_note_at.set(elapsed());
        }
        let age = age_ms.clamp(0, MAX_NOTE_AGE_MS);
        // The note's position was true [age] before it was sent (it may be an earlier note, sent again).
        let received_at = elapsed() - age;
        let me = self.me();
        let take = move || {
            rt::spawn(async move {
                let waiting = me.recovering.borrow().clone();
                let known = me.state.borrow().known.clone();
                let device = me.state.borrow().device.clone();
                let same_note = known.as_ref().is_some_and(|k| k.note == note);
                if waiting.is_some() && same_note && note.player.as_deref() == Some(device.as_str()) {
                    // This device's own last state, as the other device last heard it play.
                    me.recover_position(note.pos + age);
                } else if same_note && known.as_ref().is_some_and(|k| k.applied) && note.player.as_deref() == Some(peer.as_str()) && peer != device {
                    // The playing device, linked again, says where it is now.
                    me.anchor_pos.set(note.pos);
                    me.anchor_at.set(received_at);
                    me.player_lost_at.set(None);
                    me.follow_now();
                } else {
                    let from_link = songs.as_ref().and_then(|s| remote_of(s, current_index, &note));
                    match from_link {
                        Some(remote) => me.receive(&note, received_at, async move { Some(remote) }).await,
                        None => me.receive(&note, received_at, me.server_queue(&note)).await,
                    }
                    me.schedule_verify();
                }
                if let Some(waiting) = waiting {
                    waiting.complete();
                }
            });
        };
        if !self.started.get() {
            *self.waiting_link_state.borrow_mut() = Some(Box::new(take));
        } else {
            take();
        }
    }

    /// After a restart: the song was at [position_ms] when this device stopped (a linked
    /// device's guess).
    fn recover_position(&self, position_ms: i64) {
        let Some(host) = self.host() else { return };
        let Some(snapshot) = host.sync_snapshot() else {
            return;
        };
        if snapshot.playing {
            return;
        }
        let Some(song_id) = snapshot.item_ids.get(snapshot.current_index as usize).cloned() else {
            return;
        };
        if Some(song_id.as_str()) != self.state.borrow().known.as_ref().map(|k| k.song_id.as_str()) {
            return;
        }
        let Some(song) = host.sync_songs().into_iter().find(|s| s.id == song_id) else {
            return;
        };
        let position = clamp_to_song(position_ms, &song);
        // Saved positions lag a little behind; only ever forward from them.
        if position <= snapshot.position_ms {
            return;
        }
        self.log(format!("Picking up where it stopped ({} s)", position / 1000));
        self.applying(|| host.follow_position(position));
    }

    /// Whether [note] is news here.
    fn wants(&self, note: &Note) -> bool {
        let state = self.state.borrow();
        let Some(known) = &state.known else {
            return true;
        };
        note.is_newer_than(Some(&known.note)) || (*note == known.note && !known.applied)
    }

    /// Puts another device's [note] in place, if it's news ([received_at]: when its position
    /// was true, elapsed ms). [queue] gets the songs (only run if it's news).
    async fn receive(&self, note: &Note, received_at: i64, queue: impl Future<Output = Option<RemoteQueue>>) {
        if !self.wants(note) {
            return;
        }
        let device = self.state.borrow().device.clone();
        if note.by != device {
            self.other_note_at.set(elapsed());
        }
        if note.rev > self.state.borrow().rev {
            let mut next = self.state.borrow().clone();
            next.rev = note.rev;
            self.set_state(next);
        }
        let Some(remote) = queue.await else {
            self.log(format!("Couldn't get the queue for {}'s note", note.name));
            return;
        };
        // Something newer may have arrived while the songs were fetched.
        if !self.wants(note) {
            return;
        }
        let Some(host) = self.host() else { return };
        let snapshot = host.sync_snapshot();
        let playing_here = snapshot.as_ref().is_some_and(|s| s.playing) && self.started.get();
        let now_elapsed = elapsed();
        let position = position_of(note, &remote, received_at, now_elapsed);
        if !playing_here {
            self.place(note, remote, Some(position), false);
        } else if note.player.as_deref() == Some(device.as_str()) {
            // Changed on another device while it plays here: carry on with the change.
            let snapshot = snapshot.expect("playing here");
            let same_song = snapshot.item_ids[snapshot.current_index as usize] == remote.items[remote.current_index as usize].id;
            let seek = !same_song || (position - snapshot.position_ms).abs() > SEEK_SLACK_MS;
            self.place(note, remote, if seek { Some(position) } else { None }, true);
        } else if note.player.is_some() && note.since >= self.playing_since.get() {
            self.log(format!("Playing on {}: pausing here", note.player_name.clone().unwrap_or_default()));
            self.applying(|| host.pause_for_other_device());
            self.was_playing.set(false);
            self.report_stopped();
            self.place(note, remote, Some(position), false);
        } else if let Some(snapshot) = snapshot {
            // Playing here, and since after that device's note: this device's state wins.
            self.publish(&snapshot, false);
        }
    }

    fn place(&self, note: &Note, remote: RemoteQueue, position: Option<i64>, keep_playing: bool) {
        let Some(host) = self.host() else { return };
        let length_ms = remote.items[remote.current_index as usize].duration_seconds as i64 * 1000;
        let placed = RemoteQueue { position_ms: position, ..remote };
        let ok = self.applying(|| host.apply_queue(placed, keep_playing));
        let after = host.sync_snapshot();
        let wall = now();
        let after = match after {
            Some(after) if ok => after,
            _ => {
                let mut next = self.state.borrow().clone();
                next.known = Some(Known { note: note.clone(), key: String::new(), applied: false, pos: note.pos, at: wall, song_id: String::new() });
                self.set_state(next);
                return;
            }
        };
        // [position] is where the song is now (worked out from received_at); None kept this device's.
        self.anchor_pos.set(position.unwrap_or(after.position_ms));
        self.anchor_at.set(elapsed());
        self.player_lost_at.set(None);
        self.current_length_ms.set(length_ms);
        let mut next = self.state.borrow().clone();
        next.known = Some(Known {
            note: note.clone(),
            key: key_of(&after),
            applied: true,
            pos: self.anchor_pos.get(),
            at: wall,
            song_id: after.item_ids[after.current_index as usize].clone(),
        });
        self.set_state(next);
        self.log(format!("Now in step with {}", note.name));
        self.update();
    }

    /// Where the shared song is now (moving on while a device plays it). If the link to that
    /// device closed, it stops moving on: at the moment it closed ([when_gone]) or a moment after.
    fn expected_position(&self, when_gone: bool) -> i64 {
        let state = self.state.borrow();
        let Some(note) = state.known.as_ref().map(|k| &k.note) else {
            return self.anchor_pos.get();
        };
        let Some(player) = &note.player else {
            return self.anchor_pos.get();
        };
        let mut until = elapsed();
        if *player != state.device
            && let Some(lost) = self.player_lost_at.get()
        {
            until = until.min(lost + if when_gone { 0 } else { LINK_GONE_GRACE_MS });
        }
        self.anchor_pos.get() + (until - self.anchor_at.get()).max(0)
    }

    /// Following another device that plays: show where it is now.
    fn follow_now(&self) {
        if !self.following_player() {
            return;
        }
        let Some(host) = self.host() else { return };
        let Some(snapshot) = host.sync_snapshot() else {
            return;
        };
        // Only on the song the other device plays (a song chosen here starts where it is).
        let current = snapshot.item_ids.get(snapshot.current_index as usize).cloned();
        if current.as_deref() != self.state.borrow().known.as_ref().map(|k| k.song_id.as_str()) {
            return;
        }
        let length = self.current_length_ms.get();
        let expected = self.expected_position(false);
        let position = if length > END_MARGIN_MS { expected.clamp(0, length - END_MARGIN_MS) } else { expected.max(0) };
        if (position - snapshot.position_ms).abs() < 250 {
            return;
        }
        self.applying(|| host.follow_position(position));
    }

    /// This device isn't playing, and follows another device that is (and is still heard from).
    fn following_player(&self) -> bool {
        if !self.started.get() || self.was_playing.get() {
            return false;
        }
        let state = self.state.borrow();
        let Some(known) = state.known.as_ref().filter(|k| k.applied) else {
            return false;
        };
        let Some(player) = &known.note.player else {
            return false;
        };
        if *player == state.device {
            return false;
        }
        if self.link.is_live(player) {
            return true;
        }
        // The link to it closed since its last state (e.g. the app was killed): it isn't heard
        // any more, so stop moving on after a moment (it sends its state again if it comes back).
        if let Some(lost) = self.player_lost_at.get() {
            return elapsed() - lost < LINK_GONE_GRACE_MS;
        }
        if self.link.is_live(player) {
            return true;
        }
        // Heard from lately (a player refreshes its note every minute).
        now() - known.note.at < REFRESH_MS + STALE_GRACE_MS
    }

    fn applying<T>(&self, block: impl FnOnce() -> T) -> T {
        let before = self.applying.replace(true);
        let result = block();
        self.applying.set(before);
        result
    }

    // The link

    /// Sends this device's current state to linked devices (when it's in place here).
    fn send_to_link(&self) {
        if !self.link.connected() {
            return;
        }
        let Some(known) = self.state.borrow().known.clone().filter(|k| k.applied) else {
            return;
        };
        let Some(host) = self.host() else { return };
        let Some(snapshot) = host.sync_snapshot() else {
            return;
        };
        let layout = layout_of(&snapshot);
        if layout.stamp != known.note.stamp {
            return;
        }
        let mut songs = HashMap::new();
        for song in host.sync_songs() {
            songs.insert(song.id.clone(), song);
        }
        // A note naming this device as playing while it doesn't is from before it stopped
        // (restarted): it says where it is once it knows.
        let device = self.state.borrow().device.clone();
        let player = known.note.player.clone();
        if player.as_deref() == Some(device.as_str()) && !snapshot.playing {
            return;
        }
        // How far the song has moved on since the note's position (while a device plays it;
        // one it lost the link to: until then).
        let at = if snapshot.playing { snapshot.position_ms } else { self.expected_position(true) };
        let age = if player.is_some() { (at - known.note.pos).max(0) } else { 0 };
        let Ok(text) = serde_json::to_string(&known.note) else {
            return;
        };
        self.link.send(&text, &layout.ids, layout.current_index, &songs, age);
    }

    fn learn_links(&self, note: &Note) {
        let device = self.state.borrow().device.clone();
        let learned: Vec<(String, String)> = note.links.0.iter().filter(|(k, _)| *k != device).cloned().collect();
        let known_all = learned.iter().all(|(k, v)| self.state.borrow().links.get(k) == Some(v));
        if learned.is_empty() || known_all {
            return;
        }
        let mut next = self.state.borrow().clone();
        for (k, v) in learned {
            next.links = next.links.plus(&k, v);
        }
        self.set_state(next);
        let peers: Vec<String> = self.state.borrow().links.values().cloned().collect();
        self.link.set_peers(peers.iter());
        self.link.retry_now();
    }

    fn links_to_share(&self) -> OrderedMap<String> {
        let own = if self.listens { self.link.address() } else { None };
        let state = self.state.borrow();
        match own {
            Some(own) => state.links.plus(&state.device, own),
            None => state.links.clone(),
        }
    }

    // Background work

    /// Starts or stops the link and the regular checks, as playing and watching change.
    fn update(&self) {
        if !self.listens {
            self.link.set_wanted(self.started.get() && (self.watched.get() || self.was_playing.get() || self.recovering.borrow().is_some()));
        }
        let needed = self.started.get() && (self.watched.get() || self.was_playing.get());
        if !needed {
            self.loop_job.cancel();
            *self.loop_job.borrow_mut() = None;
            return;
        }
        if self.loop_job.is_active() {
            return;
        }
        let me = self.me();
        let job = rt::spawn(async move {
            let mut last_check = elapsed();
            let mut last_server = elapsed();
            loop {
                rt::sleep_ms(if me.watched.get() { TICK_MS } else { SLOW_TICK_MS }).await;
                let now = elapsed();
                if me.watched.get() {
                    me.follow_now();
                }
                if me.was_playing.get() && now - last_check >= CHECK_MS {
                    last_check = now;
                    me.evaluate(false);
                }
                // Without a link, the server is how changes elsewhere are heard of.
                let server_every = if me.was_playing.get() { SERVER_CHECK_PLAYING_MS } else { SERVER_CHECK_WATCHED_MS };
                if !me.link.live() && now - last_server >= server_every && !me.mutex.is_locked() {
                    last_server = now;
                    me.pull_now().await;
                }
            }
        });
        *self.loop_job.borrow_mut() = Some(job);
    }

    // The server

    /// Reads the newest note on the server and takes it in if it's news.
    async fn pull_now(&self) {
        let _guard = self.mutex.lock().await;
        let Some(marks) = self.sidecars().await else {
            return;
        };
        self.confirmed_at.set(elapsed());
        let notes: Vec<Note> = marks.iter().filter_map(|m| m.note.clone()).collect();
        for note in &notes {
            self.learn_links(note);
        }
        let newest = newest(notes.iter()).cloned();
        match newest {
            Some(newest) if self.wants(&newest) => {
                self.receive(&newest, server_received_at(&newest), self.server_queue(&newest)).await;
            }
            None if self.started.get() => {
                if let Some(snapshot) = self.snapshot() {
                    self.publish(&snapshot, false);
                }
            }
            _ => {
                if self.outbox.borrow().is_some() {
                    self.request_write();
                }
            }
        }
        self.announce(&marks).await;
    }

    /// The laptop makes sure the newest note says where it listens, so the phone can link.
    async fn announce(&self, marks: &[Mark]) {
        if !self.listens {
            return;
        }
        let Some(own) = self.link.address() else {
            return;
        };
        let mut best: Option<&Mark> = None;
        for mark in marks.iter().filter(|m| m.note.is_some()) {
            let better = match best {
                None => true,
                Some(b) => note_order(b.note.as_ref().expect("filtered"), mark.note.as_ref().expect("filtered")) == Ordering::Less,
            };
            if better {
                best = Some(mark);
            }
        }
        let Some(mark) = best else { return };
        let note = mark.note.clone().expect("filtered");
        let device = self.state.borrow().device.clone();
        if note.links.get(&device) == Some(&own) || self.outbox.borrow().is_some() {
            return;
        }
        let updated = Note { links: note.links.plus(&device, own), ..note.clone() };
        let Ok(text) = serde_json::to_string(&updated) else {
            return;
        };
        let song_id = mark.song_id.clone();
        self.send(self.repository.save_bookmark(&song_id, note.pos, &format!("{PREFIX}{text}"))).await;
    }

    fn request_write(&self) {
        self.write_again.set(true);
        if self.write_job.is_active() {
            return;
        }
        let me = self.me();
        let job = rt::spawn(async move {
            while me.write_again.get() {
                me.write_again.set(false);
                let ok = {
                    let _guard = me.mutex.lock().await;
                    me.write_now().await
                };
                if !ok {
                    // The server can't be reached: try again a little later (if it's still news then).
                    me.write_failures.set(me.write_failures.get() + 1);
                    let delay = RETRY_MS[(me.write_failures.get() - 1).min(RETRY_MS.len() - 1)];
                    rt::sleep_ms(delay).await;
                    me.write_again.set(me.outbox.borrow().is_some());
                } else {
                    me.write_failures.set(0);
                }
            }
        });
        *self.write_job.borrow_mut() = Some(job);
    }

    /// Puts [outbox] on the server unless something newer is there. False: the server can't
    /// be reached.
    async fn write_now(&self) -> bool {
        let Some(out) = self.outbox.borrow().clone() else {
            return true;
        };
        let Some(marks) = self.sidecars().await else {
            return false;
        };
        self.confirmed_at.set(elapsed());
        let notes: Vec<Note> = marks.iter().filter_map(|m| m.note.clone()).collect();
        let newest = newest(notes.iter()).cloned();
        let is_current = |me: &QueueSync| me.outbox.borrow().as_ref().is_some_and(|o| Rc::ptr_eq(o, &out));
        if let Some(newest) = &newest
            && *newest == out.note
        {
            if is_current(self) {
                *self.outbox.borrow_mut() = None;
            }
            return true;
        }
        if let Some(newest) = &newest
            && newest.is_newer_than(Some(&out.note))
        {
            // Something newer is on the server: this note is out of date.
            if is_current(self) {
                *self.outbox.borrow_mut() = None;
            }
            if self.wants(newest) {
                self.receive(newest, server_received_at(newest), self.server_queue(newest)).await;
            }
            return true;
        }
        if !self.put(&out.note, &out.layout, &marks, newest.as_ref(), false).await {
            return false;
        }
        if is_current(self) {
            *self.outbox.borrow_mut() = None;
        }
        self.schedule_verify();
        true
    }

    /// Writes [note] (with its [layout]) as the server's state, replacing every other note.
    async fn put(&self, note: &Note, layout: &Layout, marks: &[Mark], newest: Option<&Note>, queue_too: bool) -> bool {
        let current = layout.ids[layout.current_index as usize].clone();
        let Ok(text) = serde_json::to_string(note) else {
            return false;
        };
        let repository = self.repository.clone();
        let several = marks.iter().filter(|m| m.note.is_some()).count() > 1;
        let save_queue = queue_too || newest.map(|n| n.stamp.as_str()) != Some(note.stamp.as_str()) || several;
        let others: Vec<String> = marks.iter().filter(|m| m.song_id != current).map(|m| m.song_id.clone()).collect();
        let ids = layout.ids.clone();
        let index = layout.current_index;
        let pos = note.pos;
        self.send(async move {
            if save_queue {
                repository.save_server_queue(&ids, index, pos).await?;
            }
            repository.save_bookmark(&current, pos, &format!("{PREFIX}{text}")).await?;
            for old in others {
                repository.delete_bookmark(&old).await?;
            }
            Ok(())
        })
        .await
    }

    /// Checks the server a moment after changes, in case two devices wrote at once.
    fn schedule_verify(&self) {
        self.verify_job.cancel();
        let me = self.me();
        let job = rt::spawn(async move {
            rt::sleep_ms(VERIFY_MS).await;
            let _guard = me.mutex.lock().await;
            me.verify_now().await;
        });
        *self.verify_job.borrow_mut() = Some(job);
    }

    /// Two devices writing at the same moment can leave the server with the older state (the
    /// devices themselves agree, over the link). The newest state known here is put back then.
    async fn verify_now(&self) {
        if self.outbox.borrow().is_some() {
            return; // A write is on its way anyway.
        }
        let Some(known) = self.state.borrow().known.clone().filter(|k| k.applied) else {
            return;
        };
        let Some(marks) = self.sidecars().await else {
            return;
        };
        self.confirmed_at.set(elapsed());
        let notes: Vec<Note> = marks.iter().filter_map(|m| m.note.clone()).collect();
        let newest = newest(notes.iter()).cloned();
        if let Some(newest) = &newest
            && newest.is_newer_than(Some(&known.note))
        {
            if self.wants(newest) {
                self.receive(newest, server_received_at(newest), self.server_queue(newest)).await;
            }
            return;
        }
        let notes_match = newest.as_ref().is_some_and(|n| note_order(n, &known.note) == Ordering::Equal && n.stamp == known.note.stamp) && marks.len() == 1;
        // Two devices writing at the same moment can also leave one's note with the other's
        // queue: checked when another device's state came in just now.
        let queue_mismatch = notes_match && elapsed() - self.other_note_at.get() < RACE_WINDOW_MS && {
            let queue = self.fetch(self.repository.server_queue()).await;
            matches!(queue, Some(Some(q)) if stamp_of(&q.songs.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), q.current_index) != known.note.stamp)
        };
        if notes_match && !queue_mismatch {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let layout = layout_of(&snapshot);
        if layout.stamp != known.note.stamp {
            return; // Changed here since: that's being sent.
        }
        self.log("The server had an older state; putting the newest back".into());
        self.put(&known.note, &layout, &marks, newest.as_ref(), queue_mismatch).await;
    }

    /// The server's queue for [note]; tried again a few times if it's mid-change.
    async fn server_queue(&self, note: &Note) -> Option<RemoteQueue> {
        for attempt in 0..QUEUE_TRIES {
            let queue = self.fetch(self.repository.server_queue()).await??;
            if let Some(remote) = remote_of(&queue.songs, queue.current_index, note) {
                return Some(remote);
            }
            if attempt < QUEUE_TRIES - 1 {
                rt::sleep_ms(QUEUE_RETRY_MS).await;
            }
        }
        self.log(format!("The server's queue doesn't match {}'s note", note.name));
        None
    }

    // Reporting play state

    fn report(&self, snapshot: &QueueSnapshot) {
        let Some(song_id) = snapshot.item_ids.get(snapshot.current_index as usize).cloned() else {
            return;
        };
        let now = elapsed();
        let last = self.reported.borrow().clone();
        let expected = last.as_ref().map(|l| if l.playing { l.position_ms + (now - l.at) } else { l.position_ms });
        let same = last.as_ref().is_some_and(|l| l.song_id == song_id && l.playing == snapshot.playing)
            && expected.is_some_and(|e| (snapshot.position_ms - e).abs() <= SEEK_SLACK_MS);
        if same {
            return;
        }
        // Paused on a song that never played here (e.g. one followed): nothing to tell.
        if !snapshot.playing && !last.as_ref().is_some_and(|l| l.playing) {
            return;
        }
        *self.reported.borrow_mut() = Some(Reported { song_id: song_id.clone(), playing: snapshot.playing, position_ms: snapshot.position_ms, at: now });
        let state = if snapshot.playing { "playing" } else { "paused" };
        let position = snapshot.position_ms;
        let me = self.me();
        rt::spawn(async move {
            me.send(me.repository.report_playback(&song_id, position, state)).await;
        });
    }

    fn report_stopped(&self) -> Option<Job> {
        let last = self.reported.borrow_mut().take()?;
        let me = self.me();
        Some(rt::spawn(async move {
            me.send(me.repository.report_playback(&last.song_id, last.position_ms, "stopped")).await;
        }))
    }

    /// Zotify's notes among your bookmarks (older formats with a None note), or None if the
    /// server can't be reached.
    async fn sidecars(&self) -> Option<Vec<Mark>> {
        let marks = self.fetch(self.repository.bookmarks()).await?;
        Some(
            marks
                .into_iter()
                .filter_map(|mark| {
                    if let Some(rest) = mark.comment.strip_prefix(PREFIX) {
                        Some(Mark { song_id: mark.song_id, note: parse(rest) })
                    } else if mark.comment.starts_with(OLD_PREFIX) {
                        Some(Mark { song_id: mark.song_id, note: None })
                    } else {
                        None
                    }
                })
                .collect(),
        )
    }

    async fn fetch<T>(&self, call: impl Future<Output = Result<T, AppError>>) -> Option<T> {
        match call.await {
            Ok(value) => Some(value),
            Err(error) => {
                self.log(format!("Shared playback: {}", error.title()));
                None
            }
        }
    }

    async fn send(&self, call: impl Future<Output = Result<(), AppError>>) -> bool {
        self.fetch(call).await.is_some()
    }

    // Saved state

    fn set_state(&self, new: SyncState) {
        if *self.state.borrow() == new {
            return;
        }
        write(&self.state_file, &new, &self.log);
        *self.state.borrow_mut() = new;
    }

    /// The state as saved (tests read it).
    pub fn saved_state(&self) -> SyncState {
        self.state.borrow().clone()
    }
}

/// Where the [note]'s song is now: its position, moved on by the time since if it plays.
fn position_of(note: &Note, remote: &RemoteQueue, received_at: i64, now: i64) -> i64 {
    let position = note.pos + if note.player.is_some() { now - received_at } else { 0 };
    clamp_to_song(position, &remote.items[remote.current_index as usize])
}

fn clamp_to_song(position: i64, song: &Song) -> i64 {
    let length_ms = song.duration_seconds as i64 * 1000;
    if length_ms > END_MARGIN_MS { position.clamp(0, length_ms - END_MARGIN_MS) } else { position.max(0) }
}

/// When a server note's position was true, in elapsed ms (from its time stamp).
fn server_received_at(note: &Note) -> i64 {
    elapsed() - (now() - note.at).clamp(0, MAX_NOTE_AGE_MS)
}

fn parse(text: &str) -> Option<Note> {
    serde_json::from_str(text).ok()
}

/// The ids for the server: history, the current song, Up next in play order, then the rest
/// of the queue (what plays after Up next comes round again). [Layout::list] says where each
/// queue item went, so a Zotify device can rebuild the queue exactly.
fn layout_of(snapshot: &QueueSnapshot) -> Layout {
    let count = snapshot.item_ids.len();
    let order: Vec<i32> = snapshot.play_order.clone().filter(|o| o.len() == count).unwrap_or_else(|| (0..count as i32).collect());
    let at = order.iter().position(|i| *i == snapshot.current_index).unwrap_or(0);
    let up_next = &order[at + 1..count];
    let rest = &order[0..at];
    let skip = snapshot.history_ids.len().saturating_sub(HISTORY_SIZE);
    let history = &snapshot.history_ids[skip..];
    let room = MAX_SONGS - history.len();
    let mut placed = vec![order[at]];
    placed.extend_from_slice(up_next);
    placed.extend_from_slice(rest);
    let fits = placed.len() <= room;
    let kept: &[i32] = if fits { &placed } else { &placed[..room] };
    let mut ids: Vec<String> = history.to_vec();
    ids.extend(kept.iter().map(|i| snapshot.item_ids[*i as usize].clone()));
    let list = if fits {
        let mut where_ = vec![0i32; count];
        for (place, item) in kept.iter().enumerate() {
            where_[*item as usize] = (history.len() + place) as i32;
        }
        Some(where_)
    } else {
        None
    };
    let stamp = stamp_of(&ids, history.len() as i32);
    Layout { ids, current_index: history.len() as i32, up_next: (up_next.len() as i32).min(kept.len() as i32 - 1), list, stamp }
}

/// Rebuilds a queue from the [songs] in the server's layout and the note that came with them.
fn remote_of(songs: &[Song], current_index: i32, note: &Note) -> Option<RemoteQueue> {
    if current_index < 0 || current_index as usize >= songs.len() {
        return None;
    }
    let ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
    if stamp_of(&ids, current_index) != note.stamp {
        return None;
    }
    let ci = current_index as usize;
    let history = songs[..ci].to_vec();
    let source = note.source.clone().unwrap_or_default();
    let valid = note.list.as_ref().is_some_and(|list| {
        let unique: std::collections::HashSet<&i32> = list.iter().collect();
        !list.is_empty()
            && list.iter().all(|i| *i >= current_index && (*i as usize) < songs.len())
            && unique.len() == list.len()
            && list.len() == songs.len() - ci
    });
    let Some(list) = note.list.as_ref().filter(|_| valid) else {
        // Only the play order is known: the queue as it'll play, from the current song.
        let items = songs[ci..].to_vec();
        let order = if note.shuffle { Some((0..items.len() as i32).collect()) } else { None };
        return Some(RemoteQueue { history, items, current_index: 0, play_order: order, shuffle: note.shuffle, source, position_ms: Some(note.pos) });
    };
    let items: Vec<Song> = list.iter().map(|i| songs[*i as usize].clone()).collect();
    let mut item_at = vec![-1i32; songs.len()];
    for (item, place) in list.iter().enumerate() {
        item_at[*place as usize] = item as i32;
    }
    let current = item_at[ci];
    let order = if note.shuffle {
        let up_end = ci + 1 + note.up.max(0) as usize;
        let mut places: Vec<usize> = (up_end..songs.len()).collect();
        places.push(ci);
        places.extend(ci + 1..up_end);
        // A place past the list (a bad "up") can't be rebuilt: the server's queue is used instead.
        let order: Option<Vec<i32>> = places.iter().map(|p| item_at.get(*p).copied()).collect();
        Some(order?)
    } else {
        None
    };
    Some(RemoteQueue { history, items, current_index: current, play_order: order, shuffle: note.shuffle, source, position_ms: Some(note.pos) })
}

/// Everything that, changed, makes a different queue (the position and playing aside).
fn key_of(snapshot: &QueueSnapshot) -> String {
    let skip = snapshot.history_ids.len().saturating_sub(HISTORY_SIZE);
    let mut text = snapshot.history_ids[skip..].join(",");
    text.push('|');
    text.push_str(&snapshot.current_index.to_string());
    text.push('|');
    text.push_str(&snapshot.item_ids.join(","));
    text.push('|');
    if let Some(order) = &snapshot.play_order {
        text.push_str(&order.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    }
    text.push('|');
    text.push_str(if snapshot.shuffle { "true" } else { "false" });
    text.push('|');
    text.push_str(&serde_json::to_string(&snapshot.source).unwrap_or_default());
    hash(&text)
}

fn write(file: &std::path::Path, state: &SyncState, log: &Arc<dyn Fn(String) + Send + Sync>) {
    let result = serde_json::to_vec(state).map_err(std::io::Error::other).and_then(|bytes| dirs::write_atomic(file, &bytes));
    if let Err(e) = result {
        log(format!("Couldn't save the shared-playback state: {e}"));
    }
}

fn load(file: &std::path::Path) -> Option<SyncState> {
    let text = std::fs::read_to_string(file).ok()?;
    match serde_json::from_str::<SyncState>(&text) {
        Ok(state) => Some(state),
        Err(_) => {
            // An older format: keep this device's id, start the rest afresh.
            let value: serde_json::Value = serde_json::from_str(&text).ok()?;
            let device = match value.get("device")? {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            Some(SyncState::new(device))
        }
    }
}

/// The link port: 47653, or ZOTIFY_LINK_PORT (tests).
pub fn link_port() -> u16 {
    std::env::var("ZOTIFY_LINK_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() -> Note {
        Note {
            rev: 3,
            by: "d1".into(),
            name: "zotify-linux".into(),
            at: 100,
            pos: 5,
            player: None,
            player_name: None,
            since: 0,
            stamp: "abc".into(),
            shuffle: false,
            source: Some(QueueSource::default()),
            list: None,
            up: 0,
            links: OrderedMap::default(),
        }
    }

    #[test]
    fn note_json_matches_kotlinx() {
        let n = note();
        assert_eq!(serde_json::to_string(&n).unwrap(), r#"{"rev":3,"by":"d1","name":"zotify-linux","at":100,"pos":5,"stamp":"abc","source":{"type":"list"}}"#);
        let mut full = note();
        full.player = Some("d1".into());
        full.player_name = Some("zotify-linux".into());
        full.since = 9;
        full.shuffle = true;
        full.list = Some(vec![1, 0]);
        full.up = 1;
        full.links = OrderedMap(vec![("d1".into(), "100.1.2.3:47653".into())]);
        let text = serde_json::to_string(&full).unwrap();
        assert_eq!(
            text,
            r#"{"rev":3,"by":"d1","name":"zotify-linux","at":100,"pos":5,"player":"d1","playerName":"zotify-linux","since":9,"stamp":"abc","shuffle":true,"source":{"type":"list"},"list":[1,0],"up":1,"links":{"d1":"100.1.2.3:47653"}}"#
        );
        assert_eq!(parse(&text), Some(full));
        assert!(parse(r#"{"by":"x"}"#).is_none());
    }

    #[test]
    fn stamps_are_24_hex() {
        let ids = vec!["a".to_string(), "b".to_string()];
        let stamp = stamp_of(&ids, 1);
        assert_eq!(stamp.len(), 24);
        // SHA-256("a,b@1"), first 12 bytes.
        let full = hex(&Sha256::digest(b"a,b@1"));
        assert_eq!(stamp, full[..24]);
    }

    #[test]
    fn newest_keeps_the_first_of_equals() {
        let a = note();
        let mut b = note();
        b.pos = 99;
        assert_eq!(newest([&a, &b].into_iter()).unwrap().pos, 5);
        let mut c = note();
        c.rev = 4;
        assert_eq!(newest([&a, &c, &b].into_iter()).unwrap().rev, 4);
    }

    fn song(id: &str) -> Song {
        Song {
            id: id.into(),
            title: id.into(),
            artist: "a".into(),
            album: "".into(),
            cover_art_id: None,
            duration_seconds: 100,
            album_id: None,
            artist_id: None,
            track: None,
        }
    }

    #[test]
    fn layout_round_trips_shuffled() {
        let ids: Vec<String> = (0..6).map(|i| format!("s{i}")).collect();
        let snapshot = QueueSnapshot {
            history_ids: vec!["h1".into(), "h2".into()],
            item_ids: ids.clone(),
            current_index: 3,
            play_order: Some(vec![5, 3, 0, 4, 1, 2]),
            shuffle: true,
            source: QueueSource::default(),
            position_ms: 0,
            playing: false,
        };
        let layout = layout_of(&snapshot);
        assert_eq!(layout.ids, vec!["h1", "h2", "s3", "s0", "s4", "s1", "s2", "s5"]);
        assert_eq!(layout.current_index, 2);
        assert_eq!(layout.up_next, 4);
        let mut n = note();
        n.stamp = layout.stamp.clone();
        n.shuffle = true;
        n.list = layout.list.clone();
        n.up = layout.up_next;
        let songs: Vec<Song> = layout.ids.iter().map(|i| song(i)).collect();
        let remote = remote_of(&songs, layout.current_index, &n).unwrap();
        let item_ids: Vec<&str> = remote.items.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(item_ids, vec!["s0", "s1", "s2", "s3", "s4", "s5"]);
        assert_eq!(remote.current_index, 3);
        // Play order from the current song: current, then Up next, then the rest.
        let order = remote.play_order.unwrap();
        let at = order.iter().position(|i| *i == 3).unwrap();
        let from_current: Vec<i32> = order[at..].iter().chain(order[..at].iter()).copied().collect();
        assert_eq!(from_current, vec![3, 0, 4, 1, 2, 5]);
        assert_eq!(remote.history.len(), 2);
    }

    #[test]
    fn sync_state_json() {
        let mut state = SyncState::new("dev".into());
        assert_eq!(serde_json::to_string(&state).unwrap(), r#"{"device":"dev"}"#);
        state.library_seen = state.library_seen.plus("p", 5);
        state.rev = 2;
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(text, r#"{"device":"dev","rev":2,"librarySeen":{"p":5}}"#);
        assert_eq!(serde_json::from_str::<SyncState>(&text).unwrap(), state);
    }

    #[test]
    fn uuid_shape() {
        let id = random_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
