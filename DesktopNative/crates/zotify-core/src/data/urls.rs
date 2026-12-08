//! URLs for the Subsonic API use a fixed placeholder host. [`crate::data::api::sign`] swaps in
//! the real server and adds fresh auth to every request.
//!
//! Because these URLs never change, image and audio caches can recognize them, and no
//! password token ever ends up stored inside a URL.

pub const HOST: &str = "server.zotify.invalid";
pub const BASE: &str = "http://server.zotify.invalid/rest/";

/// The original file, never transcoded (the server is too slow for that).
pub fn stream(song_id: &str) -> String {
    format!("{BASE}stream?id={}&format=raw", form_encode(song_id))
}

/// [version] changes the address when the picture changes under the same id (a playlist's
/// cover is a collage of its songs), so caches fetch the new one. The server ignores it.
/// Not called "v": that's the API version, which Navidrome reads from the first "v" it finds.
pub fn cover_art(cover_art_id: &str, size: u32, version: Option<&str>) -> String {
    let mut url = format!("{BASE}getCoverArt?id={}&size={size}", form_encode(cover_art_id));
    if let Some(version) = version {
        url.push_str("&rev=");
        url.push_str(&form_encode(version));
    }
    url
}

/// Cover art sizes in pixels. Few sizes = more cache hits.
pub mod cover_size {
    pub const SMALL: u32 = 160;
    pub const LARGE: u32 = 600;
}

/// `java.net.URLEncoder.encode(value, "UTF-8")`: letters, digits and `.-*_` stay, a space
/// becomes `+`, everything else is %XX of its UTF-8 bytes.
pub fn form_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Percent-encodes a query value (everything but unreserved characters).
pub fn query_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'~' | b'_' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
