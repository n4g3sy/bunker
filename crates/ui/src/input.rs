//! One line of text to type. GPUI provides the plumbing (IME, shaping), not the field.
//! Follows the `input` example of GPUI (Apache-2.0).

use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle,
    Window, div, fill, point, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::{alpha, theme};

/// The text changed.
pub struct Changed;

pub struct TextField {
    focus: FocusHandle,
    text: SharedString,
    placeholder: SharedString,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    scroll: Pixels,
    selecting: bool,
    secret: bool,
}

impl EventEmitter<Changed> for TextField {}

impl TextField {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: SharedString::default(),
            placeholder: placeholder.into(),
            selected: 0..0,
            reversed: false,
            marked: None,
            line: None,
            bounds: None,
            scroll: px(0.),
            selecting: false,
            secret: false,
        }
    }

    /// Shows dots, for a password or a PIN.
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    /// The Tab key stops here.
    pub fn tabbed(mut self) -> Self {
        self.focus = self.focus.tab_stop(true);
        self
    }

    pub fn text(&self) -> &SharedString {
        &self.text
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.selected = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        cx.emit(Changed);
        cx.notify();
    }

    /// Selects everything, so that typing replaces it.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// What is drawn: one dot per character when it is secret.
    fn shown(&self) -> SharedString {
        if self.secret { "•".repeat(self.text.chars().count()).into() } else { self.text.clone() }
    }

    /// Offset in the drawn text of an offset in the real one.
    fn to_shown(&self, offset: usize) -> usize {
        if self.secret { self.text[..offset].chars().count() * '•'.len_utf8() } else { offset }
    }

    fn offset_of_shown(&self, offset: usize) -> usize {
        if !self.secret {
            return offset;
        }
        self.text.char_indices().nth(offset / '•'.len_utf8()).map_or(self.text.len(), |(i, _)| i)
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset
        } else {
            self.selected.end = offset
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn before(&self, offset: usize, word: bool) -> usize {
        let find = |mut starts: Box<dyn DoubleEndedIterator<Item = usize> + '_>| starts.rfind(|&i| i < offset);
        let found = if word {
            find(Box::new(self.text.unicode_word_indices().map(|(i, _)| i)))
        } else {
            find(Box::new(self.text.grapheme_indices(true).map(|(i, _)| i)))
        };
        found.unwrap_or(0)
    }

    fn after(&self, offset: usize, word: bool) -> usize {
        let found = if word {
            self.text.unicode_word_indices().map(|(i, w)| i + w.len()).find(|&i| i > offset)
        } else {
            self.text.grapheme_indices(true).map(|(i, _)| i).find(|&i| i > offset)
        };
        found.unwrap_or(self.text.len())
    }

    fn at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (&self.bounds, &self.line) else { return 0 };
        if self.text.is_empty() {
            return 0;
        }
        self.offset_of_shown(line.closest_index_for_x(position.x - bounds.left() + self.scroll))
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let (shift, control) = (key.modifiers.shift, key.modifiers.control);
        if key.modifiers.alt || key.modifiers.platform {
            return;
        }
        let go = |this: &mut Self, to: usize, window: &mut Window, cx: &mut Context<Self>| {
            if shift { this.select_to(to, window, cx) } else { this.move_to(to, window, cx) }
        };
        match key.key.as_str() {
            "left" if !shift && !self.selected.is_empty() => self.move_to(self.selected.start, window, cx),
            "right" if !shift && !self.selected.is_empty() => self.move_to(self.selected.end, window, cx),
            "left" => go(self, self.before(self.cursor(), control), window, cx),
            "right" => go(self, self.after(self.cursor(), control), window, cx),
            "home" => go(self, 0, window, cx),
            "end" => go(self, self.text.len(), window, cx),
            "backspace" | "delete" => {
                if self.selected.is_empty() {
                    let cursor = self.cursor();
                    let to =
                        if key.key == "delete" { self.after(cursor, control) } else { self.before(cursor, control) };
                    self.select_to(to, window, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "a" if control => self.select_all(cx),
            "c" | "x" if control => {
                if !self.selected.is_empty() && !self.secret {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_string()));
                    if key.key == "x" {
                        self.replace_text_in_range(None, "", window, cx);
                    }
                }
            }
            "v" if control => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace_text_in_range(None, text.replace(['\n', '\r'], " ").trim(), window, cx);
                }
            }
            // The rest is for the screen, or text that comes through the input handler.
            _ => return,
        }
        cx.stop_propagation();
    }

    fn offset_of_utf16(&self, offset: usize) -> usize {
        let mut units = 0;
        self.text
            .char_indices()
            .find(|(_, c)| {
                let here = units >= offset;
                units += c.len_utf16();
                here
            })
            .map_or(self.text.len(), |(i, _)| i)
    }

    fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let count = |to: usize| self.text[..to].encode_utf16().count();
        count(range.start)..count(range.end)
    }

    fn splice(&mut self, range: Option<Range<usize>>, new: &str) -> usize {
        let range = range
            .map(|r| self.offset_of_utf16(r.start)..self.offset_of_utf16(r.end))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.text = format!("{}{new}{}", &self.text[..range.start], &self.text[range.end..]).into();
        self.reversed = false;
        range.start
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.offset_of_utf16(range.start)..self.offset_of_utf16(range.end);
        actual.replace(self.to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.to_utf16(&self.selected), reversed: self.reversed })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.offset_of_utf16(range.start)..self.offset_of_utf16(range.end);
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.splice(range, new) + new.len();
        self.selected = end..end;
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.splice(range, new);
        self.marked = (!new.is_empty()).then(|| start..start + new.len());
        let base = self.to_utf16(&(start..start)).start;
        self.selected = selected.map_or(start + new.len()..start + new.len(), |s| {
            self.offset_of_utf16(base + s.start)..self.offset_of_utf16(base + s.end)
        });
        window.notify_text_input_changed(&self.focus);
        cx.emit(Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let x = |offset| bounds.left() - self.scroll + line.x_for_index(self.to_shown(self.offset_of_utf16(offset)));
        Some(Bounds::from_corners(point(x(range.start), bounds.top()), point(x(range.end), bounds.bottom())))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.at(position);
        Some(self.to_utf16(&(offset..offset)).start)
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TextField {
    /// Only the text: the frame around it is the screen's.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("field")
            .role(gpui::accesskit::Role::TextInput)
            .aria_label(self.placeholder.clone())
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    this.selecting = true;
                    let at = this.at(event.position);
                    match event.click_count {
                        1 if event.modifiers.shift => this.select_to(at, window, cx),
                        1 => this.move_to(at, window, cx),
                        _ => {
                            this.selected = 0..this.text.len();
                            this.reversed = false;
                            cx.notify();
                        }
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.selecting = false))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if this.selecting && event.dragging() {
                    this.select_to(this.at(event.position), window, cx);
                }
            }))
            .child(Line { field: cx.entity() })
    }
}

struct Line {
    field: Entity<TextField>,
}

struct Drawn {
    line: ShapedLine,
    mark: Option<PaintQuad>,
    scroll: Pixels,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Option<Drawn>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Drawn> {
        let t = theme(cx);
        let field = self.field.read(cx);
        let style = window.text_style();
        let (text, color) = if field.text.is_empty() {
            (field.placeholder.clone(), t.muted.into())
        } else {
            (field.shown(), style.color)
        };
        let run = |len: usize, underlined: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: underlined.then_some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
            strikethrough: None,
        };
        let runs = match &field.marked {
            Some(marked) if !field.secret => vec![
                run(marked.start, false),
                run(marked.len(), true),
                run(text.len().saturating_sub(marked.end), false),
            ],
            _ => vec![run(text.len(), false)],
        };
        let runs: Vec<TextRun> = runs.into_iter().filter(|r| r.len > 0).collect();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(text, font_size, &runs, None);
        let x = |offset| line.x_for_index(field.to_shown(offset));
        // The cursor stays visible in a text longer than the field.
        let cursor = if field.text.is_empty() { px(0.) } else { x(field.cursor()) };
        let scroll = field.scroll.min(cursor).max(cursor - bounds.size.width + px(2.)).max(px(0.));
        let quad = |from: Pixels, to: Pixels, color| {
            let corner = point(bounds.left() + from - scroll, bounds.top());
            fill(Bounds::new(corner, size(to - from, bounds.size.height)), color)
        };
        let mark = if field.selected.is_empty() {
            field.focus.is_focused(window).then(|| quad(cursor, cursor + px(1.5), t.fg))
        } else {
            Some(quad(x(field.selected.start), x(field.selected.end), alpha(t.fg, 0.2)))
        };
        Some(Drawn { line, mark, scroll })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        drawn: &mut Option<Drawn>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        let Some(Drawn { line, mark, scroll }) = drawn.take() else { return };
        if let Some(mark) = mark {
            window.paint_quad(mark);
        }
        let origin = point(bounds.left() - scroll, bounds.top());
        if let Err(error) = line.paint(origin, window.line_height(), gpui::TextAlign::Left, None, window, cx) {
            log::warn!("text cannot be painted: {error}");
        }
        self.field.update(cx, |field, _| {
            field.line = Some(line);
            field.bounds = Some(bounds);
            field.scroll = scroll;
        });
    }
}
