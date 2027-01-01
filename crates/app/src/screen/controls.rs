//! What is drawn over a film: bars, line of time, menus, what comes next.

use gpui::prelude::*;
use gpui::{AnyElement, Context, IntoElement, MouseButton, Window, div, px};
use library::sheet;
use library::text::clock;
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::{Type, over};
use ui::{Button, Look, Paragraph, Slider, art, icon};

use super::Screen;
use super::film::{FLASH, JUMP, Playing, chapter_name, heading};
use super::knobs::tip;
use super::player_menu::Panel;
use super::settings::key_cap;
use crate::i18n::tr;
use crate::knob::Knob;
use crate::layout::{self, FRAME_W, PLAYER_BOTTOM, PLAYER_SIDE, PLAYER_SKIP, PLAYER_TOP};
use crate::state::View;

/// The slider of the volume, next to its button.
const VOLUME_W: f32 = 84.;
/// What a key did: from the top of the window, and its height.
const FLASH_TOP: f32 = 92.;
const FLASH_H: f32 = 46.;
/// The list of the keys.
const KEYS_W: f32 = 760.;
const KEYS_ROW: f32 = 38.;
/// Longest name of a chapter over the line of time.
const CHAPTER_W: f32 = 200.;

type Click = fn(&mut Screen, &mut Window, &mut Context<Screen>);

impl Screen {
    pub(super) fn player_controls(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.playing.as_ref()?;
        let f = self.motion.frame;
        let shown = p.controls.alpha();
        // At the same place as the panel of the room, which leaves when the film comes: one, then the other.
        let notice = self.waiting_text(p).filter(|_| !self.company_shows());
        let flash = self.flash_panel(p, cx);
        if shown < 0.01 && notice.is_none() && flash.is_none() {
            return None;
        }
        let whole = || div().absolute().inset_0().text_color(over::text());
        // The words that say why nothing moves stay when the rest leaves.
        let notice = notice.map(|text| {
            let top = PLAYER_TOP + 11.;
            whole().child(div().absolute().right(px(PLAYER_SIDE + 13.)).top(px(top)).medium(16.).child(text))
        });
        if shown < 0.01 {
            return Some(div().absolute().inset_0().children(notice).children(flash).into_any_element());
        }
        // They come in once the picture is nearly there.
        let enter = if cx.reduce_motion() { 1. } else { p.born.at(1, 900, 900) };
        let b = layout::timeline(f);
        let rise = 26. * (1. - enter);
        let mut line = b;
        line.y += rise;
        let top = div()
            .absolute()
            .left(px(PLAYER_SIDE))
            .top(px(PLAYER_TOP))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.control(
                "close",
                "left",
                (tr("Retour", "Back"), tr("Échap", "Esc")),
                false,
                |s, w, cx| s.leave_film(w, cx),
                cx,
            ))
            .child(div().medium(16.).max_w(px(f.w * 0.6)).truncate().child(heading(&p.what)));
        let low = whole()
            .opacity(enter)
            .child(p.line.line(line, p.share(), p.marks(), cx.reduce_motion()))
            .child(self.bar_of_player(p, rise, window, cx));
        let reel = (self.state.view == View::Play).then(|| self.reel(p, window, cx)).flatten();
        let all = whole()
            .opacity(shown)
            .child(top)
            .child(low)
            .children(reel)
            .children(self.skip(p, cx))
            .children(self.sample_over_film(p, window, cx))
            .children(self.menu(p, window, cx))
            .children(self.keys_panel(p, window, cx));
        Some(div().absolute().inset_0().children(notice).child(all).children(flash).into_any_element())
    }

    fn waiting_text(&self, p: &Playing) -> Option<String> {
        if self.state.view != View::Play {
            return None;
        }
        let text = match p.local() || !self.offline {
            true => tr("Chargement", "Loading"),
            false => tr("Silo ne répond pas", "Silo does not answer"),
        };
        self.company_text(p).or_else(|| p.waiting.then(|| text.to_owned()))
    }

    fn control(
        &self,
        id: &'static str,
        icon: &'static str,
        (name, key): (&str, &'static str),
        on: bool,
        run: Click,
        cx: &mut Context<Self>,
    ) -> Button {
        let tip = if id == "close" { tip(name, key).below() } else { tip(name, key) };
        Button::new(id, Look::Clear).icon(icon).tip(tip).on(on).on_click(cx.listener(move |this, _, window, cx| {
            // Space is for the film, not for the last button.
            window.focus(&this.focus, cx);
            run(this, window, cx);
        }))
    }

    fn bar_of_player(
        &self,
        p: &Playing,
        rise: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (play, name) = if p.on { ("pause", tr("Pause", "Pause")) } else { ("play", tr("Lecture", "Play")) };
        let strip = match self.state.strip {
            s if s.count == 0 || s.people => None,
            _ if p.what.episode.is_some() => Some(tr("Épisodes", "Episodes")),
            _ => Some(tr("Scènes", "Scenes")),
        };
        let full = window.is_fullscreen();
        let whole = if full { tr("Fenêtre", "Window") } else { tr("Plein écran", "Full screen") };
        let tracks = tr("Audio et sous-titres", "Audio and subtitles");
        let settings = p.menu.is_some() && !self.in_tracks(p);
        // Without episodes or chapters, there is nothing to go to.
        let series = p.what.episode.is_some();
        let around = (series || p.chapters.len() > 1).then(|| {
            let (names, open) = match series {
                true => (
                    [(tr("Épisode précédent", "Previous episode"), "P"), (tr("Épisode suivant", "Next episode"), "N")],
                    [self.beside(false).is_some(), self.beside(true).is_some()],
                ),
                false => (
                    [
                        (tr("Chapitre précédent", "Previous chapter"), tr("Page ↑", "Page Up")),
                        (tr("Chapitre suivant", "Next chapter"), tr("Page ↓", "Page Down")),
                    ],
                    [true, p.chapter_at(p.position()).is_none_or(|k| k + 1 < p.chapters.len())],
                ),
            };
            let before = self.control("before", "prev", names[0], false, |s, w, cx| s.go_beside(false, w, cx), cx);
            let after = self.control("after", "next", names[1], false, |s, w, cx| s.go_beside(true, w, cx), cx);
            [before.disabled(!open[0]), after.disabled(!open[1])]
        });
        let [before, after] = around.map_or([None, None], |pair| pair.map(Some));
        div()
            .absolute()
            .left(px(PLAYER_SIDE))
            .right(px(PLAYER_SIDE))
            .bottom(px(PLAYER_BOTTOM - rise))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(self.control(
                "toggle",
                play,
                (name, tr("Espace", "Space")),
                false,
                |s, w, cx| s.toggle_play(w, cx),
                cx,
            ))
            .children(before)
            .child(self.control(
                "back-10",
                "back",
                (tr("Reculer de 10 s", "Back 10 s"), "←"),
                false,
                |s, _, cx| s.jump(-JUMP, cx),
                cx,
            ))
            .child(self.control(
                "on-10",
                "fwd",
                (tr("Avancer de 10 s", "Forward 10 s"), "→"),
                false,
                |s, _, cx| s.jump(JUMP, cx),
                cx,
            ))
            .children(after)
            .child(self.time(p, cx))
            .child(div().flex_1())
            .children(
                strip.map(|name| {
                    self.control("strip", "grid", (name, "↓"), false, |s, _, cx| s.show_scenes(true, cx), cx)
                }),
            )
            .child(self.control(
                "tracks",
                "cc",
                (tracks, "C"),
                self.in_tracks(p),
                |s, _, cx| s.toggle_menu(Panel::Tracks, cx),
                cx,
            ))
            .child(self.control(
                "options",
                "gear",
                (tr("Réglages", "Settings"), "S"),
                settings,
                |s, _, cx| s.toggle_menu(Panel::Root, cx),
                cx,
            ))
            .child(self.volume(p, cx))
            .child(self.control(
                "corner",
                "corner",
                (tr("Réduire", "Shrink"), "R"),
                false,
                |s, w, cx| s.shrink_film(w, cx),
                cx,
            ))
            .child(self.control(
                "small",
                "pip",
                (tr("Petite fenêtre", "Picture in Picture"), "V"),
                false,
                |s, w, cx| s.open_small(false, w, cx),
                cx,
            ))
            .child(self.control(
                "full",
                if full { "min" } else { "max" },
                (whole, "F"),
                false,
                |s, w, cx| s.toggle_full(w, cx),
                cx,
            ))
    }

    /// Whether the menu was opened from the button of the tracks.
    fn in_tracks(&self, p: &Playing) -> bool {
        p.menu.is_some_and(|open| p.trail.first().copied().unwrap_or(open) == Panel::Tracks)
    }

    /// Where the film is, and its length or what is left of it: a click goes from one to the other.
    fn time(&self, p: &Playing, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let position = p.line.held().map_or(p.position(), |share| f64::from(share) * p.duration());
        let left = self.settings.time_left;
        let end = match left {
            true => format!("−{}", clock((p.duration() - position).max(0.) as f32)),
            false => clock(p.duration() as f32),
        };
        let name = if left { tr("Durée", "Length") } else { tr("Temps restant", "Time left") };
        let id = gpui::ElementId::from("time");
        div()
            .id(id)
            .debug_selector(|| "time".into())
            .role(gpui::accesskit::Role::Button)
            .aria_label(name)
            .ml(px(4.))
            .px(px(8.))
            .h(px(34.))
            .flex()
            .items_center()
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|s| s.bg(over::hover()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| this.set(|s| s.time_left = !s.time_left, window, cx)))
            .mono(13.)
            .child(format!("{} / {end}", clock(position as f32)))
    }

    fn volume(&self, p: &Playing, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let level = if p.mute { 0 } else { self.settings.volume };
        let name = if p.mute { tr("Remettre le son", "Unmute") } else { tr("Couper le son", "Mute") };
        let button = self.control("sound", sound_icon(level), (name, "M"), false, |s, _, cx| s.toggle_mute(cx), cx);
        let screen = cx.entity().downgrade();
        let slider =
            Slider::new("volume-bar", tr("Volume", "Volume"), f32::from(level) / 100., move |to, window, cx| {
                _ = screen.update(cx, |this, cx| this.set_volume((to * 100.).round() as u8, window, cx));
            });
        let slider = slider.width(VOLUME_W).steps(Knob::Volume.count() - 1).over_film();
        div().flex().flex_none().items_center().mr(px(6.)).child(button).child(slider)
    }

    pub(super) fn set_volume(&mut self, percent: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing.as_ref().is_some_and(|p| p.mute) {
            self.toggle_mute(cx);
        }
        self.set(|s| s.volume = percent.min(100), window, cx);
    }

    /// Louder or softer, with a word about it.
    pub(super) fn turn_volume(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mute = self.playing.as_ref().is_some_and(|p| p.mute);
        let mut level = if mute { 0 } else { Knob::Volume.get(&self.settings) };
        level = if up { (level + 1).min(Knob::Volume.count() - 1) } else { level.saturating_sub(1) };
        self.set_volume(level as u8 * 5, window, cx);
        self.flash(sound_icon(self.settings.volume), Knob::Volume.text(level), cx);
    }

    /// What a key just did.
    fn flash_panel(&self, p: &Playing, cx: &mut Context<Self>) -> Option<AnyElement> {
        let flash = p.flash.as_ref()?;
        let since = flash.since.elapsed();
        let gone = since.saturating_sub(FLASH).as_secs_f32() / super::film::FADE.as_secs_f32();
        let opacity = 1. - gone.min(1.);
        // It is there at once: the hand is on the key.
        let small = if cx.reduce_motion() { 0. } else { 6. * gone.min(1.) };
        if opacity < 0.02 {
            return None;
        }
        let panel = div()
            .debug_selector(|| "flash".into())
            .h(px(FLASH_H))
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(14.))
            .bg(over::panel())
            .border_1()
            .border_color(over::line())
            .medium(16.)
            .text_color(over::text())
            .child(icon(flash.icon, 19., over::text()))
            .child(div().max_w(px(420.)).truncate().child(flash.text.clone()));
        let row = div().absolute().left_0().right_0().top(px(FLASH_TOP - small)).flex().justify_center();
        Some(row.opacity(opacity).child(panel).into_any_element())
    }

    /// Every key of the player.
    fn keys_panel(&self, p: &Playing, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = use_spring("player-keys", if p.keys { 1. } else { 0. }, Tune::PANEL, window, cx);
        if open < 0.02 {
            return None;
        }
        let f = self.motion.frame;
        let all = self.film_keys();
        let half = all.len().div_ceil(2);
        let column = |keys: &[super::settings::Shortcut]| {
            div().flex_1().min_w_0().children(keys.iter().map(|((fr, en), keys)| {
                div()
                    .h(px(KEYS_ROW))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .body(14.)
                    .child(div().min_w_0().truncate().child(tr(fr, en)))
                    .child(div().flex().flex_none().gap(px(5.)).children(keys.iter().map(|k| key_cap(k, true, cx))))
            }))
        };
        let (first, second) = all.split_at(half);
        let (width, height) = (KEYS_W.min(f.w - 48.), KEYS_ROW * half as f32 + 86.);
        let panel = div()
            .debug_selector(|| "player-keys".into())
            .absolute()
            .left(px((f.w - width) / 2.))
            .top(px((f.h - height) / 2. + 8. * (1. - open)))
            .w(px(width))
            .px(px(26.))
            .pt(px(18.))
            .pb(px(18.))
            .rounded(px(18.))
            .bg(over::panel())
            .border_1()
            .border_color(over::line())
            .text_color(over::text())
            .opacity(open.clamp(0., 1.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().h(px(44.)).flex().items_center().medium(16.).child(tr("Raccourcis", "Shortcuts")))
            .child(div().flex().gap(px(44.)).child(column(first)).child(column(second)));
        Some(panel.into_any_element())
    }

    /// While the look of the subtitles is chosen and nobody speaks, a line to see it on.
    fn sample_over_film(&self, p: &Playing, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let wanted = p.menu == Some(Panel::Subtitles) && p.quiet;
        let shown = use_spring("film-sample", wanted as u8 as f32, Tune::FADE, window, cx).clamp(0., 1.);
        if shown < 0.02 {
            return None;
        }
        let bottom = self.motion.frame.h - self.settings.style.bottom(self.sight());
        Some(self.letters("film-line", Self::short_sample(), bottom, shown, window, cx))
    }

    /// The images of the film around the pointer.
    fn reel(&self, p: &Playing, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = p.line.shown();
        if shown < 0.01 || p.duration() <= 0. {
            return None;
        }
        let b = layout::timeline(self.motion.frame);
        let at = p.line.pointed(b);
        let seconds = f64::from(at) * p.duration();
        let scenes = if p.what.episode.is_some() { &[][..] } else { &self.page.sheet.scenes };
        let tiles = p.tiles.as_ref().filter(|t| t.thumbnail_count > 0 && t.interval_ms > 0);
        // Which image is under the pointer, how far in it, and how to find the others.
        let (first, sub, count) = match tiles {
            Some(tiles) => {
                let n = (seconds * 1000. / f64::from(tiles.interval_ms)).min(f64::from(tiles.thumbnail_count) - 0.001);
                (n as i32, (n.fract() - 0.5) as f32, tiles.thumbnail_count as i32)
            }
            None => (scenes.iter().rposition(|s| s.at <= at).unwrap_or(0) as i32, 0., scenes.len() as i32),
        };
        let height = match tiles {
            Some(t) if t.thumbnail_width > 0 => FRAME_W * t.thumbnail_height as f32 / t.thumbnail_width as f32,
            _ => FRAME_W / self.aspect(),
        };
        let bottom = b.y + b.h / 2. - 33.;
        let center = p.line.center(b);
        let image = |n: i32, window: &Window, cx: &mut Context<Self>| {
            let art = match tiles {
                Some(tiles) => sheet::tile(tiles, n as u32)?,
                None => scenes.get(n as usize)?.image.clone(),
            };
            art::get(&art, FRAME_W, height, window, cx)
        };
        let mut images = Vec::new();
        for frame in p.line.frames(sub) {
            let n = first + frame.step;
            if !(0..count).contains(&n) {
                continue;
            }
            let Some(image) = image(n, window, cx) else { continue };
            let (w, h) = (FRAME_W * frame.scale, height * frame.scale);
            images.push(
                div()
                    .absolute()
                    .left(px(center + frame.x - w / 2.))
                    .top(px(bottom - h + frame.rise))
                    .w(px(w))
                    .h(px(h))
                    .opacity(frame.opacity)
                    .child(art::instant(image, 12. * frame.scale)),
            );
        }
        let chapter = p.chapter_at(seconds).filter(|_| p.chapters.len() > 1);
        let chapter = chapter.map(|k| chapter_name(&p.chapters[k].1, k));
        let time = div()
            .absolute()
            .left(px(center - FRAME_W / 2. - 40.))
            .w(px(FRAME_W + 80.))
            .top(px(bottom + 6.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .opacity(shown)
            .children(chapter.map(|name| div().min_w_0().max_w(px(CHAPTER_W)).truncate().medium(13.).child(name)))
            .child(div().flex_none().mono(13.).child(clock(seconds as f32)));
        Some(div().absolute().inset_0().children(images).child(time).into_any_element())
    }

    fn skip(&self, p: &Playing, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (name, to) = p.skippable().filter(|_| p.menu.is_none() && !p.keys)?;
        let button = Button::new("skip", Look::White).label(name).on_click(cx.listener(move |this, _, window, cx| {
            window.focus(&this.focus, cx);
            this.seek(to, cx);
        }));
        Some(div().absolute().right(px(PLAYER_SIDE + 10.)).bottom(px(PLAYER_SKIP)).child(button))
    }

    /// Next to the end of a film: what comes after it.
    pub(super) fn next_block(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let opacity = self.motion.next.alpha();
        let next = self.next.as_ref().filter(|_| opacity > 0.02)?;
        let b = layout::next_block(self.motion.frame);
        let soon = match next.left() {
            Some(s) => format!("{} {s} s", tr("À voir ensuite, dans", "Up next, in")),
            None => tr("À voir ensuite", "Up next").to_owned(),
        };
        let watch = Button::new("next", Look::White).icon("play").label(tr("Regarder", "Watch"));
        let again = Button::new("again", Look::Dark).label(tr("Revoir la fin", "See the end"));
        Some(
            div()
                .absolute()
                .left(px(b.x))
                .top(px(b.y))
                .w(px(b.w))
                .opacity(opacity)
                .text_color(over::text())
                .child(div().body(15.).text_color(over::faint()).child(soon))
                .child(
                    div()
                        .mt(px(2.))
                        .heading(38., "Geist T35")
                        .line_height(px(44.))
                        .child(Paragraph::new(next.name.clone(), b.w).lines(3)),
                )
                .child(
                    div()
                        .mt(px(10.))
                        .mb(px(22.))
                        .body(15.5)
                        .line_height(px(23.25))
                        .text_color(over::soft())
                        .child(Paragraph::new(next.text.clone(), b.w).lines(5)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(watch.on_click(cx.listener(|this, _, window, cx| this.play_next(window, cx))))
                        .child(again.on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.see_the_end(cx);
                        }))),
                ),
        )
    }

    /// The card that is becoming the picture.
    pub(super) fn flying_card(&self, window: &Window, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let flight = self.flight.as_ref()?;
        let [x, y, w, h, r] = [0, 1, 2, 3, 4].map(|i| flight.at[i].get());
        let image = art::get(&flight.art, layout::CARD_W, layout::CARD_H, window, cx)?;
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w.max(1.)))
                .h(px(h.max(1.)))
                .opacity(flight.opacity())
                .child(art::instant(image, r)),
        )
    }
}

/// The sound as loud as it is.
pub(super) fn sound_icon(level: u8) -> &'static str {
    match level {
        0 => "mute",
        1..50 => "quiet",
        _ => "vol",
    }
}
