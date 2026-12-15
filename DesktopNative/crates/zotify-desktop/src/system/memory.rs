//! Hands memory back to the system while Zotify sits in the background (window closed, nothing
//! playing): the allocator's free pages, and the program's own code and the libraries' code,
//! which the kernel keeps in its file cache anyway. Nothing is lost: code pages come back from
//! that cache (a page fault each, microseconds) the moment they're used again.

use std::fs;
use std::sync::OnceLock;

/// The files mapped when the program started (it and the libraries it was linked with): they
/// stay mapped until it ends, whatever is loaded or unloaded later.
static LASTING: OnceLock<Vec<String>> = OnceLock::new();

/// Notes what's mapped now as lasting: call first thing in main, before any library is loaded
/// at run time.
pub fn note_lasting_mappings() {
    LASTING.get_or_init(|| {
        let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let mut paths: Vec<String> = maps
            .lines()
            .filter_map(|line| line.split_whitespace().nth(5).map(str::to_string))
            // Code only: the program and shared libraries (not the loader's cache, which it may
            // unmap).
            .filter(|path| path.starts_with('/') && !path.starts_with("/etc/") && !path.ends_with("(deleted)"))
            .collect();
        paths.sort();
        paths.dedup();
        paths
    });
}

/// Which mappings [release] may let go of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every clean read-only file mapping: only when no other thread can be loading or
    /// unloading a library (it could map something else at that address between the listing
    /// and the release).
    All,
    /// Only the program's and its linked libraries' ([note_lasting_mappings]): safe any time.
    Lasting,
}

/// How much went back (kB), for logs and tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct Released {
    pub file_kb: u64,
    pub mappings: u32,
}

/// Frees what the allocator holds unused, then lets go of every read-only, file-backed mapping
/// of this process that was never written (code and constants of the program and libraries).
/// Only such pages: they're the file's own bytes, so dropping them from the process changes
/// nothing; anything ever written (relocated data, variables) is anonymous and left alone.
pub fn release(scope: Scope) -> Released {
    super::libc::trim_memory();
    let mut released = Released::default();
    let Ok(smaps) = fs::read_to_string("/proc/self/smaps") else {
        return released;
    };
    let lasting = LASTING.get().map(Vec::as_slice).unwrap_or(&[]);
    for (range, rss, anonymous, path) in clean_file_mappings(&smaps) {
        if rss == 0 || anonymous != 0 {
            continue;
        }
        if scope == Scope::Lasting && lasting.binary_search(&path).is_err() {
            continue;
        }
        // SAFETY: a range of our own address space that /proc just listed as a private,
        // read-only, file-backed mapping with no anonymous (written) pages: MADV_DONTNEED only
        // drops those pages from our page tables, and the next access reads them again from
        // the file (its page cache), unchanged.
        let done = unsafe { libc::madvise(range.0 as *mut libc::c_void, range.1 - range.0, libc::MADV_DONTNEED) };
        if done == 0 {
            released.file_kb += rss;
            released.mappings += 1;
        }
    }
    released
}

/// This process's anonymous memory in RAM (kB: heap, stacks, buffers), None if unknown.
pub fn anon_kb() -> Option<u64> {
    status_field(&fs::read_to_string("/proc/self/status").ok()?, "RssAnon:")
}

/// A "Name:   123 kB" line's number from /proc/…/status.
fn status_field(status: &str, name: &str) -> Option<u64> {
    status.lines().find_map(|line| line.strip_prefix(name))?.split_whitespace().next()?.parse().ok()
}

/// Private read-only mappings of real files: ((start, end), resident kB, anonymous kB, path).
fn clean_file_mappings(smaps: &str) -> Vec<((usize, usize), u64, u64, String)> {
    let mut found = Vec::new();
    let mut current: Option<((usize, usize), u64, u64, String)> = None;
    for line in smaps.lines() {
        if let Some(mapping) = mapping_header(line) {
            if let Some(done) = current.take() {
                found.push(done);
            }
            current = mapping.map(|(range, path)| (range, 0, 0, path));
        } else if let Some(c) = current.as_mut() {
            if let Some(kb) = field_kb(line, "Rss:") {
                c.1 = kb;
            } else if let Some(kb) = field_kb(line, "Anonymous:") {
                c.2 = kb;
            }
        }
    }
    found.extend(current);
    found
}

/// A mapping's first line: Some(Some(range)) if it's one to release, Some(None) for any other
/// mapping, None for a field line.
fn mapping_header(line: &str) -> Option<Option<((usize, usize), String)>> {
    let mut parts = line.split_whitespace();
    let range = parts.next()?;
    let (start, end) = range.split_once('-')?;
    let (Ok(start), Ok(end)) = (usize::from_str_radix(start, 16), usize::from_str_radix(end, 16)) else {
        return None;
    };
    let perms = parts.next()?;
    let (_offset, _device, _inode) = (parts.next()?, parts.next()?, parts.next()?);
    let path: Vec<&str> = parts.collect();
    let path = path.join(" ");
    // Read-only (no w), private (p), from a file that's still there (not [vdso], memfd, a
    // deleted or replaced file).
    let wanted = perms.len() == 4
        && perms.as_bytes()[0] == b'r'
        && perms.as_bytes()[1] == b'-'
        && perms.as_bytes()[3] == b'p'
        && path.starts_with('/')
        && !path.ends_with("(deleted)")
        && !path.starts_with("/memfd:")
        && !path.starts_with("/dev/");
    Some(wanted.then_some(((start, end), path)))
}

fn field_kb(line: &str, name: &str) -> Option<u64> {
    line.strip_prefix(name)?.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMAPS: &str = "\
5629bb2d9000-5629bb35e000 r--p 00000000 103:02 123 /usr/bin/zotify-desktop
Rss:                 532 kB
Anonymous:           528 kB
5629bb35e000-5629bbf00000 r-xp 00085000 103:02 123 /usr/bin/zotify-desktop
Rss:                9000 kB
Anonymous:             0 kB
5629bbf00000-5629bbf10000 rw-p 00c27000 103:02 123 /usr/bin/zotify-desktop
Rss:                  64 kB
Anonymous:            64 kB
7f0af0000000-7f0af06da000 rw-p 00000000 00:00 0
Rss:                4204 kB
Anonymous:          4204 kB
7f0b00000000-7f0b00010000 r--p 00000000 00:01 77 /memfd:pipewire (deleted)
Rss:                  64 kB
Anonymous:             0 kB
7f0b10000000-7f0b10100000 r--p 00000000 103:02 99 /usr/lib/libc.so.6
Rss:                 200 kB
Anonymous:             0 kB
7fff00000000-7fff00002000 r-xp 00000000 00:00 0 [vdso]
Rss:                   8 kB
Anonymous:             0 kB
";

    #[test]
    fn reads_status_fields() {
        let status = "Name:\tzotify-desktop\nVmRSS:\t   15580 kB\nRssAnon:\t   11220 kB\nRssFile:\t    4360 kB\n";
        assert_eq!(status_field(status, "RssAnon:"), Some(11220));
        assert_eq!(status_field(status, "RssFile:"), Some(4360));
        assert_eq!(status_field(status, "RssShmem:"), None);
        assert!(anon_kb().is_some_and(|kb| kb > 0));
    }

    #[test]
    fn only_clean_read_only_file_mappings() {
        let found = clean_file_mappings(SMAPS);
        // The relocated part (written: anonymous pages) is listed but must be skipped by release.
        let found: Vec<_> = found.into_iter().map(|(r, rss, anon, path)| (r, rss, anon, path.rsplit('/').next().unwrap_or("").to_string())).collect();
        assert_eq!(
            found,
            vec![
                ((0x5629bb2d9000, 0x5629bb35e000), 532, 528, "zotify-desktop".to_string()),
                ((0x5629bb35e000, 0x5629bbf00000), 9000, 0, "zotify-desktop".to_string()),
                ((0x7f0b10000000, 0x7f0b10100000), 200, 0, "libc.so.6".to_string()),
            ]
        );
    }

    #[test]
    fn released_pages_read_back_the_same() {
        // A read-only file mapping of our own, released, then read again: the same bytes.
        let path = std::env::temp_dir().join(format!("zotify-memory-test-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64 * 1024).map(|i| (i % 251) as u8).collect();
        fs::write(&path, &bytes).unwrap();
        let file = fs::File::open(&path).unwrap();
        use std::os::fd::AsRawFd;
        // SAFETY: a fresh private read-only mapping of a file we just wrote.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), bytes.len(), libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
        assert_ne!(at, libc::MAP_FAILED);
        // SAFETY: the mapping is bytes.len() long and readable.
        let read = || unsafe { std::slice::from_raw_parts(at as *const u8, bytes.len()) }.to_vec();
        assert_eq!(read(), bytes);
        // Not lasting (mapped after the start): only a release of everything takes it.
        note_lasting_mappings();
        let before = release(Scope::Lasting);
        assert_eq!(read(), bytes);
        let released = release(Scope::All);
        assert!(released.mappings > 0);
        assert_eq!(read(), bytes);
        let _ = before;
        // SAFETY: unmapping what was mapped above.
        unsafe { libc::munmap(at, bytes.len()) };
        let _ = fs::remove_file(path);
    }
}
