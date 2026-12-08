//! A small single-threaded executor for the main thread.
//!
//! The Kotlin app runs its queue, shared playback and screens as coroutines on the main
//! thread (`Dispatchers.Main.immediate`). Here they are Rust futures polled on the main
//! thread, so the code keeps the Kotlin shape: `scope.launch { … }` is [`spawn`] (it runs at
//! once, up to its first `.await`, like the immediate dispatcher), `launch(Dispatchers.Main)`
//! is [`spawn_later`] (next turn of the loop), `delay` is [`sleep`], `withTimeoutOrNull` is
//! [`with_timeout`], `Job.cancel()` is [`Job::cancel`] (the future is dropped, so it stops at
//! its next suspension point), and blocking I/O goes to worker threads through [`blocking`].
//!
//! The loop that drives it (winit's event loop in the app, a parking loop in tests) calls
//! [`run_ready`], sleeps until [`next_deadline`], and is woken by the `notify` callback given
//! to [`init`] when another thread has work for it.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

type BoxFuture = Pin<Box<dyn Future<Output = ()>>>;
type Posted = Box<dyn FnOnce() + Send>;

/// What other threads hand to the main thread: tasks to wake and closures to run.
struct Shared {
    woken: Mutex<Vec<(usize, u64)>>,
    posted: Mutex<Vec<Posted>>,
    /// Set once the loop has been told; cleared when it looks. Saves repeated wake-ups.
    notified: AtomicBool,
    notify: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn poke(&self) {
        if !self.notified.swap(true, Ordering::AcqRel) {
            (self.notify)();
        }
    }
}

struct TaskWaker {
    id: usize,
    generation: u64,
    shared: Arc<Shared>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if let Ok(mut woken) = self.shared.woken.lock() {
            woken.push((self.id, self.generation));
        }
        self.shared.poke();
    }
}

struct JobState {
    id: usize,
    generation: u64,
    active: Cell<bool>,
    finished: Cell<bool>,
    joiners: RefCell<Vec<Waker>>,
}

impl JobState {
    fn finish(&self) {
        self.active.set(false);
        self.finished.set(true);
        for waker in self.joiners.borrow_mut().drain(..) {
            waker.wake();
        }
    }
}

struct Slot {
    generation: u64,
    /// None while the task is being polled (it's taken out for that).
    future: Option<BoxFuture>,
    job: Rc<JobState>,
}

struct Runtime {
    shared: Arc<Shared>,
    tasks: RefCell<Vec<Option<Slot>>>,
    free: RefCell<Vec<usize>>,
    next_generation: Cell<u64>,
    ready: RefCell<VecDeque<(usize, u64)>>,
    deferred: RefCell<VecDeque<Box<dyn FnOnce()>>>,
    timers: RefCell<BTreeMap<(Instant, u64), Waker>>,
    next_timer: Cell<u64>,
}

thread_local! {
    static RT: RefCell<Option<Rc<Runtime>>> = const { RefCell::new(None) };
    static REDRAW: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

fn rt() -> Rc<Runtime> {
    RT.with(|cell| cell.borrow().clone().expect("rt::init must run on this thread first"))
}

/// Sets up the executor on this thread. [notify] wakes the thread's loop (from any thread).
pub fn init(notify: impl Fn() + Send + Sync + 'static) {
    let shared = Arc::new(Shared { woken: Mutex::new(Vec::new()), posted: Mutex::new(Vec::new()), notified: AtomicBool::new(false), notify: Box::new(notify) });
    let runtime = Rc::new(Runtime {
        shared,
        tasks: RefCell::new(Vec::new()),
        free: RefCell::new(Vec::new()),
        next_generation: Cell::new(1),
        ready: RefCell::new(VecDeque::new()),
        deferred: RefCell::new(VecDeque::new()),
        timers: RefCell::new(BTreeMap::new()),
        next_timer: Cell::new(0),
    });
    RT.with(|cell| *cell.borrow_mut() = Some(runtime));
}

/// Whether [init] ran on this thread.
pub fn is_initialized() -> bool {
    RT.with(|cell| cell.borrow().is_some())
}

/// A handle that lets other threads run closures on the main thread.
#[derive(Clone)]
pub struct MainHandle {
    shared: Arc<Shared>,
}

impl MainHandle {
    /// Runs [f] on the main thread, on its next turn.
    pub fn post(&self, f: impl FnOnce() + Send + 'static) {
        if let Ok(mut posted) = self.shared.posted.lock() {
            posted.push(Box::new(f));
        }
        self.shared.poke();
    }
}

/// The handle for posting work to this thread's executor.
pub fn main_handle() -> MainHandle {
    MainHandle { shared: rt().shared.clone() }
}

/// What the UI uses to hear that something it shows may have changed.
pub fn set_redraw_hook(hook: impl Fn() + 'static) {
    REDRAW.with(|cell| *cell.borrow_mut() = Some(Rc::new(hook)));
}

/// Something on screen may have changed (state flows call this).
pub fn request_redraw() {
    let hook = REDRAW.with(|cell| cell.borrow().clone());
    if let Some(hook) = hook {
        hook();
    }
}

/// A launched coroutine. Dropping the handle doesn't cancel it (as in Kotlin).
#[derive(Clone)]
pub struct Job {
    state: Rc<JobState>,
}

impl Job {
    /// Whether it's still running (false once finished or cancelled).
    pub fn is_active(&self) -> bool {
        self.state.active.get()
    }

    /// Stops it at its current suspension point (its future is dropped).
    pub fn cancel(&self) {
        if !self.state.active.get() {
            return;
        }
        self.state.active.set(false);
        let runtime = rt();
        let taken = {
            let mut tasks = runtime.tasks.borrow_mut();
            match tasks.get_mut(self.state.id) {
                Some(Some(slot)) if slot.generation == self.state.generation => {
                    match slot.future.take() {
                        // Not running right now: it goes at once.
                        Some(future) => {
                            tasks[self.state.id] = None;
                            Some(future)
                        }
                        // It's being polled (it cancelled itself, or something it called did):
                        // dropped when that poll returns.
                        None => None,
                    }
                }
                _ => None,
            }
        };
        if let Some(future) = taken {
            runtime.free.borrow_mut().push(self.state.id);
            drop(future);
            self.state.finish();
        }
    }

    /// Waits until it has finished (or was cancelled).
    pub fn join(&self) -> JoinFuture {
        JoinFuture { state: self.state.clone() }
    }
}

/// Optional job helpers, like Kotlin's `job?.cancel()` and `job?.isActive == true`.
pub trait JobExt {
    fn cancel(&self);
    fn is_active(&self) -> bool;
}

impl JobExt for Option<Job> {
    fn cancel(&self) {
        if let Some(job) = self {
            job.cancel();
        }
    }

    fn is_active(&self) -> bool {
        self.as_ref().is_some_and(Job::is_active)
    }
}

impl JobExt for RefCell<Option<Job>> {
    fn cancel(&self) {
        let job = self.borrow().clone();
        if let Some(job) = job {
            job.cancel();
        }
    }

    fn is_active(&self) -> bool {
        self.borrow().as_ref().is_some_and(Job::is_active)
    }
}

pub struct JoinFuture {
    state: Rc<JobState>,
}

impl Future for JoinFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.state.finished.get() {
            Poll::Ready(())
        } else {
            self.state.joiners.borrow_mut().push(cx.waker().clone());
            Poll::Pending
        }
    }
}

fn insert(future: BoxFuture) -> Job {
    let runtime = rt();
    let generation = runtime.next_generation.get();
    runtime.next_generation.set(generation + 1);
    let id = runtime.free.borrow_mut().pop().unwrap_or_else(|| {
        let mut tasks = runtime.tasks.borrow_mut();
        tasks.push(None);
        tasks.len() - 1
    });
    let state = Rc::new(JobState { id, generation, active: Cell::new(true), finished: Cell::new(false), joiners: RefCell::new(Vec::new()) });
    runtime.tasks.borrow_mut()[id] = Some(Slot { generation, future: Some(future), job: state.clone() });
    Job { state }
}

/// `scope.launch { … }` on the immediate main dispatcher: runs now, up to its first suspension.
pub fn spawn(future: impl Future<Output = ()> + 'static) -> Job {
    let job = insert(Box::pin(future));
    poll_task(job.state.id, job.state.generation);
    job
}

/// `scope.launch(Dispatchers.Main) { … }`: starts on the next turn of the loop.
pub fn spawn_later(future: impl Future<Output = ()> + 'static) -> Job {
    let job = insert(Box::pin(future));
    let runtime = rt();
    runtime.ready.borrow_mut().push_back((job.state.id, job.state.generation));
    runtime.shared.poke();
    job
}

/// Runs [f] on the next turn of the loop (after what's running now).
pub fn defer(f: impl FnOnce() + 'static) {
    let runtime = rt();
    runtime.deferred.borrow_mut().push_back(Box::new(f));
    runtime.shared.poke();
}

fn poll_task(id: usize, generation: u64) {
    let runtime = rt();
    let (mut future, job) = {
        let mut tasks = runtime.tasks.borrow_mut();
        match tasks.get_mut(id) {
            Some(Some(slot)) if slot.generation == generation => match slot.future.take() {
                Some(future) => (future, slot.job.clone()),
                None => return, // Already being polled (a wake from inside its own poll).
            },
            _ => return,
        }
    };
    let waker = Waker::from(Arc::new(TaskWaker { id, generation, shared: runtime.shared.clone() }));
    let mut cx = Context::from_waker(&waker);
    let result = catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(&mut cx)));
    let done = match result {
        Ok(Poll::Ready(())) => true,
        Ok(Poll::Pending) => !job.active.get(),
        Err(panic) => {
            log_panic("a task", &panic);
            true
        }
    };
    if done {
        {
            let mut tasks = runtime.tasks.borrow_mut();
            if let Some(slot) = tasks.get_mut(id)
                && slot.as_ref().is_some_and(|s| s.generation == generation)
            {
                *slot = None;
            }
        }
        runtime.free.borrow_mut().push(id);
        drop(future);
        job.finish();
    } else {
        let mut tasks = runtime.tasks.borrow_mut();
        if let Some(Some(slot)) = tasks.get_mut(id)
            && slot.generation == generation
        {
            slot.future = Some(future);
        }
    }
}

/// Writes a caught panic to stderr; the app carries on.
pub fn log_panic(what: &str, panic: &Box<dyn std::any::Any + Send>) {
    let message =
        panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown panic".to_string());
    eprintln!("Zotify: {what} failed: {message}");
}

/// Runs everything that's ready: woken tasks, posted closures, deferred work. Returns once
/// nothing is left to do right now.
pub fn run_ready() {
    let runtime = rt();
    loop {
        runtime.shared.notified.store(false, Ordering::Release);
        let posted: Vec<Posted> = runtime.shared.posted.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        let woken: Vec<(usize, u64)> = runtime.shared.woken.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default();
        runtime.ready.borrow_mut().extend(woken);
        let mut did_something = false;
        for f in posted {
            did_something = true;
            if let Err(panic) = catch_unwind(AssertUnwindSafe(f)) {
                log_panic("a posted call", &panic);
            }
        }
        loop {
            let next = runtime.ready.borrow_mut().pop_front();
            let Some((id, generation)) = next else { break };
            did_something = true;
            poll_task(id, generation);
        }
        loop {
            let next = runtime.deferred.borrow_mut().pop_front();
            let Some(f) = next else { break };
            did_something = true;
            if let Err(panic) = catch_unwind(AssertUnwindSafe(f)) {
                log_panic("a deferred call", &panic);
            }
        }
        fire_timers();
        if !did_something
            && runtime.ready.borrow().is_empty()
            && runtime.deferred.borrow().is_empty()
            && runtime.shared.woken.lock().map(|w| w.is_empty()).unwrap_or(true)
            && runtime.shared.posted.lock().map(|p| p.is_empty()).unwrap_or(true)
        {
            break;
        }
    }
}

/// Wakes every timer that is due. Returns whether any was.
pub fn fire_timers() -> bool {
    let runtime = rt();
    let now = Instant::now();
    let mut due = Vec::new();
    {
        let mut timers = runtime.timers.borrow_mut();
        while let Some(entry) = timers.first_entry() {
            if entry.key().0 > now {
                break;
            }
            due.push(entry.remove());
        }
    }
    let any = !due.is_empty();
    for waker in due {
        waker.wake();
    }
    any
}

/// When the next timer is due, if any.
pub fn next_deadline() -> Option<Instant> {
    rt().timers.borrow().first_key_value().map(|(key, _)| key.0)
}

/// Whether anything is waiting to run right now.
pub fn has_ready() -> bool {
    let runtime = rt();
    !runtime.ready.borrow().is_empty()
        || !runtime.deferred.borrow().is_empty()
        || runtime.shared.woken.lock().map(|w| !w.is_empty()).unwrap_or(false)
        || runtime.shared.posted.lock().map(|p| !p.is_empty()).unwrap_or(false)
}

// Time

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Monotonic milliseconds (like `System.nanoTime() / 1_000_000`). Starts well above 0.
pub fn elapsed_ms() -> i64 {
    epoch().elapsed().as_millis() as i64 + 1_000_000
}

/// Wall-clock milliseconds since 1970 (like `System.currentTimeMillis()`).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// `delay(ms)`.
pub fn sleep(duration: Duration) -> Sleep {
    Sleep { deadline: Instant::now() + duration, timer: None }
}

pub fn sleep_ms(ms: i64) -> Sleep {
    sleep(Duration::from_millis(ms.max(0) as u64))
}

pub struct Sleep {
    deadline: Instant,
    timer: Option<(Instant, u64)>,
}

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let runtime = rt();
        if Instant::now() >= self.deadline {
            if let Some(key) = self.timer.take() {
                runtime.timers.borrow_mut().remove(&key);
            }
            return Poll::Ready(());
        }
        let key = match self.timer {
            Some(key) => key,
            None => {
                let seq = runtime.next_timer.get();
                runtime.next_timer.set(seq + 1);
                let key = (self.deadline, seq);
                self.timer = Some(key);
                key
            }
        };
        runtime.timers.borrow_mut().insert(key, cx.waker().clone());
        Poll::Pending
    }
}

impl Drop for Sleep {
    fn drop(&mut self) {
        if let Some(key) = self.timer.take() {
            RT.with(|cell| {
                if let Some(runtime) = cell.borrow().as_ref() {
                    runtime.timers.borrow_mut().remove(&key);
                }
            });
        }
    }
}

/// `withTimeoutOrNull(ms) { … }`.
pub async fn with_timeout<T>(duration: Duration, future: impl Future<Output = T>) -> Option<T> {
    let mut future = std::pin::pin!(future);
    let mut timer = std::pin::pin!(sleep(duration));
    std::future::poll_fn(move |cx| {
        if let Poll::Ready(value) = future.as_mut().poll(cx) {
            return Poll::Ready(Some(value));
        }
        if timer.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

pub async fn with_timeout_ms<T>(ms: i64, future: impl Future<Output = T>) -> Option<T> {
    with_timeout(Duration::from_millis(ms.max(0) as u64), future).await
}

/// Runs the first of two futures to finish; the other is dropped.
pub async fn select<A, B>(a: impl Future<Output = A>, b: impl Future<Output = B>) -> Either<A, B> {
    let mut a = std::pin::pin!(a);
    let mut b = std::pin::pin!(b);
    std::future::poll_fn(move |cx| {
        if let Poll::Ready(value) = a.as_mut().poll(cx) {
            return Poll::Ready(Either::Left(value));
        }
        if let Poll::Ready(value) = b.as_mut().poll(cx) {
            return Poll::Ready(Either::Right(value));
        }
        Poll::Pending
    })
    .await
}

pub enum Either<A, B> {
    Left(A),
    Right(B),
}

/// Lets other ready work run first (like `yield()`).
pub async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(move |cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await
}

// Blocking work on worker threads

/// How soon a piece of blocking work should run.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Priority {
    /// Something you're waiting to see.
    Visible = 0,
    /// Pictures on screen (from the disk: a few ms each).
    Covers = 1,
    /// Everything else (sharing, saving).
    Background = 2,
    /// Pictures just past what's on screen, read ahead of scrolling.
    CoversAhead = 3,
    /// Pictures the server must send (on screen, then read ahead).
    Downloads = 4,
    DownloadsAhead = 5,
}

type PoolJob = Box<dyn FnOnce() + Send>;

/// Worker threads taking jobs from their queues, the first non-empty queue first.
struct Pool {
    queues: Mutex<[VecDeque<PoolJob>; 2]>,
    available: Condvar,
}

/// Network and disk work (requests wait on a slow server for a while).
const IO_THREADS: usize = 4;
/// Pictures have their own threads, so a slow request never keeps a cover waiting; and
/// pictures the server must send have theirs, so they never keep one on the disk waiting.
const COVER_THREADS: usize = 3;
const DOWNLOAD_THREADS: usize = 4;

fn start_pool(name: &str, threads: usize) -> Arc<Pool> {
    let pool = Arc::new(Pool { queues: Mutex::new([VecDeque::new(), VecDeque::new()]), available: Condvar::new() });
    for n in 0..threads {
        let pool = pool.clone();
        let _ = std::thread::Builder::new().name(format!("{name}-{n}")).stack_size(256 * 1024).spawn(move || worker(pool));
    }
    pool
}

/// The pool and queue for [priority].
fn pool_for(priority: Priority) -> (&'static Arc<Pool>, usize) {
    static IO: OnceLock<Arc<Pool>> = OnceLock::new();
    static COVERS: OnceLock<Arc<Pool>> = OnceLock::new();
    static DOWNLOADS: OnceLock<Arc<Pool>> = OnceLock::new();
    match priority {
        Priority::Visible => (IO.get_or_init(|| start_pool("zotify-io", IO_THREADS)), 0),
        Priority::Background => (IO.get_or_init(|| start_pool("zotify-io", IO_THREADS)), 1),
        Priority::Covers => (COVERS.get_or_init(|| start_pool("zotify-covers", COVER_THREADS)), 0),
        Priority::CoversAhead => (COVERS.get_or_init(|| start_pool("zotify-covers", COVER_THREADS)), 1),
        Priority::Downloads => (DOWNLOADS.get_or_init(|| start_pool("zotify-fetch", DOWNLOAD_THREADS)), 0),
        Priority::DownloadsAhead => (DOWNLOADS.get_or_init(|| start_pool("zotify-fetch", DOWNLOAD_THREADS)), 1),
    }
}

fn worker(pool: Arc<Pool>) {
    loop {
        let job = {
            let Ok(mut queues) = pool.queues.lock() else {
                return;
            };
            loop {
                if let Some(job) = queues.iter_mut().find_map(|q| q.pop_front()) {
                    break job;
                }
                queues = match pool.available.wait(queues) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
        };
        if let Err(panic) = catch_unwind(AssertUnwindSafe(job)) {
            log_panic("background work", &panic);
        }
    }
}

/// Runs [work] on a worker thread (any thread may call this).
pub fn run_in_background(priority: Priority, work: impl FnOnce() + Send + 'static) {
    let (pool, queue) = pool_for(priority);
    if let Ok(mut queues) = pool.queues.lock() {
        queues[queue].push_back(Box::new(work));
    }
    pool.available.notify_one();
}

struct Oneshot<T> {
    value: Option<T>,
    waker: Option<Waker>,
    /// The awaiting future was dropped: no need to start the work.
    abandoned: bool,
}

/// Runs [work] on a worker thread and waits for its result (like `withContext(Dispatchers.IO)`).
/// Dropping the future abandons the result (work already running finishes on its own).
pub fn blocking<T: Send + 'static>(priority: Priority, work: impl FnOnce() -> T + Send + 'static) -> BlockingFuture<T> {
    let slot = Arc::new(Mutex::new(Oneshot { value: None, waker: None, abandoned: false }));
    let theirs = slot.clone();
    run_in_background(priority, move || {
        if theirs.lock().map(|s| s.abandoned).unwrap_or(true) {
            return;
        }
        let value = work();
        let waker = match theirs.lock() {
            Ok(mut s) => {
                s.value = Some(value);
                s.waker.take()
            }
            Err(_) => None,
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    });
    BlockingFuture { slot }
}

pub struct BlockingFuture<T> {
    slot: Arc<Mutex<Oneshot<T>>>,
}

impl<T> Future for BlockingFuture<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let Ok(mut slot) = self.slot.lock() else {
            return Poll::Pending;
        };
        match slot.value.take() {
            Some(value) => Poll::Ready(value),
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl<T> Drop for BlockingFuture<T> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            slot.abandoned = true;
            slot.waker = None;
        }
    }
}

// Synchronisation between coroutines (all on the main thread)

/// `kotlinx.coroutines.sync.Mutex`: one holder at a time, first come first served.
#[derive(Default)]
pub struct AsyncMutex {
    locked: Cell<bool>,
    next_ticket: Cell<u64>,
    queue: RefCell<VecDeque<(u64, Option<Waker>)>>,
}

impl AsyncMutex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_locked(&self) -> bool {
        self.locked.get()
    }

    pub async fn lock(&self) -> MutexGuard<'_> {
        let ticket = self.next_ticket.get();
        self.next_ticket.set(ticket + 1);
        self.queue.borrow_mut().push_back((ticket, None));
        let mut waiting = TicketGuard { mutex: self, ticket, armed: true };
        std::future::poll_fn(|cx| {
            let front = self.queue.borrow().front().map(|(t, _)| *t);
            if !self.locked.get() && front == Some(ticket) {
                self.queue.borrow_mut().pop_front();
                self.locked.set(true);
                Poll::Ready(())
            } else {
                if let Some(entry) = self.queue.borrow_mut().iter_mut().find(|(t, _)| *t == ticket) {
                    entry.1 = Some(cx.waker().clone());
                }
                Poll::Pending
            }
        })
        .await;
        waiting.armed = false;
        MutexGuard { mutex: self }
    }

    fn wake_front(&self) {
        let waker = self.queue.borrow().front().and_then(|(_, w)| w.clone());
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Takes a waiter out of the queue if it's dropped before getting the lock (cancelled).
struct TicketGuard<'a> {
    mutex: &'a AsyncMutex,
    ticket: u64,
    armed: bool,
}

impl Drop for TicketGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let was_front = self.mutex.queue.borrow().front().map(|(t, _)| *t) == Some(self.ticket);
            self.mutex.queue.borrow_mut().retain(|(t, _)| *t != self.ticket);
            if was_front && !self.mutex.locked.get() {
                self.mutex.wake_front();
            }
        }
    }
}

pub struct MutexGuard<'a> {
    mutex: &'a AsyncMutex,
}

impl Drop for MutexGuard<'_> {
    fn drop(&mut self) {
        self.mutex.locked.set(false);
        self.mutex.wake_front();
    }
}

/// `CompletableDeferred<Unit>`.
#[derive(Clone, Default)]
pub struct Deferred {
    inner: Rc<DeferredInner>,
}

#[derive(Default)]
struct DeferredInner {
    done: Cell<bool>,
    waiters: RefCell<Vec<Waker>>,
}

impl Deferred {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn complete(&self) {
        if self.inner.done.replace(true) {
            return;
        }
        for waker in self.inner.waiters.borrow_mut().drain(..) {
            waker.wake();
        }
    }

    pub fn is_completed(&self) -> bool {
        self.inner.done.get()
    }

    pub fn same(&self, other: &Deferred) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }

    pub async fn wait(&self) {
        std::future::poll_fn(|cx| {
            if self.inner.done.get() {
                Poll::Ready(())
            } else {
                self.inner.waiters.borrow_mut().push(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

// Driving the executor without a window (tests, the training of tools)

/// Runs the executor on this thread until [future] finishes. Sets up the executor if needed.
pub fn block_on<T: 'static>(future: impl Future<Output = T> + 'static) -> T {
    // Set up by someone else (the window's loop), wakeups go to them, not to this thread:
    // look again every 2 ms instead of sleeping until a timer (quitting runs here).
    let owned = !is_initialized();
    if owned {
        let thread = std::thread::current();
        init(move || thread.unpark());
    }
    let longest = if owned { Duration::MAX } else { Duration::from_millis(2) };
    let result = Rc::new(RefCell::new(None));
    let theirs = result.clone();
    spawn(async move {
        let value = future.await;
        *theirs.borrow_mut() = Some(value);
    });
    loop {
        run_ready();
        if let Some(value) = result.borrow_mut().take() {
            return value;
        }
        if has_ready() {
            continue;
        }
        match next_deadline() {
            Some(deadline) => {
                let now = Instant::now();
                if deadline > now {
                    std::thread::park_timeout((deadline - now).min(longest));
                }
            }
            None if owned => std::thread::park(),
            None => std::thread::park_timeout(longest),
        }
    }
}
