//! Where Zotify keeps its files, following the XDG base directories: settings and login in
//! ~/.config/zotify-desktop, the queue in ~/.local/state/zotify-desktop, covers in
//! ~/.cache/zotify-desktop. Each folder is readable only by you.
//!
//! "zotify-desktop", not "zotify": the Zotify downloader (a different program) uses
//! ~/.config/zotify and the `zotify` command.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The folder name. A build with the `next` feature (made before the switch from the Kotlin
/// app) keeps its own copies under another name, so both never share files.
#[cfg(not(feature = "next"))]
pub const NAME: &str = "zotify-desktop";
#[cfg(feature = "next")]
pub const NAME: &str = "zotify-desktop-next";

/// Test runs can point everything at a folder of their own.
static OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Puts config, state and cache under [base] (tests).
pub fn override_base(base: &Path) {
    let _ = OVERRIDE.set(base.to_path_buf());
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg(variable: &str, fallback: &str, sub: &str) -> PathBuf {
    if let Some(base) = OVERRIDE.get() {
        return private(base.join(sub));
    }
    let base = std::env::var(variable).ok().filter(|v| v.starts_with('/')).map(PathBuf::from).unwrap_or_else(|| home().join(fallback));
    private(base.join(NAME))
}

pub fn config() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| xdg("XDG_CONFIG_HOME", ".config", "config")).clone()
}

pub fn state() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| xdg("XDG_STATE_HOME", ".local/state", "state")).clone()
}

pub fn cache() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| xdg("XDG_CACHE_HOME", ".cache", "cache")).clone()
}

fn private(dir: PathBuf) -> PathBuf {
    let _ = fs::create_dir_all(&dir);
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    dir
}

/// Makes [file] readable and writable only by you (like an SSH key).
pub fn make_private(file: &Path) {
    let _ = fs::set_permissions(file, fs::Permissions::from_mode(0o600));
}

/// Writes to a temporary file first, then renames it, so a crash mid-write never leaves a
/// broken file. The file is private (0600).
pub fn write_atomic(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = file.with_file_name(format!("{name}.tmp"));
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut out = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temp)?;
        out.write_all(bytes)?;
    }
    fs::rename(&temp, file)
}
