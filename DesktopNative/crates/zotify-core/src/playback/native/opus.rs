//! Opus songs (in Ogg, as the library's files are): the Ogg pages are read here and the audio
//! decoded with libopus, loaded at run time (the sound server's own audio stack needs it, so
//! it's there wherever mpv is). Fed like [super::mpg123]: Zotify hands it the song's bytes
//! as they come; it never reads or waits by itself.
//!
//! Gapless as the format says: the encoder's delay at the start is skipped, and the last page
//! says where the song ends. Positions come from the pages themselves (each says how far into
//! the song its last packet ends), so a seek lands on the exact sample: the page before the
//! place is found by its position in a few reads, and decoding starts a little before it so
//! the decoder has settled when the first sample that counts comes.

use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Arc;

use super::codec::Decoded;

/// Opus is always decoded at 48 kHz.
pub const RATE: u32 = 48_000;
const OK: c_int = 0;
// opus_defines.h
const RESET_STATE: c_int = 4028;
const SET_GAIN: c_int = 4034;
/// The longest packet: 120 ms.
const MAX_PACKET_FRAMES: usize = 5760;
/// Decoding starts this far before a seek's place: Opus needs 80 ms to settle, and a page can
/// start with the end of a packet from the page before (up to 120 ms, which is dropped).
const PREROLL: i64 = 3840 + 5760;
/// The biggest an Ogg page can be.
const MAX_PAGE: usize = 27 + 255 + 255 * 255;
/// A seek stops narrowing down once the place is within this many bytes (about a page).
const SEEK_CLOSE: u64 = 24 * 1024;
/// At most this many reads to find a seek's place.
const SEEK_STEPS: u32 = 32;
/// Each read aims this far before where the place should be, so it usually lands just before.
const SEEK_AIM_EARLY: u64 = 16 * 1024;
/// A seek's first read assumes this many bytes per sample when the song's length isn't known
/// yet (128 kbit/s).
const BYTES_PER_SAMPLE: f64 = 16_000.0 / RATE as f64;
/// Fed bytes already read are dropped once this many have piled up.
const COMPACT_AFTER: usize = 64 * 1024;

struct Lib {
    _library: libloading::Library,
    create: unsafe extern "C" fn(i32, c_int, *mut c_int) -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void),
    decode_float: unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut f32, c_int, c_int) -> c_int,
    ctl: unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int,
    packet_samples: unsafe extern "C" fn(*const u8, i32, i32) -> c_int,
    strerror: unsafe extern "C" fn(c_int) -> *const c_char,
}

// SAFETY: plain C functions; each decoder state is used by one thread at a time.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

/// The loaded library, shared by every decoder: unloaded once this and every decoder are gone.
pub struct Opus {
    lib: Arc<Lib>,
}

impl Opus {
    pub fn load() -> Result<Opus, String> {
        // SAFETY: loading libopus runs no initialisers that need anything.
        let library = unsafe { libloading::Library::new("libopus.so.0") }.map_err(|e| format!("libopus not found: {e}"))?;
        // SAFETY: each symbol is looked up by its C name with its exact C signature from
        // opus.h (stable since libopus 1.0).
        let lib = unsafe {
            macro_rules! sym {
                ($name:literal) => {
                    *library.get($name).map_err(|e| format!("libopus too old ({e})"))?
                };
            }
            Lib {
                create: sym!(b"opus_decoder_create\0"),
                destroy: sym!(b"opus_decoder_destroy\0"),
                decode_float: sym!(b"opus_decode_float\0"),
                ctl: sym!(b"opus_decoder_ctl\0"),
                packet_samples: sym!(b"opus_packet_get_nb_samples\0"),
                strerror: sym!(b"opus_strerror\0"),
                _library: library,
            }
        };
        Ok(Opus { lib: Arc::new(lib) })
    }

    /// A decoder for one song.
    pub fn decoder(&self) -> Result<Decoder, String> {
        let lib = self.lib.clone();
        let mut error: c_int = 0;
        // SAFETY: 48 kHz stereo (a mono song comes out on both sides); error receives the code.
        let state = unsafe { (lib.create)(RATE as i32, 2, &mut error) };
        if state.is_null() || error != OK {
            return Err(error_text(&lib, error));
        }
        Ok(Decoder {
            lib,
            state,
            buf: Vec::new(),
            buf_at: 0,
            used: 0,
            size: None,
            serial: None,
            pre_skip: 0,
            head_end: 0,
            partial: Vec::new(),
            partial_ok: false,
            ready: VecDeque::new(),
            arena: Vec::new(),
            position: None,
            origin: None,
            pending_seek: None,
            skip_before: 0,
            end_granule: None,
            eos: false,
            last_granule: None,
            pcm: Vec::new(),
            pcm_at: 0,
            decoded: vec![0.0; MAX_PACKET_FRAMES * 2],
            seeking: None,
        })
    }
}

fn error_text(lib: &Lib, code: c_int) -> String {
    // SAFETY: returns a static string for any code.
    let text = unsafe { CStr::from_ptr((lib.strerror)(code)) }.to_string_lossy().into_owned();
    format!("Opus: {text}")
}

/// Ogg's checksum: CRC-32, polynomial 0x04c11db7, not reflected, starting from 0.
fn crc_table() -> &'static [u32; 256] {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (i, entry) in table.iter_mut().enumerate() {
            let mut r = (i as u32) << 24;
            for _ in 0..8 {
                r = if r & 0x8000_0000 != 0 { (r << 1) ^ 0x04c1_1db7 } else { r << 1 };
            }
            *entry = r;
        }
        table
    })
}

fn crc(bytes: &[u8], mut value: u32) -> u32 {
    let table = crc_table();
    for &b in bytes {
        value = (value << 8) ^ table[((value >> 24) as u8 ^ b) as usize];
    }
    value
}

const CONTINUED: u8 = 0x01;
const FIRST: u8 = 0x02;
const LAST: u8 = 0x04;

/// One Ogg page, read in place.
struct Page<'a> {
    flags: u8,
    /// How far into the stream (in 48 kHz samples) its last finished packet ends; -1: none
    /// finishes on it.
    granule: i64,
    serial: u32,
    lacing: &'a [u8],
    body: &'a [u8],
    /// Its whole length in bytes.
    len: usize,
}

enum Read<'a> {
    Page(Page<'a>),
    /// Not all of it is here yet.
    Short,
    /// Not a page (a damaged one, or bytes that only look like its start).
    Bad,
}

/// Reads the page at the start of [bytes] (which start with "OggS").
fn read_page(bytes: &[u8]) -> Read<'_> {
    if bytes.len() < 27 {
        return Read::Short;
    }
    if &bytes[..4] != b"OggS" || bytes[4] != 0 {
        return Read::Bad;
    }
    let segments = bytes[26] as usize;
    let header = 27 + segments;
    if bytes.len() < header {
        return Read::Short;
    }
    let lacing = &bytes[27..header];
    let body_len: usize = lacing.iter().map(|&l| l as usize).sum();
    let len = header + body_len;
    if bytes.len() < len {
        return Read::Short;
    }
    let stored = u32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
    let mut value = crc(&bytes[..22], 0);
    value = crc(&[0, 0, 0, 0], value);
    value = crc(&bytes[26..len], value);
    if value != stored {
        return Read::Bad;
    }
    Read::Page(Page {
        flags: bytes[5],
        granule: i64::from_le_bytes(bytes[6..14].try_into().unwrap_or([0xff; 8])),
        serial: u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]),
        lacing,
        body: &bytes[header..len],
        len,
    })
}

/// Where "OggS" next starts in [bytes].
fn find_sync(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|w| w == b"OggS")
}

/// Narrowing down where a seek's place is: [lo] is a page boundary known to be at or before
/// it (the stream is at [lo_granule] there), [hi] a byte known to be after it.
struct Seeking {
    /// The granule decoding should start at or before.
    target: i64,
    lo: u64,
    lo_granule: i64,
    hi: u64,
    hi_granule: Option<i64>,
    /// Where this read started.
    probe: u64,
    steps: u32,
}

pub struct Decoder {
    lib: Arc<Lib>,
    state: *mut c_void,
    /// Bytes fed and not yet read; [buf_at]: the song byte [buf]'s first is.
    buf: Vec<u8>,
    buf_at: u64,
    used: usize,
    size: Option<u64>,
    /// The Opus stream's (other streams in the file are passed over).
    serial: Option<u32>,
    /// Samples at the start that only get the decoder going (not part of the song).
    pre_skip: i64,
    /// The byte after the first page (the stream's head).
    head_end: u64,
    /// A packet that goes on in the next page; [partial_ok]: its start is here.
    partial: Vec<u8>,
    partial_ok: bool,
    /// Packets of the page being decoded, as (start, end) in [arena], with the granule each
    /// starts at.
    ready: VecDeque<(usize, usize, i64)>,
    arena: Vec<u8>,
    /// The granule the decoded stream has reached (None right after a seek, until a page says).
    position: Option<i64>,
    /// The granule the stream starts at (its first audio page says: not always 0). The song's
    /// first sample is [pre_skip] after it.
    origin: Option<i64>,
    /// A seek asked for before the start was known: made once it is.
    pending_seek: Option<i64>,
    /// Song frames before this aren't given out (a seek's place).
    skip_before: i64,
    /// The last page's granule: the song ends there.
    end_granule: Option<i64>,
    /// The last page has been read.
    eos: bool,
    /// The granule the last page says (from the song's last bytes).
    last_granule: Option<i64>,
    /// Decoded samples not given out yet.
    pcm: Vec<f32>,
    pcm_at: usize,
    decoded: Vec<f32>,
    seeking: Option<Seeking>,
}

// SAFETY: a decoder is only ever used by the thread that owns it (moved, never shared).
unsafe impl Send for Decoder {}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: a valid state, destroyed exactly once.
        unsafe { (self.lib.destroy)(self.state) };
    }
}

impl Decoder {
    pub fn set_size(&mut self, bytes: u64) {
        self.size = Some(bytes);
    }

    pub fn rate(&self) -> u32 {
        if self.serial.is_some() { RATE } else { 0 }
    }

    /// The song's length in sample frames, once its last page and its start have been seen.
    pub fn length(&self) -> Option<i64> {
        let last = self.last_granule.or(self.end_granule)?;
        Some((last - self.origin? - self.pre_skip).max(0))
    }

    /// The granule song frame [frame] is at (its start, until known: 0).
    fn granule_of(&self, frame: i64) -> i64 {
        frame + self.pre_skip + self.origin.unwrap_or(0)
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        if self.used >= COMPACT_AFTER || (self.used > 0 && self.used == self.buf.len()) {
            self.buf.drain(..self.used);
            self.buf_at += self.used as u64;
            self.used = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// Starts reading the song afresh from byte [at].
    fn restart_at(&mut self, at: u64) {
        self.buf.clear();
        self.buf_at = at;
        self.used = 0;
    }

    /// Decodes into [out] (interleaved stereo float samples).
    pub fn decode(&mut self, out: &mut [f32]) -> Result<Decoded, String> {
        loop {
            if self.origin.is_some()
                && let Some(frame) = self.pending_seek.take()
            {
                return self.seek(frame).map(Decoded::FeedFrom);
            }
            if self.pcm_at < self.pcm.len() {
                let n = (self.pcm.len() - self.pcm_at).min(out.len() & !1);
                out[..n].copy_from_slice(&self.pcm[self.pcm_at..self.pcm_at + n]);
                self.pcm_at += n;
                return Ok(Decoded::Samples(n * 4));
            }
            if let Some((start, end, granule)) = self.ready.pop_front() {
                self.decode_packet(start, end, granule);
                continue;
            }
            if self.eos && self.seeking.is_none() {
                return Ok(Decoded::Done);
            }
            if let Some(decoded) = self.next_page()? {
                return Ok(decoded);
            }
        }
    }

    /// Reads the next page: Some when the caller must hear of it (more bytes wanted, the
    /// format, a seek's next read); None when it was taken in.
    fn next_page(&mut self) -> Result<Option<Decoded>, String> {
        let rest = &self.buf[self.used..];
        let Some(sync) = find_sync(rest) else {
            // Keep the last 3 bytes: "OggS" may be cut across feeds.
            self.used = self.buf.len().saturating_sub(3).max(self.used);
            return Ok(Some(Decoded::NeedMore));
        };
        let page_at = self.buf_at + (self.used + sync) as u64;
        if let Some(seeking) = &self.seeking
            && page_at >= seeking.hi
        {
            // No page starts between this read's start and the known end.
            let probe = seeking.probe;
            return Ok(Some(self.seek_found(None, probe)));
        }
        self.used += sync;
        let (flags, granule, serial, len) = match read_page(&self.buf[self.used..]) {
            Read::Short => {
                if self.buf.len() - self.used > MAX_PAGE {
                    self.used += 1;
                    return Ok(None);
                }
                return Ok(Some(Decoded::NeedMore));
            }
            Read::Bad => {
                self.used += 1;
                return Ok(None);
            }
            Read::Page(page) => (page.flags, page.granule, page.serial, page.len),
        };
        let page_end = page_at + len as u64;
        let Some(stream) = self.serial else {
            // The first page must be an Opus stream's head.
            self.take_head(flags, serial)?;
            self.used += len;
            self.head_end = page_end;
            return Ok(Some(Decoded::NewFormat));
        };
        if serial != stream {
            self.used += len;
            return Ok(None);
        }
        if self.seeking.is_some() {
            self.used += len;
            if granule == -1 {
                return Ok(None);
            }
            return Ok(Some(self.seek_found(Some((page_at, page_end, granule)), 0)));
        }
        self.take_page(len);
        self.used += len;
        Ok(None)
    }

    /// The stream's first page: its head says how to decode it.
    fn take_head(&mut self, flags: u8, serial: u32) -> Result<(), String> {
        let Read::Page(page) = read_page(&self.buf[self.used..]) else { return Err("not an Ogg file".into()) };
        let head = page.body;
        if flags & FIRST == 0 || head.len() < 19 || &head[..8] != b"OpusHead" {
            return Err("not an Opus file".into());
        }
        let version = head[8];
        let channels = head[9];
        let pre_skip = u16::from_le_bytes([head[10], head[11]]);
        let gain = i16::from_le_bytes([head[16], head[17]]);
        let family = head[18];
        if version >> 4 != 0 || family != 0 || !(1..=2).contains(&channels) {
            return Err(format!("an Opus layout this player doesn't have (version {version}, {channels} channels, family {family})"));
        }
        // SAFETY: a valid state; the gain is the head's (Q7.8 dB), as opus.h asks.
        let result = unsafe { (self.lib.ctl)(self.state, SET_GAIN, gain as c_int) };
        if result != OK {
            return Err(error_text(&self.lib, result));
        }
        self.serial = Some(serial);
        self.pre_skip = pre_skip as i64;
        Ok(())
    }

    /// Takes in a page of the stream: its finished packets are lined up with the granule each
    /// starts at.
    fn take_page(&mut self, len: usize) {
        let Read::Page(page) = read_page(&self.buf[self.used..self.used + len]) else { return };
        let continued = page.flags & CONTINUED != 0;
        if !continued {
            // A packet left unfinished by the last page: the stream is damaged there.
            self.partial.clear();
            self.partial_ok = false;
        }
        self.arena.clear();
        let mut packets: Vec<(usize, usize)> = Vec::new();
        let mut packet_start = 0usize;
        let mut whole = !continued || self.partial_ok;
        if continued && self.partial_ok {
            self.arena.extend_from_slice(&self.partial);
        }
        let mut at = 0usize;
        for &lace in page.lacing {
            self.arena.extend_from_slice(&page.body[at..at + lace as usize]);
            at += lace as usize;
            if lace < 255 {
                if whole {
                    packets.push((packet_start, self.arena.len()));
                }
                packet_start = self.arena.len();
                whole = true;
            }
        }
        // What's left goes on in the next page.
        self.partial.clear();
        self.partial.extend_from_slice(&self.arena[packet_start..]);
        self.partial_ok = whole && !self.partial.starts_with(b"OpusTags");
        if !self.partial_ok {
            self.partial.clear();
        }
        // The head and tags aren't audio.
        packets.retain(|&(s, e)| !self.arena[s..e].starts_with(b"OpusTags") && !self.arena[s..e].starts_with(b"OpusHead"));
        let last = page.flags & LAST != 0;
        let granule = page.granule;
        if last {
            self.eos = true;
            if granule >= 0 {
                self.end_granule = Some(granule);
            }
        }
        if packets.is_empty() {
            if granule >= 0 && self.position.is_none() {
                self.position = Some(granule);
            }
            return;
        }
        let samples: Vec<i64> = packets.iter().map(|&(s, e)| self.packet_samples(&self.arena[s..e])).collect();
        let total: i64 = samples.iter().sum();
        let start = if granule < 0 {
            // Not allowed (finished packets but no position): carry on from where it was.
            self.position.or(self.origin).unwrap_or(0)
        } else if last {
            // The last page may end before its packets do: it starts where the stream was (a
            // song of one page starts at 0).
            self.position.or(self.origin).unwrap_or(0)
        } else {
            granule - total
        };
        if self.origin.is_none() {
            // The first audio page: where the stream starts.
            self.origin = Some(start.max(0));
        }
        let mut g = start;
        for (&(s, e), &n) in packets.iter().zip(&samples) {
            self.ready.push_back((s, e, g));
            g += n;
        }
        self.position = Some(if granule >= 0 { granule } else { g });
    }

    fn packet_samples(&self, packet: &[u8]) -> i64 {
        // SAFETY: a packet in memory of the given length.
        let n = unsafe { (self.lib.packet_samples)(packet.as_ptr(), packet.len() as i32, RATE as i32) };
        n.max(0) as i64
    }

    /// Decodes one packet that starts at granule [granule], keeping only the song's samples.
    fn decode_packet(&mut self, start: usize, end: usize, granule: i64) {
        let packet = &self.arena[start..end];
        // SAFETY: a valid state, a packet of the given length, and room for the longest
        // packet in stereo.
        let n = unsafe { (self.lib.decode_float)(self.state, packet.as_ptr(), packet.len() as i32, self.decoded.as_mut_ptr(), MAX_PACKET_FRAMES as c_int, 0) };
        let n = if n < 0 {
            // A damaged packet: its time passes in silence.
            let n = self.packet_samples(packet).min(MAX_PACKET_FRAMES as i64) as usize;
            self.decoded[..n * 2].fill(0.0);
            n as i64
        } else {
            n as i64
        };
        let first = (self.granule_of(self.skip_before) - granule).clamp(0, n);
        let last = match self.end_granule {
            Some(end) => (end - granule).clamp(first, n),
            None => n,
        };
        self.pcm.clear();
        self.pcm.extend_from_slice(&self.decoded[first as usize * 2..last as usize * 2]);
        self.pcm_at = 0;
    }

    /// Gets ready to go on from song frame [frame]: returns the byte to feed from next.
    pub fn seek(&mut self, frame: i64) -> Result<u64, String> {
        if self.serial.is_none() {
            return Err("seeking before the song's head".into());
        }
        if self.origin.is_none() {
            // Where the stream starts comes first (the pages right after the head say): until
            // then nothing is given out, then the seek is made.
            self.pending_seek = Some(frame.max(0));
            self.skip_before = i64::MAX / 4;
            return Ok(self.buf_at + self.buf.len() as u64);
        }
        self.pcm.clear();
        self.pcm_at = 0;
        self.ready.clear();
        self.partial.clear();
        self.partial_ok = false;
        self.eos = false;
        self.position = None;
        self.skip_before = frame.max(0);
        // SAFETY: a valid state.
        unsafe { (self.lib.ctl)(self.state, RESET_STATE) };
        let target = self.granule_of(self.skip_before) - PREROLL;
        let Some(size) = self.size.filter(|_| target > self.origin.unwrap_or(0)) else {
            self.seeking = None;
            self.restart_at(self.head_end);
            return Ok(self.head_end);
        };
        let hi_granule = self.last_granule.or(self.end_granule);
        self.seeking = Some(Seeking { target, lo: self.head_end, lo_granule: 0, hi: size, hi_granule, probe: 0, steps: 0 });
        let probe = self.next_probe();
        Ok(probe)
    }

    /// Where the next read of a seek starts.
    fn next_probe(&mut self) -> u64 {
        let Some(s) = self.seeking.as_mut() else { return self.head_end };
        let span = s.hi.saturating_sub(s.lo);
        let ahead = (s.target - s.lo_granule).max(0) as f64;
        let guess = match s.hi_granule {
            Some(hi) if hi > s.lo_granule => s.lo + (ahead / (hi - s.lo_granule) as f64 * span as f64) as u64,
            _ => s.lo + (ahead * BYTES_PER_SAMPLE) as u64,
        };
        let probe = guess.saturating_sub(SEEK_AIM_EARLY).clamp(s.lo, s.hi.saturating_sub(1).max(s.lo));
        s.probe = probe;
        self.restart_at(probe);
        probe
    }

    /// A seek's read found the page [found] (start, end, granule), or no page before its end
    /// (None: the read from [probe] reached the known end).
    fn seek_found(&mut self, found: Option<(u64, u64, i64)>, probe: u64) -> Decoded {
        let Some(s) = self.seeking.as_mut() else { return Decoded::NeedMore };
        match found {
            None => s.hi = probe.max(s.lo),
            Some((start, end, granule)) => {
                if granule <= s.target {
                    s.lo = end;
                    s.lo_granule = granule;
                } else {
                    s.hi = start.max(s.lo);
                    s.hi_granule = Some(granule);
                }
            }
        }
        s.steps += 1;
        if s.hi <= s.lo + SEEK_CLOSE || s.steps >= SEEK_STEPS {
            let lo = s.lo;
            let lo_granule = s.lo_granule;
            self.seeking = None;
            self.position = Some(lo_granule);
            self.restart_at(lo);
            return Decoded::FeedFrom(lo);
        }
        Decoded::FeedFrom(self.next_probe())
    }

    /// The song's bytes ran out: a seek's read past the last page goes on narrowing down;
    /// otherwise the song is over.
    pub fn input_ended(&mut self) -> Option<u64> {
        let probe = self.seeking.as_ref()?.probe;
        match self.seek_found(None, probe) {
            Decoded::FeedFrom(at) => Some(at),
            _ => None,
        }
    }

    /// How many of the song's last bytes it needs to know its length.
    pub fn end_bytes_wanted(&self) -> Option<u64> {
        (self.serial.is_some() && self.last_granule.is_none() && self.end_granule.is_none()).then_some(MAX_PAGE as u64 + 4096)
    }

    /// The song's last bytes: its last page says its length.
    pub fn learn_end(&mut self, bytes: &[u8]) {
        let Some(stream) = self.serial else { return };
        let mut last = None;
        let mut i = 0;
        while let Some(sync) = find_sync(&bytes[i..]) {
            let at = i + sync;
            match read_page(&bytes[at..]) {
                Read::Page(page) => {
                    if page.serial == stream && page.granule >= 0 {
                        last = Some(page.granule);
                    }
                    i = at + page.len;
                }
                Read::Short | Read::Bad => i = at + 1,
            }
        }
        if let Some(granule) = last {
            self.last_granule = Some(granule);
            if let Some(s) = self.seeking.as_mut()
                && s.hi_granule.is_none()
            {
                s.hi_granule = Some(granule);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an Ogg page around [packets] (the last one may go on: [open_end]).
    pub(super) fn page(serial: u32, sequence: u32, flags: u8, granule: i64, packets: &[&[u8]], open_end: bool) -> Vec<u8> {
        let mut lacing = Vec::new();
        let mut body = Vec::new();
        for (i, p) in packets.iter().enumerate() {
            let mut left = p.len();
            loop {
                let lace = left.min(255);
                lacing.push(lace as u8);
                left -= lace;
                if lace < 255 {
                    break;
                }
                if left == 0 {
                    if !(open_end && i == packets.len() - 1) {
                        lacing.push(0);
                    }
                    break;
                }
            }
            body.extend_from_slice(p);
        }
        if open_end {
            // The last packet goes on: its lacing must end on 255.
            assert_eq!(lacing.last(), Some(&255));
        }
        let mut out = b"OggS\0".to_vec();
        out.push(flags);
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&sequence.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.push(lacing.len() as u8);
        out.extend_from_slice(&lacing);
        out.extend_from_slice(&body);
        let sum = crc(&out, 0);
        out[22..26].copy_from_slice(&sum.to_le_bytes());
        out
    }

    /// An Opus file made here: [seconds] of a tone sweeping up (so every place sounds
    /// different), with a big tags packet across pages and an end inside the last packet.
    /// Returns the file, the song's length in frames, and the pre-skip.
    fn opus_file(seconds: f64, origin: i64) -> Option<(Vec<u8>, i64, i64, Vec<f32>)> {
        // SAFETY: libopus's encoder API, by its C signatures (opus.h).
        unsafe {
            let library = libloading::Library::new("libopus.so.0").ok()?;
            let create: libloading::Symbol<unsafe extern "C" fn(i32, c_int, c_int, *mut c_int) -> *mut c_void> = library.get(b"opus_encoder_create\0").ok()?;
            let encode: libloading::Symbol<unsafe extern "C" fn(*mut c_void, *const f32, c_int, *mut u8, i32) -> i32> =
                library.get(b"opus_encode_float\0").ok()?;
            let ctl: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int> = library.get(b"opus_encoder_ctl\0").ok()?;
            let destroy: libloading::Symbol<unsafe extern "C" fn(*mut c_void)> = library.get(b"opus_encoder_destroy\0").ok()?;
            let mut error = 0;
            let encoder = create(48_000, 2, 2049, &mut error); // OPUS_APPLICATION_AUDIO
            assert!(!encoder.is_null() && error == 0);
            let mut lookahead: i32 = 0;
            ctl(encoder, 4027, &mut lookahead as *mut i32); // OPUS_GET_LOOKAHEAD
            let pre_skip = lookahead as i64;
            let length = (seconds * 48_000.0) as i64;
            let frames = 960usize;
            let packets = ((length + pre_skip) as usize).div_ceil(frames);
            let mut file = Vec::new();
            let mut head = b"OpusHead".to_vec();
            head.extend_from_slice(&[1, 2]);
            head.extend_from_slice(&(pre_skip as u16).to_le_bytes());
            head.extend_from_slice(&48_000u32.to_le_bytes());
            head.extend_from_slice(&[0, 0, 0]);
            file.extend(page(0x1234, 0, FIRST, 0, &[&head], false));
            // Tags with a "cover" across three pages: 255 * 255 bytes fill a page exactly.
            let mut tags = b"OpusTags".to_vec();
            tags.resize(255 * 255 * 2 + 1000, 7);
            file.extend(page(0x1234, 1, 0, -1, &[&tags[..255 * 255]], true));
            file.extend(page(0x1234, 2, CONTINUED, -1, &[&tags[255 * 255..255 * 255 * 2]], true));
            file.extend(page(0x1234, 3, CONTINUED, 0, &[&tags[255 * 255 * 2..]], false));
            let mut sequence = 4;
            let mut on_page: Vec<Vec<u8>> = Vec::new();
            let mut granule = origin;
            let mut pcm = vec![0f32; frames * 2];
            let mut signal = Vec::new();
            for p in 0..packets {
                for (i, pair) in pcm.chunks_mut(2).enumerate() {
                    let t = (p * frames + i) as f64 / 48_000.0;
                    let v = (0.3 * (2.0 * std::f64::consts::PI * (200.0 + 300.0 * t) * t).sin()) as f32;
                    pair[0] = v;
                    pair[1] = -v;
                }
                signal.extend_from_slice(&pcm);
                let mut out = vec![0u8; 1500];
                let n = encode(encoder, pcm.as_ptr(), frames as c_int, out.as_mut_ptr(), out.len() as i32);
                assert!(n > 0);
                out.truncate(n as usize);
                on_page.push(out);
                granule += frames as i64;
                let last = p == packets - 1;
                if on_page.len() == 50 || last {
                    let refs: Vec<&[u8]> = on_page.iter().map(|v| v.as_slice()).collect();
                    let g = if last { origin + pre_skip + length } else { granule };
                    file.extend(page(0x1234, sequence, if last { LAST } else { 0 }, g, &refs, false));
                    sequence += 1;
                    on_page.clear();
                }
            }
            destroy(encoder);
            Some((file, length, pre_skip, signal))
        }
    }

    /// Plays [file] through [decoder] as the player would, feeding [chunk] bytes at a time;
    /// [seek_to]: first seek there (once the format is known). Returns the samples.
    fn play(decoder: &mut Decoder, file: &[u8], chunk: usize, seek_to: Option<i64>) -> Vec<f32> {
        decoder.set_size(file.len() as u64);
        let mut at = 0u64;
        let mut samples = Vec::new();
        let mut out = vec![0f32; 4096];
        let mut sought = seek_to.is_none();
        for _ in 0..1_000_000 {
            match decoder.decode(&mut out).expect("decodes") {
                Decoded::Samples(bytes) => samples.extend_from_slice(&out[..bytes / 4]),
                Decoded::NewFormat => {
                    assert_eq!(decoder.rate(), RATE);
                    if !sought {
                        at = decoder.seek(seek_to.unwrap()).expect("seeks");
                        sought = true;
                    }
                }
                Decoded::FeedFrom(byte) => at = byte,
                Decoded::NeedMore => {
                    if at >= file.len() as u64 {
                        match decoder.input_ended() {
                            Some(byte) => at = byte,
                            None => return samples,
                        }
                        continue;
                    }
                    let end = (at as usize + chunk).min(file.len());
                    decoder.feed(&file[at as usize..end]);
                    at = end as u64;
                }
                Decoded::Done => return samples,
            }
        }
        panic!("never ended");
    }

    #[test]
    fn opus_plays_gapless_and_seeks_to_the_sample() {
        // Streams may start at a granule other than 0 (the library's start at 24).
        for origin in [0, 24, 5000] {
            plays_gapless_and_seeks_to_the_sample(origin);
        }
    }

    fn plays_gapless_and_seeks_to_the_sample(origin: i64) {
        let Some((file, length, _pre_skip, signal)) = opus_file(7.37, origin) else {
            eprintln!("no libopus here: skipped");
            return;
        };
        let opus = Opus::load().expect("libopus");
        // The whole song, fed in odd sizes: exactly its length, and the tone (not silence).
        let mut decoder = opus.decoder().unwrap();
        let whole = play(&mut decoder, &file, 1000, None);
        assert_eq!(whole.len() as i64, length * 2);
        let rms = (whole.iter().map(|v| v * v).sum::<f32>() / whole.len() as f32).sqrt();
        assert!(rms > 0.15, "rms {rms}");
        // Lined up with what was encoded: the song's first sample is the signal's first (the
        // encoder's delay is gone, nothing more). Checked over a stretch a second in.
        let error_at = |lag: i64| -> f32 { (48_000..60_000i64).map(|i| (whole[(i * 2) as usize] - signal[((i + lag) * 2) as usize]).abs()).sum() };
        let best = (-40..=40).min_by(|&a, &b| error_at(a).total_cmp(&error_at(b))).unwrap();
        assert_eq!(best, 0, "origin {origin}: the song is {best} samples off");
        // Its length from its last bytes.
        let mut decoder = opus.decoder().unwrap();
        assert!(decoder.end_bytes_wanted().is_none());
        play(&mut decoder, &file[..100], 100, None);
        assert!(decoder.end_bytes_wanted().is_some());
        let tail = &file[file.len().saturating_sub(decoder.end_bytes_wanted().unwrap() as usize)..];
        decoder.learn_end(tail);
        // (Where the stream starts isn't known yet: the first audio page says.)
        assert_eq!(decoder.length(), None);
        let mut decoder = opus.decoder().unwrap();
        play(&mut decoder, &file[..file.len() - 60_000], 4096, None);
        assert_eq!(decoder.length(), None);
        decoder.learn_end(tail);
        assert_eq!(decoder.length(), Some(length));
        // The other way: the same as playing straight through, from the very sample (Opus
        // settles within its preroll: tiny differences only).
        for (seek, chunk) in [(0, 70_000), (1, 4096), (2000, 333), (48_000 * 3 + 17, 16_384), (length - 5000, 999), (length - 1, 50), (length + 100, 16_384)] {
            let mut decoder = opus.decoder().unwrap();
            let from = play(&mut decoder, &file, chunk, Some(seek));
            assert_eq!(decoder.length(), Some(length));
            let expected = &whole[(seek.min(length) * 2) as usize..];
            assert_eq!(from.len(), expected.len(), "seek to {seek}");
            let worst = from.iter().zip(expected).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
            assert!(worst < 0.02, "seek to {seek}: off by up to {worst}");
        }
    }

    #[test]
    fn the_checksum_is_oggs() {
        // The CRC-32/BZIP2 check value without its final inversion ("123456789").
        assert_eq!(crc(b"123456789", 0), 0x89a1_897f);
    }

    #[test]
    fn pages_are_read_and_damage_is_caught() {
        let p = page(7, 0, FIRST, 0, &[b"OpusHead-ish packet"], false);
        let Read::Page(read) = read_page(&p) else { panic!("not read") };
        assert_eq!((read.flags, read.granule, read.serial, read.body.len(), read.len), (FIRST, 0, 7, 19, p.len()));
        assert!(matches!(read_page(&p[..p.len() - 1]), Read::Short));
        let mut damaged = p.clone();
        damaged[30] ^= 1;
        assert!(matches!(read_page(&damaged), Read::Bad));
    }
}
