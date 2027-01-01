//! The render thread: owns the GBM device, EGL display and context, mpv's render contexts and every
//! GL object; renders each frame of each mpv into the next buffer of its ring and publishes it.

#![allow(unsafe_code)]

use std::fs::File;
use std::os::fd::AsRawFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread::JoinHandle;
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

/// What an output asks of the render thread.
#[derive(Default)]
struct Wake {
    mpv_frame: bool,
    size: (u32, u32),
}

/// State shared between the consumer, mpv's update callback and the render thread, for one mpv core.
pub(crate) struct Shared {
    wake: Mutex<Wake>,
    bell: Arc<Bell>,
    latest: Mutex<Option<Frame>>,
    /// Its producer is being dropped.
    gone: AtomicBool,
}

impl Shared {
    fn new(bell: Arc<Bell>, size: (u32, u32)) -> Self {
        let wake = Mutex::new(Wake { size, ..Wake::default() });
        Self { wake, bell, latest: Mutex::new(None), gone: AtomicBool::new(false) }
    }

    pub(crate) fn set_size(&self, size: (u32, u32)) {
        if std::mem::replace(&mut lock(&self.wake).size, size) != size {
            self.bell.ring();
        }
    }
    pub(crate) fn latest(&self) -> Option<Frame> {
        lock(&self.latest).clone()
    }
    pub(super) fn mpv_frame(&self) {
        lock(&self.wake).mpv_frame = true;
        self.bell.ring();
    }
}

/// Wakes the render thread, and tells it which outputs come and go.
#[derive(Default)]
struct Bell {
    calls: Mutex<Calls>,
    cv: Condvar,
}

#[derive(Default)]
struct Calls {
    rung: bool,
    stop: bool,
    orders: Vec<Order>,
}

enum Order {
    Add(Box<Asked>, SyncSender<Result<()>>),
    /// Answers once nothing of it is left.
    Remove(Arc<Shared>, SyncSender<()>),
}

impl Bell {
    fn ring(&self) {
        lock(&self.calls).rung = true;
        self.cv.notify_one();
    }

    fn order(&self, order: Order) {
        lock(&self.calls).orders.push(order);
        self.ring();
    }

    /// Waits to be rung. Nothing once the thread has to stop.
    fn wait(&self) -> Option<Vec<Order>> {
        let mut calls = lock(&self.calls);
        while !calls.rung && !calls.stop {
            calls = self.cv.wait(calls).unwrap_or_else(PoisonError::into_inner);
        }
        calls.rung = false;
        (!calls.stop).then(|| std::mem::take(&mut calls.orders))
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
/// next one waits for the last one to be gone. Pictures shown side by side share one: see [`Studio`].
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
/// The same when others wait for the thread.
const FREE_TIMEOUT_SHARED: Duration = Duration::from_millis(4);

/// The ring of the render thread.
struct Ring {
    slots: Vec<Slot>,
    size: (u32, u32),
}

impl Ring {
    /// A buffer nobody reads. The consumer lets go within a frame or two: wait for that rather than lose the frame,
    /// but not for a window that is stuck.
    fn free(&self, shared: &Shared, most: Duration) -> Option<&Slot> {
        let since = Instant::now();
        loop {
            if let Some(slot) = self.slots.iter().find(|slot| slot.is_free()) {
                return Some(slot);
            }
            if since.elapsed() > most || shared.gone.load(Ordering::Acquire) {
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

/// A new output for the render thread.
struct Asked {
    core: Arc<Mpv>,
    shared: Arc<Shared>,
    modifier: Arc<AtomicU64>,
    on_frame: OnFrame,
    explicit_sync: bool,
}

/// A render thread, with its graphics device and its GL context. Several producers can share one: then it draws the
/// pictures of their players in turn.
pub struct Studio {
    bell: Arc<Bell>,
    handle: Option<JoinHandle<()>>,
    device: DrmDevice,
    modifiers: Vec<u64>,
}

impl Studio {
    /// Starts a thread for several producers. There is one at a time in a process, and a producer without a studio has
    /// its own: this waits for the last one to be dropped, and fails if it is not after a few seconds.
    ///
    /// The thread waits for no frame, so each player needs `video-timing-offset=0` to be on time.
    pub fn new(device: Option<DrmDevice>, modifiers: Vec<u64>) -> Result<Arc<Self>> {
        Self::open(device, modifiers, false)
    }

    pub(super) fn open(device: Option<DrmDevice>, modifiers: Vec<u64>, alone: bool) -> Result<Arc<Self>> {
        if modifiers.is_empty() {
            return Err(PlayerError::InvalidArgument("modifiers must not be empty".into()));
        }
        let bell = Arc::new(Bell::default());
        let (ready, answer) = sync_channel::<Result<DrmDevice>>(1);
        let (rung, allowed) = (Arc::clone(&bell), modifiers.clone());
        let handle = std::thread::Builder::new()
            .name("player-dmabuf".into())
            .spawn(move || run(&rung, device, &allowed, alone, &ready))?;
        match answer.recv() {
            Ok(Ok(device)) => Ok(Arc::new(Self { bell, handle: Some(handle), device, modifiers })),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => Err(render_err("the render thread exited during setup")),
        }
    }

    pub(super) fn add(
        self: Arc<Self>,
        core: Arc<Mpv>,
        size: (u32, u32),
        on_frame: OnFrame,
        explicit_sync: bool,
    ) -> Result<FrameProducer> {
        let shared = Arc::new(Shared::new(Arc::clone(&self.bell), size));
        let modifier = Arc::new(AtomicU64::new(self.modifiers[0]));
        let asked =
            Asked { core, shared: Arc::clone(&shared), modifier: Arc::clone(&modifier), on_frame, explicit_sync };
        let (ready, answer) = sync_channel(1);
        self.bell.order(Order::Add(Box::new(asked), ready));
        answer.recv().map_err(|_| render_err("the render thread is gone"))??;
        Ok(FrameProducer { shared, device: self.device, modifier, studio: self })
    }

    /// Returns once the thread uses nothing of it any more.
    pub(super) fn remove(&self, shared: &Arc<Shared>) {
        shared.gone.store(true, Ordering::Release);
        let (done, answer) = sync_channel(1);
        self.bell.order(Order::Remove(Arc::clone(shared), done));
        if answer.recv().is_err() {
            tracing::error!("the render thread is gone");
        }
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        lock(&self.bell.calls).stop = true;
        self.bell.cv.notify_one();
        if let Some(handle) = self.handle.take()
            && handle.join().is_err()
        {
            tracing::error!("dma-buf render thread panicked");
        }
    }
}

/// An mpv core on the render thread. Field order is drop order.
struct Output {
    ctx: MpvRender,
    _decoder: File,
    asked: Asked,
    ring: Ring,
    sequence: u64,
    have_video: bool,
    /// The size last asked for, which `ring.size` is not when its buffers could not be allocated.
    size: (u32, u32),
}

impl Output {
    fn new(gpu: &Gpu, asked: Asked) -> Result<Self> {
        let decoder = gpu.device.decoder()?;
        // SAFETY: the GL context of `gpu` is current on this thread, which uses and drops the render context before
        // `gpu`; the decoder file is dropped after it.
        let ctx = unsafe { MpvRender::new(Arc::clone(&asked.core), decoder.as_raw_fd(), Arc::clone(&asked.shared)) }?;
        let ring = Ring { slots: vec![], size: (0, 0) };
        Ok(Self { ctx, _decoder: decoder, asked, ring, sequence: 0, have_video: false, size: (0, 0) })
    }

    /// Draws the new frame of mpv, if there is one, or the last one again at a new size.
    fn work(&mut self, gpu: &Gpu, modifiers: &[u64], alone: bool) {
        let shared = &self.asked.shared;
        let (mpv_frame, size) = {
            let mut wake = lock(&shared.wake);
            (std::mem::take(&mut wake.mpv_frame), wake.size)
        };
        let mut resized = size != self.size;
        if !mpv_frame && !resized {
            return;
        }
        self.size = size;
        if resized && let Err(e) = self.ring.rebuild(gpu, size, modifiers, &self.asked.modifier) {
            tracing::error!(%e, "cannot rebuild the dma-buf ring");
            resized = false;
        }
        let new_frame = mpv_frame && self.ctx.has_new_frame();
        self.have_video |= new_frame;
        if self.ring.slots.is_empty() || !(new_frame || (resized && self.have_video)) {
            return;
        }
        let Some(slot) = self.ring.free(shared, if alone { FREE_TIMEOUT } else { FREE_TIMEOUT_SHARED }) else {
            tracing::debug!("every buffer is in use, a frame is lost");
            return;
        };
        let (w, h) = self.ring.size;
        // Unflipped: the top picture row goes to the buffer's first row, as importers read it.
        if let Err(e) = self.ctx.render(slot.fbo.0.get() as i32, w as i32, h as i32, alone) {
            tracing::warn!(%e, "mpv render failed");
            return;
        }
        self.sequence += 1;
        // Another API reads the buffer next and not every driver orders it after our writes: hand
        // over a fence when the consumer waits for it, otherwise wait for completion here.
        let fence = self.asked.explicit_sync.then(|| {
            // SAFETY: GL context current on this thread.
            gpu.display.export_fence(|| unsafe { gpu.gl.flush() })
        });
        let acquire_fence = fence.flatten().map(Arc::new);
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
            sequence: self.sequence,
            acquire_fence,
            lease: Arc::clone(&slot.lease),
        });
        (self.asked.on_frame)();
    }

    fn close(mut self, gpu: &Gpu) {
        self.ring.release(&gpu.gl);
    }
}

fn run(bell: &Bell, device: Option<DrmDevice>, modifiers: &[u64], alone: bool, ready: &SyncSender<Result<DrmDevice>>) {
    // Held until everything below is dropped.
    let _turn = match turn() {
        Ok(turn) => turn,
        Err(e) => {
            _ = ready.send(Err(e));
            return;
        }
    };
    let gpu = match Gpu::select(device, modifiers) {
        Ok(gpu) => gpu,
        Err(e) => {
            _ = ready.send(Err(e));
            return;
        }
    };
    _ = ready.send(Ok(gpu.node.device));
    let mut outputs: Vec<Output> = vec![];
    while let Some(orders) = bell.wait() {
        for order in orders {
            match order {
                Order::Add(asked, ready) => {
                    let made = Output::new(&gpu, *asked).map(|output| outputs.push(output));
                    _ = ready.send(made);
                }
                Order::Remove(shared, done) => {
                    if let Some(k) = outputs.iter().position(|o| Arc::ptr_eq(&o.asked.shared, &shared)) {
                        outputs.remove(k).close(&gpu);
                    }
                    _ = done.send(());
                }
            }
        }
        for output in &mut outputs {
            output.work(&gpu, modifiers, alone);
        }
    }
    for output in outputs {
        output.close(&gpu);
    }
}
