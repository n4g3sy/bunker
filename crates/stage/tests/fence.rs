//! Waiting for an acquire fence, compiled on its own. An eventfd polls readable once written, as a signalled
//! `sync_file` does.
#![cfg(target_os = "linux")]
#![allow(unsafe_code)] // descriptors of the libc

#[path = "../../../vendor/gpui_renderer_wgpu/src/fence.rs"]
mod fence;

use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

fn eventfd() -> OwnedFd {
    // SAFETY: a fresh descriptor, owned from here.
    unsafe {
        let fd = libc::eventfd(0, libc::EFD_CLOEXEC);
        assert!(fd >= 0);
        OwnedFd::from_raw_fd(fd)
    }
}

#[test]
fn times_out_while_unsignalled_and_returns_once_signalled() {
    let fd = eventfd();
    let start = Instant::now();
    assert!(!fence::wait_signalled(fd.as_fd(), Duration::from_millis(30)).unwrap());
    assert!(start.elapsed() >= Duration::from_millis(30));

    let one = 1u64.to_ne_bytes();
    // SAFETY: an open eventfd and an 8-byte buffer.
    assert_eq!(unsafe { libc::write(std::os::fd::AsRawFd::as_raw_fd(&fd), one.as_ptr().cast(), 8) }, 8);
    assert!(fence::wait_signalled(fd.as_fd(), Duration::from_secs(5)).unwrap());
}

#[test]
fn a_closed_peer_is_an_error_not_a_hang() {
    let mut ends = [0; 2];
    // SAFETY: room for two descriptors.
    assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
    // SAFETY: fresh descriptors, owned from here.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    drop(write);
    // A hung-up pipe polls POLLHUP, which is not a signalled fence.
    assert!(fence::wait_signalled(read.as_fd(), Duration::from_secs(5)).is_err());
}
