//! Zotify on the session bus as an MPRIS player (Mpris.kt): media keys, the desktop's media
//! widget and `playerctl` see and control what's playing. Owning the bus name is also how only
//! one Zotify runs: a second launch finds it taken and asks this one to show its window.
//!
//! zbus runs on a thread of its own ("dbus"). Calls from the desktop are posted to the main
//! thread; the player's changes go to the D-Bus thread through a small queue. The tray item
//! (tray.rs) shares the connection.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, mpsc};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use futures_core::Stream;
use zbus::object_server::SignalEmitter;
use zbus::wire::{ObjectPath, Variant};
use zbus::{Connection, interface};
use zotify_core::playback::state::PlayerState;
use zrt::rt::{self, MainHandle};

use super::tray::{self, TrayItem};
use crate::names;

const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
/// A jump in position bigger than this (not just time passing) is announced as a seek.
const SEEK_SLACK_MS: i64 = 1_500;

/// What the media controls can ask of Zotify (run on the main thread).
#[derive(Clone, Copy, Debug)]
pub enum Command {
    Raise,
    Quit,
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
    SeekTo(i64),
    SetShuffle(bool),
    /// Zotify's own volume, 0–1.
    SetVolume(f64),
}

/// The player as the D-Bus thread sees it.
#[derive(Clone, Debug, Default)]
struct Snapshot {
    song_id: Option<String>,
    title: String,
    artist: String,
    play_when_ready: bool,
    error: bool,
    shuffle: bool,
    duration_ms: i64,
    position_ms: i64,
    position_at_ms: i64,
    is_playing: bool,
}

impl Snapshot {
    fn of(state: &PlayerState) -> Snapshot {
        let song = state.now_playing.as_ref();
        Snapshot {
            song_id: song.map(|s| s.song_id.clone()),
            title: song.map(|s| s.title.clone()).unwrap_or_default(),
            artist: song.map(|s| s.artist.clone()).unwrap_or_default(),
            play_when_ready: state.play_when_ready,
            error: state.error.is_some(),
            shuffle: state.shuffle,
            duration_ms: state.duration_ms,
            position_ms: state.position_ms,
            position_at_ms: state.position_at_ms,
            is_playing: state.is_playing,
        }
    }

    /// PlayerState.positionAt: where the song is at [at] (monotonic ms).
    fn position_at(&self, at: i64) -> i64 {
        let position = if self.is_playing { self.position_ms + (at - self.position_at_ms).max(0) } else { self.position_ms };
        if self.duration_ms > 0 { position.min(self.duration_ms) } else { position }
    }

    fn position_now(&self) -> i64 {
        self.position_at(rt::elapsed_ms())
    }
}

/// The player's properties, as last announced (only changes are sent).
#[derive(Clone, Debug, PartialEq)]
struct Props {
    status: &'static str,
    shuffle: bool,
    track: String,
    title: Option<String>,
    artist: Option<String>,
    length_us: Option<i64>,
    art: Option<String>,
    has_song: bool,
    can_seek: bool,
    /// Zotify's own volume as heard, 0–1.
    volume: f64,
}

impl Props {
    fn of(s: &Snapshot, cover: &Option<(String, String)>, volume: f64) -> Props {
        let status = match &s.song_id {
            None => "Stopped",
            Some(_) if s.play_when_ready && !s.error => "Playing",
            Some(_) => "Paused",
        };
        let art = match (&s.song_id, cover) {
            (Some(id), Some((for_id, path))) if id == for_id => Some(format!("file://{path}")),
            _ => None,
        };
        Props {
            status,
            shuffle: s.shuffle,
            track: s.song_id.as_deref().map(track_path).unwrap_or_else(|| NO_TRACK.to_string()),
            title: s.song_id.as_ref().map(|_| s.title.clone()),
            artist: s.song_id.as_ref().map(|_| s.artist.clone()),
            length_us: (s.song_id.is_some() && s.duration_ms > 0).then_some(s.duration_ms * 1000),
            art,
            has_song: s.song_id.is_some(),
            can_seek: s.song_id.is_some() && s.duration_ms > 0,
            volume,
        }
    }

    fn metadata(&self) -> HashMap<String, Variant<'static>> {
        let mut m: HashMap<String, Variant<'static>> = HashMap::new();
        let path = ObjectPath::try_from(self.track.clone()).unwrap_or_else(|_| ObjectPath::from_static_str_unchecked(NO_TRACK));
        m.insert("mpris:trackid".into(), Variant::from(path));
        if let Some(title) = &self.title {
            m.insert("xesam:title".into(), Variant::from(title.clone()));
        }
        if let Some(artist) = &self.artist {
            m.insert("xesam:artist".into(), Variant::from(vec![artist.clone()]));
        }
        if let Some(length) = self.length_us {
            m.insert("mpris:length".into(), Variant::from(length));
        }
        if let Some(art) = &self.art {
            m.insert("mpris:artUrl".into(), Variant::from(art.clone()));
        }
        m
    }

    /// The properties that differ from [before] (all of them the first time).
    fn changes(&self, before: Option<&Props>) -> HashMap<&'static str, Variant<'static>> {
        let mut c: HashMap<&'static str, Variant<'static>> = HashMap::new();
        let first = before.is_none();
        let b = before.cloned().unwrap_or_else(|| self.clone());
        if first || b.status != self.status {
            c.insert("PlaybackStatus", Variant::from(self.status.to_string()));
        }
        if first {
            c.insert("LoopStatus", Variant::from("Playlist".to_string()));
            c.insert("Rate", Variant::from(1.0f64));
            c.insert("MinimumRate", Variant::from(1.0f64));
            c.insert("MaximumRate", Variant::from(1.0f64));
            c.insert("CanPlay", Variant::from(true));
            c.insert("CanControl", Variant::from(true));
        }
        if first || b.volume != self.volume {
            c.insert("Volume", Variant::from(self.volume));
        }
        if first || b.shuffle != self.shuffle {
            c.insert("Shuffle", Variant::from(self.shuffle));
        }
        if first || b.track != self.track || b.title != self.title || b.artist != self.artist || b.length_us != self.length_us || b.art != self.art {
            c.insert("Metadata", Variant::from(self.metadata()));
        }
        if first || b.has_song != self.has_song {
            c.insert("CanGoNext", Variant::from(self.has_song));
            c.insert("CanGoPrevious", Variant::from(self.has_song));
            c.insert("CanPause", Variant::from(self.has_song));
        }
        if first || b.can_seek != self.can_seek {
            c.insert("CanSeek", Variant::from(self.can_seek));
        }
        c
    }
}

/// A D-Bus object path for a song (letters, digits and _ only).
fn track_path(song_id: &str) -> String {
    let safe: String = song_id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("/com/madhava/zotify/track/{safe}")
}

/// What both threads share.
struct Shared {
    snapshot: Snapshot,
    cover: Option<(String, String)>,
    volume: f64,
    announced: Option<Props>,
}

enum Update {
    State(Snapshot),
    Cover(String, Option<String>),
    Volume(f64),
    Close,
}

/// Updates waiting for the D-Bus thread, and its waker.
#[derive(Default)]
struct Queue {
    items: Mutex<(VecDeque<Update>, Option<Waker>)>,
}

impl Queue {
    fn push(&self, update: Update) {
        if let Ok(mut q) = self.items.lock() {
            q.0.push_back(update);
            if let Some(w) = q.1.take() {
                w.wake();
            }
        }
    }
    fn next(self: &Arc<Self>) -> impl Future<Output = Vec<Update>> {
        struct Next(Arc<Queue>);
        impl Future for Next {
            type Output = Vec<Update>;
            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Vec<Update>> {
                let Ok(mut q) = self.0.items.lock() else {
                    return Poll::Ready(vec![Update::Close]);
                };
                if q.0.is_empty() {
                    q.1 = Some(cx.waker().clone());
                    Poll::Pending
                } else {
                    Poll::Ready(q.0.drain(..).collect())
                }
            }
        }
        Next(self.clone())
    }
}

/// Runs a command on the main thread.
pub(super) fn send(main: &MainHandle, command: Command) {
    main.post(move || CONTROLS.with(|c| c.borrow().as_ref().map(|f| f(command))).unwrap_or(()));
}

thread_local! {
    /// The main thread's handler of the media controls' commands.
    static CONTROLS: RefCell<Option<Box<dyn Fn(Command)>>> = const { RefCell::new(None) };
}

struct Root {
    main: MainHandle,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        send(&self.main, Command::Raise);
    }
    fn quit(&self) {
        send(&self.main, Command::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> String {
        "Zotify".to_string()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        names::DESKTOP_ENTRY.to_string()
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Player {
    main: MainHandle,
    shared: Arc<Mutex<Shared>>,
}

impl Player {
    fn snapshot(&self) -> Snapshot {
        self.shared.lock().map(|s| s.snapshot.clone()).unwrap_or_default()
    }
    fn props(&self) -> Props {
        self.shared.lock().map(|s| Props::of(&s.snapshot, &s.cover, s.volume)).unwrap_or_else(|_| Props::of(&Snapshot::default(), &None, 1.0))
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        send(&self.main, Command::Next);
    }
    fn previous(&self) {
        send(&self.main, Command::Previous);
    }
    fn pause(&self) {
        send(&self.main, Command::Pause);
    }
    fn play_pause(&self) {
        send(&self.main, Command::PlayPause);
    }
    fn stop(&self) {
        send(&self.main, Command::Pause);
    }
    fn play(&self) {
        send(&self.main, Command::Play);
    }
    fn seek(&self, offset: i64) {
        let s = self.snapshot();
        if s.song_id.is_none() {
            return;
        }
        let target = s.position_now() + offset / 1000;
        if target >= s.duration_ms && s.duration_ms > 0 {
            send(&self.main, Command::Next);
        } else {
            send(&self.main, Command::SeekTo(target.max(0)));
        }
    }
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let s = self.snapshot();
        let Some(song) = &s.song_id else { return };
        if track_id.as_str() != track_path(song) || position < 0 {
            return;
        }
        if s.duration_ms > 0 && position / 1000 > s.duration_ms {
            return;
        }
        send(&self.main, Command::SeekTo(position / 1000));
    }
    fn open_uri(&self, _uri: String) {
        // Zotify plays your library only.
    }

    /// The position jumped (a seek), in microseconds.
    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.props().status.to_string()
    }
    #[zbus(property)]
    fn loop_status(&self) -> String {
        "Playlist".to_string()
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.snapshot().shuffle
    }
    #[zbus(property)]
    fn set_shuffle(&self, enabled: bool) {
        // zbus announces the property (read back from the getter) as soon as this returns,
        // before the player has the command: show the new value now, and count it as
        // announced so it isn't sent twice when the player confirms it.
        if let Ok(mut s) = self.shared.lock() {
            s.snapshot.shuffle = enabled;
            if let Some(announced) = s.announced.as_mut() {
                announced.shuffle = enabled;
            }
        }
        send(&self.main, Command::SetShuffle(enabled));
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    /// Zotify's own volume (the player bar's slider), under the system's.
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.props().volume
    }
    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        if volume.is_finite() {
            send(&self.main, Command::SetVolume(volume.clamp(0.0, 1.0)));
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Variant<'static>> {
        self.props().metadata()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.snapshot().position_now() * 1000
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.props().has_song
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.props().has_song
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.props().has_song
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.props().can_seek
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

/// Zotify's place on the session bus.
pub struct Mpris {
    queue: Arc<Queue>,
}

/// How claiming the bus name went.
pub enum Claim {
    /// Zotify is on the bus.
    Got(Mpris),
    /// Another Zotify has the name.
    Taken,
    /// No session bus: run without media controls (and without the single-instance check).
    NoBus(String),
}

/// Starts the D-Bus thread and claims the name. Returns at once; [ClaimPending::wait] gives the
/// answer (the window can open meanwhile).
pub fn claim() -> ClaimPending {
    let (tx, rx) = mpsc::channel::<Result<(), Option<String>>>();
    let shared = Arc::new(Mutex::new(Shared { snapshot: Snapshot::default(), cover: None, volume: 1.0, announced: None }));
    let queue = Arc::new(Queue::default());
    let (s, q) = (shared.clone(), queue.clone());
    let main = rt::main_handle();
    let spawned = std::thread::Builder::new().name("dbus".into()).spawn(move || run(main, s, q, tx));
    if let Err(e) = spawned {
        return ClaimPending { rx: None, queue, error: Some(e.to_string()) };
    }
    ClaimPending { rx: Some(rx), queue, error: None }
}

pub struct ClaimPending {
    rx: Option<mpsc::Receiver<Result<(), Option<String>>>>,
    queue: Arc<Queue>,
    error: Option<String>,
}

impl ClaimPending {
    pub fn wait(self) -> Claim {
        let Some(rx) = self.rx else {
            return Claim::NoBus(self.error.unwrap_or_default());
        };
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Claim::Got(Mpris { queue: self.queue }),
            Ok(Err(None)) => Claim::Taken,
            Ok(Err(Some(e))) => Claim::NoBus(e),
            Err(_) => {
                // Running without media controls: if the claim still goes through later, the
                // bus thread lets the name go at once (a later start then finds it free instead
                // of a name nobody answers for).
                self.queue.push(Update::Close);
                Claim::NoBus("the session bus didn't answer".to_string())
            }
        }
    }
}

fn run(main: MainHandle, shared: Arc<Mutex<Shared>>, queue: Arc<Queue>, tx: mpsc::Sender<Result<(), Option<String>>>) {
    zbus::block_on(async move {
        let built = zbus::connection::Builder::session()
            .name(names::BUS_NAME)
            // Never take the name from a running Zotify, and never let one take it from us.
            .allow_name_replacements(false)
            .replace_existing_names(false)
            .serve_at(OBJECT_PATH, Root { main: main.clone() })
            .serve_at(OBJECT_PATH, Player { main: main.clone(), shared: shared.clone() })
            .serve_at(tray::OBJECT_PATH, TrayItem { main })
            .build()
            .await;
        let connection = match built {
            Ok(c) => c,
            Err(zbus::Error::NameTaken) => {
                let _ = tx.send(Err(None));
                return;
            }
            Err(e) => {
                let _ = tx.send(Err(Some(e.to_string())));
                return;
            }
        };
        let _ = tx.send(Ok(()));
        let Ok(emitter) = SignalEmitter::new(&connection, OBJECT_PATH) else {
            return;
        };
        // In the tray with the apps running in the background; again whenever a tray starts.
        let mut trays = tray::watcher_changes(&connection).await;
        tray::register(&connection).await;
        loop {
            let updates = match next_event(&queue, &mut trays).await {
                Event::Updates(updates) => updates,
                Event::Tray(Some(Ok(message))) => {
                    if tray::watcher_started(&message) {
                        tray::register(&connection).await;
                    }
                    continue;
                }
                Event::Tray(Some(Err(_))) => continue,
                Event::Tray(None) => {
                    trays = None;
                    continue;
                }
            };
            let mut announce = false;
            let mut seeked: Option<i64> = None;
            for update in updates {
                match update {
                    Update::Close => {
                        let _ = connection.release_name(names::BUS_NAME).await;
                        return;
                    }
                    Update::Cover(song, path) => {
                        if let Ok(mut s) = shared.lock() {
                            s.cover = path.map(|p| (song, p));
                        }
                        announce = true;
                    }
                    Update::Volume(volume) => {
                        if let Ok(mut s) = shared.lock() {
                            s.volume = volume;
                        }
                        announce = true;
                    }
                    Update::State(next) => {
                        if let Ok(mut s) = shared.lock() {
                            // A jump in position (a seek, not just time passing) is announced too.
                            let previous = &s.snapshot;
                            if s.announced.is_some() && previous.song_id.is_some() && previous.song_id == next.song_id {
                                let expected = previous.position_at(next.position_at_ms);
                                if (expected - next.position_ms).abs() > SEEK_SLACK_MS {
                                    seeked = Some(next.position_ms * 1000);
                                }
                            }
                            s.snapshot = next;
                        }
                        announce = true;
                    }
                }
            }
            if announce {
                let changes = match shared.lock() {
                    Ok(mut s) => {
                        let props = Props::of(&s.snapshot, &s.cover, s.volume);
                        let changes = props.changes(s.announced.as_ref());
                        s.announced = Some(props);
                        changes
                    }
                    Err(_) => HashMap::new(),
                };
                if !changes.is_empty() {
                    let interface = zbus::names::InterfaceName::from_static_str_unchecked(PLAYER_INTERFACE);
                    if let Err(e) = zbus::fdo::Properties::properties_changed(&emitter, interface, changes, Cow::Borrowed(&[])).await {
                        eprintln!("MPRIS: couldn't announce a change: {e}");
                    }
                }
            }
            if let Some(position) = seeked
                && let Err(e) = Player::seeked(&emitter, position).await
            {
                eprintln!("MPRIS: couldn't announce a seek: {e}");
            }
        }
    });
}

/// What the D-Bus thread wakes up for.
enum Event {
    /// The player changed (or Zotify is quitting).
    Updates(Vec<Update>),
    /// A tray started or stopped (None: no more news of them).
    Tray(Option<zbus::Result<zbus::Message>>),
}

/// Waits for the player's next changes or news of a tray, whichever comes first.
async fn next_event(queue: &Arc<Queue>, trays: &mut Option<zbus::MessageStream>) -> Event {
    let mut updates = std::pin::pin!(queue.next());
    std::future::poll_fn(|cx| {
        if let Poll::Ready(u) = updates.as_mut().poll(cx) {
            return Poll::Ready(Event::Updates(u));
        }
        if let Some(stream) = trays.as_mut()
            && let Poll::Ready(m) = Pin::new(stream).poll_next(cx)
        {
            return Poll::Ready(Event::Tray(m));
        }
        Poll::Pending
    })
    .await
}

impl Mpris {
    /// Sets what the media controls' commands do (on the main thread).
    pub fn set_controls(&self, controls: impl Fn(Command) + 'static) {
        CONTROLS.with(|c| *c.borrow_mut() = Some(Box::new(controls)));
    }

    /// The player changed: tells the desktop what's different.
    pub fn update(&self, state: &PlayerState) {
        self.queue.push(Update::State(Snapshot::of(state)));
    }

    /// Zotify's own volume changed (0–1, as heard).
    pub fn set_volume(&self, volume: f64) {
        self.queue.push(Update::Volume(volume));
    }

    /// The current song's cover is saved at [path] (a local file).
    pub fn set_cover(&self, song_id: &str, path: Option<String>) {
        self.queue.push(Update::Cover(song_id.to_string(), path));
    }

    /// Gives the name up (quitting).
    pub fn close(&self) {
        self.queue.push(Update::Close);
    }
}

/// Asks the Zotify that's already running to show its window.
pub fn raise_running() {
    let result: zbus::Result<()> = zbus::block_on(async {
        let connection = Connection::session().await?;
        connection.call_method(Some(names::BUS_NAME), OBJECT_PATH, Some(ROOT_INTERFACE), "Raise", &()).await?;
        Ok(())
    });
    if let Err(e) = result {
        eprintln!("Zotify is already running, but didn't answer: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_paths_are_safe() {
        assert_eq!(track_path("ab-12_Z.é"), "/com/madhava/zotify/track/ab_12_Z__");
    }

    /// On the real session bus with a tray running (e.g. Quickshell): Zotify shows up in the
    /// tray with its id and icon, a click asks for the window, and quitting takes it away.
    /// `cargo test --profile quick -p zotify-desktop -- --ignored in_the_tray` (the dev build's
    /// names, so it never meets the installed app; a dev build must not be running).
    #[test]
    #[ignore = "needs the session bus and a tray"]
    fn in_the_tray_while_running() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use zbus::wire::OwnedVariant;

        rt::init(|| {});
        let mpris = match claim().wait() {
            Claim::Got(m) => m,
            Claim::Taken => panic!("a dev build of Zotify is running: quit it first"),
            Claim::NoBus(e) => panic!("no session bus: {e}"),
        };
        let heard: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let h = heard.clone();
        mpris.set_controls(move |c| h.borrow_mut().push(format!("{c:?}")));

        let get = |c: &Connection, dest: &str, path: &str, iface: &str, prop: &str| -> zbus::Result<OwnedVariant> {
            zbus::block_on(async {
                let reply = c.call_method(Some(dest), path, Some("org.freedesktop.DBus.Properties"), "Get", &(iface, prop)).await?;
                let value = reply.body().deserialize::<Variant>()?.try_into_owned()?;
                Ok(value)
            })
        };
        let me = zbus::block_on(Connection::session()).expect("session bus");
        let item_id = |service: &str| -> Option<String> {
            let v = get(&me, service, "/StatusNotifierItem", "org.kde.StatusNotifierItem", "Id").ok()?;
            String::try_from(v).ok()
        };
        // Ours among the tray's items (it registers by its unique name, at /StatusNotifierItem).
        let find = || -> Option<String> {
            let items =
                get(&me, "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems").ok()?;
            let items: Vec<String> = items.try_into().ok()?;
            items.into_iter().filter_map(|i| i.split('/').next().map(str::to_string)).find(|s| item_id(s).as_deref() == Some(names::DESKTOP_ENTRY))
        };
        let mut service = None;
        for _ in 0..40 {
            service = find();
            if service.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let service = service.expect("Zotify in the tray");
        let pixmaps = get(&me, &service, "/StatusNotifierItem", "org.kde.StatusNotifierItem", "IconPixmap").expect("icon");
        assert_eq!(pixmaps.value_signature().to_string(), "a(iiay)");
        let status: String = get(&me, &service, "/StatusNotifierItem", "org.kde.StatusNotifierItem", "Status").unwrap().try_into().unwrap();
        assert_eq!(status, "Active");

        // Sitting in the tray costs nothing: no thread wakes up while nothing happens.
        let switches = || -> u64 {
            let mut total = 0;
            for task in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
                let path = task.path();
                // The test's own thread (the one sleeping here) is left out.
                if path.file_name().and_then(|n| n.to_str()) == Some(&this_thread_id()) {
                    continue;
                }
                let status = std::fs::read_to_string(path.join("status")).unwrap_or_default();
                for line in status.lines() {
                    if let Some(v) = line.strip_prefix("voluntary_ctxt_switches:").or_else(|| line.strip_prefix("nonvoluntary_ctxt_switches:")) {
                        total += v.trim().parse::<u64>().unwrap_or(0);
                    }
                }
            }
            total
        };
        std::thread::sleep(Duration::from_millis(500));
        let before = switches();
        std::thread::sleep(Duration::from_secs(5));
        assert_eq!(switches(), before, "a thread woke up while Zotify sat in the tray");

        // A click opens the window.
        zbus::block_on(me.call_method(Some(service.as_str()), "/StatusNotifierItem", Some("org.kde.StatusNotifierItem"), "Activate", &(0i32, 0i32)))
            .expect("Activate");
        for _ in 0..40 {
            rt::run_ready();
            if !heard.borrow().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(*heard.borrow(), vec!["Raise".to_string()]);

        // Quitting: gone from the tray.
        mpris.close();
        let mut gone = false;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            if find().is_none() {
                gone = true;
                break;
            }
        }
        assert!(gone, "still in the tray after quitting");
    }

    /// This thread's id as /proc/self/task names it.
    fn this_thread_id() -> String {
        // SAFETY: gettid has no preconditions.
        unsafe { libc::gettid() }.to_string()
    }

    #[test]
    fn only_changes_are_announced() {
        let mut s =
            Snapshot { song_id: Some("a".into()), title: "T".into(), artist: "A".into(), play_when_ready: true, duration_ms: 1000, ..Default::default() };
        let first = Props::of(&s, &None, 1.0);
        // Mpris.kt playerProperties: 14 properties.
        assert_eq!(first.changes(None).len(), 14);
        s.play_when_ready = false;
        let second = Props::of(&s, &None, 1.0);
        let c = second.changes(Some(&first));
        assert_eq!(c.len(), 1);
        assert!(c.contains_key("PlaybackStatus"));
        // Zotify's own volume, when it changes.
        let third = Props::of(&s, &None, 0.5);
        let c = third.changes(Some(&second));
        assert_eq!(c.len(), 1);
        assert!(c.contains_key("Volume"));
    }
}
