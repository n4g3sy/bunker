//! How the film reaches the screen. The only crate that knows: mpv renders into dma-bufs on its own thread, and GPUI
//! draws the last one as part of its scene, so the picture moves with everything else.
//!
//! The canvas and producer pattern comes from Osmose's `player-gpui`, itself after vegidio/player-rs (Apache-2.0).

pub mod geometry;

use std::cell::RefCell;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;

use gpui::{Bounds, Corners, DmaBufLayout, DmaBufTexture, IntoElement, Pixels, Styled, Window, canvas, dma_buf_import};
use player::Player;
use player::dmabuf::{DrmDevice, Frame, FrameProducer};

pub use geometry::Fit;

/// The frames of one mpv core, ready to paint.
pub struct Film {
    producer: FrameProducer,
    painted: RefCell<Option<Picture>>,
}

/// One frame, kept alive for as long as it is painted.
#[derive(Clone)]
pub struct Picture {
    texture: DmaBufTexture,
    sequence: u64,
}

impl Picture {
    /// Width over height of the frame.
    pub fn aspect(&self) -> f32 {
        let layout = self.texture.layout();
        layout.width as f32 / layout.height.max(1) as f32
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }
}

impl Film {
    /// Starts rendering `player`. Must be called before a file is loaded, or mpv finds no video output. The receiver
    /// gets a message when there is a new frame to paint.
    pub fn new(player: &Player) -> player::Result<(Self, flume::Receiver<()>)> {
        let (signal, frames) = flume::bounded(1);
        let producer = build_producer(player, move || _ = signal.try_send(()))?;
        Ok((Self { producer, painted: RefCell::new(None) }, frames))
    }

    /// The size mpv renders at, in device pixels. Rebuilds the buffers: not to be called while the picture moves.
    pub fn set_size(&self, width: u32, height: u32) {
        self.producer.set_size(width, height);
    }

    /// The graphics card mpv renders on, which is the one it can decode with.
    pub fn device(&self) -> Option<DrmDevice> {
        Some(self.producer.device())
    }

    /// The last frame, if there is one.
    pub fn picture(&self) -> Option<Picture> {
        let frame = self.producer.latest()?;
        let mut painted = self.painted.borrow_mut();
        if painted.as_ref().is_none_or(|p| p.sequence != frame.sequence()) {
            match texture(&frame) {
                Ok(texture) => *painted = Some(Picture { texture, sequence: frame.sequence() }),
                Err(error) => log::warn!("a video frame cannot be shown: {error}"),
            }
        }
        painted.clone()
    }
}

/// Paints `picture` over the whole element, whose size, radius and opacity are the caller's.
pub fn film(picture: Picture, fit: Fit, radius: Pixels) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, (), window, _| paint(window, bounds, fit, radius, &picture)).size_full()
}

/// Same as [`film`], inside the paint phase of another element.
pub fn paint(window: &mut Window, bounds: Bounds<Pixels>, fit: Fit, radius: Pixels, picture: &Picture) {
    let whole = fit.place(bounds, picture.aspect());
    window.paint_surface(bounds, whole, Corners::all(radius), picture.texture.clone());
}

fn texture(frame: &Frame) -> std::io::Result<DmaBufTexture> {
    let duplicate = |fd: &OwnedFd| fd.as_fd().try_clone_to_owned();
    let layout = DmaBufLayout {
        width: frame.width(),
        height: frame.height(),
        fourcc: frame.fourcc(),
        modifier: frame.modifier(),
        stride: frame.stride(),
        offset: frame.offset(),
    };
    // GPUI keeps the buffer through the duplicate for as long as it draws it.
    let texture = DmaBufTexture::new(duplicate(frame.fd())?, layout).with_lease(frame.lease());
    match frame.acquire_fence() {
        Some(fence) => Ok(texture.with_acquire_fence(duplicate(fence)?)),
        None => Ok(texture),
    }
}

fn build_producer(player: &Player, on_frame: impl Fn() + Send + Sync + 'static) -> player::Result<FrameProducer> {
    let on_frame = Arc::new(on_frame);
    let signal = {
        let on_frame = Arc::clone(&on_frame);
        move || on_frame()
    };
    // Frames are finished when they arrive (no `explicit_sync`): GPUI would wait for their fence on the UI thread, and
    // mpv's own thread is the one with time to wait.
    // GPUI's own render node and the modifiers it imports, when it reports them.
    if let Some(import) = dma_buf_import()
        && let Some((major, minor)) = import.render_node
    {
        let device = DrmDevice { major, minor };
        let built =
            FrameProducer::builder(player).device(device).modifiers(import.modifiers).on_frame(signal.clone()).build();
        match built {
            Ok(producer) => return Ok(producer),
            Err(error) => log::debug!("cannot render on GPUI's node {device}: {error}"),
        }
    }
    FrameProducer::builder(player).on_frame(signal).build()
}
