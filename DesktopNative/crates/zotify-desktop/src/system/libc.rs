//! The two C library calls the app needs.

/// Gives memory the allocator keeps for reuse back to the system (after the window closes).
pub fn trim_memory() {
    // SAFETY: malloc_trim only walks glibc's own heap; it takes no pointers from us.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Ends the process at once, once everything is saved: no exit handlers (a graphics driver's
/// can hang waiting for a lock another thread holds).
pub fn exit_now(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    // SAFETY: _exit ends the process; nothing runs after it.
    unsafe { libc::_exit(code) }
}
