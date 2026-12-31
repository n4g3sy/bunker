//! Headless EGL on a GBM device: display, surfaceless GL context and dma-buf EGLImages.
//!
//! Structure ported from vegidio/player-rs (Apache-2.0, `crates/player/src/linux/egl.rs`), rewritten
//! for this crate. EGL 1.4 core functions are linked from libEGL; extensions are loaded with
//! `eglGetProcAddress`.

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_void};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::ptr;
use std::rc::Rc;

use super::gbm;
use crate::error::{PlayerError, Result};

type EGLDisplay = *mut c_void;
type EGLContext = *mut c_void;
type EGLConfig = *mut c_void;
type EGLImage = *mut c_void;
type EGLSync = *mut c_void;
type EGLBoolean = u32;
type EGLenum = u32;
type EGLint = i32;

const EGL_TRUE: EGLBoolean = 1;
const EGL_SYNC_NATIVE_FENCE_ANDROID: EGLenum = 0x3144;
const EGL_NO_NATIVE_FENCE_FD_ANDROID: EGLint = -1;
const EGL_NONE: EGLint = 0x3038;
const EGL_EXTENSIONS: EGLint = 0x3055;
const EGL_RENDERABLE_TYPE: EGLint = 0x3040;
const EGL_SURFACE_TYPE: EGLint = 0x3033;
const EGL_OPENGL_BIT: EGLint = 0x0008;
const EGL_OPENGL_ES3_BIT: EGLint = 0x0040;
const EGL_OPENGL_API: EGLenum = 0x30A2;
const EGL_OPENGL_ES_API: EGLenum = 0x30A0;
const EGL_CONTEXT_MAJOR_VERSION: EGLint = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: EGLint = 0x30FB;
const EGL_CONTEXT_OPENGL_PROFILE_MASK: EGLint = 0x30FD;
const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: EGLint = 0x0001;
const EGL_CONTEXT_PRIORITY_LEVEL_IMG: EGLint = 0x3100;
const EGL_CONTEXT_PRIORITY_LOW_IMG: EGLint = 0x3103;
const EGL_PLATFORM_GBM_KHR: EGLenum = 0x31D7;
const EGL_LINUX_DMA_BUF_EXT: EGLenum = 0x3270;
const EGL_WIDTH: EGLint = 0x3057;
const EGL_HEIGHT: EGLint = 0x3056;
const EGL_LINUX_DRM_FOURCC_EXT: EGLint = 0x3271;
const EGL_DMA_BUF_PLANE0_FD_EXT: EGLint = 0x3272;
const EGL_DMA_BUF_PLANE0_OFFSET_EXT: EGLint = 0x3273;
const EGL_DMA_BUF_PLANE0_PITCH_EXT: EGLint = 0x3274;
const EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT: EGLint = 0x3443;
const EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT: EGLint = 0x3444;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglInitialize(display: EGLDisplay, major: *mut EGLint, minor: *mut EGLint) -> EGLBoolean;
    fn eglTerminate(display: EGLDisplay) -> EGLBoolean;
    fn eglQueryString(display: EGLDisplay, name: EGLint) -> *const c_char;
    fn eglBindAPI(api: EGLenum) -> EGLBoolean;
    fn eglChooseConfig(
        display: EGLDisplay,
        attributes: *const EGLint,
        configs: *mut EGLConfig,
        size: EGLint,
        count: *mut EGLint,
    ) -> EGLBoolean;
    fn eglCreateContext(
        display: EGLDisplay,
        config: EGLConfig,
        share: EGLContext,
        attributes: *const EGLint,
    ) -> EGLContext;
    fn eglDestroyContext(display: EGLDisplay, context: EGLContext) -> EGLBoolean;
    fn eglMakeCurrent(display: EGLDisplay, draw: *mut c_void, read: *mut c_void, context: EGLContext) -> EGLBoolean;
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
    fn eglGetError() -> EGLint;
}

type GetPlatformDisplayExt = unsafe extern "C" fn(EGLenum, *mut c_void, *const EGLint) -> EGLDisplay;
type CreateImageKhr = unsafe extern "C" fn(EGLDisplay, EGLContext, EGLenum, *mut c_void, *const EGLint) -> EGLImage;
type DestroyImageKhr = unsafe extern "C" fn(EGLDisplay, EGLImage) -> EGLBoolean;
type CreateSyncKhr = unsafe extern "C" fn(EGLDisplay, EGLenum, *const EGLint) -> EGLSync;
type DestroySyncKhr = unsafe extern "C" fn(EGLDisplay, EGLSync) -> EGLBoolean;
type DupNativeFenceFd = unsafe extern "C" fn(EGLDisplay, EGLSync) -> EGLint;
type ImageTargetTexture2dOes = unsafe extern "C" fn(u32, EGLImage);

fn render_err(message: impl Into<String>) -> PlayerError {
    PlayerError::Render(message.into())
}

/// Resolve an EGL or GL function of the current context, or null. Thread-safe.
pub(super) fn get_proc_address(name: &CStr) -> *const c_void {
    // SAFETY: `name` is NUL-terminated and outlives the call; no other preconditions.
    unsafe { eglGetProcAddress(name.as_ptr()) }
}

/// Load an extension function, failing with its name.
///
/// # Safety
/// `F` must be the function pointer type of `name`.
unsafe fn load<F>(name: &CStr) -> Result<F> {
    let address = get_proc_address(name);
    if address.is_null() {
        return Err(render_err(format!("EGL has no {}", name.to_string_lossy())));
    }
    // SAFETY: the caller guarantees the type; function and data pointers have the same size here.
    Ok(unsafe { std::mem::transmute_copy::<*const c_void, F>(&address) })
}

fn error() -> String {
    // SAFETY: no preconditions; reads this thread's EGL error state.
    format!("EGL error {:#x}", unsafe { eglGetError() })
}

/// Whether the space-separated `extensions` list contains exactly `name`.
pub(super) fn has(extensions: &str, name: &str) -> bool {
    extensions.split_ascii_whitespace().any(|e| e == name)
}

/// An initialised EGL display on a GBM device; terminated on drop. It holds the GBM device, so the
/// device outlives everything created from the display.
pub(super) struct Display {
    raw: EGLDisplay,
    no_config: bool,
    /// `EGL_IMG_context_priority`.
    priorities: bool,
    create_image: CreateImageKhr,
    destroy_image: DestroyImageKhr,
    fence: Option<FenceApi>,
    _gbm: Rc<gbm::Device>,
}

/// `EGL_KHR_fence_sync` + `EGL_ANDROID_native_fence_sync` entry points.
struct FenceApi {
    create: CreateSyncKhr,
    destroy: DestroySyncKhr,
    dup: DupNativeFenceFd,
}

impl Display {
    /// Export the commands issued so far on the current context as a `sync_file` fd, signalled
    /// when they complete. `flush` must submit them (`glFlush`) once the fence is created.
    /// Returns `None` when unsupported or when the driver refuses.
    pub(super) fn export_fence(&self, flush: impl FnOnce()) -> Option<OwnedFd> {
        let api = self.fence.as_ref()?;
        // SAFETY: the display is initialised and the caller's context is current on this thread;
        // the attribute list is NONE-terminated; the sync is destroyed before returning and the
        // duplicated fd (a new descriptor we own) is wrapped exactly once.
        unsafe {
            let sync = (api.create)(self.raw, EGL_SYNC_NATIVE_FENCE_ANDROID, [EGL_NONE].as_ptr());
            if sync.is_null() {
                return None;
            }
            flush();
            let fd = (api.dup)(self.raw, sync);
            (api.destroy)(self.raw, sync);
            (fd != EGL_NO_NATIVE_FENCE_FD_ANDROID).then(|| OwnedFd::from_raw_fd(fd))
        }
    }

    pub(super) fn new(gbm: Rc<gbm::Device>) -> Result<Rc<Display>> {
        // SAFETY: EGL_NO_DISPLAY asks for client extensions, which needs no display.
        let client = unsafe { string(ptr::null_mut(), EGL_EXTENSIONS) };
        if !has(&client, "EGL_KHR_platform_gbm") && !has(&client, "EGL_MESA_platform_gbm") {
            return Err(render_err("EGL has no GBM platform (EGL_KHR_platform_gbm)"));
        }
        // SAFETY: the types match the extensions' prototypes.
        let get_platform_display = unsafe { load::<GetPlatformDisplayExt>(c"eglGetPlatformDisplayEXT")? };
        // SAFETY: as above.
        let (create_image, destroy_image) =
            unsafe { (load::<CreateImageKhr>(c"eglCreateImageKHR")?, load::<DestroyImageKhr>(c"eglDestroyImageKHR")?) };
        // SAFETY: the GBM device is valid and kept alive by the returned `Display`.
        let raw = unsafe { get_platform_display(EGL_PLATFORM_GBM_KHR, gbm.as_ptr(), [EGL_NONE].as_ptr()) };
        if raw.is_null() {
            return Err(render_err(format!("no EGL display on the GBM device ({})", error())));
        }
        // SAFETY: `raw` is a display; the version out-pointers may be null.
        if unsafe { eglInitialize(raw, ptr::null_mut(), ptr::null_mut()) } != EGL_TRUE {
            return Err(render_err(format!("EGL display cannot be initialised ({})", error())));
        }
        let mut display =
            Display { raw, no_config: false, priorities: false, create_image, destroy_image, fence: None, _gbm: gbm };
        // SAFETY: `raw` is initialised.
        let extensions = unsafe { string(raw, EGL_EXTENSIONS) };
        display.no_config = has(&extensions, "EGL_KHR_no_config_context");
        display.priorities = has(&extensions, "EGL_IMG_context_priority");
        if has(&extensions, "EGL_KHR_fence_sync") && has(&extensions, "EGL_ANDROID_native_fence_sync") {
            // SAFETY: the functions are resolved by name and match the extensions' signatures.
            display.fence = unsafe {
                match (
                    load::<CreateSyncKhr>(c"eglCreateSyncKHR"),
                    load::<DestroySyncKhr>(c"eglDestroySyncKHR"),
                    load::<DupNativeFenceFd>(c"eglDupNativeFenceFDANDROID"),
                ) {
                    (Ok(create), Ok(destroy), Ok(dup)) => Some(FenceApi { create, destroy, dup }),
                    _ => None,
                }
            };
        }
        for needed in
            ["EGL_EXT_image_dma_buf_import", "EGL_EXT_image_dma_buf_import_modifiers", "EGL_KHR_surfaceless_context"]
        {
            if !has(&extensions, needed) {
                return Err(render_err(format!("the EGL driver has no {needed}")));
            }
        }
        Ok(Rc::new(display))
    }

    /// Import a single-plane dma-buf as an EGLImage.
    pub(super) fn import(self: &Rc<Self>, plane: &Plane<'_>) -> Result<Image> {
        let int = |v: u32| EGLint::try_from(v).map_err(|_| render_err(format!("dma-buf value {v}")));
        let attributes = [
            EGL_WIDTH,
            int(plane.width)?,
            EGL_HEIGHT,
            int(plane.height)?,
            EGL_LINUX_DRM_FOURCC_EXT,
            // Fourccs are bit patterns; EGL takes them as EGLint.
            plane.fourcc as EGLint,
            EGL_DMA_BUF_PLANE0_FD_EXT,
            plane.fd.as_raw_fd(),
            EGL_DMA_BUF_PLANE0_OFFSET_EXT,
            int(plane.offset)?,
            EGL_DMA_BUF_PLANE0_PITCH_EXT,
            int(plane.stride)?,
            EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
            plane.modifier as u32 as EGLint,
            EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
            (plane.modifier >> 32) as u32 as EGLint,
            EGL_NONE,
        ];
        // SAFETY: the display is initialised; dma-buf images take no context or client buffer; the
        // attribute list is terminated and the fd is open for the call (EGL dups what it keeps).
        let raw = unsafe {
            (self.create_image)(self.raw, ptr::null_mut(), EGL_LINUX_DMA_BUF_EXT, ptr::null_mut(), attributes.as_ptr())
        };
        if raw.is_null() {
            return Err(render_err(format!("dma-buf cannot be imported into EGL ({})", error())));
        }
        Ok(Image { raw, display: Rc::clone(self) })
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // SAFETY: the display is initialised; contexts and images hold it so they are already gone.
        unsafe { eglTerminate(self.raw) };
    }
}

/// Read an EGL string; empty when missing.
///
/// # Safety
/// `display` must be initialised, or null for client strings.
unsafe fn string(display: EGLDisplay, name: EGLint) -> String {
    // SAFETY: as the caller guarantees; EGL returns a static NUL-terminated string or null.
    let raw = unsafe { eglQueryString(display, name) };
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: non-null strings from EGL are NUL-terminated and live as long as the display.
    unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned()
}

/// A dma-buf plane to import.
pub(super) struct Plane<'a> {
    pub(super) fd: BorrowedFd<'a>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fourcc: u32,
    pub(super) stride: u32,
    pub(super) offset: u32,
    pub(super) modifier: u64,
}

/// An EGLImage of a dma-buf; destroyed on drop.
pub(super) struct Image {
    raw: EGLImage,
    display: Rc<Display>,
}

impl Image {
    /// Make this image the storage of the texture bound to `GL_TEXTURE_2D` on the current context.
    pub(super) fn bind_texture(&self, context: &Context) {
        // SAFETY: `context` is current on this thread (it is `!Send`) and the image belongs to its
        // display.
        unsafe { (context.image_target_texture)(glow::TEXTURE_2D, self.raw) };
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: the image is valid and destroyed only here; textures keep their storage.
        unsafe { (self.display.destroy_image)(self.display.raw, self.raw) };
    }
}

/// A surfaceless GL context, current on the thread that created it. `!Send`.
pub(super) struct Context {
    raw: EGLContext,
    display: Rc<Display>,
    image_target_texture: ImageTargetTexture2dOes,
}

impl Context {
    /// Create a 3.2 core, legacy or GLES 3 context and make it current.
    pub(super) fn new(display: &Rc<Display>) -> Result<Context> {
        let core = [
            EGL_CONTEXT_MAJOR_VERSION,
            3,
            EGL_CONTEXT_MINOR_VERSION,
            2,
            EGL_CONTEXT_OPENGL_PROFILE_MASK,
            EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
            EGL_NONE,
        ];
        let legacy = [EGL_NONE];
        let gles = [EGL_CONTEXT_MAJOR_VERSION, 3, EGL_NONE];
        // SAFETY: the type matches the extension's prototype.
        let image_target_texture = unsafe { load::<ImageTargetTexture2dOes>(c"glEGLImageTargetTexture2DOES")? };
        let raw = Self::create(display, EGL_OPENGL_API, EGL_OPENGL_BIT, &core)
            .or_else(|_| Self::create(display, EGL_OPENGL_API, EGL_OPENGL_BIT, &legacy))
            .or_else(|_| Self::create(display, EGL_OPENGL_ES_API, EGL_OPENGL_ES3_BIT, &gles))?;
        // SAFETY: the context was just created on this display; no surface (surfaceless context).
        if unsafe { eglMakeCurrent(display.raw, ptr::null_mut(), ptr::null_mut(), raw) } != EGL_TRUE {
            let message = format!("EGL context cannot be made current ({})", error());
            // SAFETY: created on this display and not current.
            unsafe { eglDestroyContext(display.raw, raw) };
            return Err(render_err(message));
        }
        Ok(Context { raw, display: Rc::clone(display), image_target_texture })
    }

    fn create(display: &Display, api: EGLenum, renderable: EGLint, attributes: &[EGLint]) -> Result<EGLContext> {
        // SAFETY: `api` is a valid client API.
        if unsafe { eglBindAPI(api) } != EGL_TRUE {
            return Err(render_err(format!("EGL cannot bind API {api:#x} ({})", error())));
        }
        let mut config = ptr::null_mut();
        if !display.no_config {
            let wanted = [EGL_RENDERABLE_TYPE, renderable, EGL_SURFACE_TYPE, 0, EGL_NONE];
            let mut count = 0;
            // SAFETY: initialised display, terminated attribute list, out-pointers valid for one.
            let ok = unsafe { eglChooseConfig(display.raw, wanted.as_ptr(), &mut config, 1, &mut count) };
            if ok != EGL_TRUE || count < 1 {
                return Err(render_err(format!("no EGL config for API {api:#x} ({})", error())));
            }
        }
        // A film has 40 ms for each picture, the interface 8: the graphics card serves the interface first.
        let priority: &[EGLint] = match display.priorities {
            true => &[EGL_CONTEXT_PRIORITY_LEVEL_IMG, EGL_CONTEXT_PRIORITY_LOW_IMG],
            false => &[],
        };
        let attributes = [priority, attributes].concat();
        // SAFETY: initialised display; null config only with EGL_KHR_no_config_context; nothing
        // shared; `attributes` ends with EGL_NONE.
        let raw = unsafe { eglCreateContext(display.raw, config, ptr::null_mut(), attributes.as_ptr()) };
        if raw.is_null() {
            return Err(render_err(format!("no EGL context ({})", error())));
        }
        Ok(raw)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: current on this thread; released before being destroyed.
        unsafe {
            eglMakeCurrent(self.display.raw, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            eglDestroyContext(self.display.raw, self.raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_lists_match_whole_names() {
        let list = "EGL_EXT_image_dma_buf_import_modifiers EGL_KHR_surfaceless_context";
        assert!(has(list, "EGL_KHR_surfaceless_context"));
        assert!(!has(list, "EGL_EXT_image_dma_buf_import"));
    }
}
