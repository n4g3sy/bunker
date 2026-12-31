//! A virtual pointer for the headless session. After `vpointer.c` of the same author's Kumihan.

use anyhow::{Context, Result};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

/// Linux's `BTN_LEFT`.
const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);

pub struct Pointer {
    queue: EventQueue<State>,
    pointer: ZwlrVirtualPointerV1,
    size: (u32, u32),
    start: std::time::Instant,
}

impl Pointer {
    pub fn connect(socket: &std::path::Path, size: (u32, u32)) -> Result<Self> {
        let stream = std::os::unix::net::UnixStream::connect(socket).context("connecting the pointer")?;
        let connection = Connection::from_socket(stream)?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
        let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&handle, 1..=1, ())?;
        let pointer = manager.create_virtual_pointer(Some(&seat), &handle, ());
        queue.roundtrip(&mut State)?;
        Ok(Self { queue, pointer, size, start: std::time::Instant::now() })
    }

    fn now(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    fn commit(&mut self) -> Result<()> {
        self.pointer.frame();
        self.queue.roundtrip(&mut State)?;
        Ok(())
    }

    pub fn move_to(&mut self, x: f32, y: f32) -> Result<()> {
        // In tenths of a pixel, so that slow drags are not a staircase.
        let (x, y) = ((x.max(0.) * 10.) as u32, (y.max(0.) * 10.) as u32);
        self.pointer.motion_absolute(self.now(), x, y, self.size.0 * 10, self.size.1 * 10);
        self.commit()
    }

    pub fn button(&mut self, pressed: bool) -> Result<()> {
        self.press(LEFT, pressed)
    }

    pub fn right_button(&mut self, pressed: bool) -> Result<()> {
        self.press(RIGHT, pressed)
    }

    fn press(&mut self, button: u32, pressed: bool) -> Result<()> {
        let state = if pressed { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released };
        self.pointer.button(self.now(), button, state);
        self.commit()
    }

    pub fn scroll(&mut self, dx: f64, dy: f64) -> Result<()> {
        self.pointer.axis_source(wl_pointer::AxisSource::Finger);
        if dx != 0. {
            self.pointer.axis(self.now(), wl_pointer::Axis::HorizontalScroll, dx);
        }
        if dy != 0. {
            self.pointer.axis(self.now(), wl_pointer::Axis::VerticalScroll, dy);
        }
        self.commit()
    }
}
