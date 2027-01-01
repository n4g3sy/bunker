//! The trailer of a title, over its page. Trailers are on YouTube: yt-dlp, when this PC has it, says where the video
//! is. Without it the trailer opens in the browser.

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::*;
use gpui::{AnyElement, Context, MouseButton, Task, Window, div, px, rgba};
use player::{LoadRequest, PlayerEvent};
use ui::anim::{ease_out, since, use_opening};
use ui::night::film;
use ui::theme::Type;

use super::Screen;
use crate::engine::Engine;
use crate::i18n::tr;
use crate::live::look::{action, line, square};

/// With a sign-in, YouTube refuses the addresses it gives for some seconds: yt-dlp says until when.
const FROM: &str = "%(requested_formats.0.available_at,available_at|0)s";
/// Longer than any wait seen, in seconds.
const WAIT: u64 = 15;
/// yt-dlp asks several pages, but not for ever.
const PATIENCE: Duration = Duration::from_secs(40);
const BAR: f32 = 70.;
/// How long its first picture takes to come in, and its place to go.
const COMES: Duration = Duration::from_millis(220);
const LEAVES: Duration = Duration::from_millis(150);
/// A page that is only passed by asks nothing.
const STAY: Duration = Duration::from_secs(3);
/// The addresses work for some hours. This is well under it.
const FRESH: Duration = Duration::from_secs(3600);

/// YouTube refused to answer without a sign-in since Bunker started: it is not asked twice each time.
static REFUSED: AtomicBool = AtomicBool::new(false);

type Found = Result<(String, Option<String>), No>;

/// The trailer of the page that is open, looked for before anybody asks.
pub(super) struct Early {
    address: String,
    browser: Option<String>,
    since: Instant,
    found: Task<Found>,
}

pub(super) struct Trailer {
    address: String,
    engine: Option<Engine>,
    /// Of the first picture that came.
    shown: Option<Instant>,
    paused: bool,
    at: f64,
    length: f64,
    _work: Vec<Task<()>>,
}

/// Why yt-dlp gave no address.
#[derive(Clone, Copy, PartialEq)]
enum No {
    /// YouTube wants a sign-in, or refused the one of the browser.
    SignIn,
    /// The keyring that locks the cookies of the browser cannot be read without a package.
    Keyring,
    Other,
}

impl From<std::io::Error> for No {
    fn from(error: std::io::Error) -> Self {
        log::info!("yt-dlp: {error}");
        Self::Other
    }
}

/// The address of the picture, 1080 lines at most, and the one of the sound when it is apart.
/// The sign-in of the browser is used only once YouTube refused to answer without it.
fn find(address: &str, browser: Option<&str>) -> Found {
    if browser.is_some() && REFUSED.load(Ordering::Relaxed) {
        return ask(address, browser);
    }
    match (ask(address, None), browser) {
        (Err(No::SignIn), Some(_)) => {
            REFUSED.store(true, Ordering::Relaxed);
            ask(address, browser)
        }
        (found, _) => found,
    }
}

fn ask(address: &str, browser: Option<&str>) -> Found {
    let mut asked = Command::new("yt-dlp")
        .args(browser.into_iter().flat_map(|b| ["--cookies-from-browser", b]))
        .args(["--ignore-config", "--no-playlist", "--no-warnings", "--socket-timeout", "10"])
        .args(["--format", "bv*[height<=1080]+ba/b[height<=1080]/b", "--print", FROM, "--print", "urls", "--", address])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let since = Instant::now();
    while asked.try_wait()?.is_none() {
        if since.elapsed() > PATIENCE {
            asked.kill()?;
            asked.wait()?;
            return Err(No::Other);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let answer = asked.wait_with_output()?;
    let found = answer.status.success().then(|| answered(&String::from_utf8_lossy(&answer.stdout))).flatten();
    let Some((from, picture, sound)) = found else {
        return Err(why(&String::from_utf8_lossy(&answer.stderr)));
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    std::thread::sleep(Duration::from_secs(from.saturating_sub(now).min(WAIT)));
    Ok((picture, sound))
}

/// From when the addresses work, the one of the picture, and the one of the sound when it is apart.
fn answered(text: &str) -> Option<(u64, String, Option<String>)> {
    let from = text.lines().next().and_then(|l| l.trim().parse().ok()).unwrap_or(0);
    let mut found = text.lines().filter(|l| l.starts_with("https://")).map(str::to_owned);
    Some((from, found.next()?, found.next()))
}

/// What yt-dlp said when it found nothing.
fn why(said: &str) -> No {
    match said.contains("Sign in to confirm") {
        true if said.contains("secretstorage") => No::Keyring,
        true => No::SignIn,
        false => No::Other,
    }
}

/// What darkens the page around a trailer, which is in its middle.
fn backdrop() -> gpui::Div {
    div().absolute().inset_0().bg(rgba(0x08090adb)).flex().items_center().justify_center()
}

impl Screen {
    /// Looks for the trailer of the open page, once.
    pub(super) fn prepare_trailer(&mut self, cx: &mut Context<Self>) {
        let current = self.page.sheet.trailer.as_ref().filter(|_| self.titled());
        // Left before it was looked for.
        self.early.retain(|e| Some(&e.address) == current || e.since.elapsed() >= STAY);
        let here = self.titled() && self.film().is_some_and(|f| f.id == self.page.sheet.id);
        let Some(address) = self.page.sheet.trailer.clone().filter(|_| here) else { return };
        if cfg!(test) || self.trailer.is_some() || self.playing.is_some() || self.offline {
            return;
        }
        let browser = self.settings.trailers.as_deref().and_then(crate::browsers::for_ytdlp);
        if self.early.iter().any(|e| e.address == address && e.browser == browser) {
            return;
        }
        let work = cx.background_executor().clone();
        let (asked, with) = (address.clone(), browser.clone());
        let found = cx.background_executor().spawn(async move {
            work.timer(STAY).await;
            find(&asked, with.as_deref())
        });
        self.early.push(Early { address, browser, since: Instant::now(), found });
    }

    pub(super) fn open_trailer(&mut self, address: String, cx: &mut Context<Self>) {
        // One sound at a time.
        if self.playing.is_some() || self.small.is_some() {
            return cx.open_url(&address);
        }
        self.drop_preview();
        let (asked, again) = (address.clone(), address.clone());
        let browser = self.settings.trailers.as_deref().and_then(crate::browsers::for_ytdlp);
        let with = browser.clone();
        let early = self.early.iter().position(|e| e.address == address).map(|k| self.early.swap_remove(k));
        // One that still waits is not worth more than asking now.
        let early = early.filter(|e| e.browser == browser && (STAY..FRESH).contains(&e.since.elapsed()));
        let early = early.map(|e| e.found);
        let found = cx.background_executor().spawn(async move {
            match early {
                Some(early) => match early.await {
                    Err(No::Other) => find(&asked, with.as_deref()),
                    found => found,
                },
                None => find(&asked, with.as_deref()),
            }
        });
        let work = cx.spawn(async move |this, cx| {
            let found = found.await;
            let engine = match &found {
                Ok(_) => cx.background_executor().spawn(async { Engine::new() }).await.ok(),
                Err(_) => None,
            };
            _ = this.update(cx, |this, _| {
                // For the next time.
                let found = Task::ready(found.clone());
                this.early.push(Early { address: again, browser: browser.clone(), since: Instant::now(), found });
            });
            _ = this.update(cx, |this, cx| match (found, engine) {
                (Err(no @ (No::SignIn | No::Keyring)), _) => {
                    let text = match browser {
                        Some(_) if no == No::Keyring => tr(
                            "Installez python-secretstorage : yt-dlp en a besoin pour la connexion de ce navigateur.",
                            "Install python-secretstorage: yt-dlp needs it to use the sign-in of that browser.",
                        ),
                        None => tr(
                            "YouTube demande de se connecter. Voir Réglages, Lecture, Bandes-annonces.",
                            "YouTube asks for a sign-in. See Settings, Playback, Trailers.",
                        ),
                        Some(_) => tr(
                            "YouTube refuse la connexion de ce navigateur. La bande-annonce s’y ouvre.",
                            "YouTube did not accept the sign-in of that browser, so the trailer opens outside.",
                        ),
                    };
                    this.complain(text, cx);
                    this.trailer_outside(cx);
                }
                (Ok(found), Some(engine)) => this.start_trailer(found, engine, cx),
                _ => this.trailer_outside(cx),
            });
        });
        self.trailer_gone = None;
        self.trailer =
            Some(Trailer { address, engine: None, shown: None, paused: false, at: 0., length: 0., _work: vec![work] });
        self.changed(cx);
    }

    fn start_trailer(&mut self, (url, sound): (String, Option<String>), engine: Engine, cx: &mut Context<Self>) {
        let volume = f64::from(self.settings.volume);
        let (frames, events) = (engine.frames.clone(), engine.events.clone());
        if let Some(film) = engine.film() {
            let (wide, scale) = (self.trailer_width(), self.scale);
            film.set_size((wide * scale).round() as u32, (wide * 9. / 16. * scale).round() as u32);
        }
        engine.tell(|p| p.set_volume(volume));
        engine.tell(|p| p.load(&LoadRequest { url, sound, without_subtitles: true, ..LoadRequest::default() }));
        let Some(trailer) = &mut self.trailer else { return };
        trailer.engine = Some(engine);
        // The task that is ending now is among those that are replaced: it has nothing left to do.
        trailer._work.push(cx.spawn(async move |this, cx| {
            while frames.recv_async().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
        trailer._work.push(cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv_async().await {
                if this.update(cx, |this, cx| this.trailer_said(event, cx)).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn trailer_width(&self) -> f32 {
        let f = self.motion.frame;
        (f.w - 80.).min((f.h - 80. - BAR) * 16. / 9.).clamp(320., 1200.)
    }

    fn trailer_said(&mut self, event: PlayerEvent, cx: &mut Context<Self>) {
        let Some(trailer) = &mut self.trailer else { return };
        match event {
            PlayerEvent::Position(at) => trailer.at = at,
            PlayerEvent::Duration(length) => trailer.length = length,
            PlayerEvent::Paused(paused) => trailer.paused = paused,
            PlayerEvent::Restarted => _ = trailer.shown.get_or_insert_with(Instant::now),
            PlayerEvent::Ended(_) => return self.close_trailer(cx),
            PlayerEvent::Failed(_) if trailer.shown.is_none() => return self.trailer_outside(cx),
            PlayerEvent::Failed(_) => return self.close_trailer(cx),
            _ => return,
        }
        cx.notify();
    }

    fn trailer_outside(&mut self, cx: &mut Context<Self>) {
        if let Some(trailer) = &self.trailer {
            cx.open_url(&trailer.address);
        }
        self.close_trailer(cx);
    }

    pub(super) fn close_trailer(&mut self, cx: &mut Context<Self>) {
        if self.trailer.take().is_some() {
            self.trailer_gone = Some(Instant::now());
            crate::heap::give_back_soon(cx);
            self.changed(cx);
        }
    }

    pub(super) fn pause_trailer(&mut self, cx: &mut Context<Self>) {
        if let Some(engine) = self.trailer.as_ref().and_then(|t| t.engine.as_ref()) {
            engine.tell(|p| p.toggle_pause());
        }
        cx.notify();
    }

    pub(super) fn trailer_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let wide = self.trailer_width();
        if self.trailer.is_none() {
            let gone = since(self.trailer_gone?).as_secs_f32() / LEAVES.as_secs_f32();
            if gone >= 1. {
                self.trailer_gone = None;
                return None;
            }
            window.request_animation_frame();
            // The video is closed already: its place goes, black.
            let place = div().w(px(wide)).h(px((wide * 9. / 16.).round() + BAR)).rounded(px(20.)).bg(gpui::black());
            return Some(backdrop().opacity(self.trailer_lit * (1. - gone)).child(place).into_any_element());
        }
        let (shown, away) = use_opening("trailer", 12., window, cx);
        self.trailer_lit = shown;
        let trailer = self.trailer.as_ref()?;
        let come = trailer.shown.map_or(0., |at| ease_out(since(at).as_secs_f32() / COMES.as_secs_f32()));
        if trailer.shown.is_some() && come < 1. {
            window.request_animation_frame();
        }
        let picture = trailer.engine.as_ref().and_then(|e| e.film()).and_then(|f| f.picture());
        let picture = picture.filter(|_| trailer.shown.is_some());
        let coming = picture.is_none().then(|| {
            let text = tr("Recherche de la bande-annonce…", "Finding the trailer…");
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .body(15.)
                .text_color(film::muted())
                .child(text)
        });
        let control = (film::control(), film::raised(), film::ink());
        let (glyph, name) =
            if trailer.paused { ("play", tr("Lecture", "Play")) } else { ("pause", tr("Pause", "Pause")) };
        let time =
            |at: f64| div().flex_none().body(14.).text_color(film::muted()).child(library::text::clock(at as f32));
        let share = if trailer.length > 0. { (trailer.at / trailer.length) as f32 } else { 0. };
        let address = trailer.address.clone();
        let bar = div()
            .h(px(BAR))
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                square("trailer-pause", name, glyph, 42., control)
                    .on_click(cx.listener(|this, _, _, cx| this.pause_trailer(cx))),
            )
            .child(time(trailer.at))
            .child(div().flex_1().child(line(share, 3., film::control(), film::ink())))
            .child(time(trailer.length))
            .child(action("trailer-out", tr("Dans le navigateur", "Open in browser"), false).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.open_url(&address);
                    this.close_trailer(cx);
                },
            )))
            .child(
                action("trailer-close", tr("Fermer", "Close trailer"), false)
                    .on_click(cx.listener(|this, _, _, cx| this.close_trailer(cx))),
            );
        let panel = div()
            .relative()
            .top(px(away))
            .w(px(wide))
            .rounded(px(20.))
            .overflow_hidden()
            .bg(film::card())
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .relative()
                    .h(px((wide * 9. / 16.).round()))
                    .bg(gpui::black())
                    .children(picture.map(|p| {
                        div().absolute().inset_0().opacity(come).child(stage::film(p, stage::Fit::Contain, px(0.)))
                    }))
                    .children(coming),
            )
            .child(bar);
        let around = backdrop()
            .opacity(shown)
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_trailer(cx);
                }),
            )
            .child(panel);
        Some(around.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_addresses_come_with_the_time_they_work_from() {
        let two = answered("1798731468\nhttps://a/picture\nhttps://a/sound\n").unwrap();
        assert_eq!(two, (1_798_731_468, "https://a/picture".into(), Some("https://a/sound".into())));
        assert_eq!(answered("NA\nhttps://a/both\n").unwrap(), (0, "https://a/both".into(), None));
        assert!(answered("0\n").is_none());
    }

    #[test]
    fn a_refusal_says_what_is_missing() {
        let refused = "ERROR: [youtube] x: Sign in to confirm you’re not a bot.";
        let keyring = format!("ERROR: secretstorage not available as the `secretstorage` module\n{refused}");
        assert!(why(refused) == No::SignIn && why(&keyring) == No::Keyring);
        assert!(why("ERROR: [youtube] x: Video unavailable") == No::Other);
    }
}
