//! The film goes on in a corner of the window while something else is looked for.

use gpui::prelude::*;
use gpui::{AnyElement, Context, CursorStyle, MouseButton, Window, div, px};
use library::Art;
use ui::theme::{Type, over, theme};
use ui::{Button, Look, Tip, art};

use super::Screen;
use super::film::heading;
use crate::i18n::tr;
use crate::layout::{CORNER_BAR, CORNER_PAD};
use crate::state::View;

/// The panel around the film.
const RADIUS: f32 = 15.;
/// How much of the film was seen, under it.
const LINE: f32 = 3.;

/// The page the film comes back over. The picture goes with the film and the title is that of the film from the first
/// image: without this the page would be gone at once, instead of under the black that comes in.
pub(super) struct Under {
    title: usize,
    still: Option<Art>,
}

impl Screen {
    /// The page that goes, for as long as something of it shows.
    pub(super) fn under(&self) -> Option<&Under> {
        self.under.as_ref().filter(|_| self.state.view == View::Play && self.motion.black.alpha() < 0.99)
    }

    /// Its picture.
    pub(super) fn under_still(&self, window: &Window, cx: &gpui::App) -> Option<AnyElement> {
        let still = self.under()?.still.as_ref()?;
        let view = ui::frame::view(window);
        let image = art::get(still, view.width.into(), view.height.into(), window, cx)?;
        Some(div().absolute().inset_0().child(art::instant(image, 0.)).into_any_element())
    }

    /// The title whose name is on the picture, and whether it is only going.
    pub(super) fn on_picture(&self) -> (usize, bool) {
        self.under().map_or((self.state.current, false), |under| (under.title, true))
    }

    /// The film leaves the window to its page, and goes on in the corner.
    pub(super) fn shrink_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.view != View::Play {
            return;
        }
        let after = self.episodes_after();
        let Some(p) = &mut self.playing else { return };
        (p.menu, p.keys, p.after) = (None, false, after);
        p.line.leave();
        if std::mem::take(&mut p.full) && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.motion.film_to_corner();
        (self.state.mini, self.state.view) = (true, View::Title);
        (self.state.scenes, self.state.hot_card, self.page.strip) = (false, None, false);
        self.flight = None;
        window.focus(&self.focus, cx);
        self.changed(cx);
    }

    /// And comes back.
    pub(super) fn grow_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing.is_none() || !self.state.mini {
            return;
        }
        self.drop_small(window, cx);
        let Some(p) = &mut self.playing else { return };
        // At once at the size it will have: it is looked at from the first image.
        p.forget_size();
        let title = self.library.find(&p.key);
        let still = self.library.titles.get(self.state.current).and_then(|t| t.backdrop.clone());
        self.under = Some(Under { title: self.state.current, still });
        self.state.mini = false;
        if let Some(title) = title.filter(|&t| t != self.state.current || self.state.view != View::Title) {
            self.open_title(title, window, cx);
        }
        self.motion.film_from_corner();
        self.state.open = false;
        self.state.view = View::Play;
        self.last_input = std::time::Instant::now();
        window.focus(&self.focus, cx);
        self.changed(cx);
    }

    /// Whether the film that plays, in the corner or not, is the one whose page is open.
    pub(super) fn plays_here(&self) -> bool {
        let here = self.library.titles.get(self.state.current).map(|t| &t.id);
        self.playing.as_ref().is_some_and(|p| !self.state.mini || Some(&p.key) == here)
    }

    pub(super) fn corner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.playing.as_ref().filter(|_| self.state.mini && self.small.is_none())?;
        let (b, shown) = self.motion.corner();
        let t = theme(cx);
        let pad = CORNER_PAD * shown;
        let (play, name) = if p.on { ("pause", tr("Pause", "Pause")) } else { ("play", tr("Lecture", "Play")) };
        let film = p.picture().map(|(picture, opacity)| {
            div().absolute().inset_0().opacity(opacity).child(stage::film(picture, stage::Fit::Cover, px(b.r)))
        });
        let line = div()
            .absolute()
            .left_0()
            .bottom_0()
            .w_full()
            .h(px(LINE))
            .bg(over::track())
            .child(div().h_full().w(gpui::relative(p.share())).bg(over::primary()));
        let picture = div()
            .id("corner-film")
            .debug_selector(|| "corner-film".into())
            .role(gpui::accesskit::Role::Button)
            .aria_label(tr("Revenir au film", "Back to the film"))
            .absolute()
            .left(px(pad))
            .top(px(pad))
            .w(px(b.w))
            .h(px(b.h))
            .rounded(px(b.r))
            .overflow_hidden()
            .bg(gpui::black())
            .tab_index(0)
            .focus_visible(|s| s.border_2().border_color(over::text()))
            .cursor(CursorStyle::PointingHand)
            .children(film)
            .child(line)
            .on_click(cx.listener(|this, _, window, cx| this.grow_film(window, cx)));
        let bar = div()
            .absolute()
            .left(px(pad))
            .right(px(pad))
            .bottom_0()
            .h(px(CORNER_BAR))
            .opacity(shown)
            .flex()
            .items_center()
            .gap(px(2.))
            .child(div().flex_1().min_w_0().pl(px(6.)).medium(13.5).text_color(t.fg).truncate().child(heading(&p.what)))
            .child(
                Button::new("corner-toggle", Look::Bare)
                    .icon(play)
                    .small()
                    .tip(Tip::new(name).key(tr("Ctrl Espace", "Ctrl Space")))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_play(window, cx))),
            )
            .child(
                Button::new("corner-small", Look::Bare)
                    .icon("pip")
                    .small()
                    .tip(Tip::new(tr("Petite fenêtre", "Picture in Picture")))
                    .on_click(cx.listener(|this, _, window, cx| this.open_small(false, window, cx))),
            )
            .child(
                Button::new("corner-close", Look::Bare)
                    .icon("close")
                    .small()
                    .tip(Tip::new(tr("Arrêter le film", "Stop the film")))
                    .on_click(cx.listener(|this, _, window, cx| this.quit_film(window, cx))),
            );
        let panel = div()
            .id("corner")
            .absolute()
            .left(px(b.x - pad))
            .top(px(b.y - pad))
            .w(px(b.w + 2. * pad))
            .h(px(b.h + pad + CORNER_BAR * shown))
            .rounded(px(RADIUS))
            .bg(t.raised)
            .border_1()
            .border_color(t.line)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(picture)
            .child(bar);
        Some(panel.into_any_element())
    }
}
