//! The play queue and the player in one ([AudioEngine] only plays what it's given).
//! Everything runs on the main thread. A line-by-line port of the Kotlin PlaybackQueue.
//!
//! The same rules as the phone:
//! - Shuffle uses [shuffle] (SecureShuffleOrder); the queue never ends (it goes round, each
//!   shuffled round in a fresh order).
//! - The library and genres are queued in batches and topped up as you listen; a list that
//!   runs out carries on with random songs.
//! - "Previous" goes back through the songs you actually heard.
//! - The queue and position are saved, and put back (paused) the next time Zotify starts.
//! - The queue is shared with your other devices through the server ([QueueSync]).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::{Rc, Weak};

use crate::data::error::AppError;
use crate::data::models::Song;
use crate::data::repository::MusicRepository;
use crate::flow::{Events, StateFlow};
use crate::playback::engine::{AudioEngine, Listener};
use crate::playback::scrobbler::Scrobbler;
use crate::playback::shuffle;
use crate::playback::source::QueueSource;
use crate::playback::state::{NowPlaying, PlayerState};
use crate::playback::store::{QueueStore, SavedPosition, SavedQueue};
use crate::rt::{self, Job, JobExt, Priority};
use crate::sync::queue_sync::{QueueSnapshot, QueueSync, QueueSyncHost, RemoteQueue};

/// Random songs per batch (the server's maximum).
const BATCH_SIZE: i32 = 500;
/// Songs per batch when playing in order.
const PAGE_SIZE: i32 = 100;
/// Fetch more when fewer than this many songs are left.
const LOW_WATER: i32 = 10;
/// Line up what follows a list when fewer than this many of its songs are left.
const LIST_END_WATER: i32 = 2;
/// Past this size, played songs are dropped before more are added.
const MAX_QUEUE: usize = 1500;
/// How many songs "previous" can go back through.
const HISTORY_SIZE: usize = 100;

/// One place in the queue. [key] stays with it as it moves (the same song can be queued twice).
#[derive(Clone, Debug)]
pub struct QueueItem {
    pub key: i64,
    pub song: Song,
}

/// A song waiting in the queue: [index] is where it sits in the queue, [key] stays with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueEntry {
    pub key: i64,
    pub index: i32,
    pub song: Song,
}

/// A song taken out of Up next, kept so it can be put back.
#[derive(Clone, Debug)]
pub struct RemovedEntry {
    pub item: QueueItem,
    pub position: i32,
    pub title: String,
}

pub struct PlaybackQueue {
    this: Weak<PlaybackQueue>,
    repository: Rc<MusicRepository>,
    store: QueueStore,
    engine: Rc<AudioEngine>,
    /// The song's stream address with sign-in added, or None when signed out.
    stream_url: Box<dyn Fn(&str) -> Option<String>>,
    /// What to tell you when a song can't be played (no connection, Tailscale off, …).
    playback_error: Box<dyn Fn(&str) -> AppError>,
    sync: Rc<QueueSync>,

    pub state: StateFlow<PlayerState>,
    pub source: StateFlow<QueueSource>,
    /// A brand-new queue is being fetched (e.g. shuffling everything).
    pub starting: StateFlow<bool>,
    pub errors: Rc<Events<AppError>>,
    /// Things worth a short message that aren't errors.
    pub notices: Rc<Events<String>>,
    /// The songs that will play after the current one, in the order they'll play.
    pub up_next: StateFlow<Rc<Vec<QueueEntry>>>,

    /// Tells Navidrome what you listen to.
    pub scrobbler: Rc<Scrobbler>,

    items: RefCell<Vec<QueueItem>>,
    current_index: Cell<i32>,
    shuffle: Cell<bool>,
    /// With [shuffle] on: the play order, as queue indices.
    order: RefCell<Vec<i32>>,
    /// The songs played before the current one, oldest first, for "previous". Kept apart from
    /// the queue's order, which shuffle re-deals, so going back always retraces what you heard.
    history: RefCell<VecDeque<QueueItem>>,

    /// You want music playing (it may still be loading).
    play_when_ready: Cell<bool>,
    /// The current song is loaded into the engine (a restored queue isn't, until play).
    loaded: Cell<bool>,
    /// Playback has started from the current position (false while loading or seeking).
    ready: Cell<bool>,
    buffering: Cell<bool>,
    error: RefCell<Option<AppError>>,
    duration_ms: Cell<i64>,
    /// The position while nothing is loaded (and where loading starts).
    resting_position_ms: Cell<i64>,
    /// A seek that hasn't landed yet: the position to show meanwhile.
    seek_target_ms: Cell<Option<i64>>,
    was_playing: Cell<bool>,

    start_job: RefCell<Option<Job>>,
    restore_job: RefCell<Option<Job>>,
    fetch_job: RefCell<Option<Job>>,
    save_queue_job: RefCell<Option<Job>>,
    position_job: RefCell<Option<Job>>,
    play_job: RefCell<Option<Job>>,

    /// The queue changed and isn't saved yet (the position is then saved with it).
    queue_save_pending: Cell<bool>,
    /// Something was played since Zotify started, so don't restore over it.
    touched: Cell<bool>,
    last_key: Cell<i64>,
}

fn set_job(slot: &RefCell<Option<Job>>, job: Job) {
    *slot.borrow_mut() = Some(job);
}

impl PlaybackQueue {
    pub fn new(
        repository: Rc<MusicRepository>,
        store: QueueStore,
        engine: Rc<AudioEngine>,
        stream_url: impl Fn(&str) -> Option<String> + 'static,
        playback_error: impl Fn(&str) -> AppError + 'static,
        sync: Rc<QueueSync>,
    ) -> Rc<Self> {
        let queue = Rc::new_cyclic(|this| PlaybackQueue {
            this: this.clone(),
            scrobbler: Scrobbler::new(repository.clone()),
            repository,
            store,
            engine: engine.clone(),
            stream_url: Box::new(stream_url),
            playback_error: Box::new(playback_error),
            sync: sync.clone(),
            state: StateFlow::new(PlayerState::default()),
            source: StateFlow::new(QueueSource::default()),
            starting: StateFlow::new(false),
            errors: Events::new(),
            notices: Events::new(),
            up_next: StateFlow::new(Rc::new(Vec::new())),
            items: RefCell::new(Vec::new()),
            current_index: Cell::new(-1),
            shuffle: Cell::new(false),
            order: RefCell::new(Vec::new()),
            history: RefCell::new(VecDeque::new()),
            play_when_ready: Cell::new(false),
            loaded: Cell::new(false),
            ready: Cell::new(false),
            buffering: Cell::new(false),
            error: RefCell::new(None),
            duration_ms: Cell::new(0),
            resting_position_ms: Cell::new(0),
            seek_target_ms: Cell::new(None),
            was_playing: Cell::new(false),
            start_job: RefCell::new(None),
            restore_job: RefCell::new(None),
            fetch_job: RefCell::new(None),
            save_queue_job: RefCell::new(None),
            position_job: RefCell::new(None),
            play_job: RefCell::new(None),
            queue_save_pending: Cell::new(false),
            touched: Cell::new(false),
            last_key: Cell::new(0),
        });
        let listener: Weak<dyn Listener> = queue.this.clone();
        engine.set_listener(listener);
        let host: Weak<dyn QueueSyncHost> = queue.this.clone();
        sync.set_host(host);
        queue
    }

    fn me(&self) -> Rc<PlaybackQueue> {
        self.this.upgrade().expect("the queue lives as long as the app")
    }

    pub fn sync(&self) -> &Rc<QueueSync> {
        &self.sync
    }

    // Starting

    /// Puts back the saved queue (paused), then catches up with your other devices.
    pub fn start(&self) {
        self.restore();
        let sync = self.sync.clone();
        self.when_restored(move || sync.start());
    }

    /// Runs [action] once the saved queue is back (straight away if it already is).
    pub fn when_restored(&self, action: impl FnOnce() + 'static) {
        let job = self.restore_job.borrow().clone();
        match job {
            Some(job) if job.is_active() => {
                rt::spawn(async move {
                    job.join().await;
                    action();
                });
            }
            _ => action(),
        }
    }

    /// The window came forward: catch up with your other devices.
    pub fn pull_from_other_devices(&self) {
        let sync = self.sync.clone();
        self.when_restored(move || sync.pull());
    }

    // New queues

    /// Plays a list that's queued in full (album, playlist, artist, search results) from
    /// [start_index]. [shuffle]: Some sets shuffle; None keeps it as it is. With shuffle on and
    /// a negative [start_index], a random song goes first. [key] names the list.
    pub fn play_list(&self, songs: &[Song], start_index: i32, shuffle: Option<bool>, key: Option<String>) {
        if songs.is_empty() {
            return;
        }
        self.begin(QueueSource::whole_list(key));
        if let Some(shuffle) = shuffle {
            self.shuffle.set(shuffle);
        }
        let start = if start_index >= 0 && (start_index as usize) < songs.len() { start_index } else { shuffle::random_index(songs.len()) };
        self.set_items(songs, start);
        self.start_playback();
        self.continue_after_list();
    }

    /// Plays from the library (or a [genre]) starting with [loaded][start_index]. [loaded] is
    /// what's on screen so far; the rest comes in batches. With shuffle on, the song you
    /// picked plays first and random songs from everything follow it.
    pub fn play_library(&self, genre: Option<String>, loaded: &[Song], start_index: i32, shuffle: Option<bool>) {
        let Some(song) = usize::try_from(start_index).ok().and_then(|i| loaded.get(i)).cloned() else {
            return;
        };
        if let Some(shuffle) = shuffle {
            self.shuffle.set(shuffle);
        }
        if self.shuffle.get() {
            self.begin(QueueSource::library(genre));
            self.set_items(&[song], 0);
        } else {
            self.begin(QueueSource::Library { genre, next_offset: loaded.len() as i32, end_reached: false, random: false });
            self.set_items(loaded, start_index);
        }
        self.start_playback();
        self.top_up_if_low();
    }

    /// Shuffle everything (or a [genre]): a fresh queue of random songs, topped up as you listen.
    pub fn shuffle_library(&self, genre: Option<String>) {
        self.begin(QueueSource::library(genre.clone()));
        self.shuffle.set(true);
        self.starting.set(true);
        self.publish();
        let me = self.me();
        let job = rt::spawn(async move {
            match me.repository.random_songs(BATCH_SIZE, genre.as_deref()).await {
                Ok(songs) if songs.is_empty() => {
                    me.errors.emit(AppError::Server(match &genre {
                        None => "Your library is empty.".to_string(),
                        Some(genre) => format!("No songs in {genre}."),
                    }));
                }
                Ok(songs) => {
                    me.set_items(&songs, 0);
                    me.start_playback();
                }
                Err(error) => me.errors.emit(error),
            }
            me.starting.set(false);
            me.publish();
        });
        set_job(&self.start_job, job);
    }

    /// Shuffle on or off. For the library, the songs after the current one are swapped for
    /// random songs (on), or for the library in order starting at [in_order_from] (off).
    /// The current song keeps playing either way.
    pub fn set_shuffle(&self, enabled: bool, in_order_from: i32) {
        if enabled != self.shuffle.get() {
            self.shuffle.set(enabled);
            // The current song keeps playing; every other song follows in a fresh random order.
            if enabled {
                let order = shuffle::create(self.items.borrow().len(), self.current_index.get());
                *self.order.borrow_mut() = order;
            }
            self.queue_changed();
        }
        let QueueSource::Library { genre, .. } = self.source.get() else {
            return;
        };
        if self.items.borrow().is_empty() {
            return;
        }
        self.touched.set(true);
        self.fetch_job.cancel();
        // Choosing shuffle yourself ends "random after a list": it's the library, your way now.
        let next = QueueSource::Library { genre, next_offset: if enabled { 0 } else { in_order_from }, end_reached: false, random: false };
        self.source.set(next.clone());
        let me = self.me();
        let job = rt::spawn(async move {
            let current = me.current_song().map(|s| s.id);
            let exclude: HashSet<String> = current.into_iter().collect();
            match me.fetch_batch(&next, enabled, &exclude).await {
                Ok(songs) => {
                    if songs.is_empty() {
                        return;
                    }
                    me.keep_only_current();
                    me.add_items(&songs);
                }
                // The songs already queued keep playing; more are tried at the next song.
                Err(error) => eprintln!("Couldn't fetch songs: {}", error.title()),
            }
        });
        set_job(&self.fetch_job, job);
    }

    /// Stops playback, empties the queue and forgets the saved one (signing out).
    pub fn clear(&self) {
        self.sync.reset();
        self.cancel_pending_play();
        self.start_job.cancel();
        self.fetch_job.cancel();
        self.save_queue_job.cancel();
        self.queue_save_pending.set(false);
        self.position_job.cancel();
        self.starting.set(false);
        self.source.set(QueueSource::default());
        self.history.borrow_mut().clear();
        self.items.borrow_mut().clear();
        self.order.borrow_mut().clear();
        self.current_index.set(-1);
        self.play_when_ready.set(false);
        self.unload(None);
        self.scrobbler.song_changed(None, 0);
        self.refresh_up_next();
        self.publish();
        let me = self.me();
        rt::spawn(async move {
            me.save_queue_job.cancel();
            me.store.clear();
        });
    }

    // Playing

    /// Play: if another of your devices has a newer queue, it's taken over first. With nothing
    /// queued, shuffles the whole library.
    pub fn play(&self) {
        self.play_job.cancel();
        let me = self.me();
        let job = rt::spawn(async move {
            me.sync.before_play(2_000).await;
            let inner = me.clone();
            me.when_restored(move || {
                if inner.items.borrow().is_empty() {
                    inner.shuffle_library(None);
                } else {
                    inner.resume();
                }
            });
        });
        set_job(&self.play_job, job);
    }

    pub fn pause(&self) {
        self.cancel_pending_play();
        if !self.play_when_ready.get() {
            return;
        }
        self.resting_position_ms.set(self.position_ms());
        self.play_when_ready.set(false);
        self.engine.set_paused(true);
        self.play_state_changed();
    }

    pub fn toggle_play_pause(&self) {
        if self.play_when_ready.get() && self.error.borrow().is_none() {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Next song in the queue (in play order); it plays (on the device that plays).
    pub fn skip_to_next(&self) {
        let next = self.next_index(self.current_index.get(), true);
        if next < 0 {
            return;
        }
        self.cancel_pending_play();
        self.touched.set(true);
        if !self.play_when_ready.get() && self.sync.other_device_plays() {
            // The other device skips; this one stays quiet and follows.
            self.move_to(next, true, false);
            self.unload(Some(0));
            self.queue_changed();
            return;
        }
        let was_playing = self.play_when_ready.get();
        self.play_when_ready.set(true);
        let next_key = self.items.borrow()[next as usize].key;
        if self.loaded.get() && self.error.borrow().is_none() && self.engine.next_key() == next_key {
            // Already opened ahead of time: it starts at once (see on_started).
            self.engine.set_paused(false);
            self.engine.play_lined_up();
            if !was_playing {
                self.play_state_changed();
            }
        } else {
            self.move_to(next, true, false);
            self.load(0);
            self.queue_changed();
            if !was_playing {
                self.play_state_changed();
            }
        }
    }

    /// "Previous": back to the song that played before this one, retracing exactly what you
    /// heard, with shuffle on or off. Next then brings you back to where you were.
    /// With nothing played before (a fresh queue), it goes to the song before in the list,
    /// or with shuffle on, to the start of this song. [play] also starts playback (in-app
    /// buttons); media keys keep play/pause as it is.
    pub fn skip_to_previous(&self, play: bool) {
        if self.items.borrow().is_empty() || self.current_index.get() < 0 {
            return;
        }
        // While another device plays, previous goes back there (this one stays quiet).
        let play = play && !(!self.play_when_ready.get() && self.sync.other_device_plays());
        self.cancel_pending_play();
        self.touched.set(true);
        let earlier = self.history.borrow_mut().pop_back();
        let target = match earlier {
            Some(earlier) => self.place_before(&earlier),
            None if !self.shuffle.get() && self.current_index.get() > 0 => Some(self.current_index.get() - 1),
            None => None,
        };
        let start_playing = play && !self.play_when_ready.get();
        if play {
            self.play_when_ready.set(true);
        }
        match target {
            None => {
                self.seek_to(0);
                if start_playing {
                    self.resume();
                }
            }
            Some(target) => {
                self.move_to(target, false, true);
                if self.play_when_ready.get() {
                    self.load(0);
                } else {
                    self.unload(Some(0));
                }
                self.queue_changed();
                if start_playing {
                    self.play_state_changed();
                }
            }
        }
    }

    /// Jumps to [position_ms] in the current song.
    pub fn seek_to(&self, position_ms: i64) {
        if self.current_index.get() < 0 {
            return;
        }
        let target = position_ms.max(0);
        if self.loaded.get() && self.error.borrow().is_none() {
            self.seek_target_ms.set(Some(target));
            self.ready.set(false);
            self.engine.seek_to(target);
        } else {
            self.resting_position_ms.set(target);
        }
        self.publish();
        self.save_position();
        self.sync.changed(true);
    }

    /// Where the current song is, in milliseconds.
    pub fn position_ms(&self) -> i64 {
        if let Some(target) = self.seek_target_ms.get() {
            return target;
        }
        // While a song loads, mpv says 0: the position is where it'll start.
        if !self.loaded.get() || self.error.borrow().is_some() || !self.ready.get() {
            return self.resting_position_ms.get();
        }
        self.engine.position_ms().unwrap_or(self.resting_position_ms.get())
    }

    /// Length of the current song in milliseconds, or 0 if unknown.
    pub fn duration_ms(&self) -> i64 {
        self.duration_ms.get()
    }

    /// The song playing now, in full.
    pub fn current_song(&self) -> Option<Song> {
        let index = self.current_index.get();
        if index < 0 {
            return None;
        }
        self.items.borrow().get(index as usize).map(|i| i.song.clone())
    }

    /// The song "previous" would go back to, if there is one.
    pub fn previous_song(&self) -> Option<Song> {
        self.history.borrow().back().map(|i| i.song.clone())
    }

    fn resume(&self) {
        if self.current_index.get() < 0 {
            return;
        }
        self.touched.set(true);
        let was_playing = self.play_when_ready.get();
        self.play_when_ready.set(true);
        if !self.loaded.get() || self.error.borrow().is_some() {
            self.load(self.resting_position_ms.get());
        } else {
            self.engine.set_paused(false);
        }
        if !was_playing {
            self.play_state_changed();
        }
        // The device that plays keeps the queue going (one that only followed another didn't).
        self.top_up_if_low();
        self.continue_after_list();
    }

    fn cancel_pending_play(&self) {
        self.play_job.cancel();
        *self.play_job.borrow_mut() = None;
    }

    // Up next

    /// Plays the Up next song with [key] now (the ones before it are skipped).
    pub fn play_up_next(&self, key: i64) {
        let Some(entry) = self.up_next.with(|list| list.iter().find(|e| e.key == key).cloned()) else {
            return;
        };
        self.cancel_pending_play();
        self.touched.set(true);
        let was_playing = self.play_when_ready.get();
        self.play_when_ready.set(true);
        self.move_to(entry.index, true, false);
        self.load(0);
        self.queue_changed();
        if !was_playing {
            self.play_state_changed();
        }
    }

    /// Moves the Up next song at position [from] to position [to] (positions in [up_next]).
    pub fn move_up_next(&self, from: i32, to: i32) {
        let list = self.up_next.get();
        let len = list.len() as i32;
        if !(0..len).contains(&from) || !(0..len).contains(&to) || from == to {
            return;
        }
        self.touched.set(true);
        if !self.shuffle.get() {
            // In order, Up next is simply the songs after the current one.
            self.move_item(list[from as usize].index, list[to as usize].index);
        } else {
            let mut play_order = self.order.borrow().clone();
            let at = play_order.iter().position(|i| *i == self.current_index.get()).map(|p| p as i32).unwrap_or(-1);
            let start = (at + 1) as usize;
            let moved = play_order.remove(start + from as usize);
            play_order.insert(start + to as usize, moved);
            *self.order.borrow_mut() = play_order;
        }
        self.queue_changed();
    }

    /// Takes the Up next song with [key] out of the queue. Returns what's needed to put it back.
    pub fn remove_up_next(&self, key: i64) -> Option<RemovedEntry> {
        let list = self.up_next.get();
        let position = list.iter().position(|e| e.key == key)?;
        let entry = &list[position];
        self.touched.set(true);
        let item = self.items.borrow()[entry.index as usize].clone();
        self.remove_at(entry.index);
        self.queue_changed();
        self.top_up_if_low();
        self.continue_after_list();
        Some(RemovedEntry { item, position: position as i32, title: entry.song.title.clone() })
    }

    /// Puts a removed song back where it was in Up next.
    pub fn undo_remove(&self, removed: &RemovedEntry) {
        if self.items.borrow().is_empty() {
            return;
        }
        self.insert_up_next(removed.item.clone(), removed.position);
        self.queue_changed();
    }

    /// "Add to queue": [song] goes to the top of Up next, so it plays after the current song.
    /// A song already waiting in Up next moves to the top rather than being queued twice. With
    /// nothing queued at all it simply plays. While another device plays, the change happens
    /// there (shared like any other Up next edit).
    pub fn add_to_queue(&self, song: &Song) {
        if self.items.borrow().is_empty() || self.current_index.get() < 0 {
            self.play_list(std::slice::from_ref(song), 0, None, None);
            return;
        }
        let waiting = self.up_next.with(|list| list.iter().position(|e| e.song.id == song.id).map(|at| (at, list[at].index)));
        if let Some((0, _)) = waiting {
            return;
        }
        self.touched.set(true);
        // Already further down: it leaves its old place and comes in fresh at the top, so the
        // list shows it arriving there (a moved row would jump in from out of view).
        if let Some((_, index)) = waiting {
            self.remove_at(index);
        }
        let item = QueueItem { key: self.new_key(), song: song.clone() };
        self.insert_up_next(item, 0);
        self.queue_changed();
    }

    /// Puts [item] into the queue at [position] in Up next (0: right after the current song).
    fn insert_up_next(&self, item: QueueItem, position: i32) {
        let position = position.clamp(0, self.up_next.with(|l| l.len()) as i32);
        if !self.shuffle.get() {
            let index = (self.current_index.get() + 1 + position).min(self.items.borrow().len() as i32);
            self.insert_at(index, item);
        } else {
            self.items.borrow_mut().push(item);
            let added = self.items.borrow().len() as i32 - 1;
            let mut play_order = self.order.borrow().clone();
            let at = play_order.iter().position(|i| *i == self.current_index.get()).map(|p| p as i32).unwrap_or(-1) + 1 + position;
            let at = (at.max(0) as usize).min(play_order.len());
            play_order.insert(at, added);
            *self.order.borrow_mut() = play_order;
        }
    }

    // The queue itself

    /// Makes the song at [index] the current one. Moving on puts the song you left in [history].
    fn move_to(&self, index: i32, add_to_history: bool, went_back: bool) {
        let left = self.item_at(self.current_index.get());
        self.current_index.set(index);
        if add_to_history && let Some(left) = left {
            let mut history = self.history.borrow_mut();
            history.push_back(left);
            while history.len() > HISTORY_SIZE {
                history.pop_front();
            }
        }
        // The last song of a shuffled round started: deal a fresh random round to follow it,
        // so every round is a new order.
        let size = self.items.borrow().len();
        if !went_back && self.shuffle.get() && size > 1 && self.order.borrow().last() == Some(&index) {
            *self.order.borrow_mut() = shuffle::create(size, index);
        }
        let song = self.items.borrow()[index as usize].song.clone();
        self.duration_ms.set(song.duration_seconds as i64 * 1000);
        self.scrobbler.song_changed(Some(&song.id), self.duration_ms.get());
        self.top_up_if_low();
        self.continue_after_list();
    }

    fn item_at(&self, index: i32) -> Option<QueueItem> {
        if index < 0 {
            return None;
        }
        self.items.borrow().get(index as usize).cloned()
    }

    /// Loads the current song into the engine, from [start_ms]; it plays if [play_when_ready].
    fn load(&self, start_ms: i64) {
        let Some(item) = self.item_at(self.current_index.get()) else {
            return;
        };
        let Some(url) = (self.stream_url)(&item.song.id) else {
            *self.error.borrow_mut() = Some(AppError::SignedOut);
            self.publish();
            return;
        };
        *self.error.borrow_mut() = None;
        self.loaded.set(true);
        self.ready.set(false);
        self.seek_target_ms.set(None);
        self.resting_position_ms.set(start_ms);
        if !self.engine.load(item.key, &url, start_ms, self.play_when_ready.get()) {
            self.loaded.set(false);
            *self.error.borrow_mut() = Some(AppError::Server("Zotify's audio player didn't start. Is mpv installed?".into()));
            self.publish();
            return;
        }
        self.line_up_next();
        self.publish();
    }

    /// Lets the audio player go while paused ([AudioEngine::rest]): the song waits where it is,
    /// as after a restart, and Play loads it again from there. Nothing on screen changes.
    pub fn rest_audio(&self) {
        if self.play_when_ready.get() {
            return;
        }
        if self.loaded.get() && self.error.borrow().is_none() {
            self.unload(Some(self.position_ms()));
            self.publish();
        }
        self.engine.rest();
    }

    /// Nothing loaded: the current song waits at [rest_at_ms] (None: where it rests) until play.
    fn unload(&self, rest_at_ms: Option<i64>) {
        let rest_at = rest_at_ms.unwrap_or(self.resting_position_ms.get());
        if self.loaded.get() {
            self.engine.stop();
        }
        self.loaded.set(false);
        self.ready.set(false);
        *self.error.borrow_mut() = None;
        self.seek_target_ms.set(None);
        self.resting_position_ms.set(rest_at);
    }

    /// Opens the song that follows ahead of time, so it starts without a gap.
    fn line_up_next(&self) {
        if !self.loaded.get() {
            return;
        }
        let next = self.next_index(self.current_index.get(), true);
        if next < 0 {
            self.engine.clear_line_up();
            return;
        }
        let Some(item) = self.item_at(next) else {
            return;
        };
        if self.engine.next_key() == item.key {
            return;
        }
        let Some(url) = (self.stream_url)(&item.song.id) else {
            return;
        };
        self.engine.line_up(item.key, &url);
    }

    /// After the queue or its order changed: Up next, the lined-up song, saving and sharing.
    fn queue_changed(&self) {
        self.refresh_up_next();
        self.line_up_next();
        self.schedule_queue_save();
        self.publish();
        self.sync.changed(false);
    }

    fn play_state_changed(&self) {
        self.publish();
        self.save_position();
        self.sync.changed(false);
    }

    fn set_items(&self, songs: &[Song], start_index: i32) {
        let items: Vec<QueueItem> = songs.iter().map(|s| QueueItem { key: self.new_key(), song: s.clone() }).collect();
        let size = items.len();
        *self.items.borrow_mut() = items;
        self.current_index.set(start_index);
        *self.order.borrow_mut() = if self.shuffle.get() { shuffle::create(size, start_index) } else { Vec::new() };
        let song = self.items.borrow()[start_index as usize].song.clone();
        self.duration_ms.set(song.duration_seconds as i64 * 1000);
        self.scrobbler.song_changed(Some(&song.id), self.duration_ms.get());
    }

    fn add_items(&self, songs: &[Song]) {
        if songs.is_empty() {
            return;
        }
        let from = self.items.borrow().len() as i32;
        let new: Vec<QueueItem> = songs.iter().map(|s| QueueItem { key: self.new_key(), song: s.clone() }).collect();
        self.items.borrow_mut().extend(new);
        if self.shuffle.get() {
            let order = shuffle::with_added(&self.order.borrow(), from, songs.len());
            *self.order.borrow_mut() = order;
        }
        self.queue_changed();
    }

    fn insert_at(&self, index: i32, item: QueueItem) {
        self.items.borrow_mut().insert(index as usize, item);
        if index <= self.current_index.get() {
            self.current_index.set(self.current_index.get() + 1);
        }
        if self.shuffle.get() {
            let mut order: Vec<i32> = self.order.borrow().iter().map(|i| if *i >= index { i + 1 } else { *i }).collect();
            order.push(index);
            *self.order.borrow_mut() = order;
        }
    }

    fn remove_at(&self, index: i32) {
        self.items.borrow_mut().remove(index as usize);
        if index < self.current_index.get() {
            self.current_index.set(self.current_index.get() - 1);
        }
        if self.shuffle.get() {
            let order: Vec<i32> = self.order.borrow().iter().filter(|i| **i != index).map(|i| if *i > index { i - 1 } else { *i }).collect();
            *self.order.borrow_mut() = order;
        }
    }

    fn move_item(&self, from: i32, to: i32) {
        let current_key = self.items.borrow()[self.current_index.get() as usize].key;
        {
            let mut items = self.items.borrow_mut();
            let moved = items.remove(from as usize);
            items.insert(to as usize, moved);
        }
        let index = self.items.borrow().iter().position(|i| i.key == current_key).map(|p| p as i32).unwrap_or(-1);
        self.current_index.set(index);
    }

    fn keep_only_current(&self) {
        let Some(current) = self.item_at(self.current_index.get()) else {
            return;
        };
        *self.items.borrow_mut() = vec![current];
        self.current_index.set(0);
        *self.order.borrow_mut() = if self.shuffle.get() { vec![0] } else { Vec::new() };
    }

    /// The queue's indices in play order.
    fn play_order(&self) -> Vec<i32> {
        if self.shuffle.get() { self.order.borrow().clone() } else { (0..self.items.borrow().len() as i32).collect() }
    }

    /// The index after [index] in play order; with [wrap], the first one after the last. -1 if none.
    fn next_index(&self, index: i32, wrap: bool) -> i32 {
        if self.items.borrow().is_empty() {
            return -1;
        }
        let play_order = self.play_order();
        let Some(at) = play_order.iter().position(|i| *i == index) else {
            return -1;
        };
        if at + 1 < play_order.len() {
            play_order[at + 1]
        } else if wrap {
            play_order[0]
        } else {
            -1
        }
    }

    /// Makes [item] the song that comes right before the current one and returns its index, so
    /// playing it and then pressing next returns to the current song. Usually it's already
    /// there; otherwise it's moved (or added back, if it has left the queue). None if [item] is
    /// the current song.
    fn place_before(&self, item: &QueueItem) -> Option<i32> {
        let current = self.items.borrow()[self.current_index.get() as usize].clone();
        if item.song.id == current.song.id {
            return None;
        }
        let play_order = self.play_order();
        let at = play_order.iter().position(|i| *i == self.current_index.get()).map(|p| p as i32).unwrap_or(-1);
        let before = if at > 0 { play_order[(at - 1) as usize] } else { -1 };
        if before >= 0 && self.items.borrow()[before as usize].song.id == item.song.id {
            return Some(before);
        }

        let found = self.items.borrow().iter().position(|i| i.song.id == item.song.id).map(|p| p as i32);
        if !self.shuffle.get() {
            // In order: move it in front of the current song.
            return match found {
                None => {
                    let key = self.new_key();
                    self.insert_at(self.current_index.get(), QueueItem { key, song: item.song.clone() });
                    Some(self.current_index.get() - 1)
                }
                Some(found) => {
                    let current_index = self.current_index.get();
                    self.move_item(found, if found < current_index { current_index - 1 } else { current_index });
                    Some(self.current_index.get() - 1)
                }
            };
        }
        // Shuffled: the queue stays as it is; only the play order changes, putting the song
        // just before the current one.
        let index = match found {
            Some(found) => found,
            None => {
                let key = self.new_key();
                self.items.borrow_mut().push(QueueItem { key, song: item.song.clone() });
                self.items.borrow().len() as i32 - 1
            }
        };
        let mut new_order: Vec<i32> = self.order.borrow().iter().copied().filter(|i| *i != index).collect();
        let at = new_order.iter().position(|i| *i == self.current_index.get()).unwrap_or(0);
        new_order.insert(at, index);
        *self.order.borrow_mut() = new_order;
        Some(index)
    }

    /// Works out [up_next] again (after anything that changes the queue or its order).
    fn refresh_up_next(&self) {
        if self.items.borrow().is_empty() || self.current_index.get() < 0 {
            self.up_next.set(Rc::new(Vec::new()));
            return;
        }
        let play_order = self.play_order();
        let at = play_order.iter().position(|i| *i == self.current_index.get()).map(|p| p as i32).unwrap_or(-1);
        let items = self.items.borrow();
        let list: Vec<QueueEntry> = ((at + 1) as usize..play_order.len())
            .map(|place| {
                let index = play_order[place];
                let item = &items[index as usize];
                QueueEntry { key: item.key, index, song: item.song.clone() }
            })
            .collect();
        drop(items);
        self.up_next.set(Rc::new(list));
    }

    /// A new queue is starting: stop anything still being fetched for the old one.
    fn begin(&self, source: QueueSource) {
        self.touched.set(true);
        self.start_job.cancel();
        self.fetch_job.cancel();
        self.starting.set(false);
        self.source.set(source);
        self.history.borrow_mut().clear();
    }

    fn start_playback(&self) {
        self.cancel_pending_play();
        self.play_when_ready.set(true);
        self.load(0);
        self.queue_changed();
        self.play_state_changed();
    }

    /// When only a few songs are left before the queue would loop, fetch more.
    fn top_up_if_low(&self) {
        let source = self.source.get();
        let QueueSource::Library { end_reached, random, .. } = &source else {
            return;
        };
        if *end_reached || self.fetch_job.is_active() || self.items.borrow().is_empty() {
            return;
        }
        if self.songs_left() >= LOW_WATER {
            return;
        }
        let random = self.shuffle.get() || *random;
        let me = self.me();
        let job = rt::spawn(async move {
            let queued: HashSet<String> = me.items.borrow().iter().map(|i| i.song.id.clone()).collect();
            match me.fetch_batch(&source, random, &queued).await {
                Ok(songs) => {
                    if songs.is_empty() {
                        // Everything is queued already: the queue just loops (reshuffled each round).
                        if let QueueSource::Library { genre, next_offset, random, .. } = me.source.get() {
                            me.source.set(QueueSource::Library { genre, next_offset, end_reached: true, random });
                        }
                        return;
                    }
                    // A very long session: drop what's been played so the queue stays light.
                    if random && me.items.borrow().len() > MAX_QUEUE {
                        me.keep_only_current();
                    }
                    me.add_items(&songs);
                }
                Err(error) => eprintln!("Couldn't top up the queue: {}", error.title()),
            }
        });
        set_job(&self.fetch_job, job);
    }

    /// A list (album, playlist, liked songs, search results) is about to run out: carry on
    /// with random songs from the whole library rather than starting the list over. (A
    /// one-song album would otherwise just repeat.) A shuffled list of several songs keeps
    /// going round instead, in a fresh order each time.
    fn continue_after_list(&self) {
        if !self.source.with(QueueSource::is_whole_list) {
            return;
        }
        if self.fetch_job.is_active() || self.items.borrow().is_empty() {
            return;
        }
        if self.shuffle.get() && self.items.borrow().len() > 1 {
            return;
        }
        if self.songs_left() >= LIST_END_WATER {
            return;
        }
        let me = self.me();
        let job = rt::spawn(async move {
            let queued: HashSet<String> = me.items.borrow().iter().map(|i| i.song.id.clone()).collect();
            match me.repository.random_songs(BATCH_SIZE, None).await {
                Ok(songs) => {
                    let songs = distinct_new(songs, &queued);
                    if songs.is_empty() || !me.source.with(QueueSource::is_whole_list) {
                        return;
                    }
                    me.source.set(QueueSource::Library { genre: None, next_offset: 0, end_reached: false, random: true });
                    me.add_items(&songs);
                }
                // The list goes round again for now; this is tried again at the next song.
                Err(error) => {
                    eprintln!("Couldn't fetch songs to follow the list: {}", error.title())
                }
            }
        });
        set_job(&self.fetch_job, job);
    }

    /// The next batch for [source], leaving out songs in [exclude]: random songs when
    /// [random] is on, otherwise the next page in order. After the last page it wraps back
    /// to the start, so songs before where you began get their turn too.
    async fn fetch_batch(&self, source: &QueueSource, random: bool, exclude: &HashSet<String>) -> Result<Vec<Song>, AppError> {
        let QueueSource::Library { genre, next_offset, .. } = source else {
            return Ok(Vec::new());
        };
        if random {
            let songs = self.repository.random_songs(BATCH_SIZE, genre.as_deref()).await?;
            return Ok(distinct_new(songs, exclude));
        }
        let page = match genre {
            Some(genre) => self.repository.songs_by_genre(genre, *next_offset, PAGE_SIZE).await?,
            None => self.repository.songs("", *next_offset, PAGE_SIZE).await?,
        };
        let last_page = (page.len() as i32) < PAGE_SIZE;
        if let QueueSource::Library { genre, end_reached, random, .. } = self.source.get() {
            self.source.set(QueueSource::Library { genre, next_offset: if last_page { 0 } else { next_offset + page.len() as i32 }, end_reached, random });
        }
        Ok(distinct_new(page, exclude))
    }

    /// How many songs will play before the queue loops (counts up to [LOW_WATER]).
    fn songs_left(&self) -> i32 {
        let play_order = self.play_order();
        match play_order.iter().position(|i| *i == self.current_index.get()) {
            None => 0,
            Some(at) => LOW_WATER.min(play_order.len() as i32 - 1 - at as i32),
        }
    }

    // Saving

    /// Puts back the saved queue, paused, if nothing has been played yet.
    fn restore(&self) {
        let me = self.me();
        let job = rt::spawn(async move {
            let Some((queue, position)) = me.store.load().await else {
                return;
            };
            if me.touched.get() || !me.items.borrow().is_empty() || queue.songs.is_empty() {
                return;
            }
            let found = position.as_ref().and_then(|saved| {
                let at = saved.index;
                if at >= 0 && queue.songs.get(at as usize).is_some_and(|s| s.id == saved.song_id) {
                    Some(at)
                } else {
                    queue.songs.iter().position(|s| s.id == saved.song_id).map(|p| p as i32)
                }
            });
            // The time belongs to the saved song: if that song isn't in the queue, start from the top.
            let index = found.unwrap_or(0);
            me.source.set(queue.source.clone());
            me.shuffle.set(queue.shuffle);
            me.set_items(&queue.songs, index);
            me.resting_position_ms.set(if found.is_some() { position.as_ref().map(|p| p.position_ms).unwrap_or(0) } else { 0 });
            // "Previous" still knows what played before (songs that have left the queue are skipped).
            let by_id: HashMap<String, QueueItem> = me.items.borrow().iter().map(|i| (i.song.id.clone(), i.clone())).collect();
            let restored: VecDeque<QueueItem> = position.map(|p| p.history.iter().filter_map(|id| by_id.get(id).cloned()).collect()).unwrap_or_default();
            *me.history.borrow_mut() = restored;
            me.refresh_up_next();
            me.publish();
            // Not loaded: nothing streams until you press play (which also tops the queue up).
        });
        set_job(&self.restore_job, job);
    }

    /// Saves everything now: the queue too, if it changed and is still waiting to be saved.
    /// Called when Zotify closes or the window goes away.
    pub fn save(&self) {
        if self.queue_save_pending.get() {
            self.save_queue_job.cancel();
            let me = self.me();
            let job = rt::spawn(async move { me.write_queue().await });
            set_job(&self.save_queue_job, job);
        } else {
            self.save_position();
            self.sync.flush();
        }
    }

    /// Saves the queue and position now, waiting until they're written (Zotify is quitting).
    pub async fn save_now(&self) {
        self.save_queue_job.cancel();
        if self.queue_save_pending.get() {
            self.write_queue().await;
        } else {
            self.save_position();
        }
    }

    /// Saves the queue a moment after it changes (changes often come in bursts).
    fn schedule_queue_save(&self) {
        self.queue_save_pending.set(true);
        self.save_queue_job.cancel();
        let me = self.me();
        let job = rt::spawn(async move {
            rt::sleep_ms(800).await;
            me.write_queue().await;
        });
        set_job(&self.save_queue_job, job);
    }

    /// Writes the queue, then the position in it, so the position on disk always matches the
    /// queue on disk.
    async fn write_queue(&self) {
        if self.items.borrow().is_empty() {
            self.store.clear();
            self.queue_save_pending.set(false);
            return;
        }
        let songs: Vec<Song> = self.items.borrow().iter().map(|i| i.song.clone()).collect();
        let position = self.position_of();
        self.store.save_queue(SavedQueue { songs, shuffle: self.shuffle.get(), source: self.source.get() }).await;
        if let Some(position) = position {
            let store = self.store.clone();
            rt::blocking(Priority::Background, move || store.save_position(&position)).await;
        }
        self.queue_save_pending.set(false);
        // Anything that moved while it was being written.
        self.save_position();
        self.sync.changed(false);
    }

    /// Remembers where you are (unless the queue is about to be saved, which saves this with it).
    fn save_position(&self) {
        if self.queue_save_pending.get() {
            return;
        }
        if let Some(position) = self.position_of() {
            self.store.save_position(&position);
        }
    }

    fn position_of(&self) -> Option<SavedPosition> {
        let item = self.item_at(self.current_index.get())?;
        Some(SavedPosition {
            song_id: item.song.id,
            index: self.current_index.get(),
            position_ms: self.position_ms(),
            history: self.history.borrow().iter().map(|i| i.song.id.clone()).collect(),
        })
    }

    // What the screen shows

    fn publish(&self) {
        let item = self.item_at(self.current_index.get());
        let error = self.error.borrow().clone();
        let is_playing = self.play_when_ready.get() && self.loaded.get() && self.ready.get() && !self.buffering.get() && error.is_none();
        let next_index = self.next_index(self.current_index.get(), true);
        let next = if next_index >= 0 { self.item_at(next_index) } else { None };
        let state = PlayerState {
            now_playing: item.map(|i| NowPlaying {
                song_id: i.song.id.clone(),
                title: i.song.title.clone(),
                artist: i.song.artist.clone(),
                cover_art_id: i.song.cover_art_id.clone(),
            }),
            play_when_ready: self.play_when_ready.get(),
            is_playing,
            is_buffering: self.play_when_ready.get() && error.is_none() && (!self.ready.get() || self.buffering.get()),
            has_next: next.is_some(),
            shuffle: self.shuffle.get(),
            error,
            next_cover_art_id: next.and_then(|n| n.song.cover_art_id),
            previous_cover_art_id: self.history.borrow().back().and_then(|i| i.song.cover_art_id.clone()),
            position_ms: self.position_ms(),
            position_at_ms: rt::elapsed_ms(),
            duration_ms: self.duration_ms.get(),
        };
        self.state.set(state);
        if is_playing != self.was_playing.get() {
            self.was_playing.set(is_playing);
            self.scrobbler.playing_changed(is_playing);
            if is_playing {
                self.start_position_saver();
            } else {
                self.position_job.cancel();
            }
        }
    }

    fn start_position_saver(&self) {
        self.position_job.cancel();
        let me = self.me();
        let job = rt::spawn(async move {
            loop {
                // Often enough that a killed app comes back close to where it was.
                rt::sleep_ms(5_000).await;
                me.save_position();
            }
        });
        set_job(&self.position_job, job);
    }

    fn new_key(&self) -> i64 {
        self.last_key.set(self.last_key.get() + 1);
        self.last_key.get()
    }
}

/// [songs] without those in [exclude], each song once (Kotlin's filter + distinctBy).
fn distinct_new(songs: Vec<Song>, exclude: &HashSet<String>) -> Vec<Song> {
    let mut seen = HashSet::new();
    songs.into_iter().filter(|s| !exclude.contains(&s.id) && seen.insert(s.id.clone())).collect()
}

// Shared playback (QueueSyncHost)

impl QueueSyncHost for PlaybackQueue {
    fn sync_snapshot(&self) -> Option<QueueSnapshot> {
        let items = self.items.borrow();
        let current = self.current_index.get();
        if items.is_empty() || current < 0 || current as usize >= items.len() {
            return None;
        }
        let snapshot = QueueSnapshot {
            history_ids: self.history.borrow().iter().map(|i| i.song.id.clone()).collect(),
            item_ids: items.iter().map(|i| i.song.id.clone()).collect(),
            current_index: current,
            play_order: if self.shuffle.get() { Some(self.order.borrow().clone()) } else { None },
            shuffle: self.shuffle.get(),
            source: self.source.get(),
            position_ms: 0,
            playing: self.play_when_ready.get(),
        };
        drop(items);
        Some(QueueSnapshot { position_ms: self.position_ms(), ..snapshot })
    }

    fn sync_songs(&self) -> Vec<Song> {
        let mut songs: Vec<Song> = self.items.borrow().iter().map(|i| i.song.clone()).collect();
        songs.extend(self.history.borrow().iter().map(|i| i.song.clone()));
        songs
    }

    fn apply_queue(&self, remote: RemoteQueue, keep_playing: bool) -> bool {
        if self.starting.get() || remote.items.is_empty() || remote.current_index < 0 || remote.current_index as usize >= remote.items.len() {
            return false;
        }
        if !keep_playing && self.play_when_ready.get() {
            return false;
        }
        let target = remote.items[remote.current_index as usize].clone();
        let current = self.item_at(self.current_index.get());
        // The song playing here stays the same item, so it isn't interrupted.
        let keep = keep_playing && self.loaded.get() && current.as_ref().is_some_and(|c| c.song.id == target.id);
        self.touched.set(true);
        self.start_job.cancel();
        self.fetch_job.cancel();
        self.source.set(remote.source.clone());
        self.shuffle.set(remote.shuffle);
        let new_items: Vec<QueueItem> = remote
            .items
            .iter()
            .enumerate()
            .map(|(index, song)| match (&current, keep && index as i32 == remote.current_index) {
                (Some(current), true) => current.clone(),
                _ => QueueItem { key: self.new_key(), song: song.clone() },
            })
            .collect();
        let size = new_items.len();
        *self.items.borrow_mut() = new_items;
        self.current_index.set(remote.current_index);
        *self.order.borrow_mut() = match (&remote.play_order, self.shuffle.get()) {
            (_, false) => Vec::new(),
            (Some(order), true) if order.len() == size => order.clone(),
            _ => shuffle::create(size, remote.current_index),
        };
        let history: VecDeque<QueueItem> = remote.history.iter().map(|s| QueueItem { key: self.new_key(), song: s.clone() }).collect();
        *self.history.borrow_mut() = history;
        if current.as_ref().map(|c| c.song.id.as_str()) != Some(target.id.as_str()) {
            self.duration_ms.set(target.duration_seconds as i64 * 1000);
            self.scrobbler.song_changed(Some(&target.id), self.duration_ms.get());
        }
        let position = remote.position_ms;
        if !keep_playing {
            let rest = position.unwrap_or_else(|| self.position_ms());
            self.unload(Some(rest));
        } else if keep {
            if let Some(position) = position {
                self.seek_target_ms.set(Some(position));
                self.ready.set(false);
                self.engine.seek_to(position);
            }
        } else {
            self.load(position.unwrap_or(0));
        }
        self.refresh_up_next();
        self.line_up_next();
        self.schedule_queue_save();
        self.publish();
        if keep_playing {
            self.top_up_if_low();
            self.continue_after_list();
        }
        true
    }

    fn follow_position(&self, position_ms: i64) {
        if self.play_when_ready.get() || self.current_index.get() < 0 {
            return;
        }
        if self.loaded.get() {
            self.unload(Some(position_ms));
        } else {
            self.resting_position_ms.set(position_ms);
        }
        self.publish();
    }

    fn pause_for_other_device(&self) {
        self.cancel_pending_play();
        if !self.play_when_ready.get() {
            return;
        }
        self.pause();
        // Following now: no audio is kept loaded (it would stream for nothing).
        self.unload(Some(self.position_ms()));
        self.publish();
        self.notices.emit("Paused: playing on another device".to_string());
    }
}

// AudioEngine's listener

impl Listener for PlaybackQueue {
    fn on_started(&self, key: i64, followed_on: bool) {
        if !followed_on {
            return;
        }
        // The song lined up after the current one has started (the last one ended, or next).
        let index = self.items.borrow().iter().position(|i| i.key == key);
        let Some(index) = index else {
            // It left the queue meanwhile: play what's current instead.
            if self.current_index.get() >= 0 {
                self.load(0);
            }
            return;
        };
        self.move_to(index as i32, true, false);
        self.loaded.set(true);
        self.ready.set(false);
        // It starts from the top: until mpv reports, the position is 0, not where the song
        // before was last paused.
        self.seek_target_ms.set(None);
        self.resting_position_ms.set(0);
        self.queue_changed();
    }

    fn on_loaded(&self, duration_ms: i64) {
        if duration_ms > 0 {
            self.duration_ms.set(duration_ms);
        }
        self.publish();
    }

    fn on_failed(&self, key: i64, reason: String) {
        if self.item_at(self.current_index.get()).map(|i| i.key) != Some(key) {
            return;
        }
        self.resting_position_ms.set(self.position_ms());
        self.loaded.set(false);
        self.ready.set(false);
        *self.error.borrow_mut() = Some((self.playback_error)(&reason));
        self.engine.stop();
        self.publish();
    }

    fn on_idle(&self) {
        // The last song ended with nothing after it (the queue always goes round, so this is rare).
        self.loaded.set(false);
        self.ready.set(false);
        self.resting_position_ms.set(0);
        if self.play_when_ready.get() {
            self.play_when_ready.set(false);
            self.play_state_changed();
        } else {
            self.publish();
        }
    }

    fn on_paused_changed(&self, _paused: bool) {
        self.publish();
    }

    fn on_buffering_changed(&self, buffering: bool) {
        self.buffering.set(buffering);
        self.publish();
    }

    fn on_position_jumped(&self) {
        self.seek_target_ms.set(None);
        self.ready.set(true);
        self.publish();
    }
}
