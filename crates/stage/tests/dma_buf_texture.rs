//! `gpui::DmaBufTexture`, from our patch.
#![cfg(target_os = "linux")]

use gpui::{DmaBufLayout, DmaBufTexture};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;

const LAYOUT: DmaBufLayout =
    DmaBufLayout { width: 2, height: 2, fourcc: 0x3432_4241, modifier: 0, stride: 8, offset: 0 };

#[test]
fn duplicate_outlives_the_original() {
    let original = std::fs::File::open("/proc/self/exe").unwrap();
    let inode = original.metadata().unwrap().ino();
    let texture = DmaBufTexture::duplicate(original.as_fd(), LAYOUT).unwrap();
    drop(original);

    let reopened = std::fs::File::from(texture.fd().try_clone_to_owned().unwrap());
    assert_eq!(reopened.metadata().unwrap().ino(), inode, "the duplicate still refers to the file");
    assert_eq!(texture.layout(), LAYOUT);
}

#[test]
fn clones_are_equal_and_duplicates_are_not() {
    let file = std::fs::File::open("/proc/self/exe").unwrap();
    let first = DmaBufTexture::duplicate(file.as_fd(), LAYOUT).unwrap();
    let second = DmaBufTexture::duplicate(file.as_fd(), LAYOUT).unwrap();
    assert_eq!(first.clone(), first);
    assert_ne!(first, second);
}

#[test]
fn acquire_fence_is_taken_once_across_clones() {
    let file = std::fs::File::open("/proc/self/exe").unwrap();
    let plain = DmaBufTexture::duplicate(file.as_fd(), LAYOUT).unwrap();
    assert!(plain.take_acquire_fence().is_none(), "no fence, none to take");

    let fence = file.try_clone().unwrap();
    let fenced = plain.clone().with_acquire_fence(fence.into());
    assert_ne!(fenced, plain, "a fence makes a different frame");
    let clone = fenced.clone();
    assert_eq!(clone, fenced);
    assert!(clone.take_acquire_fence().is_some());
    assert!(fenced.take_acquire_fence().is_none(), "clones share the one wait");
}

#[test]
fn size_saturates_instead_of_wrapping() {
    let file = std::fs::File::open("/proc/self/exe").unwrap();
    let layout = DmaBufLayout { width: u32::MAX, height: 1 << 31, ..LAYOUT };
    let size = DmaBufTexture::duplicate(file.as_fd(), layout).unwrap().size();
    assert_eq!((size.width.0, size.height.0), (i32::MAX, i32::MAX));
}
