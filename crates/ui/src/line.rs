//! One line of text that is shaped once and then only painted. Text in a `div` is shaped, or at least laid out, each
//! frame: under hundreds of moving posters that is most of the frame.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{
    App, FontWeight, Global, Hsla, IntoElement, Pixels, Point, SharedString, Styled, TextAlign, TextRun, TruncateFrom,
    Window, canvas, font, px,
};

use crate::theme::{MONO, SANS};

/// Lines kept when they are not on screen.
const KEPT: usize = 1024;
/// New lines shaped in one frame. In a very fast scroll the others wait: nobody reads them, and the frame is on time.
const PER_FRAME: usize = 9;

#[derive(PartialEq, Eq, Hash)]
struct Key {
    text: SharedString,
    size: u32,
    width: u32,
    color: [u32; 4],
}

#[derive(Default)]
struct Lines(RefCell<Shaped>);

#[derive(Default)]
struct Shaped {
    lines: HashMap<Key, gpui::ShapedLine>,
    /// Asked for since the start of this frame, and new.
    fresh: usize,
}
impl Global for Lines {}

/// `text` in medium weight, cut with an ellipsis at `width`.
pub fn medium(text: SharedString, size: f32, width: f32, color: Hsla) -> impl IntoElement + Styled + use<> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            paint(text, size, width, color, bounds.origin, window, cx);
        },
    )
    .w(px(width))
    .h(px(size * 1.4))
}

/// Same, painted at once at `origin`.
pub fn paint(
    text: SharedString,
    size: f32,
    width: f32,
    color: Hsla,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(line) = shaped(text, size, width, color, window, cx) else { return };
    if let Err(error) = line.paint(origin, px(size * 1.4), TextAlign::Left, None, window, cx) {
        log::warn!("a line cannot be painted: {error}");
    }
}

fn shaped(
    text: SharedString,
    size: f32,
    width: f32,
    color: Hsla,
    window: &Window,
    cx: &mut App,
) -> Option<gpui::ShapedLine> {
    let key = Key {
        text,
        size: size.to_bits(),
        width: width.to_bits(),
        color: [color.h, color.s, color.l, color.a].map(f32::to_bits),
    };
    let Shaped { lines, fresh } = &mut *cx.default_global::<Lines>().0.borrow_mut();
    if let Some(line) = lines.get(&key) {
        return Some(line.clone());
    }
    *fresh += 1;
    if *fresh > PER_FRAME {
        if *fresh == PER_FRAME + 1 {
            window.on_next_frame(|window, _| window.refresh());
        }
        return None;
    }
    let mut font = font(SANS);
    font.weight = gpui::FontWeight::MEDIUM;
    let run = TextRun {
        len: key.text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let system = window.text_system();
    let runs = [run];
    let (cut, runs) =
        system.line_wrapper(font, px(size)).truncate_line(key.text.clone(), px(width), "…", &runs, TruncateFrom::End);
    let line = system.shape_line(cut, px(size), &runs, None);
    if lines.len() >= KEPT {
        lines.clear();
    }
    lines.insert(key, line.clone());
    Some(line)
}

const FACES: [(&str, FontWeight); 8] = [
    (SANS, FontWeight::NORMAL),
    (SANS, FontWeight::MEDIUM),
    (SANS, FontWeight::SEMIBOLD),
    (MONO, FontWeight::NORMAL),
    (MONO, FontWeight::MEDIUM),
    ("Geist T18", FontWeight::SEMIBOLD),
    ("Geist T25", FontWeight::SEMIBOLD),
    ("Geist T35", FontWeight::SEMIBOLD),
];

/// Reads the font number `k` before it is needed: the first text in a face takes ten milliseconds or more, and it would
/// be in the middle of the motion that opens a page. Returns whether there was one.
pub fn warm(k: usize, window: &Window) -> bool {
    let Some((family, weight)) = FACES.get(k).copied() else { return false };
    let text = SharedString::from("Aàbcçdeéèêfghijklmnoôpqrstuùvwxyz ÀÉBCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789 ,.:’·×");
    let mut font = font(family);
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let since = std::time::Instant::now();
    window.text_system().shape_line(text, px(16.), &[run], None);
    log::debug!("{family} read in {:?}", since.elapsed());
    true
}

/// To be called once per frame, while building it.
pub fn start_frame(cx: &mut App) {
    cx.default_global::<Lines>().0.borrow_mut().fresh = 0;
}
