//! Fetches a song from the server into a file of its own (made deleted, so nothing is left
//! behind whatever happens), on a thread of its own, while it plays. The bytes sit in the
//! system's file cache, which the system can reclaim, not in Zotify's memory. The whole song
//! is kept while it's loaded: seeking back never fetches it again.
//!
//! Fetching goes from the start to the end; a seek to a part not here yet starts a new request
//! from there (the server answers ranges), and the parts skipped are filled in afterwards.
//! A dropped connection is tried again from where it stopped (the server's drive may be
//! waking up), for up to [GIVE_UP_AFTER].

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const CHUNK: usize = 64 * 1024;
/// A seek this far past what has come so far starts a request from there instead of waiting.
pub const JUMP_AHEAD: u64 = 512 * 1024;
/// Retrying a lost connection: waits between tries, and when to stop.
const RETRY_WAITS_MS: [u64; 5] = [500, 1000, 2000, 5000, 10000];
const GIVE_UP_AFTER: Duration = Duration::from_secs(45);

/// What has come so far.
struct State {
    /// The song's size, once the server said.
    total: Option<u64>,
    /// Byte ranges that are in the file, sorted, never touching.
    have: Vec<(u64, u64)>,
    /// Where the reader wants bytes from next, if that isn't here yet.
    wanted: Option<u64>,
    /// Every byte is here.
    complete: bool,
    /// It couldn't be fetched (the reason).
    failed: Option<String>,
    cancelled: bool,
    /// The reader is waiting for bytes: tell it when some come.
    waiting: bool,
}

struct Shared {
    file: File,
    state: Mutex<State>,
    /// Wakes the fetching thread (cancelled, or wanted moved).
    changed: Condvar,
    /// Tells the reader bytes came (only while it waits).
    notify: Box<dyn Fn() + Send + Sync>,
}

pub struct Fetch {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// What [Fetch::read_at] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Got {
    /// This many bytes were read.
    Bytes(usize),
    /// Not here yet: [notify] will be called when it is.
    Waiting,
    /// Past the end of the song.
    End,
    Failed(String),
}

/// A file in [directory] with no name: it's gone once closed.
fn nameless_file(directory: &Path) -> io::Result<File> {
    let _ = std::fs::create_dir_all(directory);
    use std::os::unix::fs::OpenOptionsExt;
    let opened = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_TMPFILE).mode(0o600).open(directory);
    match opened {
        Ok(file) => Ok(file),
        Err(_) => {
            // A file system without O_TMPFILE: make one, then delete its name at once.
            let path = directory.join(format!("song-{}-{}.part", std::process::id(), crate::data::api::new_salt()));
            let file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path)?;
            let _ = std::fs::remove_file(&path);
            Ok(file)
        }
    }
}

impl Fetch {
    /// Starts fetching [url] into a file in [directory]. [notify] is called (on the fetching
    /// thread) when bytes the reader waits for have come, or the fetch failed.
    pub fn start(agent: ureq::Agent, url: String, directory: &Path, notify: impl Fn() + Send + Sync + 'static) -> io::Result<Fetch> {
        let file = nameless_file(directory)?;
        let shared = Arc::new(Shared {
            file,
            state: Mutex::new(State { total: None, have: Vec::new(), wanted: None, complete: false, failed: None, cancelled: false, waiting: false }),
            changed: Condvar::new(),
            notify: Box::new(notify),
        });
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new().name("zotify-fetch-song".into()).stack_size(128 * 1024).spawn(move || run(agent, url, thread_shared))?;
        Ok(Fetch { shared, thread: Some(thread) })
    }

    /// The song's size, once known.
    pub fn total(&self) -> Option<u64> {
        self.shared.state.lock().ok().and_then(|s| s.total)
    }

    /// Every byte has come.
    pub fn complete(&self) -> bool {
        self.shared.state.lock().map(|s| s.complete).unwrap_or(false)
    }

    /// Whether [at] is here, or will be soon without a jump (the request running now is
    /// within [JUMP_AHEAD] of it).
    pub fn near(&self, at: u64) -> bool {
        let Ok(state) = self.shared.state.lock() else { return false };
        state.complete || state.have.iter().any(|&(start, end)| start <= at && at < end + JUMP_AHEAD)
    }

    /// Whether every byte of [from, to) is here (asks for nothing).
    pub fn has(&self, from: u64, to: u64) -> bool {
        let Ok(state) = self.shared.state.lock() else { return false };
        from >= to || state.have.iter().any(|&(start, end)| start <= from && to <= end)
    }

    /// Fills [buf] from [at], if those bytes are all here ([Self::has]).
    pub fn read_exact_at(&self, at: u64, buf: &mut [u8]) -> bool {
        self.has(at, at + buf.len() as u64) && self.shared.file.read_exact_at(buf, at).is_ok()
    }

    /// Reads bytes from [at] into [buf], as many as are here in one piece.
    pub fn read_at(&self, at: u64, buf: &mut [u8]) -> Got {
        let Ok(mut state) = self.shared.state.lock() else { return Got::Failed("fetch broke".into()) };
        if let Some(total) = state.total
            && at >= total
        {
            return Got::End;
        }
        if let Some(&(_, end)) = state.have.iter().find(|&&(start, end)| start <= at && at < end) {
            let n = ((end - at) as usize).min(buf.len());
            state.waiting = false;
            drop(state);
            return match self.shared.file.read_at(&mut buf[..n], at) {
                Ok(0) => Got::Failed("song file ended early".into()),
                Ok(n) => Got::Bytes(n),
                Err(e) => Got::Failed(e.to_string()),
            };
        }
        if let Some(reason) = &state.failed {
            return Got::Failed(reason.clone());
        }
        if state.complete {
            return Got::End;
        }
        state.waiting = true;
        if state.wanted != Some(at) {
            state.wanted = Some(at);
            self.shared.changed.notify_all();
        }
        Got::Waiting
    }
}

impl Drop for Fetch {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.cancelled = true;
        }
        self.shared.changed.notify_all();
        // The thread ends at its next chunk, or when its request times out; it isn't waited
        // for (the file closes when it's done with it).
        drop(self.thread.take());
    }
}

/// Adds [start, end) to the sorted ranges, merging what touches.
fn add_range(have: &mut Vec<(u64, u64)>, start: u64, end: u64) {
    if start >= end {
        return;
    }
    have.push((start, end));
    have.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(have.len());
    for &(s, e) in have.iter() {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    *have = merged;
}

/// The first byte at or after [from] that isn't here (wrapping round to the start), if any.
fn next_missing(have: &[(u64, u64)], from: u64, total: Option<u64>) -> Option<u64> {
    let missing_from = |at: u64| -> Option<u64> {
        let mut at = at;
        for &(s, e) in have {
            if s <= at && at < e {
                at = e;
            }
        }
        match total {
            Some(total) if at >= total => None,
            _ => Some(at),
        }
    };
    missing_from(from).or_else(|| if from > 0 { missing_from(0).filter(|&m| m < from) } else { None })
}

/// Parses "bytes START-END/TOTAL".
fn content_range(value: &str) -> Option<(u64, u64)> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let start = range.split_once('-')?.0.trim().parse().ok()?;
    Some((start, total.trim().parse().ok()?))
}

enum Outcome {
    /// Reached the end of what this request was for (the end, or a part already here).
    Finished,
    /// Asked to go somewhere else.
    Moved,
    Cancelled,
    Lost(String),
    Refused(String),
}

fn run(agent: ureq::Agent, url: String, shared: Arc<Shared>) {
    let mut from: u64 = 0;
    let mut lost_since: Option<Instant> = None;
    let mut tries = 0usize;
    loop {
        let next = {
            let Ok(mut state) = shared.state.lock() else { return };
            if state.cancelled {
                return;
            }
            if let Some(wanted) = state.wanted.take() {
                from = wanted;
            }
            next_missing(&state.have, from, state.total)
        };
        let Some(start) = next else {
            if let Ok(mut state) = shared.state.lock() {
                state.complete = true;
            }
            (shared.notify)();
            return;
        };
        match fetch_from(&agent, &url, &shared, start) {
            Outcome::Finished | Outcome::Moved => {
                lost_since = None;
                tries = 0;
                from = start;
            }
            Outcome::Cancelled => return,
            Outcome::Refused(reason) => {
                if let Ok(mut state) = shared.state.lock() {
                    state.failed = Some(reason);
                }
                (shared.notify)();
                return;
            }
            Outcome::Lost(reason) => {
                let since = *lost_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= GIVE_UP_AFTER {
                    if let Ok(mut state) = shared.state.lock() {
                        state.failed = Some(reason);
                    }
                    (shared.notify)();
                    return;
                }
                let wait = Duration::from_millis(RETRY_WAITS_MS[tries.min(RETRY_WAITS_MS.len() - 1)]);
                tries += 1;
                from = start;
                let Ok(state) = shared.state.lock() else { return };
                let _ = shared.changed.wait_timeout_while(state, wait, |s| !s.cancelled && s.wanted.is_none());
            }
        }
    }
}

/// One request, from byte [start] to the end or the next part already here.
fn fetch_from(agent: &ureq::Agent, url: &str, shared: &Shared, start: u64) -> Outcome {
    let mut request = agent.get(url).header("Accept-Encoding", "identity");
    if start > 0 {
        request = request.header("Range", format!("bytes={start}-"));
    }
    let mut response = match request.call() {
        Ok(response) => response,
        // Refused (gone, not allowed): trying again won't help.
        Err(ureq::Error::StatusCode(code)) if (400..500).contains(&code) => return Outcome::Refused(format!("the server answered {code}")),
        Err(e) => return Outcome::Lost(e.to_string()),
    };
    let headers = response.headers();
    let ranged = response.status().as_u16() == 206;
    let length = headers.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    let (body_start, total) = if ranged {
        match headers.get("content-range").and_then(|v| v.to_str().ok()).and_then(content_range) {
            Some(range) => range,
            None => return Outcome::Lost("server sent a range it didn't describe".into()),
        }
    } else {
        (0, length.unwrap_or(0))
    };
    if total > 0
        && let Ok(mut state) = shared.state.lock()
    {
        state.total = Some(total);
    }
    let mut reader = response.body_mut().as_reader();
    let mut buf = vec![0u8; CHUNK];
    let mut at = body_start;
    // A server that ignores ranges sends the whole song: skip to [start].
    let mut skip = start.saturating_sub(body_start);
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => {
                let short = total > 0 && at < total;
                return if short { Outcome::Lost("the connection closed early".into()) } else { mark_end(shared, at) };
            }
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Outcome::Lost(e.to_string()),
        };
        let mut chunk = &buf[..n];
        if skip > 0 {
            let s = (skip as usize).min(chunk.len());
            chunk = &chunk[s..];
            skip -= s as u64;
            at += s as u64;
            if chunk.is_empty() {
                continue;
            }
        }
        if let Err(e) = shared.file.write_all_at(chunk, at) {
            let Ok(mut state) = shared.state.lock() else { return Outcome::Cancelled };
            state.failed = Some(format!("couldn't keep the song: {e}"));
            drop(state);
            (shared.notify)();
            return Outcome::Cancelled;
        }
        let end = at + chunk.len() as u64;
        let (tell, outcome) = {
            let Ok(mut state) = shared.state.lock() else { return Outcome::Cancelled };
            add_range(&mut state.have, at, end);
            let tell = state.waiting;
            let here = |have: &[(u64, u64)], w: u64| have.iter().any(|&(s, e)| s <= w && w < e);
            if state.wanted.is_some_and(|w| here(&state.have, w)) {
                state.wanted = None;
            }
            // The piece this chunk now belongs to (it may have run into one fetched before).
            let piece_end = state.have.iter().find(|&&(s, e)| s <= at && at < e).map(|r| r.1).unwrap_or(end);
            let outcome = if state.cancelled {
                Some(Outcome::Cancelled)
            } else if state.wanted.is_some_and(|w| w < at || w >= end + JUMP_AHEAD) {
                Some(Outcome::Moved)
            } else if piece_end > end {
                // The rest of what this request would bring is here already.
                Some(Outcome::Finished)
            } else {
                None
            };
            (tell, outcome)
        };
        if tell {
            (shared.notify)();
        }
        at = end;
        if let Some(outcome) = outcome {
            return outcome;
        }
    }
}

fn mark_end(shared: &Shared, at: u64) -> Outcome {
    if let Ok(mut state) = shared.state.lock()
        && state.total.is_none()
    {
        state.total = Some(at);
    }
    Outcome::Finished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_merge_and_gaps_are_found() {
        let mut have = Vec::new();
        add_range(&mut have, 0, 10);
        add_range(&mut have, 20, 30);
        add_range(&mut have, 10, 15);
        assert_eq!(have, vec![(0, 15), (20, 30)]);
        assert_eq!(next_missing(&have, 0, Some(40)), Some(15));
        assert_eq!(next_missing(&have, 20, Some(40)), Some(30));
        assert_eq!(next_missing(&have, 30, Some(30)), Some(15));
        add_range(&mut have, 15, 20);
        assert_eq!(have, vec![(0, 30)]);
        assert_eq!(next_missing(&have, 5, Some(30)), None);
        assert_eq!(next_missing(&have, 5, None), Some(30));
        assert_eq!(content_range("bytes 100-199/1000"), Some((100, 1000)));
    }
}
