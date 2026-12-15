//! The C library calls the app needs.

/// One malloc arena, shared by every thread. glibc gives threads arenas of their own (up to 8
/// per core); what the worker threads (covers, painting bands) once used then stays in them:
/// 26 MB kept with the window closed. With two, still ~2 MB: `malloc_trim` hands back the
/// free top of the main arena only, and the second one's top keeps up to twice the largest
/// buffer freed lately (the audio queue's, a cover's). With one, closed after browsing holds
/// 4.7 MB (6.4–8.1 with two), and after playing and resting it's back to where it started;
/// painting costs the same (measured frame by frame, 2026-12-15).
/// Called first thing in main, before any thread starts.
pub fn limit_malloc_arenas() {
    // SAFETY: mallopt only sets one of glibc's malloc parameters.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
}

/// libmpv links libGL, and glvnd's libGLX loads the graphics driver's GL library as soon as it's
/// loaded (with NVIDIA's: ~48 MB of the process's memory and threads of its own), though Zotify
/// never draws with GL (the window is painted on the CPU) and plays no video. Naming a vendor
/// that doesn't exist leaves GL unloaded. Called first thing in main, before any thread starts
/// (changing the environment is only safe then).
pub fn no_gl_driver() {
    // SAFETY: no other thread exists yet to read the environment meanwhile.
    unsafe { std::env::set_var("__GLX_VENDOR_LIBRARY_NAME", "none") };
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
