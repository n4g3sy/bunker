//! Embedded video output: mpv renders (libmpv render API, OpenGL) into a ring of GBM buffers on a
//! headless EGL context and publishes them as dma-bufs for any consumer (a UI toolkit's
//! compositor, a test, ...). No UI toolkit is involved.
//!
//! Frames are complete (`glFinish`) when published, unless [`FrameProducerBuilder::explicit_sync`]
//! is on: then they carry an acquire fence (a `sync_file`) the consumer must wait for. A buffer is written
//! again only once every clone of its [`Frame`], or of [`Frame::lease`], is dropped. The only `unsafe` code of the crate lives in this module's children.
//!
//! Create the producer *before* loading media: with `vo=libmpv` mpv fails to open the video output
//! if no render context exists when a file starts.
//!
//! The design is ported from vegidio/player-rs (Apache-2.0); it is not a dependency.

mod egl;
mod gbm;
mod mpv;
mod thread;

use std::fmt;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use crate::config::Backend;
use crate::error::{PlayerError, Result};
use crate::player::Player;
pub use thread::Studio;

/// Number of buffers in the ring: the last frame, the one on screen, two the GPU may still read, one to write.
pub const RING: usize = 5;
/// Largest frame side accepted, in pixels (keeps sizes far from `i32` overflow in GL/EGL).
pub const MAX_DIMENSION: u32 = 16_384;
/// `DRM_FORMAT_MOD_LINEAR`: importable on any device.
pub const MODIFIER_LINEAR: u64 = gbm::LINEAR;

/// A DRM device number (`st_rdev` major/minor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrmDevice {
    /// Major number.
    pub major: u32,
    /// Minor number.
    pub minor: u32,
}

impl fmt::Display for DrmDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.major, self.minor)
    }
}

/// One rendered video frame: a single-plane `DRM_FORMAT_ABGR8888` dma-buf.
#[derive(Debug, Clone)]
pub struct Frame {
    pub(crate) fd: Arc<OwnedFd>,
    pub(crate) device: DrmDevice,
    pub(crate) modifier: u64,
    pub(crate) stride: u32,
    pub(crate) offset: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) sequence: u64,
    pub(crate) acquire_fence: Option<Arc<OwnedFd>>,
    pub(crate) lease: Arc<()>,
}

impl Frame {
    /// The dma-buf. Duplicate it to keep the buffer beyond the frame's validity.
    pub fn fd(&self) -> &OwnedFd {
        &self.fd
    }
    /// DRM fourcc (always `AB24`, ABGR8888).
    pub fn fourcc(&self) -> u32 {
        gbm::ABGR8888
    }
    /// DRM format modifier of the buffer.
    pub fn modifier(&self) -> u64 {
        self.modifier
    }
    /// Row pitch in bytes.
    pub fn stride(&self) -> u32 {
        self.stride
    }
    /// Plane offset in bytes.
    pub fn offset(&self) -> u32 {
        self.offset
    }
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }
    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }
    /// Monotonic frame counter, starting at 1.
    pub fn sequence(&self) -> u64 {
        self.sequence
    }
    /// `sync_file` fd signalled when the GPU finished drawing the frame; only set with
    /// [`FrameProducerBuilder::explicit_sync`]. Duplicate it to hand it to the consumer.
    pub fn acquire_fence(&self) -> Option<&OwnedFd> {
        self.acquire_fence.as_deref()
    }
    /// Keeps the content of the buffer unchanged for as long as it is held.
    pub fn lease(&self) -> Arc<()> {
        Arc::clone(&self.lease)
    }
    /// The DRM device the buffer was allocated on.
    pub fn device(&self) -> DrmDevice {
        self.device
    }
}

type OnFrame = Arc<dyn Fn() + Send + Sync>;

/// Builder for [`FrameProducer`].
pub struct FrameProducerBuilder<'a> {
    player: &'a Player,
    size: (u32, u32),
    modifiers: Vec<u64>,
    device: Option<DrmDevice>,
    on_frame: OnFrame,
    explicit_sync: bool,
    studio: Option<Arc<Studio>>,
}

impl FrameProducerBuilder<'_> {
    /// Initial frame size in pixels (default 1280x720); change it later with
    /// [`FrameProducer::set_size`].
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.size = (width, height);
        self
    }
    /// Buffer modifiers the consumer can import (default: LINEAR).
    pub fn modifiers(mut self, modifiers: Vec<u64>) -> Self {
        self.modifiers = modifiers;
        self
    }
    /// Render on this DRM device instead of the first usable node.
    pub fn device(mut self, device: DrmDevice) -> Self {
        self.device = Some(device);
        self
    }
    /// Publish frames with an acquire fence instead of blocking in `glFinish` after each one.
    /// The consumer must wait for [`Frame::acquire_fence`]. Falls back to `glFinish` (and frames
    /// without a fence) when the driver lacks `EGL_ANDROID_native_fence_sync`. Default: off.
    pub fn explicit_sync(mut self, on: bool) -> Self {
        self.explicit_sync = on;
        self
    }
    /// Called from the render thread after each published frame; keep it short and non-blocking.
    pub fn on_frame(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_frame = Arc::new(f);
        self
    }
    /// Render on the thread of `studio`, next to its other producers, rather than on one of its own. The device and the
    /// modifiers are those of the studio.
    pub fn studio(mut self, studio: Arc<Studio>) -> Self {
        self.studio = Some(studio);
        self
    }
    /// Start the render thread; errors from GBM/EGL/GL setup are returned here. There is one thread at a time in a
    /// process: without a [`Studio`] this waits for the last one to be gone, and fails if it is not after a few seconds.
    pub fn build(self) -> Result<FrameProducer> {
        if self.player.backend != Backend::Embedded {
            return Err(PlayerError::WrongBackend(self.player.backend));
        }
        if self.size.0 == 0 || self.size.1 == 0 || self.modifiers.is_empty() {
            return Err(PlayerError::InvalidArgument("frame size and modifiers must not be empty".into()));
        }
        if self.size.0 > MAX_DIMENSION || self.size.1 > MAX_DIMENSION {
            return Err(PlayerError::InvalidArgument(format!("frame size exceeds {MAX_DIMENSION} pixels")));
        }
        let studio = match self.studio {
            Some(studio) => studio,
            None => Studio::open(self.device, self.modifiers, true)?,
        };
        studio.add(Arc::clone(&self.player.core), self.size, self.on_frame, self.explicit_sync)
    }
}

/// Renders an embedded [`Player`] into dma-buf frames on the thread of its [`Studio`]. Dropping it releases all its GPU
/// objects, and the last one stops and joins the thread.
pub struct FrameProducer {
    pub(crate) shared: Arc<thread::Shared>,
    pub(crate) device: DrmDevice,
    pub(crate) modifier: Arc<AtomicU64>,
    pub(crate) studio: Arc<Studio>,
}

impl FrameProducer {
    /// Start building a producer for `player` (must use [`Backend::Embedded`]).
    pub fn builder(player: &Player) -> FrameProducerBuilder<'_> {
        FrameProducerBuilder {
            player,
            size: (1280, 720),
            modifiers: vec![MODIFIER_LINEAR],
            device: None,
            on_frame: Arc::new(|| {}),
            explicit_sync: false,
            studio: None,
        }
    }

    /// Resize the frames; ignored when unchanged. The ring is rebuilt on the render thread.
    pub fn set_size(&self, width: u32, height: u32) {
        if (1..=MAX_DIMENSION).contains(&width) && (1..=MAX_DIMENSION).contains(&height) {
            self.shared.set_size((width, height));
        }
    }

    /// The most recently published frame, if any.
    pub fn latest(&self) -> Option<Frame> {
        self.shared.latest()
    }

    /// The DRM device frames are allocated on.
    pub fn device(&self) -> DrmDevice {
        self.device
    }

    /// The modifier of the current ring buffers.
    pub fn modifier(&self) -> u64 {
        self.modifier.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for FrameProducer {
    fn drop(&mut self) {
        self.studio.remove(&self.shared);
    }
}
