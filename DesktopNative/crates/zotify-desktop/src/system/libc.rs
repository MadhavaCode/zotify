//! The C library calls the app needs.

/// At most two malloc arenas. glibc gives threads arenas of their own (up to 8 per core); what
/// the worker threads (covers, painting bands) once used then stays in them, and trimming
/// can't hand much of it back: 26 MB kept with the window closed, against 9.5 MB with two.
/// Called first thing in main, before any thread starts.
pub fn limit_malloc_arenas() {
    // SAFETY: mallopt only sets one of glibc's malloc parameters.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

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
