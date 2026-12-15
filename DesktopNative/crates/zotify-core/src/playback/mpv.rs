//! Plays audio through libmpv (the mpv player as a library): it streams, decodes and sends
//! sound to PipeWire, where it shows up as "Zotify". Holds the song playing now and the next
//! one, lined up so mpv opens it ahead of time and it follows without a gap. The queue itself
//! lives in [crate::playback::queue].
//!
//! Call everything from the main thread. Events arrive through [Listener], on the main thread
//! too. libmpv is loaded (dlopen) and started on first use, so nothing runs until something plays,
//! and let go again ([MpvEngine::rest]) while nothing needs it. Zotify's own player
//! ([crate::playback::native]) plays MP3s; mpv is there for anything it can't.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::playback::engine::Listener;
use crate::rt::{self, MainHandle};

pub const NONE: i64 = i64::MIN;

const LC_NUMERIC: c_int = libc::LC_NUMERIC;

const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;

const EVENT_SHUTDOWN: c_int = 1;
const EVENT_START_FILE: c_int = 6;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PLAYBACK_RESTART: c_int = 21;
const EVENT_PROPERTY_CHANGE: c_int = 22;

const END_REASON_EOF: c_int = 0;
const END_REASON_ERROR: c_int = 4;

const OBSERVE_PAUSE: u64 = 1;
const OBSERVE_BUFFERING: u64 = 2;
const OBSERVE_IDLE: u64 = 3;

// The parts of libmpv's C API (mpv/client.h) that Zotify uses.
type Handle = *mut c_void;
type MpvCreate = unsafe extern "C" fn() -> Handle;
type MpvInitialize = unsafe extern "C" fn(Handle) -> c_int;
type MpvSetOptionString = unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int;
type MpvCommand = unsafe extern "C" fn(Handle, *mut *const c_char) -> c_int;
type MpvSetPropertyString = unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int;
type MpvGetProperty = unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int;
type MpvObserveProperty = unsafe extern "C" fn(Handle, u64, *const c_char, c_int) -> c_int;
type MpvWaitEvent = unsafe extern "C" fn(Handle, c_double) -> *mut MpvEvent;
type MpvTerminateDestroy = unsafe extern "C" fn(Handle);
type MpvErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type MpvClientApiVersion = unsafe extern "C" fn() -> std::ffi::c_ulong;

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEventEndFile {
    reason: c_int,
    error: c_int,
    playlist_entry_id: i64,
}

/// libmpv's functions, loaded once.
struct Lib {
    _library: libloading::Library,
    create: MpvCreate,
    initialize: MpvInitialize,
    set_option_string: MpvSetOptionString,
    command: MpvCommand,
    set_property_string: MpvSetPropertyString,
    get_property: MpvGetProperty,
    observe_property: MpvObserveProperty,
    wait_event: MpvWaitEvent,
    terminate_destroy: MpvTerminateDestroy,
    error_string: MpvErrorString,
}

// SAFETY: the function pointers are plain C functions; libmpv's client API is thread-safe
// (documented in client.h), and the library stays loaded while any Arc<Lib> holds it (each
// handle's threads keep one until the handle is destroyed).
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

impl Lib {
    fn load() -> Result<Lib, String> {
        // SAFETY: loading libmpv runs its initialisers, which have no preconditions.
        let library = unsafe { libloading::Library::new("libmpv.so.2") }
            .or_else(|_| unsafe { libloading::Library::new("libmpv.so") })
            .map_err(|e| format!("libmpv not found: {e}"))?;
        // SAFETY: each symbol is looked up by its C name and given its exact C signature from
        // mpv/client.h (API 2.x).
        let version = unsafe {
            let get = library.get::<MpvClientApiVersion>(b"mpv_client_api_version\0").map_err(|e| e.to_string())?;
            get()
        };
        // Only the stable client API of libmpv 2.x is used.
        if (version >> 16) < 2 {
            return Err(format!("libmpv client API {}.{} is too old (2.0 needed)", version >> 16, version & 0xffff));
        }
        // SAFETY: as above.
        unsafe {
            Ok(Lib {
                create: *library.get::<MpvCreate>(b"mpv_create\0").map_err(|e| e.to_string())?,
                initialize: *library.get::<MpvInitialize>(b"mpv_initialize\0").map_err(|e| e.to_string())?,
                set_option_string: *library.get::<MpvSetOptionString>(b"mpv_set_option_string\0").map_err(|e| e.to_string())?,
                command: *library.get::<MpvCommand>(b"mpv_command\0").map_err(|e| e.to_string())?,
                set_property_string: *library.get::<MpvSetPropertyString>(b"mpv_set_property_string\0").map_err(|e| e.to_string())?,
                get_property: *library.get::<MpvGetProperty>(b"mpv_get_property\0").map_err(|e| e.to_string())?,
                observe_property: *library.get::<MpvObserveProperty>(b"mpv_observe_property\0").map_err(|e| e.to_string())?,
                wait_event: *library.get::<MpvWaitEvent>(b"mpv_wait_event\0").map_err(|e| e.to_string())?,
                terminate_destroy: *library.get::<MpvTerminateDestroy>(b"mpv_terminate_destroy\0").map_err(|e| e.to_string())?,
                error_string: *library.get::<MpvErrorString>(b"mpv_error_string\0").map_err(|e| e.to_string())?,
                _library: library,
            })
        }
    }

    fn error(&self, code: c_int) -> String {
        // SAFETY: mpv_error_string returns a static NUL-terminated string for any code.
        unsafe { CStr::from_ptr((self.error_string)(code)) }.to_string_lossy().into_owned()
    }
}

/// An mpv handle that can be used from any thread (libmpv's API is thread-safe).
#[derive(Clone, Copy)]
struct Ctx(Handle);
// SAFETY: see above; the handle is only destroyed after the event thread has ended.
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

impl Ctx {
    /// The raw handle (a method, so closures capture the whole Send wrapper).
    fn raw(self) -> Handle {
        self.0
    }
}

fn cstring(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn command(lib: &Lib, ctx: Ctx, args: &[&str]) {
    let owned: Vec<CString> = args.iter().map(|a| cstring(a)).collect();
    let mut pointers: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
    pointers.push(std::ptr::null());
    // SAFETY: a NULL-terminated array of valid C strings that outlive the call.
    let result = unsafe { (lib.command)(ctx.0, pointers.as_mut_ptr()) };
    if result < 0 {
        eprintln!("mpv {}: {}", args.first().copied().unwrap_or(""), lib.error(result));
    }
}

fn set_property(lib: &Lib, ctx: Ctx, name: &str, value: &str) {
    let name = cstring(name);
    let value = cstring(value);
    // SAFETY: valid C strings; mpv copies them.
    unsafe { (lib.set_property_string)(ctx.0, name.as_ptr(), value.as_ptr()) };
}

fn get_long(lib: &Lib, ctx: Ctx, name: &str) -> Option<i64> {
    let name = cstring(name);
    let mut value: i64 = 0;
    // SAFETY: FORMAT_INT64 writes one int64_t into the pointed-to value.
    let result = unsafe { (lib.get_property)(ctx.0, name.as_ptr(), FORMAT_INT64, &mut value as *mut i64 as *mut c_void) };
    (result >= 0).then_some(value)
}

fn get_double(lib: &Lib, ctx: Ctx, name: &str) -> Option<f64> {
    let name = cstring(name);
    let mut value: f64 = 0.0;
    // SAFETY: FORMAT_DOUBLE writes one double into the pointed-to value.
    let result = unsafe { (lib.get_property)(ctx.0, name.as_ptr(), FORMAT_DOUBLE, &mut value as *mut f64 as *mut c_void) };
    (result >= 0).then_some(value)
}

/// What the event thread reports to the main thread.
enum Event {
    Started(i64),
    Loaded(i64),
    Failed(i64, String),
    Idle,
    Paused(bool),
    Buffering(bool),
    Jumped,
}

thread_local! {
    /// The engine, for events posted from mpv's thread (they can't carry an Rc).
    static ENGINE: RefCell<Weak<MpvEngine>> = const { RefCell::new(Weak::new()) };
}

pub struct MpvEngine {
    /// Fixed volume (0–100) for silent testing: then [set_volume] changes nothing.
    test_volume: Option<i32>,
    /// Zotify's own volume (0–100, mpv's scale, which it hears as cubic: half way sounds about
    /// half as loud), under the system's.
    volume: Cell<f64>,
    main: MainHandle,
    listener: RefCell<Option<Weak<dyn Listener>>>,
    lib: RefCell<Option<Arc<Lib>>>,
    handle: Cell<Option<Ctx>>,
    event_thread: RefCell<Option<JoinHandle<()>>>,
    /// The thread shutting mpv down after [Self::rest], while it runs.
    rest_thread: RefCell<Option<JoinHandle<()>>>,
    /// mpv's playlist entry ids → queue keys. Written on the main thread, read on mpv's.
    keys: Arc<Mutex<HashMap<i64, i64>>>,
    /// Queue key of the song loaded now, and of the one lined up after it.
    current_key: Cell<i64>,
    next_key: Cell<i64>,
    /// mpv's playlist entry ids of those two (mpv's playlist holds nothing else that matters).
    current_entry: Cell<i64>,
    next_entry: Cell<i64>,
}

impl MpvEngine {
    pub fn new(test_volume: Option<i32>) -> Rc<Self> {
        let engine = Rc::new(MpvEngine {
            test_volume,
            volume: Cell::new(100.0),
            main: rt::main_handle(),
            listener: RefCell::new(None),
            lib: RefCell::new(None),
            handle: Cell::new(None),
            event_thread: RefCell::new(None),
            rest_thread: RefCell::new(None),
            keys: Arc::new(Mutex::new(HashMap::new())),
            current_key: Cell::new(NONE),
            next_key: Cell::new(NONE),
            current_entry: Cell::new(NONE),
            next_entry: Cell::new(NONE),
        });
        ENGINE.with(|cell| *cell.borrow_mut() = Rc::downgrade(&engine));
        engine
    }

    pub fn set_listener(&self, listener: Weak<dyn Listener>) {
        *self.listener.borrow_mut() = Some(listener);
    }

    fn listener(&self) -> Option<Rc<dyn Listener>> {
        self.listener.borrow().as_ref().and_then(Weak::upgrade)
    }

    /// Sets Zotify's own volume (0–100), at once if mpv is running, else when it starts.
    pub fn set_volume(&self, percent: f64) {
        if self.test_volume.is_some() {
            return;
        }
        let percent = percent.clamp(0.0, 100.0);
        if percent == self.volume.get() {
            return;
        }
        self.volume.set(percent);
        if let (Some(ctx), Some(lib)) = (self.handle.get(), self.lib()) {
            set_property(&lib, ctx, "volume", &format!("{percent:.2}"));
        }
    }

    pub fn current_key(&self) -> i64 {
        self.current_key.get()
    }

    pub fn next_key(&self) -> i64 {
        self.next_key.get()
    }

    fn lib(&self) -> Option<Arc<Lib>> {
        self.lib.borrow().clone()
    }

    fn insert_key(&self, entry: i64, key: i64) {
        if let Ok(mut keys) = self.keys.lock() {
            keys.insert(entry, key);
        }
    }

    /// Loads [url] as the current song (for queue item [key]) from [start_ms]. Plays it if
    /// [play]. False if mpv couldn't be started at all.
    pub fn load(&self, key: i64, url: &str, start_ms: i64, play: bool) -> bool {
        let ctx = match self.start() {
            Ok(ctx) => ctx,
            Err(e) => {
                eprintln!("Couldn't start libmpv: {e}");
                return false;
            }
        };
        let Some(lib) = self.lib() else { return false };
        set_property(&lib, ctx, "pause", if play { "no" } else { "yes" });
        let start = format!("start={:.3}", start_ms.max(0) as f64 / 1000.0);
        command(&lib, ctx, &["loadfile", url, "replace", "-1", &start]);
        self.current_key.set(key);
        self.next_key.set(NONE);
        self.next_entry.set(NONE);
        self.current_entry.set(entry_id(&lib, ctx, 0).unwrap_or(NONE));
        if self.current_entry.get() != NONE {
            self.insert_key(self.current_entry.get(), key);
        }
        true
    }

    /// Lines up [url] (queue item [key]) to follow the current song. Replaces anything lined up.
    pub fn line_up(&self, key: i64, url: &str) {
        let (Some(ctx), Some(lib)) = (self.handle.get(), self.lib()) else {
            return;
        };
        if self.current_key.get() == NONE || key == self.next_key.get() {
            return;
        }
        // mpv has just moved on to the song lined up before: its start (coming as an event)
        // lines up the next one.
        if self.moved_on(&lib, ctx) {
            return;
        }
        self.trim_to_current(&lib, ctx);
        command(&lib, ctx, &["loadfile", url, "append"]);
        self.next_key.set(key);
        let Some(count) = get_long(&lib, ctx, "playlist-count") else {
            return;
        };
        self.next_entry.set(entry_id(&lib, ctx, (count - 1) as i32).unwrap_or(NONE));
        if self.next_entry.get() != NONE {
            self.insert_key(self.next_entry.get(), key);
        }
    }

    /// Nothing follows the current song.
    pub fn clear_line_up(&self) {
        let (Some(ctx), Some(lib)) = (self.handle.get(), self.lib()) else {
            return;
        };
        if self.next_key.get() == NONE || self.moved_on(&lib, ctx) {
            return;
        }
        self.trim_to_current(&lib, ctx);
        self.next_key.set(NONE);
        self.next_entry.set(NONE);
    }

    /// Moves on to the lined-up song now (its start arrives as [Listener::on_started]).
    pub fn play_lined_up(&self) -> bool {
        let (Some(ctx), Some(lib)) = (self.handle.get(), self.lib()) else {
            return false;
        };
        if self.next_key.get() == NONE {
            return false;
        }
        command(&lib, ctx, &["playlist-next", "force"]);
        true
    }

    pub fn set_paused(&self, paused: bool) {
        let (Some(ctx), Some(lib)) = (self.handle.get(), self.lib()) else {
            return;
        };
        set_property(&lib, ctx, "pause", if paused { "yes" } else { "no" });
    }

    pub fn seek_to(&self, position_ms: i64) {
        let (Some(ctx), Some(lib)) = (self.handle.get(), self.lib()) else {
            return;
        };
        let at = format!("{:.3}", position_ms.max(0) as f64 / 1000.0);
        command(&lib, ctx, &["seek", &at, "absolute+exact"]);
    }

    /// Where the current song is, in ms (None if nothing is loaded).
    pub fn position_ms(&self) -> Option<i64> {
        let (ctx, lib) = (self.handle.get()?, self.lib()?);
        get_double(&lib, ctx, "time-pos").map(|s| (s * 1000.0) as i64)
    }

    /// Stops and unloads everything (mpv itself keeps running, idle).
    pub fn stop(&self) {
        let (Some(ctx), Some(lib)) = (self.handle.get(), self.lib()) else {
            return;
        };
        command(&lib, ctx, &["stop"]);
        self.current_key.set(NONE);
        self.next_key.set(NONE);
        self.current_entry.set(NONE);
        self.next_entry.set(NONE);
        if let Ok(mut keys) = self.keys.lock() {
            keys.clear();
        }
    }

    /// Shuts mpv down and lets libmpv go while nothing needs it (paused a while): its threads,
    /// buffers and the libraries it brought in leave memory. The next [Self::load] starts it
    /// again (a fraction of a second). Shutting down happens on a thread of its own, so this
    /// returns at once; the volume is kept for next time.
    pub fn rest(&self) {
        if self.handle.get().is_none() {
            // Loaded but never started (or already resting): just let the library go.
            self.lib.borrow_mut().take();
            return;
        }
        self.stop();
        let ctx = self.handle.take();
        let lib = self.lib.borrow_mut().take();
        let thread = self.event_thread.borrow_mut().take();
        let (Some(ctx), Some(lib)) = (ctx, lib) else {
            return;
        };
        // mpv stops, its event thread sees that and ends; only then is the handle destroyed
        // (destroying it while that thread still waits on it would hang).
        command(&lib, ctx, &["quit"]);
        let spawned = std::thread::Builder::new().name("mpv-rest".into()).stack_size(256 * 1024).spawn(move || {
            if let Some(thread) = thread {
                let _ = thread.join();
            }
            // SAFETY: the event thread has ended, so nothing else uses the handle; it's
            // destroyed exactly once.
            unsafe { (lib.terminate_destroy)(ctx.raw()) };
            // The last reference: libmpv is unloaded, and with it the libraries only it needed.
            drop(lib);
            // What mpv used goes back to the system, not just to the allocator.
            // SAFETY: malloc_trim only walks glibc's own heap.
            unsafe { libc::malloc_trim(0) };
        });
        match spawned {
            Ok(thread) => *self.rest_thread.borrow_mut() = Some(thread),
            Err(e) => eprintln!("Couldn't shut libmpv down: {e}"),
        }
    }

    /// Nothing is being shut down or unloaded right now (after [Self::rest]).
    pub fn settled(&self) -> bool {
        let done = self.rest_thread.borrow().as_ref().is_none_or(|t| t.is_finished());
        if done && let Some(thread) = self.rest_thread.borrow_mut().take() {
            let _ = thread.join();
        }
        done
    }

    /// Whether libmpv is running now (tests, measuring).
    pub fn is_running(&self) -> bool {
        self.handle.get().is_some()
    }

    /// Shuts mpv down (Zotify is quitting). Waits at most a couple of seconds.
    pub fn release(&self) {
        let Some(ctx) = self.handle.take() else {
            return;
        };
        let Some(lib) = self.lib() else { return };
        // mpv stops, its event thread sees that and ends; only then is the handle destroyed
        // (destroying it while that thread still waits on it would hang).
        command(&lib, ctx, &["quit"]);
        let thread = self.event_thread.borrow_mut().take();
        if let Some(thread) = thread {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !thread.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if !thread.is_finished() {
                return;
            }
            let _ = thread.join();
        }
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let destroy_lib = lib.clone();
        let _ = std::thread::Builder::new().name("mpv-destroy".into()).spawn(move || {
            // SAFETY: the event thread has ended, so nothing else uses the handle; it's
            // destroyed exactly once.
            unsafe { (destroy_lib.terminate_destroy)(ctx.raw()) };
            let _ = done_tx.send(());
        });
        let _ = done_rx.recv_timeout(Duration::from_secs(2));
    }

    fn start(&self) -> Result<Ctx, String> {
        if let Some(ctx) = self.handle.get() {
            return Ok(ctx);
        }
        let lib = match self.lib() {
            Some(lib) => lib,
            None => {
                let lib = Arc::new(Lib::load()?);
                *self.lib.borrow_mut() = Some(lib.clone());
                lib
            }
        };
        // libmpv only works with C number formatting (a decimal point, whatever your language).
        // SAFETY: setlocale with a valid category and a static C string.
        unsafe { libc::setlocale(LC_NUMERIC, c"C".as_ptr()) };
        // SAFETY: mpv_create has no preconditions; a null return means failure.
        let handle = unsafe { (lib.create)() };
        if handle.is_null() {
            return Err("libmpv couldn't start".into());
        }
        let ctx = Ctx(handle);
        // The song's data goes into a file (deleted as soon as it's made) instead of memory:
        // the whole song is still kept (seeking back never fetches it again), but it sits in
        // the system's file cache, which it can reclaim, not in Zotify (~15 MB less playing).
        let cache_dir = crate::dirs::cache().join("audio");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache_dir = cache_dir.to_string_lossy().into_owned();
        let volume = match self.test_volume {
            Some(fixed) => fixed.to_string(),
            None => format!("{:.2}", self.volume.get()),
        };
        let options: &[(&str, &str)] = &[
            // Ignore your own mpv settings and scripts: Zotify only plays audio, its own way.
            ("config", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            // None of mpv's built-in scripts either (each is a Lua interpreter on a thread of
            // its own: on-screen controls, stats, console, menus, auto profiles).
            ("osc", "no"),
            ("load-stats-overlay", "no"),
            ("load-console", "no"),
            ("load-auto-profiles", "no"),
            ("load-select", "no"),
            ("load-commands", "no"),
            ("load-positioning", "no"),
            ("load-context-menu", "no"),
            ("terminal", "no"),
            ("input-default-bindings", "no"),
            ("vid", "no"),
            ("audio-display", "no"),
            ("cover-art-auto", "no"),
            ("sub-auto", "no"),
            ("idle", "yes"),
            ("audio-client-name", "Zotify"),
            // The server's drive may need several seconds to wake up.
            ("network-timeout", "45"),
            // Open the next song before this one ends, and join them without a gap.
            ("prefetch-playlist", "yes"),
            ("gapless-audio", "weak"),
            // Keep the whole song once loaded, so seeking back never fetches it again.
            ("cache", "yes"),
            ("cache-on-disk", "yes"),
            ("demuxer-cache-dir", &cache_dir),
            ("demuxer-max-bytes", "40MiB"),
            ("demuxer-max-back-bytes", "40MiB"),
            ("hr-seek", "yes"),
            ("volume", &volume),
            ("volume-max", "100"),
        ];
        for &(name, value) in options {
            let name = cstring(name);
            let value = cstring(value);
            // SAFETY: valid handle and C strings.
            unsafe { (lib.set_option_string)(ctx.0, name.as_ptr(), value.as_ptr()) };
        }
        // SAFETY: valid, not yet initialised handle.
        if unsafe { (lib.initialize)(ctx.0) } < 0 {
            // SAFETY: the handle failed to initialise; destroying it is the documented cleanup.
            unsafe { (lib.terminate_destroy)(ctx.0) };
            return Err("libmpv couldn't start".into());
        }
        for (id, name) in [(OBSERVE_PAUSE, "pause"), (OBSERVE_BUFFERING, "paused-for-cache"), (OBSERVE_IDLE, "idle-active")] {
            let name = cstring(name);
            // SAFETY: valid handle and property name.
            unsafe { (lib.observe_property)(ctx.0, id, name.as_ptr(), FORMAT_FLAG) };
        }
        self.handle.set(Some(ctx));
        let keys = self.keys.clone();
        let main = self.main.clone();
        let thread_lib = lib.clone();
        let thread = std::thread::Builder::new()
            .name("mpv-events".into())
            .stack_size(256 * 1024)
            .spawn(move || read_events(thread_lib, ctx, keys, main))
            .map_err(|e| e.to_string())?;
        *self.event_thread.borrow_mut() = Some(thread);
        Ok(ctx)
    }

    fn handle_event(&self, event: Event) {
        match event {
            Event::Started(key) => self.on_started(key),
            Event::Loaded(duration) => {
                if let Some(listener) = self.listener() {
                    listener.on_loaded(duration);
                }
            }
            Event::Failed(key, reason) => {
                if let Some(listener) = self.listener() {
                    listener.on_failed(key, reason);
                }
            }
            Event::Idle => self.on_idle(),
            Event::Paused(on) => {
                if let Some(listener) = self.listener() {
                    listener.on_paused_changed(on);
                }
            }
            Event::Buffering(on) => {
                if let Some(listener) = self.listener() {
                    listener.on_buffering_changed(on);
                }
            }
            Event::Jumped => {
                if let Some(listener) = self.listener() {
                    listener.on_position_jumped();
                }
            }
        }
    }

    fn on_started(&self, key: i64) {
        let followed_on = key == self.next_key.get();
        if followed_on {
            self.current_key.set(key);
            self.current_entry.set(self.next_entry.get());
            self.next_key.set(NONE);
            self.next_entry.set(NONE);
        }
        if let Some(listener) = self.listener() {
            listener.on_started(key, followed_on);
        }
    }

    fn on_idle(&self) {
        if self.current_key.get() == NONE {
            return;
        }
        self.current_key.set(NONE);
        self.next_key.set(NONE);
        self.current_entry.set(NONE);
        self.next_entry.set(NONE);
        if let Some(listener) = self.listener() {
            listener.on_idle();
        }
    }

    /// Removes every playlist entry but the current song's (songs already played, a song
    /// lined up before). Goes by entry id: right after loading, mpv may not count the new song
    /// as playing yet.
    fn trim_to_current(&self, lib: &Lib, ctx: Ctx) {
        let Some(count) = get_long(lib, ctx, "playlist-count") else {
            return;
        };
        let playing = playing_entry(lib, ctx);
        for index in (0..count as i32).rev() {
            let Some(id) = entry_id(lib, ctx, index) else {
                continue;
            };
            if id != self.current_entry.get() && Some(id) != playing {
                command(lib, ctx, &["playlist-remove", &index.to_string()]);
                if let Ok(mut keys) = self.keys.lock() {
                    keys.remove(&id);
                }
            }
        }
    }

    /// mpv already plays the lined-up song, and its start hasn't reached the main thread yet.
    fn moved_on(&self, lib: &Lib, ctx: Ctx) -> bool {
        self.next_entry.get() != NONE && playing_entry(lib, ctx) == Some(self.next_entry.get())
    }
}

fn entry_id(lib: &Lib, ctx: Ctx, index: i32) -> Option<i64> {
    get_long(lib, ctx, &format!("playlist/{index}/id"))
}

/// The entry mpv is playing (or opening) right now, if any.
fn playing_entry(lib: &Lib, ctx: Ctx) -> Option<i64> {
    get_long(lib, ctx, "playlist-playing-pos").filter(|p| *p >= 0).and_then(|p| entry_id(lib, ctx, p as i32))
}

fn post(main: &MainHandle, event: Event) {
    main.post(move || {
        let engine = ENGINE.with(|cell| cell.borrow().upgrade());
        if let Some(engine) = engine {
            engine.handle_event(event);
        }
    });
}

/// mpv's events, read on their own thread (it sleeps in mpv until something happens).
fn read_events(lib: Arc<Lib>, ctx: Ctx, keys: Arc<Mutex<HashMap<i64, i64>>>, main: MainHandle) {
    // mpv reports "idle" once at the start too, and after every stop (Zotify stopping it to
    // load another song: by the time that idle reaches the main thread, the new song may
    // already be loading). Only idle after a song played to its end means the music ran out.
    let mut file_started = false;
    let mut ended_naturally = false;
    let key_of = |entry: i64| keys.lock().ok().and_then(|k| k.get(&entry).copied());
    loop {
        // SAFETY: the handle stays valid until this thread has seen EVENT_SHUTDOWN and ended.
        let event = unsafe { &*(lib.wait_event)(ctx.0, -1.0) };
        match event.event_id {
            EVENT_SHUTDOWN => return,
            EVENT_START_FILE => {
                file_started = true;
                // SAFETY: START_FILE's data is an mpv_event_start_file (one int64 entry id).
                let entry = unsafe { *(event.data as *const i64) };
                if let Some(key) = key_of(entry) {
                    post(&main, Event::Started(key));
                }
            }
            EVENT_FILE_LOADED => {
                let duration = get_double(&lib, ctx, "duration").map(|s| (s * 1000.0) as i64).unwrap_or(0);
                post(&main, Event::Loaded(duration));
            }
            EVENT_END_FILE => {
                // SAFETY: END_FILE's data is an mpv_event_end_file.
                let end = unsafe { &*(event.data as *const MpvEventEndFile) };
                ended_naturally = end.reason == END_REASON_EOF;
                if end.reason == END_REASON_ERROR {
                    let error = lib.error(end.error);
                    if let Some(key) = key_of(end.playlist_entry_id) {
                        post(&main, Event::Failed(key, error));
                    }
                }
            }
            EVENT_PLAYBACK_RESTART => post(&main, Event::Jumped),
            EVENT_PROPERTY_CHANGE => {
                // SAFETY: PROPERTY_CHANGE's data is an mpv_event_property.
                let property = unsafe { &*(event.data as *const MpvEventProperty) };
                if property.format != FORMAT_FLAG || property.data.is_null() {
                    continue;
                }
                // SAFETY: FORMAT_FLAG data points at an int.
                let on = unsafe { *(property.data as *const c_int) } != 0;
                match event.reply_userdata {
                    OBSERVE_PAUSE => post(&main, Event::Paused(on)),
                    OBSERVE_BUFFERING => post(&main, Event::Buffering(on)),
                    OBSERVE_IDLE if on && file_started => {
                        file_started = false;
                        if ended_naturally {
                            post(&main, Event::Idle);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
