//! The audio thread: fetches, decodes and sends the song to the sound server, keeping two
//! seconds queued there, so it wakes about once a second while playing and not at all while
//! paused. Commands come from the main thread ([Command]); what happens goes back as [Report]s.
//!
//! The song playing and the one lined up after it are [Track]s. When the first ends, the next
//! one's audio follows in the same stream with no gap; it's reported as started when it's
//! actually heard. Everything sent is kept (before the volume is applied) until it has played,
//! so a volume change rewrites what's queued and is heard at once, and so does lining up a
//! different song while the next one's start is already queued.

use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::codec::{Codec, Codecs, Decoded, Format, format_of};
use super::fetch::{Fetch, Got};
use super::pulse::{self, BufferSizes, Event, Pulse, Timing};

/// How much the sound server keeps queued, and how much it asks for at a time.
const QUEUED_MS: u32 = 2000;
const REQUEST_MS: u32 = 1000;
/// Playback starts (or goes on after running dry) once this much is queued.
const START_AFTER_MS: u32 = 300;
/// A rewrite starts this far after what the server has taken (it may take more meanwhile).
const REWRITE_LEAD_MS: i64 = 30;
/// Volume changes closer together than this are rewritten together (a slider being dragged).
const VOLUME_REWRITE_EVERY: Duration = Duration::from_millis(100);
/// Position samples kept to smooth the server's per-cycle steps.
const TIMING_SAMPLES: usize = 8;

pub enum Command {
    Load { key: i64, url: String, start_ms: i64, play: bool },
    LineUp { key: i64, url: String },
    ClearLineUp,
    PlayLinedUp,
    Pause(bool),
    Seek(i64),
    Gain(f32),
    Stop,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    Started {
        key: i64,
        followed_on: bool,
    },
    Loaded(i64),
    /// [fetching]: the song's bytes couldn't be had (the network, the server), so another
    /// player wouldn't do better; otherwise this player couldn't play it.
    Failed {
        key: i64,
        reason: String,
        fetching: bool,
    },
    Idle,
    Paused(bool),
    Buffering(bool),
    Jumped,
}

/// Where playback is, for the main thread to read at any moment without asking.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub key: i64,
    /// The position at [at].
    pub base_ms: f64,
    pub at: Instant,
    /// Moving on from [base_ms] in real time.
    pub running: bool,
    /// It can't pass this (the end of what's queued for this song).
    pub limit_ms: f64,
}

impl Clock {
    pub fn idle() -> Clock {
        Clock { key: super::super::mpv::NONE, base_ms: 0.0, at: Instant::now(), running: false, limit_ms: f64::INFINITY }
    }

    pub fn position_ms(&self, now: Instant) -> i64 {
        let moved = if self.running { now.saturating_duration_since(self.at).as_secs_f64() * 1000.0 } else { 0.0 };
        (self.base_ms + moved).min(self.limit_ms).max(0.0) as i64
    }
}

/// What the main thread and the audio thread share.
pub struct Shared {
    pub commands: Mutex<VecDeque<Command>>,
    pub wake: OwnedFd,
    pub clock: Mutex<Clock>,
}

impl Shared {
    pub fn send(&self, command: Command) {
        if let Ok(mut commands) = self.commands.lock() {
            commands.push_back(command);
        }
        wake(&self.wake);
    }
}

pub fn wake(fd: &OwnedFd) {
    let one: u64 = 1;
    // SAFETY: writing 8 bytes to an eventfd we own.
    unsafe { libc::write(fd.as_raw_fd(), (&one as *const u64).cast(), 8) };
}

fn drain_wake(fd: &OwnedFd) {
    let mut value: u64 = 0;
    // SAFETY: reading 8 bytes from a non-blocking eventfd we own.
    unsafe { libc::read(fd.as_raw_fd(), (&mut value as *mut u64).cast(), 8) };
}

/// The song's id in its stream address (tests).
fn song_id(url: &str) -> String {
    url.split(['?', '&']).find_map(|p| p.strip_prefix("id=")).unwrap_or("").to_string()
}

/// One song: its bytes coming in, its decoder, and how far decoding has got.
struct Track {
    key: i64,
    url: String,
    fetch: Option<Fetch>,
    decoder: Option<Codec>,
    /// The next byte of the song to give the decoder.
    feed_at: u64,
    /// The song's length was given to the decoder.
    size_told: bool,
    /// Sample rate, once known (0 before).
    rate: u32,
    length_frames: Option<i64>,
    /// Song frame the decoder's next sample is.
    frame: i64,
    /// Where to start (ms) once the format is known.
    start_ms: Option<i64>,
    /// The decoder gave its last sample.
    ended: bool,
    /// The main thread was told its length.
    loaded_told: bool,
    /// What its first bytes say it is.
    format: Option<Format>,
}

/// What pulling samples out of a track gave.
enum Pull {
    Frames(usize),
    /// Waiting for the song's bytes.
    Waiting,
    End,
    /// The reason, and whether it was fetching that failed.
    Failed(String, bool),
}

impl Track {
    fn new(key: i64, url: String, start_ms: i64) -> Track {
        Track {
            key,
            url,
            fetch: None,
            decoder: None,
            feed_at: 0,
            size_told: false,
            rate: 0,
            length_frames: None,
            frame: 0,
            start_ms: Some(start_ms),
            ended: false,
            loaded_told: false,
            format: None,
        }
    }

    fn duration_ms(&self) -> i64 {
        match (self.length_frames, self.rate) {
            (Some(frames), rate) if rate > 0 => frames * 1000 / rate as i64,
            _ => 0,
        }
    }

    /// Starts over from [start_ms] (the decoder is made again; the bytes stay).
    fn rewind(&mut self, start_ms: i64) {
        self.decoder = None;
        self.feed_at = 0;
        self.size_told = false;
        self.rate = 0;
        self.length_frames = None;
        self.frame = 0;
        self.start_ms = Some(start_ms);
        self.ended = false;
        self.loaded_told = false;
    }

    /// Decodes into [out] (stereo float), feeding the decoder from the fetch as needed. An
    /// empty [out] only gets as far as knowing the format.
    fn pull(&mut self, codecs: &Codecs, out: &mut [f32], scratch: &mut [u8]) -> Pull {
        let Some(fetch) = &self.fetch else { return Pull::Waiting };
        if self.ended {
            return Pull::End;
        }
        if self.format.is_none() {
            // The file's own first bytes say what it is (its name may not: Opus files called
            // .mp3). Anything else isn't given to a decoder that could take stray bytes in it
            // for audio and play noise before giving up.
            let mut head = [0u8; 4];
            match fetch.read_at(0, &mut head) {
                Got::Bytes(n) if n == head.len() || fetch.complete() => match format_of(&head[..n]) {
                    Some(format) => self.format = Some(format),
                    None => return Pull::Failed("not an MP3 or Opus file".into(), false),
                },
                // Only a byte or two so far: wait for the next ones (asking for them is what
                // gets this thread woken when they come).
                Got::Bytes(n) => match fetch.read_at(n as u64, &mut head[n..]) {
                    Got::Failed(reason) => return Pull::Failed(reason, true),
                    _ => return Pull::Waiting,
                },
                Got::Waiting => return Pull::Waiting,
                Got::End => return Pull::Failed("the song is empty".into(), false),
                Got::Failed(reason) => return Pull::Failed(reason, true),
            }
        }
        if self.decoder.is_none()
            && let Some(format) = self.format
        {
            match codecs.decoder(format) {
                Ok(decoder) => self.decoder = Some(decoder),
                Err(e) => return Pull::Failed(e, false),
            }
        }
        let Some(decoder) = self.decoder.as_mut() else { return Pull::Waiting };
        loop {
            if !self.size_told
                && let Some(total) = fetch.total()
            {
                decoder.set_size(total);
                self.size_told = true;
            }
            if self.length_frames.is_none()
                && let (Some(wanted), Some(total)) = (decoder.end_bytes_wanted(), fetch.total())
            {
                // Its length is in its last bytes (Opus): once they're here.
                let from = total.saturating_sub(wanted);
                if fetch.has(from, total) {
                    let mut end = vec![0u8; (total - from) as usize];
                    if fetch.read_exact_at(from, &mut end) {
                        decoder.learn_end(&end);
                    }
                }
            }
            if self.length_frames.is_none() {
                self.length_frames = decoder.length();
            }
            if out.is_empty() && self.rate > 0 {
                return Pull::Frames(0);
            }
            match decoder.decode(out) {
                Ok(Decoded::Samples(bytes)) => {
                    let frames = bytes / pulse::FRAME_BYTES;
                    self.frame += frames as i64;
                    if frames > 0 || out.is_empty() {
                        return Pull::Frames(frames);
                    }
                }
                Ok(Decoded::NewFormat) => {
                    self.rate = decoder.rate();
                    self.length_frames = decoder.length();
                    let start = self.start_ms.take().map(|ms| ms * self.rate as i64 / 1000);
                    if let Some(start) = start.filter(|f| *f > 0) {
                        // Loading from a position: go there before any sample comes out.
                        let estimate = match (fetch.total(), self.length_frames) {
                            (Some(total), Some(length)) if length > 0 => Some((total as f64 * start as f64 / length as f64) as u64),
                            _ => None,
                        };
                        let guess = self.format == Some(Format::Mp3) && estimate.is_some_and(|byte| !fetch.near(byte));
                        match decoder.seek(start, guess) {
                            Ok(byte) => {
                                self.feed_at = byte;
                                self.frame = start;
                            }
                            Err(e) => return Pull::Failed(e, false),
                        }
                    }
                }
                Ok(Decoded::FeedFrom(byte)) => self.feed_at = byte,
                Ok(Decoded::NeedMore) => match fetch.read_at(self.feed_at, scratch) {
                    Got::Bytes(n) => {
                        if let Err(e) = decoder.feed(&scratch[..n]) {
                            return Pull::Failed(e, false);
                        }
                        self.feed_at += n as u64;
                    }
                    Got::Waiting => return Pull::Waiting,
                    Got::End => match decoder.input_ended() {
                        Some(byte) => self.feed_at = byte,
                        None => {
                            self.ended = true;
                            return Pull::End;
                        }
                    },
                    Got::Failed(reason) => return Pull::Failed(reason, true),
                },
                Ok(Decoded::Done) => {
                    self.ended = true;
                    return Pull::End;
                }
                Err(e) => return Pull::Failed(e, false),
            }
        }
    }

    /// Moves decoding to [ms] (before the format is known: starts there).
    fn seek(&mut self, ms: i64) -> Result<(), String> {
        let (Some(decoder), Some(fetch)) = (self.decoder.as_mut(), self.fetch.as_ref()) else {
            self.start_ms = Some(ms);
            return Ok(());
        };
        if self.rate == 0 {
            self.start_ms = Some(ms);
            return Ok(());
        }
        let frame = ms * self.rate as i64 / 1000;
        let frame = match self.length_frames {
            Some(length) => frame.min(length),
            None => frame,
        };
        let estimate = match (fetch.total(), self.length_frames) {
            (Some(total), Some(length)) if length > 0 => Some((total as f64 * frame as f64 / length as f64) as u64),
            _ => None,
        };
        let guess = self.format == Some(Format::Mp3) && estimate.is_some_and(|byte| !fetch.near(byte));
        let byte = decoder.seek(frame, guess)?;
        self.feed_at = byte;
        self.frame = frame;
        self.ended = false;
        Ok(())
    }
}

/// A run of the stream that belongs to one song: from stream frame [start], song frame [frame0].
#[derive(Debug, Clone, Copy)]
struct Segment {
    key: i64,
    start: i64,
    frame0: i64,
    /// The song's last frame is at stream frame [end] (known once it's all sent).
    end: Option<i64>,
}

/// Everything sent and not yet played, before the volume: stream frames [start..start+len).
/// How much the kept audio grows by when it's full (samples: ~0.17 s of stereo at 48 kHz).
const KEPT_ROOM: usize = 16 * 1024;

struct Kept {
    start: i64,
    samples: VecDeque<f32>,
}

impl Kept {
    fn end(&self) -> i64 {
        self.start + (self.samples.len() / 2) as i64
    }

    /// Empty from frame [at] on. The room stays: the next song or seek fills the same block
    /// again (growing it anew each time left the old blocks behind as holes in the heap, ~7 MB
    /// a skip until the next trim).
    fn reset(&mut self, at: i64) {
        self.samples.clear();
        self.start = at;
    }

    /// Empty, and the room given back (nothing is loaded).
    fn release(&mut self) {
        self.reset(0);
        self.samples = VecDeque::new();
    }

    fn forget_before(&mut self, frame: i64) {
        let drop = ((frame - self.start).max(0) as usize * 2).min(self.samples.len());
        self.samples.drain(..drop);
        self.start += (drop / 2) as i64;
    }

    /// Keeps [samples] after the rest. The ring grows by a little at a time, never doubling:
    /// it holds the whole queue (3 s, about 1.1 MB), and a ring twice that size would have all
    /// its pages touched as it turns.
    fn push(&mut self, samples: &[f32]) {
        let needed = self.samples.len() + samples.len();
        if needed > self.samples.capacity() {
            self.samples.reserve_exact(needed + KEPT_ROOM - self.samples.len());
        }
        self.samples.extend(samples.iter().copied());
    }

    fn cut_at(&mut self, frame: i64) {
        let keep = ((frame - self.start).max(0) as usize * 2).min(self.samples.len());
        self.samples.truncate(keep);
    }
}

struct Player {
    codecs: Codecs,
    pulse: Pulse,
    shared: Arc<Shared>,
    reports: Box<dyn Fn(Report) + Send>,
    agent: ureq::Agent,
    directory: PathBuf,
    /// Connections to the sound server made again lately (it restarted?).
    reconnects: VecDeque<Instant>,

    current: Option<Track>,
    next: Option<Track>,
    /// Decoding has moved on to the next track (its start is queued after the current's end).
    decoding_next: bool,
    /// The stream's sample rate (0: no stream open).
    rate: u32,
    sizes: BufferSizes,
    /// Stream frame the next frame sent goes to.
    write_frame: i64,
    /// Bytes the server asked for and hasn't been sent yet.
    wanted: usize,
    /// Bytes sent as rewrites that the server will ask for again (see [Event::Request]).
    rewritten: usize,
    segments: VecDeque<Segment>,
    kept: Kept,
    gain: f32,
    /// Silent tests: multiplies the volume (0: nothing heard, the volume still works).
    test_gain: f32,
    /// A volume change waits to be rewritten into what's queued (at this time at the latest).
    gain_rewrite_at: Option<Instant>,
    last_gain_rewrite: Instant,
    play: bool,
    /// Told the main thread it's paused (as last reported).
    paused_told: Option<bool>,
    /// A load or seek is waiting for its first audio (then it's reported as jumped).
    jump_pending: bool,
    buffering_told: bool,
    /// The song's end is queued with nothing after it: waiting for the drain's reply.
    drain: Option<(u32, i64)>,
    /// The next track couldn't be continued into this stream (another rate, or it failed):
    /// after the current one drains, it's started fresh (or reported failed).
    switch_after_drain: Option<Option<(String, bool)>>,
    last_timing: Option<Timing>,
    /// Smoothed position: (heard stream frame − elapsed frames since [origin]) of recent samples.
    samples: VecDeque<f64>,
    origin: Instant,
    /// Position floor: never shown before this stream frame (after a seek or resume).
    floor_frame: i64,
    /// When to check whether the next song's start has been heard.
    boundary_check_at: Option<Instant>,
    out: Vec<f32>,
    bytes: Vec<u8>,
    scratch: Vec<u8>,
    /// Tests: every frame sent is also written here (ZOTIFY_TEST_CAPTURE), to check it
    /// against the songs decoded on their own.
    capture: Option<std::fs::File>,
    /// Counts streams and flushes (the capture tells them apart).
    epoch: u32,
    /// Tests: prints the queue at every position reply (ZOTIFY_TRACE_AUDIO).
    trace: bool,
    /// Take another turn at once (after connecting again: nothing else would wake the thread).
    again: bool,
}

/// Runs the audio thread until [Command::Quit].
pub fn run(
    pulse: Pulse,
    shared: Arc<Shared>,
    agent: ureq::Agent,
    directory: PathBuf,
    gain: f32,
    test_gain: Option<f32>,
    reports: impl Fn(Report) + Send + 'static,
) {
    let mut player = Player {
        codecs: Codecs::default(),
        pulse,
        shared,
        reports: Box::new(reports),
        agent,
        directory,
        reconnects: VecDeque::new(),
        current: None,
        next: None,
        decoding_next: false,
        rate: 0,
        sizes: BufferSizes { target: 0, prebuffer: 0, min_request: 0 },
        write_frame: 0,
        wanted: 0,
        rewritten: 0,
        segments: VecDeque::new(),
        kept: Kept { start: 0, samples: VecDeque::new() },
        gain,
        test_gain: test_gain.unwrap_or(1.0),
        gain_rewrite_at: None,
        last_gain_rewrite: Instant::now(),
        play: false,
        paused_told: None,
        jump_pending: false,
        buffering_told: false,
        drain: None,
        switch_after_drain: None,
        last_timing: None,
        samples: VecDeque::new(),
        origin: Instant::now(),
        floor_frame: 0,
        boundary_check_at: None,
        out: Vec::new(),
        bytes: Vec::new(),
        scratch: Vec::new(),
        capture: std::env::var_os("ZOTIFY_TEST_CAPTURE").and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok()),
        epoch: 0,
        trace: std::env::var_os("ZOTIFY_TRACE_AUDIO").is_some(),
        again: false,
    };
    player.run();
}

impl Player {
    fn report(&self, report: Report) {
        (self.reports)(report);
    }

    /// Tests: a record of frames sent ([append]: after what was sent; else rewritten at
    /// [index]), before the volume, with the song and song frame they are (appends only).
    fn capture(&mut self, append: bool, index: i64, song: Option<(&str, i64)>, samples: &[f32]) {
        let Some(file) = self.capture.as_mut() else { return };
        use std::io::Write;
        let (id, frame0) = song.unwrap_or(("", -1));
        let mut record = Vec::with_capacity(32 + samples.len() * 4);
        record.push(u8::from(!append));
        record.extend_from_slice(&self.epoch.to_le_bytes());
        record.extend_from_slice(&index.to_le_bytes());
        record.extend_from_slice(&((samples.len() / 2) as u32).to_le_bytes());
        record.extend_from_slice(&frame0.to_le_bytes());
        record.push(id.len() as u8);
        record.extend_from_slice(id.as_bytes());
        for s in samples {
            record.extend_from_slice(&s.to_le_bytes());
        }
        let _ = file.write_all(&record);
    }

    fn run(&mut self) {
        loop {
            let timeout = self.next_timer().map(|at| at.saturating_duration_since(Instant::now()));
            let mut fds = [
                libc::pollfd { fd: self.shared.wake.as_raw_fd(), events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: self.pulse.fd(), events: libc::POLLIN, revents: 0 },
            ];
            let ms = if std::mem::take(&mut self.again) {
                0
            } else {
                timeout.map(|t| t.as_millis().min(60_000) as i32 + i32::from(t.subsec_micros() % 1000 > 0)).unwrap_or(-1)
            };
            // SAFETY: two valid pollfds.
            unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
            drain_wake(&self.shared.wake);
            let commands: Vec<Command> = self.shared.commands.lock().map(|mut c| c.drain(..).collect()).unwrap_or_default();
            for command in commands {
                if matches!(command, Command::Quit) {
                    self.pulse.close_stream();
                    return;
                }
                if let Err(e) = self.command(command) {
                    self.sound_server_lost(e);
                }
            }
            if let Err(e) = self.turn() {
                self.sound_server_lost(e);
            }
        }
    }

    fn next_timer(&self) -> Option<Instant> {
        [self.boundary_check_at, self.gain_rewrite_at].into_iter().flatten().min()
    }

    /// One turn: what the server sent, timers, then sending what's wanted.
    fn turn(&mut self) -> io::Result<()> {
        let mut timing_due = false;
        for event in self.pulse.events()? {
            match event {
                Event::Request(bytes) => {
                    // The server counts every byte it gets against what it asked for, rewrites
                    // too, and asks for those again: they aren't wanted.
                    let unneeded = self.rewritten.min(bytes);
                    self.rewritten -= unneeded;
                    self.wanted += bytes - unneeded;
                    timing_due = true;
                }
                Event::Underflow => {
                    let at_end = self.drain.is_some() || self.switch_after_drain.is_some();
                    if !at_end && self.current.is_some() && !self.buffering_told {
                        self.buffering_told = true;
                        self.report(Report::Buffering(true));
                    }
                    self.samples.clear();
                    timing_due = true;
                }
                Event::Started => {
                    if self.buffering_told {
                        self.buffering_told = false;
                        self.report(Report::Buffering(false));
                    }
                    self.samples.clear();
                    timing_due = true;
                }
                Event::Killed => return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the sound server ended the stream")),
            }
        }
        if let Some((tag, end)) = self.drain
            && self.pulse.drained(tag)
        {
            self.drain = None;
            if end == self.write_frame {
                self.drained()?;
            }
        }
        if self.gain_rewrite_at.is_some_and(|at| at <= Instant::now()) {
            self.gain_rewrite_at = None;
            self.last_gain_rewrite = Instant::now();
            self.rewrite(None)?;
        }
        self.start_next_fetch();
        self.fill()?;
        if timing_due || self.boundary_check_at.is_some_and(|at| at <= Instant::now()) {
            self.refresh_timing()?;
        }
        Ok(())
    }

    fn command(&mut self, command: Command) -> io::Result<()> {
        match command {
            Command::Load { key, url, start_ms, play } => {
                self.play = play;
                self.begin(Track::new(key, url, start_ms.max(0)), false)?;
            }
            Command::LineUp { key, url } => self.line_up(Some(Track::new(key, url, 0)))?,
            Command::ClearLineUp => self.line_up(None)?,
            Command::PlayLinedUp => {
                if let Some(mut next) = self.next.take() {
                    next.rewind(0);
                    self.begin(next, true)?;
                }
            }
            Command::Pause(paused) => {
                self.play = !paused;
                if self.rate > 0 && self.pulse.has_stream() {
                    self.pulse.cork(paused)?;
                    self.samples.clear();
                    if let Some(t) = self.last_timing {
                        // Resuming: what was heard before the pause isn't heard again.
                        self.floor_frame = self.floor_frame.max(t.read_index / pulse::FRAME_BYTES as i64);
                    }
                    self.refresh_timing()?;
                }
                self.tell_paused();
            }
            Command::Seek(ms) => self.seek(ms)?,
            Command::Gain(gain) => {
                if gain != self.gain {
                    self.gain = gain;
                    // Rewritten at once, or with the next ones if they come quickly (dragging).
                    let soonest = self.last_gain_rewrite + VOLUME_REWRITE_EVERY;
                    self.gain_rewrite_at = Some(self.gain_rewrite_at.unwrap_or(soonest).min(soonest).max(Instant::now()));
                }
            }
            Command::Stop => self.stop(),
            Command::Quit => {}
        }
        Ok(())
    }

    fn tell_paused(&mut self) {
        if self.paused_told != Some(!self.play) {
            self.paused_told = Some(!self.play);
            self.report(Report::Paused(!self.play));
        }
    }

    /// Nothing loaded: the stream closes (nothing left in the system's mixer).
    fn stop(&mut self) {
        self.current = None;
        self.next = None;
        self.decoding_next = false;
        self.segments.clear();
        self.kept.release();
        self.drain = None;
        self.switch_after_drain = None;
        self.jump_pending = false;
        self.boundary_check_at = None;
        self.wanted = 0;
        self.rewritten = 0;
        self.pulse.close_stream();
        self.rate = 0;
        self.write_frame = 0;
        self.last_timing = None;
        self.samples.clear();
        if self.buffering_told {
            self.buffering_told = false;
            self.report(Report::Buffering(false));
        }
        self.publish_clock(None);
        self.out = Vec::new();
        self.bytes = Vec::new();
        self.scratch = Vec::new();
    }

    /// Makes [track] the song playing now, from its start position. [followed_on]: it was the
    /// lined-up song (next pressed, or the one before ended into another stream).
    /// Anything lined up before is dropped.
    fn begin(&mut self, mut track: Track, followed_on: bool) -> io::Result<()> {
        self.stop_keeping_stream();
        self.next = None;
        if track.fetch.is_none() {
            track.fetch = self.start_fetch(&track.url);
        }
        let key = track.key;
        let start_ms = track.start_ms.unwrap_or(0);
        self.current = Some(track);
        self.jump_pending = true;
        self.report(Report::Started { key, followed_on });
        self.tell_paused();
        self.publish_clock_at(key, start_ms as f64, false, f64::INFINITY);
        if self.pulse.has_stream() {
            self.pulse.flush()?;
            if !self.play {
                self.pulse.cork(true)?;
            }
            self.after_flush()?;
        }
        Ok(())
    }

    /// Clears what's queued and playing, keeping the stream itself open.
    fn stop_keeping_stream(&mut self) {
        self.current = None;
        self.decoding_next = false;
        self.segments.clear();
        self.drain = None;
        self.switch_after_drain = None;
        self.boundary_check_at = None;
        self.samples.clear();
        if self.buffering_told {
            self.buffering_told = false;
            self.report(Report::Buffering(false));
        }
    }

    /// After a flush the server's write position is its read position (and it asks for a
    /// whole buffer).
    fn after_flush(&mut self) -> io::Result<()> {
        self.epoch += 1;
        let t = self.pulse.timing()?;
        self.write_frame = t.write_index / pulse::FRAME_BYTES as i64;
        self.kept.reset(self.write_frame);
        self.floor_frame = self.write_frame;
        self.last_timing = Some(t);
        self.samples.clear();
        Ok(())
    }

    fn start_fetch(&self, url: &str) -> Option<Fetch> {
        let shared = self.shared.clone();
        match Fetch::start(self.agent.clone(), url.to_string(), &self.directory, move || wake(&shared.wake)) {
            Ok(fetch) => Some(fetch),
            Err(e) => {
                eprintln!("Couldn't start fetching a song: {e}");
                None
            }
        }
    }

    /// The next song starts fetching once the current one is all here.
    fn start_next_fetch(&mut self) {
        let current_complete = self.current.as_ref().is_some_and(|c| c.fetch.as_ref().is_some_and(|f| f.complete()));
        let needs = self.next.as_ref().is_some_and(|n| n.fetch.is_none());
        if current_complete && needs {
            let url = self.next.as_ref().map(|n| n.url.clone()).unwrap_or_default();
            let fetch = self.start_fetch(&url);
            if let Some(next) = self.next.as_mut() {
                next.fetch = fetch;
            }
        }
    }

    /// Lines up [track] after the current song (None: nothing after it).
    fn line_up(&mut self, track: Option<Track>) -> io::Result<()> {
        if self.current.is_none() {
            return Ok(());
        }
        if self.next.as_ref().map(|n| n.key) == track.as_ref().map(|t| t.key) {
            return Ok(());
        }
        if self.decoding_next || self.switch_after_drain.is_some() {
            // The next song's start is queued already: take it back out, if it isn't about
            // to be heard (then it stays, and its start comes as usual).
            let Some(boundary) = self.segments.get(1).map(|s| s.start) else {
                // Waiting for the current song to play out before switching streams: switch
                // to this one instead (or to nothing).
                self.switch_after_drain = None;
                self.decoding_next = false;
                self.next = track;
                if self.next.is_none() {
                    self.end_current()?;
                } else {
                    self.drain = None;
                }
                return Ok(());
            };
            if !self.rewrite(Some(boundary))? {
                return Ok(());
            }
            self.decoding_next = false;
            self.boundary_check_at = None;
            self.next = track;
            if let Some(current) = self.current.as_mut() {
                current.ended = true;
            }
            if let Some(segment) = self.segments.back_mut() {
                segment.end = Some(boundary);
            }
            return Ok(());
        }
        self.next = track;
        if self.drain.is_some() && self.next.is_some() {
            // The end was queued with nothing after it: carry on into this one instead.
            self.drain = None;
        }
        Ok(())
    }

    /// Rewrites what's queued from just after the server's position, with the current volume:
    /// up to [cut] (a stream frame; what's after it is dropped) or all of it. False if [cut] is
    /// too close to be taken back.
    fn rewrite(&mut self, cut: Option<i64>) -> io::Result<bool> {
        if self.rate == 0 || !self.pulse.has_stream() {
            return Ok(cut.is_none());
        }
        let t = self.pulse.timing()?;
        self.note_timing(t);
        let lead = if self.play { REWRITE_LEAD_MS * self.rate as i64 / 1000 } else { 0 };
        let from = (t.read_index / pulse::FRAME_BYTES as i64 + lead).max(self.kept.start);
        let until = cut.unwrap_or(self.write_frame).min(self.kept.end());
        if let Some(cut) = cut
            && from >= cut
        {
            return Ok(false);
        }
        if from < until {
            let mut first = true;
            let mut at = from;
            while at < until {
                let frames = ((until - at) as usize).min(pulse::PACKET_BYTES / pulse::FRAME_BYTES);
                let offset = ((at - self.kept.start) * 2) as usize;
                self.bytes.clear();
                for &sample in self.kept.samples.range(offset..offset + frames * 2) {
                    self.bytes.extend_from_slice(&(sample * self.gain * self.test_gain).to_le_bytes());
                }
                if first {
                    self.pulse.write_at_index(&self.bytes, at * pulse::FRAME_BYTES as i64)?;
                    first = false;
                } else {
                    self.pulse.write(&self.bytes)?;
                }
                if self.capture.is_some() {
                    let samples: Vec<f32> = self.kept.samples.range(offset..offset + frames * 2).copied().collect();
                    self.capture(false, at, None, &samples);
                }
                self.rewritten += frames * pulse::FRAME_BYTES;
                at += frames as i64;
            }
        }
        if let Some(cut) = cut {
            // The server's write position is [cut] now: it asks for what's missing.
            self.kept.cut_at(cut);
            self.write_frame = cut;
            self.segments.retain(|s| s.start < cut);
        }
        Ok(true)
    }

    /// Moves the current song to [ms].
    fn seek(&mut self, ms: i64) -> io::Result<()> {
        let Some(current) = self.current.as_mut() else { return Ok(()) };
        if current.rate == 0 {
            // Not even started: begin from there instead.
            current.start_ms = Some(ms.max(0));
            let key = current.key;
            self.publish_clock_at(key, ms.max(0) as f64, false, f64::INFINITY);
            self.jump_pending = true;
            return Ok(());
        }
        let rate = current.rate as i64;
        if let Err(e) = current.seek(ms.max(0)) {
            let key = current.key;
            self.stop();
            self.report(Report::Failed { key, reason: e, fetching: false });
            return Ok(());
        }
        let key = current.key;
        let frame0 = current.frame;
        // Whatever of the next song was decoded is redone when this one ends again.
        if self.decoding_next
            && let Some(next) = self.next.as_mut()
        {
            next.rewind(0);
        }
        self.decoding_next = false;
        self.drain = None;
        self.switch_after_drain = None;
        self.boundary_check_at = None;
        if self.pulse.has_stream() {
            self.pulse.flush()?;
            self.after_flush()?;
        }
        self.segments.clear();
        self.segments.push_back(Segment { key, start: self.write_frame, frame0, end: None });
        self.jump_pending = true;
        self.publish_clock_at(key, (frame0 * 1000 / rate) as f64, false, f64::INFINITY);
        Ok(())
    }

    /// Sends audio while the server wants some and there is some.
    fn fill(&mut self) -> io::Result<()> {
        loop {
            if self.current.is_none() || self.drain.is_some() || self.switch_after_drain.is_some() {
                return Ok(());
            }
            let decoding_next = self.decoding_next;
            // The song playing now needs its format known and a stream at its rate first.
            let current_rate = self.current.as_ref().map(|c| c.rate).unwrap_or(0);
            let need_stream = !decoding_next && (current_rate == 0 || current_rate != self.rate || !self.pulse.has_stream());
            if need_stream && current_rate > 0 {
                self.open_stream()?;
                continue;
            }
            if !need_stream && self.wanted < pulse::FRAME_BYTES {
                return Ok(());
            }
            let frames = if need_stream { 0 } else { self.wanted.min(pulse::PACKET_BYTES) / pulse::FRAME_BYTES };
            self.out.resize(frames * 2, 0.0);
            self.scratch.resize(16 * 1024, 0);
            let track = if decoding_next { self.next.as_mut() } else { self.current.as_mut() };
            let Some(track) = track else { return Ok(()) };
            let pulled = track.pull(&self.codecs, &mut self.out[..frames * 2], &mut self.scratch);
            match pulled {
                Pull::Frames(n) => {
                    if n > 0 {
                        self.tell_loaded();
                        self.send(n)?;
                    }
                }
                Pull::Waiting => return Ok(()),
                Pull::End => {
                    if !self.track_ended()? {
                        return Ok(());
                    }
                }
                Pull::Failed(reason, fetching) => {
                    let key = if decoding_next { self.next.as_ref().map(|t| t.key) } else { self.current.as_ref().map(|t| t.key) };
                    if decoding_next {
                        // The next song can't be played: the current one ends, then it's reported.
                        self.decoding_next = false;
                        self.switch_after_drain = Some(Some((reason, fetching)));
                        self.end_current()?;
                        return Ok(());
                    }
                    if let Some(key) = key {
                        self.stop();
                        self.report(Report::Failed { key, reason, fetching });
                    }
                    return Ok(());
                }
            }
        }
    }

    /// The current song's length to the main thread, once.
    fn tell_loaded(&mut self) {
        let decoding_next = self.decoding_next;
        if decoding_next {
            return;
        }
        if let Some(current) = self.current.as_mut()
            && !current.loaded_told
            && current.rate > 0
            && current.length_frames.is_some()
        {
            current.loaded_told = true;
            let duration = current.duration_ms();
            self.report(Report::Loaded(duration));
        }
    }

    /// Opens (or reuses) the stream at the current track's rate, paused unless playing.
    fn open_stream(&mut self) -> io::Result<()> {
        let Some(current) = self.current.as_ref() else { return Ok(()) };
        let rate = current.rate;
        let key = current.key;
        if rate == 0 {
            return Ok(());
        }
        let ms = |ms: u32| (rate as u64 * ms as u64 / 1000) as u32 * pulse::FRAME_BYTES as u32;
        self.sizes = BufferSizes { target: ms(QUEUED_MS), prebuffer: ms(START_AFTER_MS), min_request: ms(REQUEST_MS) };
        let wanted = self.pulse.open_stream(rate, self.sizes, !self.play, "Zotify")?;
        self.rewritten = 0;
        self.epoch += 1;
        self.rate = rate;
        self.wanted = wanted;
        self.write_frame = 0;
        self.kept.reset(0);
        self.floor_frame = 0;
        self.samples.clear();
        self.last_timing = None;
        let frame0 = self.current.as_ref().map(|t| t.frame).unwrap_or(0);
        self.segments.clear();
        self.segments.push_back(Segment { key, start: 0, frame0, end: None });
        self.tell_loaded();
        Ok(())
    }

    /// Sends [frames] decoded frames (in [out]) with the volume applied, and keeps them.
    fn send(&mut self, frames: usize) -> io::Result<()> {
        if self.segments.is_empty() {
            let (key, frame) = match (self.decoding_next, &self.current, &self.next) {
                (true, _, Some(n)) => (n.key, n.frame - frames as i64),
                (_, Some(c), _) => (c.key, c.frame - frames as i64),
                _ => return Ok(()),
            };
            self.segments.push_back(Segment { key, start: self.write_frame, frame0: frame, end: None });
        }
        self.bytes.clear();
        self.bytes.reserve(frames * pulse::FRAME_BYTES);
        for &sample in &self.out[..frames * 2] {
            self.bytes.extend_from_slice(&(sample * self.gain * self.test_gain).to_le_bytes());
        }
        self.pulse.write(&self.bytes)?;
        if self.capture.is_some() {
            let (id, frame0) = match (self.decoding_next, &self.current, &self.next) {
                (true, _, Some(n)) => (song_id(&n.url), n.frame - frames as i64),
                (_, Some(c), _) => (song_id(&c.url), c.frame - frames as i64),
                _ => (String::new(), -1),
            };
            let samples = self.out[..frames * 2].to_vec();
            let index = self.write_frame;
            self.capture(true, index, Some((&id, frame0)), &samples);
        }
        self.kept.push(&self.out[..frames * 2]);
        self.write_frame += frames as i64;
        self.wanted = self.wanted.saturating_sub(frames * pulse::FRAME_BYTES);
        if self.jump_pending {
            self.jump_pending = false;
            self.report(Report::Jumped);
        }
        Ok(())
    }

    /// The song being decoded gave its last sample. True to go on filling (the next one follows).
    fn track_ended(&mut self) -> io::Result<bool> {
        if self.decoding_next {
            // The next song ended before it was even heard (a very short song): wait for the
            // main thread to line up what follows it once it starts.
            return Ok(false);
        }
        let end = self.write_frame;
        if let Some(segment) = self.segments.back_mut() {
            segment.end = Some(end);
        }
        let Some(next) = self.next.as_mut() else {
            self.end_current()?;
            return Ok(false);
        };
        if next.fetch.is_none() {
            // Not fetching yet (the current song's bytes weren't all here): start now.
            let url = next.url.clone();
            let fetch = self.start_fetch(&url);
            if let Some(next) = self.next.as_mut() {
                next.fetch = fetch;
            }
        }
        let Some(next) = self.next.as_mut() else { return Ok(false) };
        // Get far enough into the next song to know its format.
        let mut empty: [f32; 0] = [];
        self.scratch.resize(16 * 1024, 0);
        match next.pull(&self.codecs, &mut empty, &mut self.scratch) {
            Pull::Frames(_) => {
                if next.rate != self.rate {
                    // Another sample rate: it gets a stream of its own once this one has played.
                    self.switch_after_drain = Some(None);
                    self.end_current()?;
                    return Ok(false);
                }
                let key = next.key;
                self.decoding_next = true;
                self.segments.push_back(Segment { key, start: end, frame0: 0, end: None });
                self.schedule_boundary_check();
                Ok(true)
            }
            Pull::Waiting => Ok(false),
            Pull::End => {
                // An empty song: nothing to follow with.
                self.switch_after_drain = Some(Some(("the song is empty".into(), false)));
                self.end_current()?;
                Ok(false)
            }
            Pull::Failed(reason, fetching) => {
                self.switch_after_drain = Some(Some((reason, fetching)));
                self.end_current()?;
                Ok(false)
            }
        }
    }

    /// Everything of the current song is queued and nothing follows in this stream: wait for
    /// it to play out.
    fn end_current(&mut self) -> io::Result<()> {
        if self.drain.is_some() || !self.pulse.has_stream() {
            if !self.pulse.has_stream() {
                return self.drained();
            }
            return Ok(());
        }
        let tag = self.pulse.start_drain()?;
        self.drain = Some((tag, self.write_frame));
        Ok(())
    }

    /// The last queued song has played to its end.
    fn drained(&mut self) -> io::Result<()> {
        if let Some(outcome) = self.switch_after_drain.take() {
            let Some(mut next) = self.next.take() else {
                self.finish();
                return Ok(());
            };
            match outcome {
                None => {
                    // A song at another rate: its own stream.
                    next.rewind(0);
                    self.pulse.close_stream();
                    self.rate = 0;
                    self.begin(next, true)?;
                }
                Some((reason, fetching)) => {
                    let key = next.key;
                    self.stop();
                    self.report(Report::Started { key, followed_on: true });
                    self.report(Report::Failed { key, reason, fetching });
                }
            }
            return Ok(());
        }
        if self.next.is_some() {
            // Lined up after the end was queued: it plays now.
            if let Some(mut next) = self.next.take() {
                next.rewind(0);
                self.begin(next, true)?;
            }
            return Ok(());
        }
        self.finish();
        Ok(())
    }

    /// The music ran out.
    fn finish(&mut self) {
        let end_ms = self.clock().map(|c| c.limit_ms).unwrap_or(0.0);
        let key = self.current.as_ref().map(|t| t.key);
        self.stop();
        if let Some(key) = key {
            self.publish_clock_at(key, if end_ms.is_finite() { end_ms } else { 0.0 }, false, f64::INFINITY);
        }
        self.report(Report::Idle);
    }

    fn clock(&self) -> Option<Clock> {
        self.shared.clock.lock().ok().map(|c| *c)
    }

    fn schedule_boundary_check(&mut self) {
        let Some(next_start) = self.segments.get(1).map(|s| s.start).filter(|_| self.play) else {
            self.boundary_check_at = None;
            return;
        };
        let heard = self.heard_frame(Instant::now());
        let frames = (next_start as f64 - heard).max(0.0);
        let wait = Duration::from_secs_f64(frames / self.rate.max(1) as f64) + Duration::from_millis(2);
        self.boundary_check_at = Some(Instant::now() + wait);
    }

    fn refresh_timing(&mut self) -> io::Result<()> {
        if self.rate == 0 || !self.pulse.has_stream() {
            return Ok(());
        }
        let t = self.pulse.timing()?;
        self.note_timing(t);
        Ok(())
    }

    /// Takes in a position reply: forgets what has played, moves the clock, notices the next
    /// song's start being heard.
    fn note_timing(&mut self, t: Timing) {
        if self.trace {
            let queued = (t.write_index - t.read_index) as f64 / (self.rate.max(1) as f64 * pulse::FRAME_BYTES as f64);
            eprintln!(
                "audio: queued {queued:.2} s (sent to {}, server's {}), playing {}, owed {} bytes",
                self.write_frame,
                t.write_index / pulse::FRAME_BYTES as i64,
                t.playing,
                self.wanted
            );
        }
        self.last_timing = Some(t);
        let read_frame = t.read_index / pulse::FRAME_BYTES as i64;
        self.kept.forget_before(read_frame.min(self.write_frame));
        // A guard: the queue running low with nothing owed means the server's count and this
        // one's differ (it didn't ask again for rewritten bytes after all): top it up.
        let queued = (t.write_index - t.read_index).max(0) as usize;
        let at_end = self.drain.is_some() || self.switch_after_drain.is_some() || self.current.as_ref().is_none_or(|c| c.ended && !self.decoding_next);
        if self.play && !at_end && queued < self.sizes.min_request as usize && self.wanted + queued < self.sizes.target as usize {
            if self.trace {
                eprintln!("audio: queue low ({queued} bytes, {} rewritten): topping up", self.rewritten);
            }
            self.rewritten = 0;
            self.wanted = self.sizes.target as usize - queued;
        }
        let running = t.playing && self.play;
        if running {
            let sink = t.sink_latency.as_secs_f64() * self.rate as f64;
            let heard = read_frame as f64 - sink;
            let elapsed = t.at.saturating_duration_since(self.origin).as_secs_f64() * self.rate as f64;
            self.samples.push_back(heard - elapsed);
            if self.samples.len() > TIMING_SAMPLES {
                self.samples.pop_front();
            }
        } else {
            self.samples.clear();
        }
        // The next song's start has been heard.
        while self.segments.len() > 1 && self.segments.get(1).is_some_and(|s| self.heard_frame(t.at) >= s.start as f64) {
            self.segments.pop_front();
            if self.decoding_next {
                self.decoding_next = false;
                self.current = self.next.take();
                let key = self.current.as_ref().map(|c| c.key).unwrap_or(super::super::mpv::NONE);
                self.report(Report::Started { key, followed_on: true });
                if let Some(current) = self.current.as_mut()
                    && current.length_frames.is_some()
                {
                    // (Not known yet: told when it is, see [Self::tell_loaded].)
                    current.loaded_told = true;
                    let duration = current.duration_ms();
                    self.report(Report::Loaded(duration));
                }
                self.report(Report::Jumped);
            }
        }
        if self.segments.len() > 1 {
            self.schedule_boundary_check();
        } else {
            self.boundary_check_at = None;
        }
        self.publish_clock(Some(t));
    }

    /// The stream frame being heard at [now] (smoothed; never before the floor or after what's
    /// queued).
    fn heard_frame(&self, now: Instant) -> f64 {
        let Some(t) = self.last_timing else { return self.floor_frame as f64 };
        let read_frame = (t.read_index / pulse::FRAME_BYTES as i64) as f64;
        let heard = if t.playing && self.play {
            match self.samples.iter().copied().reduce(f64::max) {
                Some(offset) => offset + now.saturating_duration_since(self.origin).as_secs_f64() * self.rate as f64,
                None => read_frame - t.sink_latency.as_secs_f64() * self.rate as f64,
            }
        } else {
            read_frame
        };
        heard.max(self.floor_frame as f64).min(self.write_frame as f64)
    }

    fn publish_clock(&mut self, t: Option<Timing>) {
        let Some(t) = t else {
            if let Ok(mut clock) = self.shared.clock.lock() {
                *clock = Clock::idle();
            }
            return;
        };
        let Some(segment) = self.segments.front().copied() else { return };
        let rate = self.rate.max(1) as f64;
        let heard = self.heard_frame(t.at);
        let base_ms = (segment.frame0 as f64 + (heard - segment.start as f64).max(0.0)) * 1000.0 / rate;
        let end = self.segments.get(1).map(|s| s.start).or(segment.end).unwrap_or(self.write_frame);
        let limit_ms = (segment.frame0 + (end - segment.start).max(0)) as f64 * 1000.0 / rate;
        let running = t.playing && self.play;
        self.publish_clock_at(segment.key, base_ms, running, limit_ms);
        if let Ok(mut clock) = self.shared.clock.lock() {
            clock.at = t.at;
        }
    }

    fn publish_clock_at(&self, key: i64, base_ms: f64, running: bool, limit_ms: f64) {
        if let Ok(mut clock) = self.shared.clock.lock() {
            *clock = Clock { key, base_ms, at: Instant::now(), running, limit_ms: limit_ms.max(base_ms) };
        }
    }

    /// The connection to the sound server broke (it restarted?): connect again and go on from
    /// where playback was; if that fails too, the song fails.
    fn sound_server_lost(&mut self, error: io::Error) {
        eprintln!("Sound server: {error}");
        let at_ms = self.clock().map(|c| c.position_ms(Instant::now())).unwrap_or(0);
        let current = self.current.take();
        let next = self.next.take();
        self.stop_keeping_stream();
        self.rate = 0;
        let now = Instant::now();
        self.reconnects.retain(|at| now.duration_since(*at) < Duration::from_secs(20));
        self.reconnects.push_back(now);
        let connected = if self.reconnects.len() > 3 { Err(io::Error::other("it keeps failing")) } else { Pulse::connect("Zotify") };
        match connected {
            Ok(pulse) => {
                self.pulse = pulse;
                self.again = true;
                if let Some(mut track) = current {
                    track.rewind(at_ms);
                    if let Err(e) = self.begin(track, false) {
                        eprintln!("Sound server: {e}");
                    }
                    self.next = next.map(|mut n| {
                        n.rewind(0);
                        n
                    });
                }
            }
            Err(e) => {
                eprintln!("Sound server: {e}");
                if let Some(track) = current {
                    self.report(Report::Failed { key: track.key, reason: format!("the sound server went away ({e})"), fetching: false });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_stops_at_its_limit() {
        let at = Instant::now();
        let clock = Clock { key: 1, base_ms: 1000.0, at, running: true, limit_ms: 1500.0 };
        assert_eq!(clock.position_ms(at), 1000);
        assert_eq!(clock.position_ms(at + Duration::from_millis(300)), 1300);
        assert_eq!(clock.position_ms(at + Duration::from_secs(5)), 1500);
        let paused = Clock { running: false, ..clock };
        assert_eq!(paused.position_ms(at + Duration::from_secs(5)), 1000);
    }

    #[test]
    fn kept_audio_follows_the_stream() {
        let mut kept = Kept { start: 100, samples: (0..20).map(|i| i as f32).collect() };
        assert_eq!(kept.end(), 110);
        kept.forget_before(103);
        assert_eq!((kept.start, kept.samples.front().copied()), (103, Some(6.0)));
        kept.cut_at(105);
        assert_eq!(kept.end(), 105);
        kept.forget_before(200);
        assert_eq!((kept.start, kept.end()), (105, 105));
    }

    #[test]
    fn kept_audio_grows_only_as_far_as_the_queue() {
        // Three seconds queued at 48 kHz, sent in 2048-frame pieces, the played part dropped as
        // it goes: the ring never holds more than the queue plus a little room, and what it
        // holds is the audio sent, in order, as it wraps round.
        let queue = 3 * 48_000 * 2;
        let mut kept = Kept { start: 0, samples: VecDeque::new() };
        let mut sent = 0usize;
        for piece in 0..400 {
            let samples: Vec<f32> = (0..4096).map(|i| (sent + i) as f32).collect();
            kept.push(&samples);
            sent += samples.len();
            if sent > queue {
                kept.forget_before(((sent - queue) / 2) as i64);
            }
            assert!(kept.samples.capacity() <= queue + 4096 + KEPT_ROOM, "piece {piece}: {}", kept.samples.capacity());
            let first = kept.start as usize * 2;
            assert!(kept.samples.iter().enumerate().all(|(i, &v)| v == (first + i) as f32));
        }
        assert_eq!(kept.end() as usize, sent / 2);
        // A new song or seek reuses the same block; only release gives it back.
        let room = kept.samples.capacity();
        kept.reset(77);
        assert_eq!((kept.start, kept.samples.len(), kept.samples.capacity()), (77, 0, room));
        for _ in 0..200 {
            kept.push(&[0.0; 4096]);
            kept.forget_before(kept.end() - (queue / 2) as i64);
        }
        assert_eq!(kept.samples.capacity(), room, "filling it again doesn't grow it");
        kept.release();
        assert_eq!((kept.samples.len(), kept.samples.capacity()), (0, 0));
    }
}
