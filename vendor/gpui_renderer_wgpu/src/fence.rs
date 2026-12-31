//! Waiting for a producer's acquire fence (Linux).
//!
//! Free of crate dependencies besides `libc`, so `tests/fence.rs` compiles it on its own.

use std::os::fd::{AsRawFd, BorrowedFd};
use std::time::{Duration, Instant};

/// Waits until `fence`, a `sync_file` (such as an EGL native fence's fd) or anything else that polls readable once
/// signalled, has signalled. `Ok(false)` if `timeout` passed first.
pub(crate) fn wait_signalled(fence: BorrowedFd<'_>, timeout: Duration) -> std::io::Result<bool> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        // Round up, so a sub-millisecond remainder is not a busy loop of zero timeouts.
        let millis = remaining.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        let mut poll = libc::pollfd { fd: fence.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid `pollfd`, and the count says so.
        match unsafe { libc::poll(&mut poll, 1, millis) } {
            0 if Instant::now() >= deadline => return Ok(false),
            0 => continue,
            n if n > 0 => {
                // POLLERR/POLLHUP/POLLNVAL: not a fence that can signal; do not wait on it forever.
                return if poll.revents & libc::POLLIN != 0 {
                    Ok(true)
                } else {
                    Err(std::io::Error::other(format!("the fence polled {:#x}, not readable", poll.revents)))
                };
            }
            _ => {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
}
