//! The render thread: owns the GBM device, EGL display and context, mpv's render context and every
//! GL object; renders each mpv frame into the next ring buffer and publishes it.

#![allow(unsafe_code)]

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use glow::HasContext;
use libmpv2::Mpv;

use super::egl::{self, Context, Display};
use super::gbm::{self, Device, Node, Slot};
use super::mpv::MpvRender;
use super::{DrmDevice, Frame, FrameProducer, OnFrame, RING};
use crate::error::{PlayerError, Result};

fn render_err(message: impl Into<String>) -> PlayerError {
    PlayerError::Render(message.into())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Wake {
    mpv_frame: bool,
    size: (u32, u32),
    stop: bool,
}

/// State shared between the consumer, mpv's update callback and the render thread.
pub(crate) struct Shared {
    wake: Mutex<Wake>,
    cv: Condvar,
    latest: Mutex<Option<Frame>>,
}

impl Shared {
    pub(crate) fn set_size(&self, size: (u32, u32)) {
        let mut wake = lock(&self.wake);
        if wake.size != size {
            wake.size = size;
            self.cv.notify_one();
        }
    }
    pub(crate) fn latest(&self) -> Option<Frame> {
        lock(&self.latest).clone()
    }
    pub(crate) fn stop(&self) {
        lock(&self.wake).stop = true;
        self.cv.notify_one();
    }
    pub(super) fn mpv_frame(&self) {
        lock(&self.wake).mpv_frame = true;
        self.cv.notify_one();
    }
}

/// A node with a GBM device, EGL display and current GL context. Field order is drop order.
struct Gpu {
    gl: glow::Context,
    context: Context,
    display: Rc<Display>,
    device: Rc<Device>,
    node: Node,
}

impl Gpu {
    fn select(device: Option<DrmDevice>, modifiers: &[u64]) -> Result<Gpu> {
        let nodes = gbm::nodes();
        if let Some(device) = device {
            let node = nodes
                .iter()
                .find(|n| n.device == device)
                .ok_or_else(|| render_err(format!("no DRM node has device number {device}")))?;
            return Gpu::new(node, modifiers);
        }
        let mut failures = vec![];
        for node in &nodes {
            match Gpu::new(node, modifiers) {
                Ok(gpu) => return Ok(gpu),
                Err(e) => failures.push(format!("{}: {e}", node.path.display())),
            }
        }
        Err(render_err(format!(
            "no usable DRM node: {}",
            if failures.is_empty() { "none found".into() } else { failures.join("; ") }
        )))
    }

    /// Set up the node and check a buffer with one of `modifiers` can be allocated and drawn into.
    fn new(node: &Node, modifiers: &[u64]) -> Result<Gpu> {
        let device = Device::open(node)?;
        let display = Display::new(Rc::clone(&device))?;
        let context = Context::new(&display)?;
        // SAFETY: `context` is current on this thread and the loader resolves its functions.
        let gl = unsafe { glow::Context::from_loader_function_cstr(egl::get_proc_address) };
        if !gl.supported_extensions().contains("GL_OES_EGL_image") {
            return Err(render_err("the OpenGL driver has no GL_OES_EGL_image"));
        }
        let probe = Slot::new(&device, &display, &context, &gl, (64, 64), modifiers)?;
        probe.delete(&gl);
        Ok(Gpu { gl, context, display, device, node: node.clone() })
    }
}

/// Two of these threads at work in one process crash inside Mesa's Intel driver (25.0.7), whatever they render: the
/// next one waits for the last one to be gone.
static TURN: Mutex<()> = Mutex::new(());
/// Closing a film takes a few tenths of a second.
const TURN_TIMEOUT: Duration = Duration::from_secs(5);

fn turn() -> Result<MutexGuard<'static, ()>> {
    let since = Instant::now();
    loop {
        match TURN.try_lock() {
            Ok(turn) => return Ok(turn),
            Err(TryLockError::Poisoned(turn)) => return Ok(turn.into_inner()),
            Err(TryLockError::WouldBlock) if since.elapsed() > TURN_TIMEOUT => {
                return Err(render_err("another player is still rendering"));
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

const FREE_TIMEOUT: Duration = Duration::from_millis(50);

/// The ring of the render thread.
struct Ring {
    slots: Vec<Slot>,
    size: (u32, u32),
}

impl Ring {
    /// A buffer nobody reads. The consumer lets go within a frame or two: wait for that rather than lose the frame,
    /// but not for a window that is stuck.
    fn free(&self, shared: &Shared) -> Option<&Slot> {
        let since = Instant::now();
        loop {
            if let Some(slot) = self.slots.iter().find(|slot| slot.is_free()) {
                return Some(slot);
            }
            if since.elapsed() > FREE_TIMEOUT || lock(&shared.wake).stop {
                return None;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn release(&mut self, gl: &glow::Context) {
        for slot in self.slots.drain(..) {
            slot.delete(gl);
        }
    }

    /// Replace the buffers with `RING` new ones of `size`, all with one modifier.
    fn rebuild(&mut self, gpu: &Gpu, size: (u32, u32), modifiers: &[u64], current: &AtomicU64) -> Result<()> {
        let make = |m: &[u64]| Slot::new(&gpu.device, &gpu.display, &gpu.context, &gpu.gl, size, m);
        // Keep the modifier in use if the driver can still allocate it at the new size.
        let first = make(&[current.load(Ordering::Relaxed)]).or_else(|_| make(modifiers))?;
        let modifier = first.buffer.modifier;
        let mut slots = vec![first];
        while slots.len() < RING {
            match make(&[modifier]) {
                Ok(slot) => slots.push(slot),
                Err(e) => {
                    // The old buffers stay in use: a picture at the wrong size beats none.
                    slots.into_iter().for_each(|slot| slot.delete(&gpu.gl));
                    return Err(e);
                }
            }
        }
        self.release(&gpu.gl);
        self.slots = slots;
        self.size = size;
        current.store(modifier, Ordering::Relaxed);
        Ok(())
    }
}

/// What the render thread needs besides the core and the shared state.
struct Setup {
    modifiers: Vec<u64>,
    device: Option<DrmDevice>,
    on_frame: OnFrame,
    explicit_sync: bool,
}

pub(super) fn spawn(
    core: Arc<Mpv>,
    size: (u32, u32),
    modifiers: Vec<u64>,
    device: Option<DrmDevice>,
    on_frame: OnFrame,
    explicit_sync: bool,
) -> Result<FrameProducer> {
    let shared = Arc::new(Shared {
        wake: Mutex::new(Wake { size, ..Wake::default() }),
        cv: Condvar::new(),
        latest: Mutex::new(None),
    });
    let modifier = Arc::new(AtomicU64::new(modifiers[0]));
    let (ready_tx, ready_rx) = sync_channel::<Result<DrmDevice>>(1);

    let thread_shared = Arc::clone(&shared);
    let thread_modifier = Arc::clone(&modifier);
    let handle = std::thread::Builder::new().name("player-dmabuf".into()).spawn(move || {
        let setup = Setup { modifiers, device, on_frame, explicit_sync };
        run(core, thread_shared, thread_modifier, setup, ready_tx);
    })?;
    match ready_rx.recv() {
        Ok(Ok(device)) => Ok(FrameProducer { shared, handle: Some(handle), device, modifier }),
        Ok(Err(e)) => {
            let _ = handle.join();
            Err(e)
        }
        Err(_) => Err(render_err("the render thread exited during setup")),
    }
}

fn run(
    core: Arc<Mpv>,
    shared: Arc<Shared>,
    modifier: Arc<AtomicU64>,
    setup: Setup,
    ready: std::sync::mpsc::SyncSender<Result<DrmDevice>>,
) {
    let Setup { modifiers, device, on_frame, explicit_sync } = setup;
    // Held until everything below is dropped.
    let _turn = match turn() {
        Ok(turn) => turn,
        Err(e) => {
            _ = ready.send(Err(e));
            return;
        }
    };
    let setup = || -> Result<(Gpu, MpvRender)> {
        let gpu = Gpu::select(device, &modifiers)?;
        // SAFETY: the GL context of `gpu` is current on this thread, which uses and drops the render
        // context (before `gpu`); the decoder fd stays open as long as `gpu`.
        let ctx = unsafe { MpvRender::new(Arc::clone(&core), gpu.device.decoder_fd(), Arc::clone(&shared)) }?;
        Ok((gpu, ctx))
    };
    // Declared in drop order: the render context goes before the GL context it uses.
    let (gpu, ctx) = match setup() {
        Ok(pair) => pair,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(gpu.node.device));

    let mut ring = Ring { slots: vec![], size: (0, 0) };
    let mut sequence = 0u64;
    let mut have_video = false;
    // The size last asked for, which `ring.size` is not when its buffers could not be allocated.
    let mut asked = ring.size;
    loop {
        let (mpv_frame, size) = {
            let mut wake = lock(&shared.wake);
            while !wake.stop && !wake.mpv_frame && wake.size == asked {
                wake = shared.cv.wait(wake).unwrap_or_else(PoisonError::into_inner);
            }
            if wake.stop {
                break;
            }
            (std::mem::take(&mut wake.mpv_frame), wake.size)
        };
        let mut resized = size != asked;
        asked = size;
        if resized && let Err(e) = ring.rebuild(&gpu, size, &modifiers, &modifier) {
            tracing::error!(%e, "cannot rebuild the dma-buf ring");
            resized = false;
        }
        let new_frame = mpv_frame && ctx.has_new_frame();
        have_video |= new_frame;
        if ring.slots.is_empty() || !(new_frame || (resized && have_video)) {
            continue;
        }
        let Some(slot) = ring.free(&shared) else {
            tracing::debug!("every buffer is in use, a frame is lost");
            continue;
        };
        sequence += 1;
        let (w, h) = ring.size;
        // Unflipped: the top picture row goes to the buffer's first row, as importers read it.
        if let Err(e) = ctx.render(slot.fbo.0.get() as i32, w as i32, h as i32) {
            tracing::warn!(%e, "mpv render failed");
            sequence -= 1;
            continue;
        }
        // Another API reads the buffer next and not every driver orders it after our writes: hand
        // over a fence when the consumer waits for it, otherwise wait for completion here.
        let acquire_fence = explicit_sync
            .then(|| {
                // SAFETY: GL context current on this thread.
                gpu.display.export_fence(|| unsafe { gpu.gl.flush() })
            })
            .flatten()
            .map(Arc::new);
        if acquire_fence.is_none() {
            // SAFETY: GL context current on this thread.
            unsafe { gpu.gl.finish() };
        }
        *lock(&shared.latest) = Some(Frame {
            fd: Arc::clone(&slot.buffer.fd),
            device: gpu.node.device,
            modifier: slot.buffer.modifier,
            stride: slot.buffer.stride,
            offset: slot.buffer.offset,
            width: w,
            height: h,
            sequence,
            acquire_fence,
            lease: Arc::clone(&slot.lease),
        });
        on_frame();
    }
    ring.release(&gpu.gl);
    drop(ctx);
    drop(gpu);
}
