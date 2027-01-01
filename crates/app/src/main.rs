//! Bunker: films and series, from Silo and from this PC.

mod asked;
mod backend;
mod backup;
mod browsers;
mod data;
mod desktop;
mod diary;
mod engine;
mod files;
mod heap;
mod i18n;
mod knob;
mod layout;
mod live;
mod menu;
mod meter;
mod motion;
mod pad;
mod picture;
mod pictures;
mod play;
mod report;
mod screen;
mod settings;
mod state;
mod timeline;
mod together;
mod update;

use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, WindowOptions, px, size};
use library::{Art, Library};

/// Working name. It may change: it is written nowhere else.
pub const NAME: &str = "Bunker";
pub const APP_ID: &str = "io.github.n4g3sy.Bunker";

fn main() {
    heap::stay_small();
    _ = meter::START.set(std::time::Instant::now());
    env_logger::init();
    // A relative name is one of the folder the app was started from.
    let files: Vec<PathBuf> = std::env::args_os().skip(1).filter_map(|file| std::path::absolute(file).ok()).collect();
    i18n::from_environment();
    let sample = sample();
    let backend = match &sample {
        Some(_) => None,
        None => {
            let (tell, news) = flume::unbounded();
            backend::Backend::open(tell)
                .map(|backend| (backend, news))
                .map_err(|e| log::error!("no data directory: {e}"))
                .ok()
        }
    };
    let mut settings = backend.as_ref().map(|(b, _)| settings::Settings::load(&b.settings_file())).unwrap_or_default();
    settings.reduced |= std::env::var_os("BUNKER_REDUCE_MOTION").is_some();
    gpui_platform::application().with_assets(ui::Assets).run(move |cx: &mut App| {
        if let Err(error) = ui::load_fonts(cx) {
            log::error!("the fonts cannot be loaded: {error}");
        }
        match &backend {
            Some((backend, _)) => ui::art::init(Arc::new(backend.fetcher()), cx),
            None => ui::art::init(Arc::new(fetch), cx),
        }
        let options = WindowOptions {
            app_id: Some(APP_ID.into()),
            // In pixels of the platform: 720 by 540 when the interface is at its largest.
            window_min_size: Some(size(px(828.), px(621.))),
            titlebar: Some(gpui::TitlebarOptions { title: Some(NAME.into()), ..Default::default() }),
            // GPUI falls to 30 images per second on a laptop that saves its battery, and to 60 when it is warm. The app
            // draws nothing while nothing moves: what is saved there is not worth a motion that stutters.
            low_power_frame_interval: None,
            thermal_frame_interval: None,
            inactive_frame_interval: None,
            ..Default::default()
        };
        let library = sample.unwrap_or_default();
        let window = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                cx.spawn_in(window, async move |screen, cx| pad::run(screen, cx).await).detach();
                cx.spawn_in(window, async move |_, cx| {
                    // Once the first page has come in, one font at a time, between two motions when there are any. A film
                    // behind the page never rests: they are not waited for long.
                    cx.background_executor().timer(std::time::Duration::from_millis(1200)).await;
                    for k in 0.. {
                        for _ in 0..8 {
                            cx.background_executor().timer(std::time::Duration::from_millis(60)).await;
                            if cx.update(|_, cx| ui::anim::at_rest(cx)).unwrap_or(true) {
                                break;
                            }
                        }
                        if !cx.update(|window, _| ui::line::warm(k, window)).unwrap_or(false) {
                            break;
                        }
                    }
                })
                .detach();
                cx.spawn_in(window, async move |screen: gpui::WeakEntity<screen::Screen>, cx| {
                    let (tell, asks) = flume::unbounded();
                    let _follows = cx.background_executor().spawn(desktop::follow_motion(tell));
                    while let Ok(calm) = asks.recv_async().await {
                        if screen.update_in(cx, |screen, window, cx| screen.calm_down(calm, window, cx)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                cx.spawn_in(window, async move |screen: gpui::WeakEntity<screen::Screen>, cx| {
                    let (tell, says) = flume::unbounded();
                    let _follows = cx.background_executor().spawn(desktop::follow_light(tell));
                    while let Ok(light) = says.recv_async().await {
                        if screen.update_in(cx, |screen, window, cx| screen.desktop_is(light, window, cx)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                let mut screen = screen::Screen::new(library, backend, settings, window, cx);
                screen.open_paths(&files, window, cx);
                screen
            })
        });
        cx.spawn(async move |cx| {
            if let Err(error) = window.await {
                log::error!("no window: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            // The small ones come and go.
            if !cx.windows().iter().any(|window| window.downcast::<screen::Screen>().is_some()) {
                cx.quit();
            }
        })
        .detach();
    });
}

fn fetch(art: &Art) -> Result<Vec<u8>, artwork::Error> {
    match art {
        Art::File(path) => Ok(std::fs::read(path)?),
        // The sheet of the sample is a file.
        Art::Part(sheet, _) => Ok(std::fs::read(sheet.path())?),
        Art::Silo(_) | Art::Web(_) => Err(artwork::Error::Missing),
        Art::Welcome => Ok(backend::WELCOME.to_vec()),
    }
}

/// `BUNKER_SAMPLE=<folder>` shows its content, `BUNKER_COUNT=20000` repeats it.
fn sample() -> Option<Library> {
    let root = std::env::var_os("BUNKER_SAMPLE").map(PathBuf::from)?;
    let count = std::env::var("BUNKER_COUNT").ok().and_then(|n| n.parse().ok());
    let loaded = library::sample::load(&root).and_then(|library| match count {
        Some(count) => library::sample::grow(library, count, &root, &std::env::temp_dir().join("bunker-copies")),
        None => Ok(library),
    });
    loaded.map_err(|error| log::error!("no sample content: {error}")).ok()
}
