//! Memory that is no longer used goes back to the system. On its own, the allocator of glibc keeps what every thread
//! once needed, and a long playlist or a film leaves a lot of it behind.

#![allow(unsafe_code)]

use std::time::Duration;

/// The player needs this long to let go of what it had read.
const LET_GO: Duration = Duration::from_secs(2);

/// Fewer heaps, that shrink as soon as they can. To be called before the first thread.
pub fn stay_small() {
    #[cfg(target_env = "gnu")]
    // SAFETY: these only set numbers of the allocator, and no other thread runs yet.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

/// After something large was read. Takes a few milliseconds: not for the thread of the window.
pub fn give_back() {
    #[cfg(target_env = "gnu")]
    // SAFETY: it takes the locks it needs, and moves nothing that is in use.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// After a film or a channel that was closed.
pub fn give_back_soon(cx: &gpui::App) {
    let executor = cx.background_executor().clone();
    let timer = executor.timer(LET_GO);
    executor
        .spawn(async move {
            timer.await;
            give_back();
        })
        .detach();
}
