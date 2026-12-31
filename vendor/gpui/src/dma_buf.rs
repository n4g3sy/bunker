//! Linux: the dma-bufs painted with `Window::paint_surface`.

use crate::Size;

/// A single-plane dma-buf, which GPUI imports on its own device to draw it, with no copy.
///
/// The buffer must be in the [`DmaBufLayout`] given with it. Only `DRM_FORMAT_ABGR8888` (R, G, B, A bytes in memory
/// order) is drawn; its colours are shown unchanged. A buffer GPUI cannot import is skipped, and a warning is logged
/// once. [`dma_buf_import`] tells which device and layouts GPUI's renderer can import.
///
/// GPUI does no synchronisation of its own: the producer must have finished writing the buffer, on the GPU too,
/// before it is painted (with `glFinish`, or by giving the fence of that write to
/// [`with_acquire_fence`](Self::with_acquire_fence)), and must not write it again while a frame that painted it may
/// still be drawn.
///
/// The file descriptor is owned, so the buffer stays alive for as long as GPUI holds it, whatever the producer does
/// meanwhile. Clones share the descriptor.
#[derive(Clone, Debug)]
pub struct DmaBufTexture {
    fd: std::sync::Arc<std::os::fd::OwnedFd>,
    layout: DmaBufLayout,
    acquire: Option<std::sync::Arc<AcquireFence>>,
    lease: Option<Lease>,
}

/// Something the producer watches: it may write the buffer again once every clone is dropped.
type Lease = std::sync::Arc<dyn std::any::Any + Send + Sync>;

/// A producer's fence, waited for once by the renderer.
#[derive(Debug)]
struct AcquireFence {
    fd: std::os::fd::OwnedFd,
    consumed: std::sync::atomic::AtomicBool,
}

/// How a single-plane dma-buf's pixels are laid out in its memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DmaBufLayout {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The DRM fourcc format code, such as `DRM_FORMAT_ABGR8888`.
    pub fourcc: u32,
    /// The DRM format modifier, such as `DRM_FORMAT_MOD_LINEAR` (0).
    pub modifier: u64,
    /// The distance in bytes between the starts of two rows.
    pub stride: u32,
    /// Where the first row starts, in bytes from the start of the buffer.
    pub offset: u32,
}

impl DmaBufTexture {
    /// Takes ownership of `fd`, a dma-buf file descriptor of the buffer.
    pub fn new(fd: std::os::fd::OwnedFd, layout: DmaBufLayout) -> Self {
        Self {
            fd: std::sync::Arc::new(fd),
            layout,
            acquire: None,
            lease: None,
        }
    }

    /// Ties the buffer's content to `lease`. GPUI keeps a clone until the GPU has finished the last frame that draws
    /// this texture, so a producer that finds its own the only one left can write the buffer again.
    #[must_use]
    pub fn with_lease(mut self, lease: Lease) -> Self {
        self.lease = Some(lease);
        self
    }

    /// The lease, for GPUI's renderer to hold while the GPU reads. Not for applications.
    #[doc(hidden)]
    pub fn lease(&self) -> Option<Lease> {
        self.lease.clone()
    }

    /// The buffer alone, for a cache that keeps it open whatever it contains. Not for applications.
    #[doc(hidden)]
    pub fn without_lease(&self) -> Self {
        Self {
            lease: None,
            ..self.clone()
        }
    }

    /// Makes GPUI wait for `fence` before it first draws this texture. `fence` is a `sync_file` descriptor, such as
    /// an EGL native fence's (`EGL_ANDROID_native_fence_sync`) or a Vulkan semaphore's exported one, which signals
    /// when the producer has finished writing the buffer. It replaces a `glFinish` on the producer's side.
    ///
    /// The fence is waited for once, however many clones are painted or for however many frames; give each new
    /// frame of a buffer its own fence by calling this on a fresh clone. A fence that does not signal within 100 ms
    /// is given up on, with a warning, and the frame is drawn anyway.
    #[must_use]
    pub fn with_acquire_fence(mut self, fence: std::os::fd::OwnedFd) -> Self {
        self.acquire = Some(std::sync::Arc::new(AcquireFence {
            fd: fence,
            consumed: std::sync::atomic::AtomicBool::new(false),
        }));
        self
    }

    /// The acquire fence, the first time this is called for it, and `None` after, or without one. Called by GPUI's
    /// renderer. Not for applications.
    #[doc(hidden)]
    pub fn take_acquire_fence(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        let acquire = self.acquire.as_ref()?;
        let already = acquire
            .consumed
            .swap(true, std::sync::atomic::Ordering::AcqRel);
        (!already).then(|| std::os::fd::AsFd::as_fd(&acquire.fd))
    }

    /// Duplicates `fd`, a dma-buf file descriptor of the buffer, so the caller keeps its own.
    pub fn duplicate(
        fd: std::os::fd::BorrowedFd<'_>,
        layout: DmaBufLayout,
    ) -> std::io::Result<Self> {
        Ok(Self::new(fd.try_clone_to_owned()?, layout))
    }

    /// The dma-buf file descriptor.
    pub fn fd(&self) -> std::os::fd::BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(&*self.fd)
    }

    /// The buffer's layout.
    pub fn layout(&self) -> DmaBufLayout {
        self.layout
    }

    /// The buffer's size in pixels.
    pub fn size(&self) -> Size<crate::DevicePixels> {
        // Saturating: a layout is not trusted, and a wrapped negative size would reach the layout maths.
        crate::size(
            crate::DevicePixels(i32::try_from(self.layout.width).unwrap_or(i32::MAX)),
            crate::DevicePixels(i32::try_from(self.layout.height).unwrap_or(i32::MAX)),
        )
    }
}

/// Two dma-buf textures are equal if they share one descriptor and one acquire fence (or none), as clones do.
/// Duplicates of a descriptor are not equal.
impl PartialEq for DmaBufTexture {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.fd, &other.fd)
            && match (&self.acquire, &other.acquire) {
                (None, None) => true,
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

impl Eq for DmaBufTexture {}

/// What GPUI's renderer can import as a [`DmaBufTexture`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DmaBufImport {
    /// The DRM render node of the device GPUI renders with, as its device number (`major`, `minor`), when the
    /// renderer reports it. Buffers allocated there import without crossing devices.
    pub render_node: Option<(u32, u32)>,
    /// The DRM format modifiers GPUI imports for single-plane `DRM_FORMAT_ABGR8888` buffers, in order of preference.
    /// `DRM_FORMAT_MOD_LINEAR` (0) is always among them.
    pub modifiers: Vec<u64>,
}

static DMA_BUF_IMPORT: std::sync::Mutex<Option<DmaBufImport>> = std::sync::Mutex::new(None);

/// What GPUI's renderer can import as a [`DmaBufTexture`], once it has a device: `None` before, and when the renderer
/// cannot import dma-bufs at all. Every window shares one device, so this holds for all of them.
pub fn dma_buf_import() -> Option<DmaBufImport> {
    DMA_BUF_IMPORT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Called by GPUI's renderer whenever it creates a device. Not for applications.
#[doc(hidden)]
pub fn set_dma_buf_import(import: Option<DmaBufImport>) {
    *DMA_BUF_IMPORT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = import;
}

