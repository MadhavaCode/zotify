//! Encrypts the saved password, so it's never on disk in plain text.
//!
//! The key is a random file in ~/.config/zotify-desktop that only you can read
//! (AES-256-GCM, a 12-byte IV in front, base64). The same format as the Kotlin app's, so
//! either app can read what the other saved.

use std::fs;
use std::path::PathBuf;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::data::api::random_bytes;
use crate::dirs;

const IV_SIZE: usize = 12;

fn key_file() -> PathBuf {
    dirs::config().join("key")
}

pub fn encrypt(plain: &str) -> Option<String> {
    let key = key()?;
    let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
    let mut iv = [0u8; IV_SIZE];
    random_bytes(&mut iv);
    let nonce = Nonce::<Aes256Gcm>::try_from(&iv[..]).ok()?;
    let encrypted = cipher.encrypt(&nonce, plain.as_bytes()).ok()?;
    let mut out = iv.to_vec();
    out.extend_from_slice(&encrypted);
    Some(STANDARD.encode(out))
}

/// None if the data can't be decrypted (e.g. the key file was deleted).
pub fn decrypt(stored: &str) -> Option<String> {
    let bytes = STANDARD.decode(stored).ok()?;
    if bytes.len() < IV_SIZE {
        return None;
    }
    let key = existing_key()?;
    let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
    let nonce = Nonce::<Aes256Gcm>::try_from(&bytes[..IV_SIZE]).ok()?;
    let plain = cipher.decrypt(&nonce, &bytes[IV_SIZE..]).ok()?;
    String::from_utf8(plain).ok()
}

fn existing_key() -> Option<Vec<u8>> {
    let file = key_file();
    if !file.is_file() {
        return None;
    }
    fs::read(file).ok().filter(|k| k.len() == 32)
}

fn key() -> Option<Vec<u8>> {
    if let Some(key) = existing_key() {
        return Some(key);
    }
    let mut bytes = [0u8; 32];
    random_bytes(&mut bytes);
    dirs::write_atomic(&key_file(), &bytes).ok()?;
    Some(bytes.to_vec())
}
