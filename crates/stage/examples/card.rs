//! Proof of the video path: a film in a card of the scene that springs to the whole window and back.
//! `card <file>...`: space springs, `n` opens the next file. `CARD_LOG=1` prints mpv's counters every second,
//! `CARD_CYCLE=<seconds>` opens the next file on its own.

use std::time::{Duration, Instant};

use gpui::*;
use player::{Backend, LoadRequest, Player, PlayerConfig, PlayerEvent};
use stage::{Film, Fit, geometry::render_size};
use ui::spring::{Spring, Tune};

const CARD: [f32; 4] = [100., 660., 212., 119.];

struct Card {
    player: Player,
    film: Film,
    files: Vec<String>,
    file: usize,
    open: bool,
    aspect: f32,
    rect: [Spring; 5],
    last: Option<Instant>,
    focus: FocusHandle,
}

impl Card {
    fn load(&mut self) {
        let mut request = LoadRequest::new(self.files[self.file % self.files.len()].clone());
        request.start = Some(1.);
        if let Err(error) = self.player.load(&request) {
            log::error!("cannot open: {error}");
        }
    }

    fn goals(&self, window: &Window) -> [f32; 5] {
        let size = window.viewport_size();
        if self.open {
            [0., 0., size.width.into(), size.height.into(), 0.]
        } else {
            [CARD[0], CARD[1], CARD[2], CARD[3], 12.]
        }
    }

    fn resize(&self, window: &Window) {
        let size = window.viewport_size();
        let ends = [(CARD[2], CARD[3], Fit::Cover), (size.width.into(), size.height.into(), Fit::Cover)];
        let (w, h) = render_size(if self.open { &ends } else { &ends[..1] }, self.aspect, window.scale_factor());
        self.film.set_size(w, h);
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = self.last.replace(now).map_or(0., |last| (now - last).as_secs_f32()).min(0.05);
        let goals = self.goals(window);
        let mut moving = false;
        for (spring, goal) in self.rect.iter_mut().zip(goals) {
            spring.goal = goal;
            moving |= spring.step(dt, false);
        }
        if moving {
            window.request_animation_frame();
        } else {
            self.last = None;
            self.resize(window);
        }
        let [x, y, w, h, r] = self.rect.map(|s| s.get());
        div()
            .size_full()
            .bg(rgb(0x111111))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "space" => {
                        this.open = !this.open;
                        if this.open {
                            this.resize(window);
                        }
                    }
                    "n" => {
                        this.file += 1;
                        this.load();
                    }
                    _ => return,
                }
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .children(self.film.picture().map(|picture| stage::film(picture, Fit::Cover, px(r.max(0.))))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(100.))
                    .top(px(600.))
                    .text_color(white())
                    .text_size(px(36.))
                    .child("Text above the film"),
            )
    }
}

fn main() -> anyhow::Result<()> {
    env_logger::init();
    let files: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(!files.is_empty(), "usage: card <file>...");
    gpui_platform::application().run(move |cx| {
        let options = WindowOptions { app_id: Some("io.github.xeriioo.Rushes.Card".into()), ..Default::default() };
        let opened = cx.open_window(options, |window, cx| cx.new(|cx| card(files, window, cx)));
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                log::error!("no window: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    Ok(())
}

fn card(files: Vec<String>, window: &mut Window, cx: &mut Context<Card>) -> Card {
    let config = PlayerConfig {
        extra_options: vec![("ao".into(), "null".into()), ("keep-open".into(), "yes".into())],
        ..Default::default()
    };
    let (player, events) = Player::new(config, Backend::Embedded).expect("mpv starts");
    let (film, frames) = Film::new(&player).expect("a GPU that can export dma-bufs");
    cx.spawn(async move |this, cx| {
        while frames.recv_async().await.is_ok() {
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
    cx.spawn(async move |this, cx| {
        while let Ok(event) = events.recv_async().await {
            let seen = this.update(cx, |this: &mut Card, cx| {
                if let PlayerEvent::VideoSize(w, h) = event {
                    this.aspect = w as f32 / h as f32;
                    cx.notify();
                }
            });
            if seen.is_err() {
                break;
            }
        }
    })
    .detach();
    if std::env::var_os("CARD_LOG").is_some() {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let line = this.update(cx, |this: &mut Card, _| {
                    let s = this.player.stats();
                    println!(
                        "hwdec={} pos={:.1} fps={:.2} dropped={} decoder={} delayed={} frame={}",
                        s.hwdec.unwrap_or_default(),
                        this.player.position().unwrap_or(0.),
                        s.display_fps.unwrap_or(0.),
                        s.dropped_output.unwrap_or(0),
                        s.dropped_decoder.unwrap_or(0),
                        s.delayed.unwrap_or(0),
                        this.film.picture().map_or(0, |p| p.sequence()),
                    );
                });
                if line.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    if let Some(every) = std::env::var("CARD_CYCLE").ok().and_then(|v| v.parse::<f32>().ok()) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs_f32(every)).await;
                let done = this.update(cx, |this: &mut Card, _| {
                    this.file += 1;
                    this.load();
                });
                if done.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    let focus = cx.focus_handle();
    window.focus(&focus, cx);
    let rect = [CARD[0], CARD[1], CARD[2], CARD[3], 12.].map(|v| Spring::px(v, Tune::STILL));
    let mut card = Card { player, film, files, file: 0, open: false, aspect: 16. / 9., rect, last: None, focus };
    card.load();
    card
}
