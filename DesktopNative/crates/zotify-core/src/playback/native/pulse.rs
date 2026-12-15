//! Just enough of the PulseAudio native protocol for one playback stream, spoken straight over
//! the sound server's socket (PipeWire's pulse server, or PulseAudio itself). No library is
//! loaded for it: the protocol is a socket of small packets, and a sound library would bring
//! a dozen others along (codecs, D-Bus, X11) for nothing Zotify uses.
//!
//! What it does: say hello, open a stream of 32-bit float samples, send audio when the server
//! asks for it (it asks once a second: the stream keeps two seconds queued), pause (cork),
//! drop what's queued (flush), rewrite queued audio in place (a volume change is heard at once
//! though two seconds are queued), wait for the end (drain), and ask where playback is.
//!
//! Everything is called from one thread (the audio thread). Replies are waited for in place
//! (a round trip is a fraction of a millisecond); what the server sends meanwhile (requests for
//! more audio, underruns) is kept and handed out by [Pulse::events].

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

// Commands (pulsecore/native-common.h).
const ERROR: u32 = 0;
const REPLY: u32 = 2;
const CREATE_PLAYBACK_STREAM: u32 = 3;
const DELETE_PLAYBACK_STREAM: u32 = 4;
const AUTH: u32 = 8;
const SET_CLIENT_NAME: u32 = 9;
const DRAIN_PLAYBACK_STREAM: u32 = 12;
const GET_PLAYBACK_LATENCY: u32 = 14;
const CORK_PLAYBACK_STREAM: u32 = 41;
const FLUSH_PLAYBACK_STREAM: u32 = 42;
const REQUEST: u32 = 61;
const UNDERFLOW: u32 = 63;
const PLAYBACK_STREAM_KILLED: u32 = 64;
const STARTED: u32 = 86;

/// Protocol version 32 (PulseAudio 13+; PipeWire speaks 35): no shared memory, audio goes
/// over the socket itself.
const VERSION: u32 = 32;
const COMMAND_CHANNEL: u32 = u32::MAX;
const NO_INDEX: u32 = u32::MAX;
/// Seek modes of an audio packet.
const SEEK_RELATIVE: u32 = 0;
const SEEK_ABSOLUTE: u32 = 1;
/// 32-bit float, little endian.
const SAMPLE_FLOAT32LE: u8 = 5;
const CHANNEL_FRONT_LEFT: u8 = 1;
const CHANNEL_FRONT_RIGHT: u8 = 2;
const VOLUME_NORM: u32 = 0x10000;
/// Bytes per frame: two channels of 32-bit floats.
pub const FRAME_BYTES: usize = 8;
/// One audio packet at most (the server accepts far more; this keeps buffers small).
pub const PACKET_BYTES: usize = 64 * 1024;
/// Waiting for a reply longer than this means the server is gone.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// What the server sent on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// It wants this many more bytes.
    Request(usize),
    /// It ran out of audio.
    Underflow,
    /// Playback (re)started after the stream filled up.
    Started,
    /// The stream is gone (its device went away and nothing could take it).
    Killed,
}

/// The stream's playback position as the server sees it.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Bytes the server has taken from the stream so far (stream index).
    pub read_index: i64,
    pub write_index: i64,
    /// How long audio takes from the server to the speakers.
    pub sink_latency: Duration,
    /// Whether audio is moving (not paused, not waiting to fill up).
    pub playing: bool,
    /// When the answer arrived.
    pub at: Instant,
}

/// The stream's buffer, in bytes.
#[derive(Debug, Clone, Copy)]
pub struct BufferSizes {
    /// How much the server keeps queued.
    pub target: u32,
    /// How much must be queued before playback starts (after opening, a flush or an underrun).
    pub prebuffer: u32,
    /// The smallest request it sends.
    pub min_request: u32,
}

pub struct Pulse {
    socket: UnixStream,
    tag: u32,
    /// Bytes received but not yet a whole packet.
    inbox: Vec<u8>,
    events: VecDeque<Event>,
    /// The open stream's channel, if any.
    channel: Option<u32>,
    /// Tags of replies that came while nothing waited for them (a drain's).
    done_tags: Vec<u32>,
}

/// Where the sound server listens: $PULSE_SERVER (unix:PATH or a path), else the user's
/// runtime directory.
fn socket_path() -> Option<PathBuf> {
    if let Ok(server) = std::env::var("PULSE_SERVER") {
        for part in server.split_whitespace() {
            let path = part.strip_prefix("unix:").unwrap_or(part);
            if path.starts_with('/') {
                return Some(PathBuf::from(path));
            }
        }
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("pulse/native"))
}

/// The cookie PulseAudio checks (PipeWire ignores it); 256 zero bytes without one.
fn cookie() -> Vec<u8> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let paths = [std::env::var_os("PULSE_COOKIE").map(PathBuf::from), home.map(|h| h.join(".config/pulse/cookie"))];
    for path in paths.into_iter().flatten() {
        if let Ok(bytes) = std::fs::read(path)
            && bytes.len() == 256
        {
            return bytes;
        }
    }
    vec![0; 256]
}

fn broken(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

impl Pulse {
    /// Connects and says hello as [app_name].
    pub fn connect(app_name: &str) -> io::Result<Pulse> {
        let path = socket_path().ok_or_else(|| broken("no sound server socket"))?;
        let socket = UnixStream::connect(path)?;
        let mut pulse = Pulse { socket, tag: 0, inbox: Vec::with_capacity(4096), events: VecDeque::new(), channel: None, done_tags: Vec::new() };
        let mut auth = Tags::new();
        auth.u32(VERSION).arbitrary(&cookie());
        let mut reply = pulse.call(AUTH, auth)?;
        let server_version = reply.u32()? & 0xffff;
        if server_version < 13 {
            return Err(broken(format!("sound server protocol {server_version} is too old")));
        }
        let mut name = Tags::new();
        let pid = std::process::id().to_string();
        let binary = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
        name.proplist(&[
            ("application.name", app_name),
            ("application.process.id", &pid),
            ("application.process.binary", &binary),
            ("application.icon_name", "zotify-desktop"),
        ]);
        pulse.call(SET_CLIENT_NAME, name)?;
        Ok(pulse)
    }

    /// The socket, to wait on with poll.
    pub fn fd(&self) -> RawFd {
        self.socket.as_raw_fd()
    }

    /// Opens the playback stream: stereo float at [rate], [sizes] as the buffer, [paused] to
    /// start corked. Replaces any stream open before. Returns how many bytes to send now.
    pub fn open_stream(&mut self, rate: u32, sizes: BufferSizes, paused: bool, media_name: &str) -> io::Result<usize> {
        self.close_stream();
        let mut t = Tags::new();
        t.sample_spec(SAMPLE_FLOAT32LE, 2, rate)
            .channel_map(&[CHANNEL_FRONT_LEFT, CHANNEL_FRONT_RIGHT])
            .u32(NO_INDEX)
            .null_string()
            .u32(u32::MAX)
            .boolean(paused)
            .u32(sizes.target)
            .u32(sizes.prebuffer)
            .u32(sizes.min_request)
            .u32(0)
            .cvolume(&[VOLUME_NORM, VOLUME_NORM]);
        // Version 12: no_remap, no_remix, fix_format, fix_rate, fix_channels, no_move, variable_rate.
        for _ in 0..7 {
            t.boolean(false);
        }
        // 13: start muted, adjust latency (the device keeps up with the buffer asked for), properties.
        t.boolean(false).boolean(true).proplist(&[("media.name", media_name), ("media.role", "music")]);
        // 14: volume set, early requests. 15: muted set, don't inhibit suspend, fail on suspend.
        t.boolean(false).boolean(false).boolean(false).boolean(false).boolean(false);
        // 17: relative volume. 18: passthrough. 21: no extra formats.
        t.boolean(false).boolean(false).u8(0);
        let mut reply = self.call(CREATE_PLAYBACK_STREAM, t)?;
        let channel = reply.u32()?;
        let _sink_input = reply.u32()?;
        let missing = reply.u32()? as usize;
        self.channel = Some(channel);
        Ok(missing)
    }

    pub fn has_stream(&self) -> bool {
        self.channel.is_some()
    }

    pub fn close_stream(&mut self) {
        let Some(channel) = self.channel.take() else { return };
        let mut t = Tags::new();
        t.u32(channel);
        let _ = self.call(DELETE_PLAYBACK_STREAM, t);
        self.events.clear();
    }

    fn stream_command(&mut self, command: u32, extra: Option<bool>) -> io::Result<()> {
        let channel = self.channel.ok_or_else(|| broken("no stream"))?;
        let mut t = Tags::new();
        t.u32(channel);
        if let Some(on) = extra {
            t.boolean(on);
        }
        self.call(command, t).map(|_| ())
    }

    /// Pauses (true) or resumes the stream; what's queued stays.
    pub fn cork(&mut self, paused: bool) -> io::Result<()> {
        self.stream_command(CORK_PLAYBACK_STREAM, Some(paused))
    }

    /// Drops everything queued; the next audio sent plays next. The server then asks for a
    /// whole buffer (less what it asked for before and hasn't had: that is still owed).
    pub fn flush(&mut self) -> io::Result<()> {
        self.stream_command(FLUSH_PLAYBACK_STREAM, None)
    }

    /// Asks for a reply once everything queued has played. Returns the tag the reply carries
    /// (see [Pulse::drained]); doesn't wait.
    pub fn start_drain(&mut self) -> io::Result<u32> {
        let channel = self.channel.ok_or_else(|| broken("no stream"))?;
        let mut t = Tags::new();
        t.u32(channel);
        self.send_command(DRAIN_PLAYBACK_STREAM, t)
    }

    /// Where playback is.
    pub fn timing(&mut self) -> io::Result<Timing> {
        let channel = self.channel.ok_or_else(|| broken("no stream"))?;
        let mut t = Tags::new();
        t.u32(channel).timeval(std::time::SystemTime::now());
        let mut reply = self.call(GET_PLAYBACK_LATENCY, t)?;
        let at = Instant::now();
        let sink = reply.u64()?;
        let _source = reply.u64()?;
        let playing = reply.boolean()?;
        // When it asked and when the server answered: not needed.
        reply.timeval()?;
        reply.timeval()?;
        let write_index = reply.i64()?;
        let read_index = reply.i64()?;
        Ok(Timing { read_index, write_index, sink_latency: Duration::from_micros(sink), playing, at })
    }

    /// Sends audio after what was sent before.
    pub fn write(&mut self, samples: &[u8]) -> io::Result<()> {
        self.write_at(samples, SEEK_RELATIVE, 0)
    }

    /// Sends audio to stream index [index], replacing what was queued from there on (the
    /// stream continues after it).
    pub fn write_at_index(&mut self, samples: &[u8], index: i64) -> io::Result<()> {
        self.write_at(samples, SEEK_ABSOLUTE, index)
    }

    fn write_at(&mut self, samples: &[u8], seek: u32, offset: i64) -> io::Result<()> {
        let channel = self.channel.ok_or_else(|| broken("no stream"))?;
        if samples.is_empty() {
            return Ok(());
        }
        let mut header = [0u8; 20];
        header[0..4].copy_from_slice(&(samples.len() as u32).to_be_bytes());
        header[4..8].copy_from_slice(&channel.to_be_bytes());
        header[8..12].copy_from_slice(&((offset as u64 >> 32) as u32).to_be_bytes());
        header[12..16].copy_from_slice(&(offset as u64 as u32).to_be_bytes());
        header[16..20].copy_from_slice(&seek.to_be_bytes());
        self.socket.write_all(&header)?;
        self.socket.write_all(samples)
    }

    /// What the server has sent on its own, oldest first, reading what's waiting on the socket
    /// without blocking. Err: the connection is gone.
    pub fn events(&mut self) -> io::Result<Vec<Event>> {
        self.read_waiting()?;
        while let Some(packet) = self.next_packet()? {
            self.handle_unasked(packet)?;
        }
        Ok(self.events.drain(..).collect())
    }

    /// Whether the reply to a drain started with [start_drain] has come (it arrives with
    /// [events]: the tag is kept until asked for).
    pub fn drained(&mut self, tag: u32) -> bool {
        if let Some(i) = self.done_tags.iter().position(|t| *t == tag) {
            self.done_tags.swap_remove(i);
            true
        } else {
            false
        }
    }

    fn send_command(&mut self, command: u32, body: Tags) -> io::Result<u32> {
        self.tag = self.tag.wrapping_add(1) & 0x7fff_ffff;
        let tag = self.tag;
        let mut head = Tags::new();
        head.u32(command).u32(tag);
        let length = head.bytes.len() + body.bytes.len();
        let mut packet = Vec::with_capacity(20 + length);
        packet.extend_from_slice(&(length as u32).to_be_bytes());
        packet.extend_from_slice(&COMMAND_CHANNEL.to_be_bytes());
        packet.extend_from_slice(&[0; 12]);
        packet.extend_from_slice(&head.bytes);
        packet.extend_from_slice(&body.bytes);
        self.socket.write_all(&packet)?;
        Ok(tag)
    }

    /// Sends a command and waits for its reply (anything else arriving meanwhile is kept).
    fn call(&mut self, command: u32, body: Tags) -> io::Result<Reader> {
        let tag = self.send_command(command, body)?;
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            while let Some(packet) = self.next_packet()? {
                let mut reader = Reader::new(packet);
                let (kind, got) = (reader.u32()?, reader.u32()?);
                if got == tag && (kind == REPLY || kind == ERROR) {
                    if kind == ERROR {
                        let code = reader.u32().unwrap_or(0);
                        return Err(broken(format!("sound server refused (error {code})")));
                    }
                    return Ok(reader);
                }
                self.handle_unasked(reader.into_packet())?;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "sound server didn't answer"));
            }
            self.socket.set_read_timeout(Some(left))?;
            let mut buf = [0u8; 4096];
            let n = match self.socket.read(&mut buf) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "sound server closed the connection")),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "sound server didn't answer"));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            self.inbox.extend_from_slice(&buf[..n]);
        }
    }

    fn read_waiting(&mut self) -> io::Result<()> {
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: a valid socket and a buffer of the given length.
            let n = unsafe { libc::recv(self.socket.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
            if n > 0 {
                self.inbox.extend_from_slice(&buf[..n as usize]);
                continue;
            }
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "sound server closed the connection"));
            }
            let e = io::Error::last_os_error();
            return match e.kind() {
                io::ErrorKind::WouldBlock => Ok(()),
                io::ErrorKind::Interrupted => continue,
                _ => Err(e),
            };
        }
    }

    /// The next whole command packet in the inbox (audio packets never come to a playback
    /// client; any that did would be skipped).
    fn next_packet(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            if self.inbox.len() < 20 {
                return Ok(None);
            }
            let length = u32::from_be_bytes(self.inbox[0..4].try_into().unwrap_or_default()) as usize;
            if length > 16 * 1024 * 1024 {
                return Err(broken("sound server sent a packet too big"));
            }
            if self.inbox.len() < 20 + length {
                return Ok(None);
            }
            let channel = u32::from_be_bytes(self.inbox[4..8].try_into().unwrap_or_default());
            let packet = self.inbox[20..20 + length].to_vec();
            self.inbox.drain(..20 + length);
            if channel == COMMAND_CHANNEL {
                return Ok(Some(packet));
            }
        }
    }

    fn handle_unasked(&mut self, packet: Vec<u8>) -> io::Result<()> {
        let mut reader = Reader::new(packet);
        let (command, tag) = (reader.u32()?, reader.u32()?);
        let ours = |reader: &mut Reader, channel: Option<u32>| reader.u32().ok().is_some_and(|c| Some(c) == channel);
        match command {
            REQUEST if ours(&mut reader, self.channel) => {
                let bytes = reader.u32()? as usize;
                self.events.push_back(Event::Request(bytes));
            }
            UNDERFLOW if ours(&mut reader, self.channel) => self.events.push_back(Event::Underflow),
            STARTED if ours(&mut reader, self.channel) => self.events.push_back(Event::Started),
            PLAYBACK_STREAM_KILLED if ours(&mut reader, self.channel) => {
                self.channel = None;
                self.events.push_back(Event::Killed);
            }
            REPLY | ERROR => {
                // Only drains are left unwaited; anything older than a few is stale.
                if self.done_tags.len() >= 8 {
                    self.done_tags.remove(0);
                }
                self.done_tags.push(tag);
            }
            _ => {}
        }
        Ok(())
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        // Closing the socket ends the stream and the client on the server's side.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}

/// A "tagstruct": every value is a type byte, then the value, big endian.
struct Tags {
    bytes: Vec<u8>,
}

impl Tags {
    fn new() -> Tags {
        Tags { bytes: Vec::with_capacity(128) }
    }

    fn u8(&mut self, v: u8) -> &mut Self {
        self.bytes.extend_from_slice(&[b'B', v]);
        self
    }

    fn u32(&mut self, v: u32) -> &mut Self {
        self.bytes.push(b'L');
        self.bytes.extend_from_slice(&v.to_be_bytes());
        self
    }

    fn boolean(&mut self, v: bool) -> &mut Self {
        self.bytes.push(if v { b'1' } else { b'0' });
        self
    }

    fn string(&mut self, v: &str) -> &mut Self {
        self.bytes.push(b't');
        self.bytes.extend(v.bytes().filter(|b| *b != 0));
        self.bytes.push(0);
        self
    }

    fn null_string(&mut self) -> &mut Self {
        self.bytes.push(b'N');
        self
    }

    fn arbitrary(&mut self, data: &[u8]) -> &mut Self {
        self.bytes.push(b'x');
        self.bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        self.bytes.extend_from_slice(data);
        self
    }

    fn sample_spec(&mut self, format: u8, channels: u8, rate: u32) -> &mut Self {
        self.bytes.extend_from_slice(&[b'a', format, channels]);
        self.bytes.extend_from_slice(&rate.to_be_bytes());
        self
    }

    fn channel_map(&mut self, positions: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(&[b'm', positions.len() as u8]);
        self.bytes.extend_from_slice(positions);
        self
    }

    fn cvolume(&mut self, volumes: &[u32]) -> &mut Self {
        self.bytes.extend_from_slice(&[b'v', volumes.len() as u8]);
        for v in volumes {
            self.bytes.extend_from_slice(&v.to_be_bytes());
        }
        self
    }

    fn timeval(&mut self, at: std::time::SystemTime) -> &mut Self {
        let since = at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        self.bytes.push(b'T');
        self.bytes.extend_from_slice(&(since.as_secs() as u32).to_be_bytes());
        self.bytes.extend_from_slice(&since.subsec_micros().to_be_bytes());
        self
    }

    /// Text properties: each a key, then the value's length and bytes (with its NUL), then a
    /// null string to end.
    fn proplist(&mut self, properties: &[(&str, &str)]) -> &mut Self {
        self.bytes.push(b'P');
        for (key, value) in properties {
            let mut data: Vec<u8> = value.bytes().filter(|b| *b != 0).collect();
            data.push(0);
            self.string(key);
            self.u32(data.len() as u32);
            self.arbitrary(&data);
        }
        self.null_string()
    }
}

struct Reader {
    packet: Vec<u8>,
    at: usize,
}

impl Reader {
    fn new(packet: Vec<u8>) -> Reader {
        Reader { packet, at: 0 }
    }

    fn into_packet(self) -> Vec<u8> {
        self.packet
    }

    fn take(&mut self, tag: &[u8], n: usize) -> io::Result<&[u8]> {
        let got = *self.packet.get(self.at).ok_or_else(|| broken("sound server reply too short"))?;
        if !tag.contains(&got) {
            return Err(broken(format!("sound server reply: expected {:?}, got {:?}", tag.iter().map(|b| *b as char).collect::<String>(), got as char)));
        }
        let start = self.at + 1;
        let end = start + n;
        if end > self.packet.len() {
            return Err(broken("sound server reply too short"));
        }
        self.at = end;
        Ok(&self.packet[start..end])
    }

    fn u32(&mut self) -> io::Result<u32> {
        let b = self.take(b"L", 4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> io::Result<u64> {
        let b = self.take(b"RU", 8)?;
        Ok(u64::from_be_bytes(b.try_into().unwrap_or_default()))
    }

    fn i64(&mut self) -> io::Result<i64> {
        let b = self.take(b"r", 8)?;
        Ok(i64::from_be_bytes(b.try_into().unwrap_or_default()))
    }

    fn boolean(&mut self) -> io::Result<bool> {
        let b = *self.packet.get(self.at).ok_or_else(|| broken("sound server reply too short"))?;
        match b {
            b'1' | b'0' => {
                self.at += 1;
                Ok(b == b'1')
            }
            _ => Err(broken("sound server reply: expected a boolean")),
        }
    }

    fn timeval(&mut self) -> io::Result<()> {
        self.take(b"T", 8).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_written_as_the_protocol_has_them() {
        let mut t = Tags::new();
        t.u32(0x01020304).boolean(true).string("ab").null_string().sample_spec(SAMPLE_FLOAT32LE, 2, 48000);
        assert_eq!(t.bytes, [b'L', 1, 2, 3, 4, b'1', b't', b'a', b'b', 0, b'N', b'a', 5, 2, 0, 0, 0xbb, 0x80]);
        let mut p = Tags::new();
        p.proplist(&[("k", "v")]);
        assert_eq!(p.bytes, [b'P', b't', b'k', 0, b'L', 0, 0, 0, 2, b'x', 0, 0, 0, 2, b'v', 0, b'N']);
    }

    #[test]
    fn replies_are_read_back() {
        let mut r = Reader::new(vec![b'L', 0, 0, 0, 7, b'0', b'U', 0, 0, 0, 0, 0, 0, 1, 0, b'r', 255, 255, 255, 255, 255, 255, 255, 254]);
        assert_eq!(r.u32().unwrap(), 7);
        assert!(!r.boolean().unwrap());
        assert_eq!(r.u64().unwrap(), 256);
        assert_eq!(r.i64().unwrap(), -2);
        assert!(r.u32().is_err());
    }
}
