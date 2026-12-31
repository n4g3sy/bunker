//! Where a picture goes in its frame, and the size mpv should render at.

use gpui::{Bounds, Pixels, point, size};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Fills the frame, the excess is cut on both sides.
    Cover,
    /// Shows everything, centred.
    Contain,
}

impl Fit {
    /// The bounds of the whole picture, of width over height `aspect`, for a frame at `frame`.
    pub fn place(self, frame: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
        let (w, h) = (f32::from(frame.size.width), f32::from(frame.size.height));
        if w <= 0. || h <= 0. || aspect <= 0. {
            return frame;
        }
        let wider_than_picture = w / h > aspect;
        let fit_width = match self {
            Fit::Cover => wider_than_picture,
            Fit::Contain => !wider_than_picture,
        };
        let (pw, ph) = if fit_width { (w, w / aspect) } else { (h * aspect, h) };
        // Rounding noise must not turn an exact fit into a crop.
        let (pw, ph) = (if (pw - w).abs() < 0.01 { w } else { pw }, if (ph - h).abs() < 0.01 { h } else { ph });
        Bounds {
            origin: frame.origin + point((w - pw) / 2., (h - ph) / 2.).map(gpui::px),
            size: size(gpui::px(pw), gpui::px(ph)),
        }
    }
}

/// The size to render at so that a picture is never enlarged in either of two frames, in device pixels: a film that
/// grows is rendered at its final size from the start.
pub fn render_size(frames: &[(f32, f32, Fit)], aspect: f32, scale: f32) -> (u32, u32) {
    let width = frames
        .iter()
        .map(|(w, h, fit)| {
            f32::from(fit.place(Bounds::new(Default::default(), size(gpui::px(*w), gpui::px(*h))), aspect).size.width)
        })
        .fold(1., f32::max)
        * scale;
    ((width.round() as u32).max(2), ((width / aspect).round() as u32).max(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    fn frame(w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(10.), px(20.)), size(px(w), px(h)))
    }

    #[test]
    fn cover_cuts_and_contain_leaves_bars() {
        let cover = Fit::Cover.place(frame(100., 100.), 2.);
        assert_eq!((cover.size.width, cover.origin.x), (px(200.), px(-40.)));
        assert_eq!((cover.size.height, cover.origin.y), (px(100.), px(20.)));
        let contain = Fit::Contain.place(frame(100., 100.), 2.);
        assert_eq!((contain.size.height, contain.origin.y), (px(50.), px(45.)));
    }

    #[test]
    fn an_exact_fit_is_not_a_crop() {
        let bounds = frame(1440., 1440. / 2.397);
        assert_eq!(Fit::Cover.place(bounds, 2.397), bounds);
    }

    #[test]
    fn renders_at_the_larger_of_both_ends() {
        let ends = [(212., 119., Fit::Cover), (1440., 900., Fit::Contain)];
        assert_eq!(render_size(&ends, 16. / 9., 1.), (1440, 810));
        assert_eq!(render_size(&ends, 16. / 9., 1.5), (2160, 1215));
    }
}
