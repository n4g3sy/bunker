//! The layout validation, compiled on its own: the crate's unit tests need Zed's repository to build.
#![cfg(target_os = "linux")]

#[path = "../../../vendor/gpui_renderer_wgpu/src/layout_check.rs"]
mod layout_check;

use layout_check::check_layout;

#[test]
fn accepts_tight_and_padded_layouts() {
    assert!(check_layout(16, 4, 64, 0, Some(256)).is_ok());
    assert!(check_layout(16, 4, 128, 0, Some(64 * 128)).is_ok());
    // The last row needs only its pixels, not its padding.
    assert!(check_layout(16, 4, 128, 0, Some(3 * 128 + 64)).is_ok());
    assert!(check_layout(16, 4, 64, 0, None).is_ok());
}

#[test]
fn rejects_empty_and_short_strides() {
    assert!(check_layout(0, 4, 64, 0, None).is_err());
    assert!(check_layout(16, 0, 64, 0, None).is_err());
    assert!(check_layout(16, 4, 63, 0, None).is_err());
}

#[test]
fn rejects_rows_past_the_allocation() {
    assert!(check_layout(16, 4, 64, 0, Some(255)).is_err());
    assert!(check_layout(16, 4, 64, 1, Some(256)).is_err());
    assert!(check_layout(16, 4, 64, 0, Some(0)).is_err());
}

#[test]
fn does_not_overflow_on_extreme_values() {
    assert!(check_layout(u32::MAX, u32::MAX, u32::MAX, u32::MAX, Some(u64::MAX)).is_err());
    assert!(check_layout(1, u32::MAX, u32::MAX, u32::MAX, Some(u64::MAX)).is_ok());
    assert!(check_layout(1, u32::MAX, u32::MAX, u32::MAX, Some(1 << 33)).is_err());
}
