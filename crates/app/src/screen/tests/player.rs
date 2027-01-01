//! What the user does over a film, without mpv: see [`Screen::pretend`].

use serde_json::json;
use silo::playback::{AUTO, Again};
use silo::types::{EffectiveRecipeV3, PlaybackSource};
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;
use crate::play::{Load, Order, Told, Window as Reach};
use crate::screen::film::{Playing, Sleep, Subtitle, What};
use crate::screen::player_menu::{Line, Panel};

struct Film<'a> {
    w: Walk<'a>,
    asked: UnboundedReceiver<Order>,
}

/// An answer of the server: `quality` asked for, `active` sent.
fn load(quality: &str, active: Option<&str>) -> Box<Load> {
    let rungs = json!([
        { "label": "1080p-high", "display_name": "1080p", "height": 1080, "bitrate_kbps": 10000, "preserves_source": false },
        { "label": "480p", "display_name": "480p", "height": 480, "bitrate_kbps": 1500, "preserves_source": false },
    ]);
    let track = |id: &str, language: &str, k: i64| {
        json!({
            "track_id": id, "combined_index": k, "source": "external", "delivery": "sidecar",
            "language": language, "forced": false, "default": false, "hearing_impaired": false,
        })
    };
    Box::new(Load {
        url: "http://127.0.0.1:1/film".into(),
        session: Some("session-1".into()),
        same: false,
        start: 0.,
        offset: 0.,
        original: active.is_none(),
        audio: Some(0),
        subtitles: serde_json::from_value(json!([track("s-fr", "fr", 0), track("s-en", "en", 1)])).unwrap(),
        subtitle: None,
        source: PlaybackSource {
            media_file_id: "file-1".into(),
            duration_seconds: Some(3600.),
            ..PlaybackSource::default()
        },
        quality: quality.into(),
        active: active.map(Into::into),
        qualities: serde_json::from_value(rungs).unwrap(),
        recipe: EffectiveRecipeV3::default(),
        window: Reach { whole: true, known: None },
    })
}

impl<'a> Film<'a> {
    fn start(cx: &'a mut TestAppContext) -> Self {
        let mut w = Walk::start(cx);
        let title = w.get(|s| s.library.titles.iter().position(|t| t.silo.as_deref() == Some("aiguilles"))).unwrap();
        let what = What { id: "aiguilles".into(), file: None, title: "Aiguilles".into(), episode: None, minutes: 60. };
        let asked = w.screen.update_in(w.cx, |s, window, cx| {
            s.open_title(title, window, cx);
            window.focus(&s.focus, cx);
            s.pretend(what, cx)
        });
        let mut film = Self { w, asked };
        film.hear(Told::Load(load(AUTO, None)));
        film
    }

    fn act<T>(&mut self, act: impl FnOnce(&mut Screen, &mut Window, &mut Context<Screen>) -> T) -> T {
        let done = self.w.screen.update_in(self.w.cx, act);
        self.w.pass();
        done
    }

    fn hear(&mut self, told: Told) {
        self.act(|s, window, cx| s.answer(told, window, cx));
    }

    fn see<T>(&mut self, read: impl FnOnce(&Playing) -> T) -> T {
        self.w.get(|s| read(s.playing.as_ref().unwrap()))
    }

    /// What the server was asked for since the last time.
    fn questions(&mut self) -> Vec<(Again, f64)> {
        let mut asked = Vec::new();
        while let Ok(order) = self.asked.try_recv() {
            if let Order::Again(why, at) = order {
                asked.push((why, at));
            }
        }
        asked
    }

    /// The line of the menu the arrows are on.
    fn row(&mut self) -> String {
        self.w.get(|s| {
            let p = s.playing.as_ref().unwrap();
            let lines = s.menu_lines(p.menu.unwrap());
            match lines.into_iter().nth(p.row.unwrap()).unwrap() {
                Line::Head(name) | Line::Fact(name, _) | Line::Do(name, _) => name.into(),
                Line::Go(panel, _) => format!("{panel:?}"),
                Line::Pick { name, .. } | Line::Name(name) | Line::Who(name, _) => name,
                Line::Give(name, ..) | Line::Code(name, ..) => name.into(),
                Line::Main(name, _) => name,
                Line::Gap => String::new(),
                Line::Knob(knob) => format!("{knob:?}"),
                Line::Turn(turn, _) => format!("{turn:?}"),
            }
        })
    }

    #[track_caller]
    fn walk_to(&mut self, name: &str) {
        for _ in 0..20 {
            self.w.keys("down");
            if self.row() == name {
                return;
            }
        }
        panic!("no line `{name}`");
    }
}

#[gpui::test]
fn another_quality_goes_on_from_the_same_second(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.act(|s, window, cx| {
        s.seek(300., cx);
        s.choose_subtitle(Subtitle::Silo("s-en".into()), cx);
        s.set_speed(125, cx);
        s.set_playing(false, window, cx);
        s.playing.as_mut().unwrap().audio = Some(1);
    });
    assert!(f.questions().is_empty());

    f.w.keys("q");
    f.walk_to("1080p");
    f.w.keys("enter");
    let asked = f.questions();
    let [(Again::Quality(label, tracks), at)] = &asked[..] else { panic!("{asked:?}") };
    assert_eq!((label.as_str(), *at), ("1080p-high", 300.));
    assert_eq!(tracks.audio.as_ref().and_then(|t| t.index), Some(1));
    assert_eq!(tracks.subtitle.as_ref().map(|t| t.id.as_str()), Some("s-en"));
    assert!(f.w.get(Screen::waits));

    // Taken elsewhere meanwhile: the new stream starts there.
    f.w.keys("escape right");
    f.hear(Told::Load(load("1080p-high", Some("1080p-high"))));
    let kept = f.see(|p| (p.position(), p.on, p.speed, p.audio, p.subtitle.clone(), p.quality.clone()));
    assert_eq!(kept, (310., false, 125, Some(1), Subtitle::Silo("s-en".into()), "1080p-high".into()));
    assert!(!f.w.get(Screen::waits));

    // The menu says what comes, and leads back to the file.
    f.w.keys("q down");
    assert_eq!(f.row(), "1080p");
    f.w.keys("up enter");
    assert!(matches!(&f.questions()[..], [(Again::Quality(label, _), at)] if label == AUTO && *at == 310.));
}

#[gpui::test]
fn a_refused_quality_leaves_the_film_as_it_was(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.act(|s, _, cx| {
        s.seek(300., cx);
        s.choose_subtitle(Subtitle::Silo("s-fr".into()), cx);
        s.choose_quality("480p".into(), cx);
    });
    assert!(f.w.get(Screen::waits));
    f.hear(Told::Kept);
    let kept = f.see(|p| (p.position(), p.on, p.audio, p.subtitle.clone(), p.quality.clone(), p.waiting));
    assert_eq!(kept, (300., true, Some(0), Subtitle::Silo("s-fr".into()), AUTO.into(), false));
    assert!(!f.w.get(Screen::waits));
}

#[gpui::test]
fn the_menus_answer_to_the_keyboard(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.w.keys("s");
    assert_eq!(f.see(|p| p.menu), Some(Panel::Root));
    f.walk_to("Picture");
    f.w.keys("right");
    assert_eq!(f.see(|p| p.menu), Some(Panel::Picture));
    f.walk_to("Contrast");
    f.w.keys("right right left");
    assert_eq!(f.w.get(|s| s.settings.contrast), 5);
    f.walk_to(tr("Tout remettre à zéro", "Reset all"));
    f.w.keys("enter");
    assert_eq!(f.w.get(|s| s.settings.contrast), 0);
    // Back on the line that led there.
    f.w.keys("escape");
    assert_eq!((f.see(|p| p.menu), f.row()), (Some(Panel::Root), "Picture".into()));
    f.walk_to("Subtitles");
    f.w.keys("enter");
    f.walk_to("Delay");
    f.w.keys("right right right left");
    assert_eq!(f.see(|p| p.delay), 100);
    f.w.keys("backspace escape");
    assert_eq!(f.see(|p| p.menu), None);
    f.w.at(View::Play, false, Page::Home);

    f.w.keys("?");
    assert!(f.see(|p| p.keys));
    f.w.keys("escape");
    assert!(!f.see(|p| p.keys));
    f.w.keys("escape");
    assert!(f.w.get(|s| s.playing.is_none()));
}

#[gpui::test]
fn the_controls_stay_while_a_menu_is_open(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    let long_ago = |f: &mut Film| f.act(|s, _, _| s.last_input = Instant::now() - Duration::from_secs(9));
    f.w.click("options");
    long_ago(&mut f);
    assert_eq!(f.see(|p| (p.controls.goal, p.menu)), (1., Some(Panel::Root)));
    // Once in the picture closes the menu, and only that.
    f.w.click_at(gpui::point(px(300.), px(300.)));
    assert_eq!(f.see(|p| (p.menu, p.on)), (None, true));
    long_ago(&mut f);
    assert_eq!(f.see(|p| p.controls.goal), 0.);
}

#[gpui::test]
fn a_film_goes_on_in_the_corner(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.act(|s, _, cx| s.seek(300., cx));
    let key = f.see(|p| p.key.clone());
    f.w.keys("r");
    f.w.at(View::Title, false, Page::Home);
    assert!(f.w.get(|s| s.state.mini));
    // Something else is looked for, with the film still there.
    f.w.keys("escape");
    f.w.click("go-movies");
    f.w.at(View::Home, true, Page::Films);
    f.w.keys("ctrl-space");
    assert!(f.see(|p| !p.on));
    f.w.click("corner-toggle");
    assert!(f.see(|p| p.on));
    f.w.click("corner-film");
    f.w.at(View::Play, false, Page::Films);
    assert!(f.w.get(|s| !s.state.mini && s.library.titles[s.state.current].id == key));
    assert_eq!(f.see(|p| p.position()), 300.);
    // Back leads to its page, then to where it was looked for.
    f.w.keys("escape");
    f.w.at(View::Title, false, Page::Films);
    f.w.keys("escape");
    f.w.at(View::Home, true, Page::Films);
}

#[gpui::test]
fn the_page_under_a_film_that_comes_back_keeps_its_title(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.w.keys("r");
    f.act(|s, window, cx| {
        let film = s.state.current;
        let other = (0..s.library.titles.len()).find(|&t| t != film).unwrap();
        s.open_title(other, window, cx);
        s.grow_film(window, cx);
        assert_eq!((s.state.current, s.on_picture()), (film, (other, true)));
    });
    f.w.until("the film covers the page", |s| s.under.is_none());
    assert!(f.w.get(|s| s.on_picture() == (s.state.current, false)));
}

#[gpui::test]
fn the_next_episode_comes_in_the_corner(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    let what = |id: &str| What { id: id.into(), file: None, title: "Phare".into(), episode: None, minutes: 50. };
    f.w.keys("r escape");
    f.w.click("go-movies");
    let key = f.see(|p| p.key.clone());
    f.act(|s, _, _| {
        s.pretends = Some(super::film::Pretence::Plays);
        s.playing.as_mut().unwrap().after = ["station-halley:1:2", "station-halley:1:3"].map(what).into();
    });
    f.act(|s, window, cx| s.film_over(window, cx));
    f.w.at(View::Home, true, Page::Films);
    assert_eq!(f.see(|p| (p.what.id.clone(), p.key.clone(), p.after.len())), ("station-halley:1:2".into(), key, 1));
    assert!(f.w.get(|s| s.state.mini));
    // Not when they do not follow each other, and not after the last one.
    f.act(|s, _, _| s.settings.next = None);
    f.act(|s, window, cx| s.film_over(window, cx));
    assert!(f.w.get(|s| s.playing.is_none() && !s.state.mini));
}

#[gpui::test]
fn the_corner_closes_where_one_is(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.w.keys("r escape");
    f.w.click("go-shows");
    f.w.click("corner-close");
    f.w.at(View::Home, true, Page::Series);
    assert!(f.w.get(|s| s.playing.is_none() && !s.state.mini));
}

#[gpui::test]
fn keys_say_what_they_did(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    crate::i18n::set_french(true);
    let said = |f: &mut Film| f.see(|p| p.flash.as_ref().unwrap().text.clone());
    f.w.keys("-");
    assert_eq!((f.w.get(|s| s.settings.volume), said(&mut f)), (95, "95 %".into()));
    f.w.keys("m");
    assert!(f.see(|p| p.mute));
    f.w.keys("+");
    assert_eq!((f.see(|p| p.mute), f.w.get(|s| s.settings.volume)), (false, 5), "from silence");
    f.w.keys("> >");
    assert_eq!((f.see(|p| p.speed), said(&mut f)), (110, "1,1×".into()));
    f.w.keys("h h g");
    assert_eq!((f.see(|p| p.delay), said(&mut f)), (50, "+0,05 s".into()));
    f.w.keys("right right right");
    assert_eq!((f.see(|p| p.position()), said(&mut f)), (30., "+30 s".into()));
    f.w.keys("left");
    assert_eq!((f.see(|p| p.position()), said(&mut f)), (20., "−10 s".into()));
}

#[gpui::test]
fn the_film_stops_by_itself(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.act(|s, _, cx| s.sleep(Some(Sleep::after(15)), cx));
    f.act(|s, window, cx| s.second(window, cx));
    assert!(f.see(|p| p.on && p.sleep.is_some_and(|sleep| sleep.left(Instant::now()) == Some(15))));
    f.act(|s, _, cx| s.sleep(Some(Sleep::At(Instant::now())), cx));
    f.act(|s, window, cx| s.second(window, cx));
    assert!(f.see(|p| !p.on && p.sleep.is_none()));

    // With the film: nothing is offered after it.
    f.act(|s, _, cx| s.sleep(Some(Sleep::End), cx));
    f.act(|s, window, cx| s.film_over(window, cx));
    assert!(f.w.get(|s| s.playing.is_none() && s.next.is_none() && s.state.view == View::Title));
}

#[gpui::test]
fn chapters_follow_each_other(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.act(|s, _, cx| {
        let chapters = [(0., "Départ"), (600., ""), (1800., "La nuit")];
        s.playing.as_mut().unwrap().chapters = chapters.map(|(at, name)| (at, name.to_owned())).into();
        cx.notify();
    });
    assert_eq!(f.see(|p| p.marks().len()), 2, "none at the very start");
    f.w.keys("pagedown pagedown");
    assert_eq!(f.see(|p| p.position()), 1800.);
    f.w.keys("pagedown");
    assert_eq!(f.see(|p| p.position()), 1800., "there is no other");
    f.w.keys("pageup");
    assert_eq!(f.see(|p| p.position()), 600.);
    f.w.keys("right pageup");
    assert_eq!(f.see(|p| p.position()), 600., "its own start first");
    f.w.click("before");
    assert_eq!(f.see(|p| p.position()), 0.);
}

#[gpui::test]
fn a_double_click_only_changes_the_window(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.act(|s, window, cx| s.click_picture(1, window, cx));
    assert!(!f.see(|p| p.on));
    f.act(|s, window, cx| s.click_picture(2, window, cx));
    assert!(f.see(|p| p.on));
    f.w.click("time");
    assert!(f.w.get(|s| s.settings.time_left));
}

/// The windows of the app, the one of the film in the corner included.
fn windows(f: &mut Film) -> usize {
    f.w.pass();
    f.w.cx.update(|_, cx| cx.windows().len())
}

#[gpui::test]
fn a_film_goes_on_in_a_small_window(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.act(|s, _, cx| s.seek(300., cx));
    f.w.keys("v");
    assert_eq!(windows(&mut f), 2);
    // Its page is there, without the film in the corner.
    f.w.at(View::Title, false, Page::Home);
    f.w.keys("escape");
    f.w.click("go-movies");
    f.w.at(View::Home, true, Page::Films);
    assert!(f.w.cx.debug_bounds("corner").is_none());
    assert!(f.see(|p| p.on && p.position() == 300.));
    f.act(|s, window, cx| s.small_back(window, cx));
    assert_eq!(windows(&mut f), 1);
    f.w.at(View::Play, false, Page::Films);
    assert!(f.see(|p| p.on && p.position() == 300.));
}

#[gpui::test]
fn closing_the_small_window_pauses_the_film(cx: &mut TestAppContext) {
    let mut f = Film::start(cx);
    f.w.keys("v");
    assert_eq!(windows(&mut f), 2);
    f.act(|s, window, cx| s.small_close(window, cx));
    assert_eq!(windows(&mut f), 1);
    assert!(f.see(|p| !p.on));
    f.w.click("corner-film");
    f.w.at(View::Play, false, Page::Home);
    // Stopped for good, it takes the small window with it.
    f.w.keys("v");
    assert_eq!(windows(&mut f), 2);
    f.act(|s, window, cx| s.quit_film(window, cx));
    assert_eq!(windows(&mut f), 1);
    assert!(f.w.get(|s| s.small.is_none() && s.playing.is_none()));
}

#[gpui::test]
fn a_minimised_film_opens_its_small_window_by_itself(cx: &mut TestAppContext) {
    use gpui::WindowVisibility::{Hidden, Visible};
    let mut f = Film::start(cx);
    f.act(|s, window, cx| s.window_seen(Hidden, window, cx));
    assert_eq!(windows(&mut f), 2);
    f.act(|s, window, cx| s.window_seen(Visible, window, cx));
    assert_eq!(windows(&mut f), 1);
    f.w.at(View::Play, false, Page::Home);
    // Not for a film that waits, nor for who does not want it.
    f.act(|s, window, cx| s.set_playing(false, window, cx));
    f.act(|s, window, cx| s.window_seen(Hidden, window, cx));
    assert_eq!(windows(&mut f), 1);
    f.act(|s, window, cx| s.set_playing(true, window, cx));
    f.act(|s, _, _| s.settings.small = false);
    f.act(|s, window, cx| s.window_seen(Hidden, window, cx));
    assert_eq!(windows(&mut f), 1);
}
