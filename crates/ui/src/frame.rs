//! Where the page is in the window. Some desktops, GNOME for one, draw no frame around a window: Bunker then draws a
//! title bar itself, and the page is what is under it. Places of the page are measured from its own corner.

use gpui::{Decorations, Pixels, Point, Size, Window, point, px};

/// Height of the title bar.
pub const BAR: f32 = 36.;

/// Whether the desktop leaves the title bar and the edges to Bunker.
pub fn is_ours(window: &Window) -> bool {
    !window.is_fullscreen() && matches!(window.window_decorations(), Decorations::Client { .. })
}

/// Where the page starts.
pub fn top(window: &Window) -> Pixels {
    px(if is_ours(window) { BAR } else { 0. })
}

/// The size of the page.
pub fn view(window: &Window) -> Size<Pixels> {
    let all = window.viewport_size();
    Size { height: (all.height - top(window)).max(px(1.)), ..all }
}

/// A point of the window, as one of the page.
pub fn inside(at: Point<Pixels>, window: &Window) -> Point<Pixels> {
    at - point(px(0.), top(window))
}
