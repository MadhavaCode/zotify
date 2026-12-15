//! The decoders Zotify's own player has, behind one face: MP3 ([super::mpg123]) and Opus in
//! Ogg ([super::opus]). Each library is loaded the first time a song needs it, so a library
//! of Opus songs never loads libmpg123, and the other way round.

use std::cell::OnceCell;

use super::mpg123::{self, Mpg123};
use super::opus::{self, Opus};

/// What a call to [Codec::decode] gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoded {
    /// This many bytes of samples were written.
    Samples(usize),
    /// The format is known now (or changed): see [Codec::rate].
    NewFormat,
    /// Give it more of the song ([Codec::feed]).
    NeedMore,
    /// Give it the song from this byte on instead (seeking reads a few places first).
    FeedFrom(u64),
    /// The song is over.
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Mp3,
    Opus,
}

/// The format a song's first bytes say it is (None: neither, or not enough bytes yet).
pub fn format_of(head: &[u8]) -> Option<Format> {
    if head.starts_with(b"OggS") {
        return Some(Format::Opus);
    }
    // An MP3 starts with its tag (ID3) or straight with a frame (11 bits set: the frame sync).
    if head.starts_with(b"ID3") || (head.len() >= 2 && head[0] == 0xff && head[1] & 0xe0 == 0xe0) {
        return Some(Format::Mp3);
    }
    None
}

/// The libraries, loaded when first needed (by the audio thread, which owns this: they're let
/// go when it ends).
#[derive(Default)]
pub struct Codecs {
    mp3: OnceCell<Result<Mpg123, String>>,
    opus: OnceCell<Result<Opus, String>>,
}

impl Codecs {
    pub fn decoder(&self, format: Format) -> Result<Codec, String> {
        match format {
            Format::Mp3 => {
                let lib = self.mp3.get_or_init(Mpg123::load).as_ref().map_err(Clone::clone)?;
                lib.decoder().map(Codec::Mp3)
            }
            Format::Opus => {
                let lib = self.opus.get_or_init(Opus::load).as_ref().map_err(Clone::clone)?;
                lib.decoder().map(|d| Codec::Opus(Box::new(d)))
            }
        }
    }
}

pub enum Codec {
    Mp3(mpg123::Decoder),
    Opus(Box<opus::Decoder>),
}

impl Codec {
    /// The song's length in bytes.
    pub fn set_size(&mut self, bytes: u64) {
        match self {
            Codec::Mp3(d) => d.set_size(bytes),
            Codec::Opus(d) => d.set_size(bytes),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self {
            Codec::Mp3(d) => d.feed(bytes),
            Codec::Opus(d) => {
                d.feed(bytes);
                Ok(())
            }
        }
    }

    /// Decodes into [out] (interleaved stereo float samples).
    pub fn decode(&mut self, out: &mut [f32]) -> Result<Decoded, String> {
        match self {
            Codec::Mp3(d) => d.decode(out),
            Codec::Opus(d) => d.decode(out),
        }
    }

    pub fn rate(&self) -> u32 {
        match self {
            Codec::Mp3(d) => d.rate(),
            Codec::Opus(d) => d.rate(),
        }
    }

    /// The song's length in sample frames, if known.
    pub fn length(&self) -> Option<i64> {
        match self {
            Codec::Mp3(d) => d.length(),
            Codec::Opus(d) => d.length(),
        }
    }

    /// Gets ready to go on from sample frame [frame]: returns the byte to feed from next.
    /// [guess] (MP3): guess the byte instead of reading through to it.
    pub fn seek(&mut self, frame: i64, guess: bool) -> Result<u64, String> {
        match self {
            Codec::Mp3(d) => d.seek(frame, guess),
            Codec::Opus(d) => d.seek(frame),
        }
    }

    /// The song's bytes ran out: where to feed from instead (a seek that read past the end),
    /// or None: it is over.
    pub fn input_ended(&mut self) -> Option<u64> {
        match self {
            Codec::Mp3(_) => None,
            Codec::Opus(d) => d.input_ended(),
        }
    }

    /// How many of the song's last bytes it needs to know its length (None: it doesn't).
    pub fn end_bytes_wanted(&self) -> Option<u64> {
        match self {
            Codec::Mp3(_) => None,
            Codec::Opus(d) => d.end_bytes_wanted(),
        }
    }

    /// The song's last bytes, for its length.
    pub fn learn_end(&mut self, bytes: &[u8]) {
        if let Codec::Opus(d) = self {
            d.learn_end(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_told_apart_by_their_first_bytes() {
        assert_eq!(format_of(b"ID3\x03"), Some(Format::Mp3));
        assert_eq!(format_of(&[0xff, 0xfb, 0x90, 0x64]), Some(Format::Mp3));
        assert_eq!(format_of(b"OggS"), Some(Format::Opus));
        assert_eq!(format_of(b"fLaC"), None);
        assert_eq!(format_of(b"RIFF"), None);
        assert_eq!(format_of(&[0, 0, 0, 0x20]), None);
        assert_eq!(format_of(b""), None);
    }
}
