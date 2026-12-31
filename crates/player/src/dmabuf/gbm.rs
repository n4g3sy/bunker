//! DRM nodes, the GBM device and the ring slots: single-plane ABGR8888 buffers allocated by GBM,
//! exported as dma-bufs and drawn into by GL through an EGLImage.
//!
//! Structure ported from vegidio/player-rs (Apache-2.0, `crates/player/src/linux/gbm.rs`).

#![allow(unsafe_code)]

use std::cmp::Reverse;
use std::ffi::{c_int, c_void};
use std::fs::{File, OpenOptions};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use glow::HasContext;

use super::DrmDevice;
use super::egl::{Context, Display, Image, Plane};
use crate::error::{PlayerError, Result};

/// `DRM_FORMAT_ABGR8888`: R, G, B, A bytes in memory order.
pub(super) const ABGR8888: u32 = u32::from_le_bytes(*b"AB24");
/// `DRM_FORMAT_MOD_LINEAR`.
pub(super) const LINEAR: u64 = 0;
/// `DRM_FORMAT_MOD_INVALID`: reported by GBM when a buffer has no explicit modifier.
const INVALID: u64 = 0x00ff_ffff_ffff_ffff;

const GBM_BO_USE_RENDERING: u32 = 1 << 2;
const GBM_BO_USE_LINEAR: u32 = 1 << 4;

#[link(name = "gbm")]
unsafe extern "C" {
    fn gbm_create_device(fd: c_int) -> *mut c_void;
    fn gbm_device_destroy(gbm: *mut c_void);
    fn gbm_bo_create(gbm: *mut c_void, w: u32, h: u32, format: u32, flags: u32) -> *mut c_void;
    fn gbm_bo_create_with_modifiers2(
        gbm: *mut c_void,
        w: u32,
        h: u32,
        format: u32,
        modifiers: *const u64,
        count: u32,
        flags: u32,
    ) -> *mut c_void;
    fn gbm_bo_get_plane_count(bo: *mut c_void) -> c_int;
    fn gbm_bo_get_fd_for_plane(bo: *mut c_void, plane: c_int) -> c_int;
    fn gbm_bo_get_stride_for_plane(bo: *mut c_void, plane: c_int) -> u32;
    fn gbm_bo_get_offset(bo: *mut c_void, plane: c_int) -> u32;
    fn gbm_bo_get_modifier(bo: *mut c_void) -> u64;
    fn gbm_bo_destroy(bo: *mut c_void);
}

fn render_err(message: impl Into<String>) -> PlayerError {
    PlayerError::Render(message.into())
}

/// A DRM device node such as `/dev/dri/renderD128`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) path: PathBuf,
    pub(super) device: DrmDevice,
}

/// Nodes of `/dev/dri`: render nodes first, then card nodes, each by minor.
pub(super) fn nodes() -> Vec<Node> {
    nodes_in(Path::new("/dev/dri"))
}

fn nodes_in(directory: &Path) -> Vec<Node> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return vec![];
    };
    let mut nodes: Vec<(bool, Node)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let render = name.starts_with("renderD");
            if !render && !name.starts_with("card") {
                return None;
            }
            let path = entry.path();
            let metadata = std::fs::metadata(&path).ok()?;
            metadata.file_type().is_char_device().then(|| (render, Node { path, device: split(metadata.rdev()) }))
        })
        .collect();
    nodes.sort_by_key(|(render, node)| (Reverse(*render), node.device.minor));
    nodes.into_iter().map(|(_, node)| node).collect()
}

/// glibc's `gnu_dev_major` / `gnu_dev_minor`.
fn split(rdev: u64) -> DrmDevice {
    DrmDevice {
        major: (((rdev >> 32) & 0xffff_f000) | ((rdev >> 8) & 0x0000_0fff)) as u32,
        minor: (((rdev >> 12) & 0xffff_ff00) | (rdev & 0x0000_00ff)) as u32,
    }
}

/// A GBM device on an open DRM node; destroyed before the node is closed.
pub(super) struct Device {
    raw: NonNull<c_void>,
    _node: File,
    decoder: File,
}

impl Device {
    pub(super) fn open(node: &Node) -> Result<Rc<Device>> {
        let path = node.path.display();
        let open = || {
            let file = OpenOptions::new().read(true).write(true).open(&node.path);
            file.map_err(|e| render_err(format!("{path} cannot be opened: {e}")))
        };
        let (file, decoder) = (open()?, open()?);
        // SAFETY: the fd is an open DRM node that outlives the device (`Drop` destroys it first).
        let raw = unsafe { gbm_create_device(file.as_raw_fd()) };
        let raw = NonNull::new(raw).ok_or_else(|| render_err(format!("no GBM device on {path}")))?;
        Ok(Rc::new(Device { raw, _node: file, decoder }))
    }

    pub(super) fn as_ptr(&self) -> *mut c_void {
        self.raw.as_ptr()
    }

    /// The same node opened apart, for mpv's VA-API decoder. Buffer handles belong to an open file: through one file,
    /// the decoder closed handles that OpenGL still used, and Mesa aborted on the first picture of one film in ten.
    pub(super) fn decoder_fd(&self) -> c_int {
        self.decoder.as_raw_fd()
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: valid device; every buffer and display on it holds it so they are gone. The node
        // closes after this with the fields.
        unsafe { gbm_device_destroy(self.raw.as_ptr()) };
    }
}

/// A single-plane buffer and its dma-buf. The memory lives as long as any fd is open.
pub(super) struct Buffer {
    bo: NonNull<c_void>,
    pub(super) fd: Arc<OwnedFd>,
    pub(super) stride: u32,
    pub(super) offset: u32,
    pub(super) modifier: u64,
    _device: Rc<Device>,
}

impl Buffer {
    /// Allocate with one of `modifiers`, whichever the driver picks.
    pub(super) fn new(device: &Rc<Device>, width: u32, height: u32, modifiers: &[u64]) -> Result<Buffer> {
        let count = u32::try_from(modifiers.len()).map_err(|_| render_err("too many modifiers"))?;
        let unusable = |reason: String| {
            render_err(format!(
                "cannot allocate a single-plane {width}x{height} buffer with modifiers {}: {reason}",
                list(modifiers)
            ))
        };
        // SAFETY: valid device; `modifiers` has `count` elements and outlives the call.
        let mut bo = unsafe {
            gbm_bo_create_with_modifiers2(
                device.as_ptr(),
                width,
                height,
                ABGR8888,
                modifiers.as_ptr(),
                count,
                GBM_BO_USE_RENDERING,
            )
        };
        // Drivers without modifier support report INVALID: ask for LINEAR explicitly instead.
        // SAFETY: the bo is checked non-null first.
        if !bo.is_null() && modifiers.contains(&LINEAR) && unsafe { gbm_bo_get_modifier(bo) } == INVALID {
            // SAFETY: valid bo, unused afterwards.
            unsafe { gbm_bo_destroy(bo) };
            bo = std::ptr::null_mut();
        }
        let mut fallback = false;
        if bo.is_null() && modifiers.contains(&LINEAR) {
            // SAFETY: valid device.
            bo = unsafe {
                gbm_bo_create(device.as_ptr(), width, height, ABGR8888, GBM_BO_USE_RENDERING | GBM_BO_USE_LINEAR)
            };
            fallback = true;
        }
        let bo = NonNull::new(bo).ok_or_else(|| unusable("GBM refused the allocation".into()))?;
        let destroy = |reason: String| {
            // SAFETY: valid bo, unused afterwards.
            unsafe { gbm_bo_destroy(bo.as_ptr()) };
            unusable(reason)
        };
        // SAFETY: valid bo.
        let planes = unsafe { gbm_bo_get_plane_count(bo.as_ptr()) };
        if planes != 1 {
            return Err(destroy(format!("its layout has {planes} planes")));
        }
        // SAFETY: valid bo with plane 0.
        let (raw_fd, stride, offset, modifier) = unsafe {
            (
                gbm_bo_get_fd_for_plane(bo.as_ptr(), 0),
                gbm_bo_get_stride_for_plane(bo.as_ptr(), 0),
                gbm_bo_get_offset(bo.as_ptr(), 0),
                gbm_bo_get_modifier(bo.as_ptr()),
            )
        };
        if raw_fd < 0 {
            return Err(destroy("its dma-buf cannot be exported".into()));
        }
        // SAFETY: GBM returns a new fd owned by the caller.
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        let modifier = if fallback && modifier == INVALID { LINEAR } else { modifier };
        if !modifiers.contains(&modifier) {
            drop(fd);
            return Err(destroy(format!("allocated with modifier {modifier:#x}")));
        }
        Ok(Buffer { bo, fd: Arc::new(fd), stride, offset, modifier, _device: Rc::clone(device) })
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: valid bo destroyed only here; exported fds keep the memory.
        unsafe { gbm_bo_destroy(self.bo.as_ptr()) };
    }
}

/// Modifiers as `[0x0, 0x100000000000001]` for messages.
pub(super) fn list(modifiers: &[u64]) -> String {
    let items: Vec<String> = modifiers.iter().map(|m| format!("{m:#x}")).collect();
    format!("[{}]", items.join(", "))
}

/// A ring buffer imported into GL as the colour attachment of a framebuffer mpv draws into.
pub(super) struct Slot {
    pub(super) fbo: glow::NativeFramebuffer,
    texture: glow::NativeTexture,
    // Destroyed after the texture using it, before the bo.
    _image: Image,
    pub(super) buffer: Buffer,
    /// Cloned into every frame published from this slot: when it is alone, nobody reads the buffer.
    pub(super) lease: Arc<()>,
}

impl Slot {
    pub(super) fn is_free(&self) -> bool {
        Arc::strong_count(&self.lease) == 1
    }

    /// Allocate on `device` and make it drawable; `context` must be current on this thread and
    /// `gl` loaded for it.
    pub(super) fn new(
        device: &Rc<Device>,
        display: &Rc<Display>,
        context: &Context,
        gl: &glow::Context,
        (width, height): (u32, u32),
        modifiers: &[u64],
    ) -> Result<Slot> {
        let buffer = Buffer::new(device, width, height, modifiers)?;
        let image = display.import(&Plane {
            fd: buffer.fd.as_fd(),
            width,
            height,
            fourcc: ABGR8888,
            stride: buffer.stride,
            offset: buffer.offset,
            modifier: buffer.modifier,
        })?;
        // SAFETY: `context` is current on this thread; objects created here are deleted on failure.
        unsafe {
            let texture = gl.create_texture().map_err(render_err)?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            image.bind_texture(context);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let fbo = match gl.create_framebuffer() {
                Ok(fbo) => fbo,
                Err(e) => {
                    gl.delete_texture(texture);
                    return Err(render_err(e));
                }
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if status != glow::FRAMEBUFFER_COMPLETE {
                gl.delete_framebuffer(fbo);
                gl.delete_texture(texture);
                return Err(render_err(format!("dma-buf framebuffer incomplete ({status:#x})")));
            }
            Ok(Slot { fbo, texture, _image: image, buffer, lease: Arc::new(()) })
        }
    }

    /// Delete the GL objects (then the image and bo drop). Frames holding the fd keep the memory.
    pub(super) fn delete(self, gl: &glow::Context) {
        // SAFETY: the objects were created on `gl`'s context, current on this thread.
        unsafe {
            gl.delete_framebuffer(self.fbo);
            gl.delete_texture(self.texture);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_numbers_split_like_glibc() {
        assert_eq!(split(0xe280), DrmDevice { major: 226, minor: 128 });
        assert_eq!(split(0xe200), DrmDevice { major: 226, minor: 0 });
    }

    #[test]
    fn no_nodes_without_a_directory() {
        assert!(nodes_in(Path::new("/nonexistent/dri")).is_empty());
    }

    #[test]
    fn modifiers_are_listed_in_hex() {
        assert_eq!(list(&[LINEAR, 0x0100_0000_0000_0001]), "[0x0, 0x100000000000001]");
    }
}
