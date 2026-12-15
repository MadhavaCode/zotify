//! MP3 decoding with libmpg123 (loaded at run time; it needs nothing but the C library). Used in
//! feed mode: Zotify hands it the song's bytes as they come, and it never reads or waits by
//! itself, so the audio thread is never stuck on the network.

use std::ffi::{CStr, c_char, c_double, c_int, c_long, c_uchar, c_void};
use std::sync::{Arc, OnceLock};

use super::codec::Decoded;

type Handle = *mut c_void;

const OK: c_int = 0;
const DONE: c_int = -12;
const NEW_FORMAT: c_int = -11;
const NEED_MORE: c_int = -10;

// enum mpg123_parms
const ADD_FLAGS: c_int = 2;
const REMOVE_FLAGS: c_int = 13;
// enum mpg123_param_flags
const FORCE_STEREO: c_long = 0x8;
const QUIET: c_long = 0x20;
const GAPLESS: c_long = 0x40;
const FUZZY: c_long = 0x200;
const SKIP_ID3V2: c_long = 0x2000;

const STEREO: c_int = 2;
const ENC_FLOAT_32: c_int = 0x200;

/// The sample rates an MP3 can have.
const RATES: [c_long; 9] = [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];

struct Lib {
    _library: libloading::Library,
    new: unsafe extern "C" fn(*const c_char, *mut c_int) -> Handle,
    delete: unsafe extern "C" fn(Handle),
    param2: unsafe extern "C" fn(Handle, c_int, c_long, c_double) -> c_int,
    format_none: unsafe extern "C" fn(Handle) -> c_int,
    format: unsafe extern "C" fn(Handle, c_long, c_int, c_int) -> c_int,
    open_feed: unsafe extern "C" fn(Handle) -> c_int,
    close: unsafe extern "C" fn(Handle) -> c_int,
    feed: unsafe extern "C" fn(Handle, *const c_uchar, usize) -> c_int,
    read: unsafe extern "C" fn(Handle, *mut c_void, usize, *mut usize) -> c_int,
    getformat: unsafe extern "C" fn(Handle, *mut c_long, *mut c_int, *mut c_int) -> c_int,
    feedseek64: unsafe extern "C" fn(Handle, i64, c_int, *mut i64) -> i64,
    length64: unsafe extern "C" fn(Handle) -> i64,
    set_filesize64: unsafe extern "C" fn(Handle, i64) -> c_int,
    plain_strerror: unsafe extern "C" fn(c_int) -> *const c_char,
    strerror: unsafe extern "C" fn(Handle) -> *const c_char,
}

// SAFETY: plain C functions; each decoder handle is used by one thread at a time.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

/// The loaded library, shared by every decoder: unloaded once this and every decoder are gone.
pub struct Mpg123 {
    lib: Arc<Lib>,
}

static INIT: OnceLock<()> = OnceLock::new();

impl Mpg123 {
    pub fn load() -> Result<Mpg123, String> {
        // SAFETY: loading libmpg123 runs its initialisers, which have no preconditions.
        let library = unsafe { libloading::Library::new("libmpg123.so.0") }.map_err(|e| format!("libmpg123 not found: {e}"))?;
        // SAFETY: each symbol is looked up by its C name with its exact C signature from
        // mpg123.h (the 64-bit portable API, mpg123 1.33+).
        let lib = unsafe {
            macro_rules! sym {
                ($name:literal) => {
                    *library.get($name).map_err(|e| format!("libmpg123 too old ({e})"))?
                };
            }
            let init: unsafe extern "C" fn() -> c_int = sym!(b"mpg123_init\0");
            INIT.get_or_init(|| {
                init();
            });
            Lib {
                new: sym!(b"mpg123_new\0"),
                delete: sym!(b"mpg123_delete\0"),
                param2: sym!(b"mpg123_param2\0"),
                format_none: sym!(b"mpg123_format_none\0"),
                format: sym!(b"mpg123_format\0"),
                open_feed: sym!(b"mpg123_open_feed\0"),
                close: sym!(b"mpg123_close\0"),
                feed: sym!(b"mpg123_feed\0"),
                read: sym!(b"mpg123_read\0"),
                getformat: sym!(b"mpg123_getformat\0"),
                feedseek64: sym!(b"mpg123_feedseek64\0"),
                length64: sym!(b"mpg123_length64\0"),
                set_filesize64: sym!(b"mpg123_set_filesize64\0"),
                plain_strerror: sym!(b"mpg123_plain_strerror\0"),
                strerror: sym!(b"mpg123_strerror\0"),
                _library: library,
            }
        };
        Ok(Mpg123 { lib: Arc::new(lib) })
    }

    /// A decoder for one song.
    pub fn decoder(&self) -> Result<Decoder, String> {
        let lib = self.lib.clone();
        let mut error: c_int = 0;
        // SAFETY: a null decoder name picks the default; error receives the code.
        let handle = unsafe { (lib.new)(std::ptr::null(), &mut error) };
        if handle.is_null() {
            // SAFETY: returns a static string for any code.
            return Err(unsafe { CStr::from_ptr((lib.plain_strerror)(error)) }.to_string_lossy().into_owned());
        }
        let decoder = Decoder { lib, handle, rate: 0, length: None };
        // SAFETY: a valid handle; the flags and formats are mpg123.h's.
        unsafe {
            (decoder.lib.param2)(handle, ADD_FLAGS, QUIET | GAPLESS | FORCE_STEREO | SKIP_ID3V2, 0.0);
            (decoder.lib.format_none)(handle);
            for rate in RATES {
                (decoder.lib.format)(handle, rate, STEREO, ENC_FLOAT_32);
            }
            if (decoder.lib.open_feed)(handle) != OK {
                return Err(decoder.error());
            }
        }
        Ok(decoder)
    }
}

pub struct Decoder {
    lib: Arc<Lib>,
    handle: Handle,
    rate: u32,
    length: Option<i64>,
}

// SAFETY: a decoder is only ever used by the thread that owns it (moved, never shared).
unsafe impl Send for Decoder {}

impl Decoder {
    fn error(&self) -> String {
        // SAFETY: a valid handle; the string is mpg123's own, copied at once.
        unsafe { CStr::from_ptr((self.lib.strerror)(self.handle)) }.to_string_lossy().into_owned()
    }

    /// The song's length in bytes (helps it tell the song's length when the song doesn't).
    pub fn set_size(&mut self, bytes: u64) {
        // SAFETY: a valid handle.
        unsafe { (self.lib.set_filesize64)(self.handle, bytes as i64) };
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), String> {
        // SAFETY: a valid handle; mpg123 copies the bytes.
        if unsafe { (self.lib.feed)(self.handle, bytes.as_ptr(), bytes.len()) } != OK {
            return Err(self.error());
        }
        Ok(())
    }

    /// Decodes into [out] (interleaved stereo float samples).
    pub fn decode(&mut self, out: &mut [f32]) -> Result<Decoded, String> {
        let mut done: usize = 0;
        // SAFETY: a valid handle and an output buffer of the given size in bytes.
        let result = unsafe { (self.lib.read)(self.handle, out.as_mut_ptr().cast(), std::mem::size_of_val(out), &mut done) };
        match result {
            OK => Ok(Decoded::Samples(done)),
            NEED_MORE if done > 0 => Ok(Decoded::Samples(done)),
            NEED_MORE => Ok(Decoded::NeedMore),
            DONE if done > 0 => Ok(Decoded::Samples(done)),
            DONE => Ok(Decoded::Done),
            NEW_FORMAT => {
                let (mut rate, mut channels, mut encoding): (c_long, c_int, c_int) = (0, 0, 0);
                // SAFETY: a valid handle and three out-values.
                unsafe { (self.lib.getformat)(self.handle, &mut rate, &mut channels, &mut encoding) };
                if channels != STEREO || encoding != ENC_FLOAT_32 || rate <= 0 {
                    return Err(format!("unexpected format ({rate} Hz, {channels} channels, encoding {encoding:#x})"));
                }
                self.rate = rate as u32;
                // SAFETY: a valid handle.
                let length = unsafe { (self.lib.length64)(self.handle) };
                self.length = (length > 0).then_some(length);
                Ok(Decoded::NewFormat)
            }
            _ => Err(self.error()),
        }
    }

    /// Samples per second, once the format is known.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The song's length in sample frames, if known.
    pub fn length(&self) -> Option<i64> {
        self.length
    }

    /// Gets ready to go on from sample frame [frame]: returns the byte of the song to feed
    /// from next. [guess]: when the parts between aren't here yet, guess the byte from the
    /// song's table of contents or bitrate instead of reading through to it (exact for a
    /// steady bitrate, within a frame or so otherwise).
    pub fn seek(&mut self, frame: i64, guess: bool) -> Result<u64, String> {
        let mut input: i64 = 0;
        // SAFETY: a valid handle and an out-value.
        let result = unsafe {
            if guess {
                (self.lib.param2)(self.handle, ADD_FLAGS, FUZZY, 0.0);
            }
            let result = (self.lib.feedseek64)(self.handle, frame.max(0), libc::SEEK_SET, &mut input);
            if guess {
                (self.lib.param2)(self.handle, REMOVE_FLAGS, FUZZY, 0.0);
            }
            result
        };
        if result < 0 {
            return Err(self.error());
        }
        Ok(input.max(0) as u64)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: a valid handle, closed and deleted exactly once.
        unsafe {
            (self.lib.close)(self.handle);
            (self.lib.delete)(self.handle);
        }
    }
}
