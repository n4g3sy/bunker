//! Validation of a painted dma-buf's layout against its allocation (Linux).
//!
//! Free of crate dependencies, so `tests/layout_check.rs` compiles it on its own (and Miri can run it).

/// Checks that the rows a layout describes lie inside a buffer of `buffer_size` bytes, when that size is known.
///
/// The layout comes from the producer and is not trusted: a stride shorter than a row, or rows past the end of the
/// allocation, would make the GPU read memory that is not the buffer's.
pub(crate) fn check_layout(
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    buffer_size: Option<u64>,
) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("the buffer is empty".into());
    }
    // 4 bytes per pixel (`DRM_FORMAT_ABGR8888`). u128 cannot overflow with u32 operands.
    let row = u128::from(width) * 4;
    if u128::from(stride) < row {
        return Err(format!("stride {stride} is shorter than a row of {width} pixels ({row} bytes)"));
    }
    let end = u128::from(offset) + u128::from(stride) * u128::from(height - 1) + row;
    if let Some(size) = buffer_size
        && end > u128::from(size)
    {
        return Err(format!("the layout reaches byte {end}, past the buffer's {size} bytes"));
    }
    Ok(())
}
