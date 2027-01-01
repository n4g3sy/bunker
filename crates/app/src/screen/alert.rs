//! What says that a match is about to start: a card of Bunker in the corner of the screen, above the other windows.
//! Some desktops, GNOME for one, let no app do that: there it is a notification of the desktop.

use std::time::{Duration, Instant};

use feeds::matches::{Match, Team};
use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{
    AnyElement, AsyncApp, Bounds, Context, Div, FontWeight, Window, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, div, point, px, size,
};
use jiff::Timestamp;
use library::Art;
use ui::anim::ease_out;
use ui::theme::Type;
use ui::{icon, night};

use crate::desktop::Picture;
use crate::i18n::tr;
use crate::live::fixtures::{badge, clock};
use crate::live::look::{Last, press};

const WIDTH: f32 = 384.;
const HEIGHT: f32 = 138.;
/// From the edges of the screen, and between two cards.
const MARGIN: f32 = 20.;
const GAP: f32 = 10.;
/// How many fit one under the other.
pub const MOST: usize = 4;
/// A card goes by itself after this long, unless the pointer is on it.
const STAYS: Duration = Duration::from_secs(12);
const COMES: Duration = Duration::from_millis(260);
const GOES: Duration = Duration::from_millis(160);
const TICK: Duration = Duration::from_millis(200);

pub struct Alert {
    game: Match,
    /// Minutes before the match.
    left: u64,
    since: Instant,
    /// Since when it goes, and whether it was clicked.
    gone: Option<Instant>,
    hovered: bool,
    tell: flume::Sender<bool>,
}

/// Shows a card, the `place`th from the top. Answers once, whether it was clicked. Fails where no app may do that.
pub async fn show(
    game: Match,
    left: u64,
    place: usize,
    cx: &mut AsyncApp,
) -> gpui::Result<(WindowHandle<Alert>, flume::Receiver<bool>)> {
    let (tell, clicked) = flume::bounded(1);
    let top = MARGIN + place as f32 * (HEIGHT + GAP);
    let options = WindowOptions {
        app_id: Some(crate::APP_ID.into()),
        titlebar: None,
        focus: false,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(HEIGHT))))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "bunker-alert".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::RIGHT,
            margin: Some((px(top), px(MARGIN), px(0.), px(0.))),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let window = cx.open_window(options, move |_, cx| {
        cx.new(|cx| {
            cx.spawn(async move |this: gpui::WeakEntity<Alert>, cx| {
                let mut shown = Duration::ZERO;
                while shown < STAYS {
                    cx.background_executor().timer(TICK).await;
                    match this.update(cx, |this, _| (this.hovered, this.gone.is_some())) {
                        Ok((false, false)) => shown += TICK,
                        Ok((true, false)) => {}
                        _ => return,
                    }
                }
                _ = this.update(cx, |this, cx| this.go(false, cx));
            })
            .detach();
            Alert { game, left, since: Instant::now(), gone: None, hovered: false, tell }
        })
    });
    Ok((window.await?, clicked))
}

/// Takes the card away, once it has faded.
pub async fn close(window: WindowHandle<Alert>, cx: &mut AsyncApp) {
    cx.background_executor().timer(GOES).await;
    _ = window.update(cx, |_, window, _| window.remove_window());
}

impl Alert {
    fn go(&mut self, clicked: bool, cx: &mut Context<Self>) {
        if self.gone.is_none() {
            self.gone = Some(Instant::now());
            _ = self.tell.try_send(clicked);
            cx.notify();
        }
    }

    fn team(team: &Team, window: &Window, cx: &gpui::App) -> Div {
        div().flex().items_center().gap(px(12.)).child(badge(team, 32., window, cx)).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .medium(16.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::ink())
                .child(team.name.clone()),
        )
    }
}

impl Render for Alert {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The window behind may rest: without this, the logos would never come in.
        ui::anim::start_frame(cx);
        let share = |since: Instant, of: Duration| (since.elapsed().as_secs_f32() / of.as_secs_f32()).min(1.);
        let (came, went) = (share(self.since, COMES), self.gone.map_or(0., |at| share(at, GOES)));
        if came < 1. || (went > 0. && went < 1.) {
            window.request_animation_frame();
        }
        let way = if cx.reduce_motion() { 0. } else { -14. * (1. - ease_out(came)) };
        let (when, color) = match self.left {
            0 => (tr("Début", "Now").to_owned(), night::live_ink()),
            left => (format!("{left} min"), night::ink()),
        };
        let words = match self.left {
            0 => tr("Ça commence", "Starting now"),
            _ => tr("Bientôt", "Starts soon"),
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon("logo", 16., night::ink()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .medium(13.)
                    .text_color(night::muted())
                    .child(format!("{words} · {}", self.game.league.name)),
            )
            .child(
                press("close-alert", tr("Fermer", "Close"))
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .hover(|s| s.bg(night::control()))
                    .child(icon("close", 14., night::muted()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.go(false, cx);
                    })),
            );
        let teams = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(Self::team(&self.game.home, window, cx))
            .child(Self::team(&self.game.away, window, cx));
        let time = div()
            .flex_none()
            .pl(px(16.))
            .border_l_1()
            .border_color(night::line())
            .h(px(56.))
            .flex()
            .flex_col()
            .justify_center()
            .items_end()
            .child(div().medium(22.).font_weight(FontWeight::BOLD).text_color(color).child(when))
            .child(div().medium(13.).text_color(night::muted()).child(clock(self.game.fixture.start)));
        let name = format!("{} v {}", self.game.home.name, self.game.away.name);
        let card: AnyElement = press("alert", name)
            .relative()
            .top(px(way))
            .opacity(ease_out(came) * (1. - went))
            .size_full()
            .p(px(14.))
            .flex()
            .flex_col()
            .justify_between()
            .rounded(px(18.))
            .border_1()
            .border_color(night::line())
            .bg(if self.hovered { night::raised() } else { night::card() })
            .child(head)
            .child(div().flex().items_center().gap(px(16.)).child(teams).child(time))
            .on_hover(cx.listener(|this, on, window, cx| {
                // A window that never saw the pointer believes it in its corner.
                this.hovered = *on && window.is_window_hovered();
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| this.go(true, cx)))
            .into_any_element();
        div().size_full().child(card).child(Last)
    }
}

/// Minutes until the match. Said a few seconds late, 30 minutes are still 30 minutes.
pub fn left(game: &Match, now: Timestamp) -> u64 {
    game.fixture.start.duration_since(now).as_secs().max(0).cast_unsigned().div_ceil(60)
}

/// Both logos in one square, for a notification of the desktop. None when one is missing.
pub fn both(game: &Match, fetch: impl Fn(&Art) -> Result<Vec<u8>, artwork::Error>) -> Option<Picture> {
    const SIDE: usize = 192;
    const LOGO: usize = 108;
    let mut rgba = vec![0u8; SIDE * SIDE * 4];
    for (team, at) in [(&game.home, 0), (&game.away, SIDE - LOGO)] {
        let art = Art::Web(team.logo.clone().or_else(|| team.logo_dark.clone())?);
        let logo = fetch(&art).and_then(|bytes| artwork::decode(&bytes, LOGO as u32, LOGO as u32)).ok()?;
        let wide = logo.width as usize;
        for (k, &[b, g, r, a]) in logo.bgra.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (k % wide, k / wide);
            if x >= LOGO || y >= LOGO || a == 0 {
                continue;
            }
            let to = ((y + at) * SIDE + x + at) * 4;
            let (over, under) = (f32::from(a) / 255., f32::from(rgba[to + 3]) / 255.);
            let whole = over + under * (1. - over);
            for (c, new) in [r, g, b].into_iter().enumerate() {
                let old = f32::from(rgba[to + c]);
                rgba[to + c] = ((f32::from(new) * over + old * under * (1. - over)) / whole).round() as u8;
            }
            rgba[to + 3] = (whole * 255.).round() as u8;
        }
    }
    Some(Picture { side: SIDE as i32, rgba })
}
