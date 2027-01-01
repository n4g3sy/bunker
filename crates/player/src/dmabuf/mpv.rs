//! mpv's render context driven through `libmpv2-sys`.
//!
//! `libmpv2`'s safe `RenderContext` cannot pass `MPV_RENDER_PARAM_DRM_DISPLAY_V2`, which mpv needs
//! to create a VA-API display (hardware decoding) when no X11/Wayland display is given.

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;
use std::sync::Arc;

use libmpv2::Mpv;
use libmpv2_sys as sys;

use super::egl;
use super::thread::Shared;
use crate::error::{PlayerError, Result};

/// `struct mpv_opengl_drm_params_v2` (render_gl.h), missing from the pregenerated bindings.
#[repr(C)]
struct DrmParamsV2 {
    fd: c_int,
    crtc_id: c_int,
    connector_id: c_int,
    atomic_request_ptr: *mut *mut c_void,
    render_fd: c_int,
}

unsafe extern "C" fn get_proc_address(_: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: mpv passes a valid NUL-terminated name.
    egl::get_proc_address(unsafe { CStr::from_ptr(name) }) as *mut c_void
}

unsafe extern "C" fn on_update(data: *mut c_void) {
    // SAFETY: `data` is the `Arc<Shared>` pointer given in `new`, alive until `Drop` clears the
    // callback and frees the context.
    unsafe { &*(data as *const Shared) }.mpv_frame();
}

/// An OpenGL render context on an mpv core. Use and drop it on the thread whose GL context was
/// current at creation, while that context is still current.
pub(super) struct MpvRender {
    ctx: *mut sys::mpv_render_context,
    shared: *const Shared,
    _core: Arc<Mpv>,
}

impl MpvRender {
    /// Create the render context.
    ///
    /// # Safety
    /// A GL context must be current on this thread and stay valid until the result is dropped;
    /// `drm_render_fd` must be an open DRM render node fd that outlives the result.
    pub(super) unsafe fn new(core: Arc<Mpv>, drm_render_fd: c_int, shared: Arc<Shared>) -> Result<Self> {
        let mut init = sys::mpv_opengl_init_params {
            get_proc_address: Some(get_proc_address),
            get_proc_address_ctx: ptr::null_mut(),
        };
        let mut drm = DrmParamsV2 {
            fd: -1,
            crtc_id: -1,
            connector_id: -1,
            atomic_request_ptr: ptr::null_mut(),
            render_fd: drm_render_fd,
        };
        let mut params = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: sys::MPV_RENDER_API_TYPE_OPENGL.as_ptr() as *mut c_void,
            },
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&raw mut init).cast(),
            },
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_DRM_DISPLAY_V2,
                data: (&raw mut drm).cast(),
            },
            sys::mpv_render_param { type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_INVALID, data: ptr::null_mut() },
        ];
        let mut ctx = ptr::null_mut();
        // SAFETY: the core handle is valid (kept alive by `core`); `params` is terminated and its
        // pointees outlive the call; mpv copies what it keeps. The caller guarantees the GL context.
        let code = unsafe { sys::mpv_render_context_create(&mut ctx, core.ctx.as_ptr(), params.as_mut_ptr()) };
        if code < 0 || ctx.is_null() {
            return Err(PlayerError::Render(format!("mpv_render_context_create failed ({code})")));
        }
        let shared = Arc::into_raw(shared);
        // SAFETY: `ctx` is valid; `shared` stays alive until `Drop`, which clears the callback
        // before releasing it.
        unsafe { sys::mpv_render_context_set_update_callback(ctx, Some(on_update), shared as *mut c_void) };
        Ok(Self { ctx, shared, _core: core })
    }

    /// Whether mpv has a new frame to draw; call after an update notification.
    pub(super) fn has_new_frame(&self) -> bool {
        // SAFETY: `ctx` is valid and used from the render thread only.
        let flags = unsafe { sys::mpv_render_context_update(self.ctx) };
        flags & u64::from(sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME) != 0
    }

    /// Draw the current frame into framebuffer `fbo` of `width` x `height` pixels, unflipped. With `waits`, mpv holds
    /// the thread until the time of the frame.
    pub(super) fn render(&self, fbo: i32, width: i32, height: i32, waits: bool) -> Result<()> {
        let mut target = sys::mpv_opengl_fbo { fbo, w: width, h: height, internal_format: 0 };
        let (mut flip, mut waits): (c_int, c_int) = (0, waits.into());
        let mut params = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&raw mut target).cast(),
            },
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_FLIP_Y,
                data: (&raw mut flip).cast(),
            },
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&raw mut waits).cast(),
            },
            sys::mpv_render_param { type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_INVALID, data: ptr::null_mut() },
        ];
        // SAFETY: valid context on its render thread with the GL context current; `params` is
        // terminated and its pointees outlive the call.
        let code = unsafe { sys::mpv_render_context_render(self.ctx, params.as_mut_ptr()) };
        if code < 0 {
            return Err(PlayerError::Render(format!("mpv render failed ({code})")));
        }
        Ok(())
    }
}

impl Drop for MpvRender {
    fn drop(&mut self) {
        // SAFETY: valid context; the callback is cleared before the context is freed (with the GL
        // context still current, as the owner guarantees), after which `shared` is released.
        unsafe {
            sys::mpv_render_context_set_update_callback(self.ctx, None, ptr::null_mut());
            sys::mpv_render_context_free(self.ctx);
            drop(Arc::from_raw(self.shared));
        }
    }
}
