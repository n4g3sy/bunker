//! The film of the picture, silent, behind the home screen and the page of a title. It leaves no trace: nothing here
//! writes where it is, and the server is asked to keep nothing, see docs/silo.md.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{Context, Task};
use player::{LoadRequest, PlayerEvent};
use tokio::sync::oneshot;

use super::{Screen, film};
use crate::desktop;
use crate::engine::Engine;
use crate::play;
use crate::state::View;

/// The picture rests this long on a title before its film starts.
const WAIT: Duration = Duration::from_millis(900);
/// The window can be left this long before the film behind it stops.
const AWAY: Duration = Duration::from_secs(30);
/// Unused, mpv and its buffers are given back after this long.
const SPARE: Duration = Duration::from_secs(60);
/// Where a film that was never started is shown from: its first minutes are logos on black.
const INSIDE: f32 = 0.1;
/// The same in seconds, when nobody says how long it is.
const PAST_LOGOS: f64 = 90.;
/// The page of a title shows a picture a little wider than the window.
const MARGIN: f32 = 100.;

#[derive(Clone)]
enum Source {
    File(PathBuf),
    /// Identifier of the film or of the episode on the server.
    Silo(String),
}

pub(super) struct Preview {
    engine: Option<Engine>,
    /// On its way, for a film that is about to be asked for.
    pub ahead: Option<Task<player::Result<Engine>>>,
    /// The title it is for, whether its film started or not.
    of: Option<String>,
    aspect: Option<f32>,
    size: (u32, u32),
    /// The last frame that is not of this film, and when the first one of it came.
    before: u64,
    shown: Option<Instant>,
    /// When the engine was last of use.
    used: Instant,
    /// When the window was left.
    pub away: Option<Instant>,
    battery: bool,
    /// The stream of the server closes when this goes.
    stream: Option<oneshot::Sender<()>>,
    /// What the server would have to convert: asked once.
    converted: HashSet<String>,
    start: Task<()>,
    _listen: Vec<Task<()>>,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            engine: None,
            ahead: None,
            of: None,
            aspect: None,
            size: (0, 0),
            before: 0,
            shown: None,
            used: Instant::now(),
            away: None,
            battery: false,
            stream: None,
            converted: HashSet::new(),
            start: Task::ready(()),
            _listen: Vec::new(),
        }
    }
}

impl Preview {
    pub fn picture(&self) -> Option<(stage::Picture, f32)> {
        let shown = self.shown?;
        let picture = self.engine.as_ref()?.film()?.picture()?;
        Some((picture, (ui::anim::since(shown).as_secs_f32() / film::FADE.as_secs_f32()).min(1.)))
    }

    pub fn is_of(&self, title: &str) -> bool {
        self.of.as_deref() == Some(title)
    }

    pub fn fading(&self) -> bool {
        self.shown.is_some_and(|since| since.elapsed() < film::FADE)
    }

    /// Gives mpv to a film that is really watched.
    pub fn take_engine(&mut self) -> Option<Engine> {
        (self.of, self.shown) = (None, None);
        (self.stream, self.start) = (None, Task::ready(()));
        self._listen.clear();
        self.engine.take()
    }

    pub fn has_engine(&self) -> bool {
        self.engine.is_some()
    }

    /// Takes it back: the next film starts sooner.
    pub fn keep_engine(&mut self, engine: Option<Engine>) {
        if let Some(engine) = engine {
            engine.tell(|p| p.stop());
            (self.engine, self.used, self.size) = (Some(engine), Instant::now(), (0, 0));
        }
    }

    fn sequence(&self) -> u64 {
        self.engine.as_ref().and_then(|e| e.film()).and_then(|f| f.picture()).map_or(0, |p| p.sequence())
    }
}

impl Screen {
    /// The title whose film can run behind the picture, where it is, and the second to start at.
    fn to_preview(&self, cx: &Context<Self>) -> Option<(String, Source, f64)> {
        let seen = self.state.view == View::Title && !self.state.open;
        let away = self.preview.away.is_some_and(|since| since.elapsed() > AWAY);
        // The film in the corner has the only mpv, and the eyes.
        if self.playing.is_some()
            || self.small.is_some()
            || self.trailer.is_some()
            || self.live_on
            || !seen
            || away
            || self.preview.battery
            || !self.settings.animate
            || cx.reduce_motion()
        {
            return None;
        }
        let title = self.library.titles.get(self.state.current)?;
        let share = if title.progress > 0. && self.settings.resume { title.progress } else { INSIDE };
        if !self.playable(title) {
            return None;
        }
        let film::What { id, file, minutes, .. } = self.what(self.state.current)?;
        let source = file.map_or_else(|| Source::Silo(id.clone()), Source::File);
        if matches!(&source, Source::Silo(id) if self.preview.converted.contains(id)) {
            return None;
        }
        let from = if minutes > 0. { f64::from(share * minutes) * 60. } else { PAST_LOGOS };
        Some((title.id.clone(), source, from))
    }

    /// Leaves the sound card, the network and the graphics card to something else.
    pub(super) fn drop_preview(&mut self) {
        self.preview.take_engine();
        self.preview.ahead = None;
    }

    /// Follows the title in the picture.
    pub(super) fn aim_preview(&mut self, cx: &mut Context<Self>) {
        let wanted = self.to_preview(cx);
        if self.preview.of.as_ref() == wanted.as_ref().map(|(id, ..)| id) {
            return;
        }
        self.fade_preview();
        if let Some(engine) = self.preview.engine.as_ref().filter(|_| self.preview.of.is_some()) {
            engine.tell(|p| p.stop());
            self.preview.used = Instant::now();
        }
        // Without its shape no frame is shown: the last ones come after it was stopped.
        (self.preview.stream, self.preview.aspect) = (None, None);
        self.preview.of = wanted.as_ref().map(|(title, ..)| title.clone());
        self.preview.start = match wanted {
            None => Task::ready(()),
            Some((_, source, from)) => cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WAIT).await;
                let Ok(missing) = this.update(cx, |this, _| this.preview.engine.is_none()) else { return };
                if missing {
                    match cx.background_executor().spawn(async { Engine::new() }).await {
                        Ok(engine) => _ = this.update(cx, |this, _| this.preview.engine = Some(engine)),
                        // Said when a film is asked for.
                        Err(error) => return log::debug!("no film behind the picture: {error}"),
                    }
                }
                let (url, from) = match source {
                    Source::File(file) => (file.to_string_lossy().into_owned(), from),
                    Source::Silo(id) => {
                        if cx.background_executor().spawn(desktop::metered()).await {
                            return;
                        }
                        let Ok(Some(answer)) = this.update(cx, |this, _| this.ask_preview(&id, from)) else { return };
                        match answer.await {
                            Ok(Some(stream)) => stream,
                            Ok(None) => {
                                _ = this.update(cx, |this, _| this.preview.converted.insert(id));
                                return;
                            }
                            Err(_) => return,
                        }
                    }
                };
                _ = this.update(cx, |this, cx| this.start_preview(url, from, cx));
            }),
        };
    }

    /// Asks the server for a stream, open until `preview.stream` goes.
    fn ask_preview(&mut self, id: &str, from: f64) -> Option<oneshot::Receiver<Option<(String, f64)>>> {
        let machine = self.preview.engine.as_ref()?.machine.clone();
        let backend = self.backend.as_mut()?;
        let client = backend.client.clone()?;
        let ((tell, answer), (stay, left)) = (oneshot::channel(), oneshot::channel());
        backend.run_preview(play::preview(client, machine, id.to_owned(), from, tell, left));
        self.preview.stream = Some(stay);
        Some(answer)
    }

    /// The still comes back under the last image.
    pub(super) fn fade_preview(&mut self) {
        if let Some((picture, _)) = self.preview.picture() {
            self.leaving = Some((picture, Instant::now()));
        }
        self.preview.shown = None;
    }

    fn start_preview(&mut self, url: String, from: f64, cx: &mut Context<Self>) {
        let preview = &mut self.preview;
        let Some(engine) = &preview.engine else { return };
        while engine.events.try_recv().is_ok() {}
        let (frames, events) = (engine.frames.clone(), engine.events.clone());
        engine.tell(|p| p.set_speed(1.));
        let request =
            LoadRequest { url, start: Some(from), silent: true, without_subtitles: true, ..LoadRequest::default() };
        engine.tell(|p| p.load(&request));
        (preview.aspect, preview.shown) = (None, None);
        preview._listen = vec![
            cx.spawn(async move |this, cx| {
                while frames.recv_async().await.is_ok() {
                    if this.update(cx, |this, cx| this.preview_frame(cx)).is_err() {
                        break;
                    }
                }
            }),
            cx.spawn(async move |this, cx| {
                while let Ok(event) = events.recv_async().await {
                    if this.update(cx, |this, cx| this.preview_said(event, cx)).is_err() {
                        break;
                    }
                }
            }),
        ];
    }

    fn preview_frame(&mut self, cx: &mut Context<Self>) {
        let preview = &mut self.preview;
        if preview.of.is_none() {
            return;
        }
        if preview.shown.is_none() {
            let picture = preview.engine.as_ref().and_then(|e| e.film()).and_then(|f| f.picture());
            // The first frames can still have the shape of the last film, with black around.
            let right = |p: &stage::Picture| {
                p.sequence() > preview.before && preview.aspect.is_some_and(|a| (p.aspect() / a - 1.).abs() < 0.02)
            };
            if !picture.as_ref().is_some_and(right) {
                return;
            }
            preview.shown = Some(Instant::now());
        }
        cx.notify();
    }

    fn preview_said(&mut self, event: PlayerEvent, cx: &mut Context<Self>) {
        match event {
            PlayerEvent::VideoSize(w, h) if w > 0 && h > 0 => {
                self.preview.aspect = Some(w as f32 / h as f32);
                self.preview.before = self.preview.sequence();
                self.size_preview();
            }
            // Its colours need Dolby's own processing: without it the picture is green and purple.
            PlayerEvent::Tracks(tracks) if film::unshowable(&tracks) => {
                let preview = &mut self.preview;
                if let Some(engine) = &preview.engine {
                    engine.tell(|p| p.stop());
                }
                (preview.stream, preview.aspect, preview.shown) = (None, None, None);
                cx.notify();
            }
            // Over, or unreadable: the still says as much.
            PlayerEvent::Ended(player::EndReason::Eof) | PlayerEvent::Failed(_) => {
                self.fade_preview();
                // Without its shape no frame is shown: the last ones come after the end.
                (self.preview.stream, self.preview.aspect) = (None, None);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Frames that cover the window: mpv would put black around the film otherwise.
    fn size_preview(&mut self) {
        let (f, scale) = (self.motion.frame, self.scale);
        let preview = &mut self.preview;
        let Some(aspect) = preview.aspect else { return };
        let w = (f.w + MARGIN).max(f.h * aspect);
        let size = ((w * scale).round() as u32, (w / aspect * scale).round() as u32);
        if size != preview.size
            && let Some(film) = preview.engine.as_ref().and_then(|e| e.film())
        {
            preview.size = size;
            film.set_size(size.0, size.1);
        }
    }

    /// Once a second.
    pub(super) fn watch_preview(&mut self, battery: bool, cx: &mut Context<Self>) {
        self.preview.battery = battery;
        self.aim_preview(cx);
        if self.preview.shown.is_some() {
            self.size_preview();
        }
        if self.preview.of.is_none() && self.preview.used.elapsed() > SPARE {
            self.preview.engine = None;
        }
    }
}

/// Whether the PC runs on its battery. One that has none has no `Mains` that is off either.
pub(super) fn on_battery() -> bool {
    let read = |path: PathBuf| std::fs::read_to_string(path).unwrap_or_default();
    let Ok(supplies) = std::fs::read_dir("/sys/class/power_supply") else { return false };
    let mains: Vec<bool> = supplies
        .flatten()
        .filter(|s| read(s.path().join("type")).trim() == "Mains")
        .map(|s| read(s.path().join("online")).trim() == "1")
        .collect();
    !mains.is_empty() && !mains.contains(&true)
}
