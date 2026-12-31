//! The two pages by day, from where they are reached to what they open.

use jiff::ToSpan;

use super::*;

/// The first thing of a page that `is` true of, by its number in the page.
fn find(s: &Screen, page: Page, is: impl Fn(&crate::diary::Thing) -> bool) -> Option<usize> {
    s.days(page).things().position(is)
}

fn home(w: &mut Walk) {
    w.click("rail-1");
    if !w.get(|s| s.state.open) {
        w.click("rail-1");
    }
    w.at(View::Home, true, Page::Home);
}

#[gpui::test]
fn the_calendar_goes_from_weeks_to_weeks(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    home(&mut w);
    w.reach("soon-all");
    let from = w.get(|s| s.state.sy);
    w.click("soon-all");
    w.at(View::Home, true, Page::Calendar);
    w.until("the days are there", |s| s.calendar.days.count() > 0);
    let start = w.get(|s| s.calendar.start);
    assert!(w.get(|s| s.calendar.days.list.windows(2).all(|d| d[0].date < d[1].date)));
    let within = move |s: &Screen, weeks: i64| {
        let first = start.checked_add((weeks * 7).days()).unwrap();
        let last = first.checked_add(28.days()).unwrap();
        s.calendar.start == first
            && s.calendar.days.count() > 0
            && s.calendar.days.list.iter().all(|d| d.date >= first && d.date < last)
    };
    assert!(w.get(|s| within(s, 0)));

    w.click("weeks-after");
    w.until("the next weeks", |s| within(s, 4));
    w.keys("pageup");
    w.until("these weeks again", |s| within(s, 0));
    w.click("weeks-before");
    w.until("the weeks before", |s| within(s, -4));
    w.click("today");
    w.until("back to today", |s| within(s, 0));
    assert!(w.cx.debug_bounds("today").is_none(), "nothing to go back to");

    // The arrows go over the edge of the page, and come back by the same way.
    let last = w.get(|s| s.calendar.days.count() - 1);
    w.screen.update(w.cx, |s, cx| s.lift_thing(last, cx));
    w.keys("right");
    w.until("the first picture of the next weeks", |s| within(s, 4) && s.state.at == Some(0));
    w.keys("left");
    w.until("the last picture of these weeks", |s| within(s, 0) && s.state.at == Some(last));

    // One step back, to where the link was.
    w.keys("escape");
    w.at(View::Home, true, Page::Home);
    assert_eq!(w.get(|s| s.state.sy), from);
}

#[gpui::test]
fn the_calendar_opens_the_titles_of_the_library(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.keys("c a l e n d r i e r enter");
    w.at(View::Home, true, Page::Calendar);
    w.until("the days are there", |s| s.calendar.days.count() > 0);
    let k = w.get(|s| find(s, Page::Calendar, |t| t.title.is_some())).unwrap();
    let title = w.get(|s| s.calendar.days.thing(k).unwrap().title.unwrap());
    w.screen.update(w.cx, |s, cx| s.lift_thing(k, cx));
    w.pass();
    w.click(&format!("day-{k}"));
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.click("back");
    w.at(View::Home, true, Page::Calendar);
    // The same with the keyboard only, and its menu.
    w.screen.update(w.cx, |s, cx| s.lift_thing(k, cx));
    w.keys("enter");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.keys("escape");
    w.at(View::Home, true, Page::Calendar);
    assert_eq!(w.get(|s| s.state.at), Some(k), "the picture is still the one that stands out");
    w.click("leave");
    w.at(View::Home, false, Page::Home);
}

#[gpui::test]
fn the_history_opens_what_was_watched(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    home(&mut w);
    w.click("resume-all");
    w.at(View::Home, true, Page::History);
    w.until("the days are there", |s| s.history.days.count() > 0);
    w.until("the episodes have their number", |s| find(s, Page::History, |t| t.episode.is_some()).is_some());
    assert!(w.get(|s| s.history.days.list.windows(2).all(|d| d[0].date > d[1].date)), "last first");

    // An episode opens its series, at its season, on its card.
    let k = w.get(|s| find(s, Page::History, |t| t.episode.is_some())).unwrap();
    let thing = w.get(|s| s.history.days.thing(k).cloned()).unwrap();
    let (season, episode) = thing.episode.clone().unwrap();
    w.screen.update(w.cx, |s, cx| s.lift_thing(k, cx));
    w.pass();
    let from = w.get(|s| s.state.sy);
    w.click(&format!("day-{k}"));
    assert_eq!(w.get(|s| (s.state.view, Some(s.state.current))), (View::Title, thing.title));
    w.until("its card stands out", |s| {
        s.state.hot_card.and_then(|c| s.episodes().nth(c)).is_some_and(|e| e.id == episode)
    });
    assert_eq!(w.get(|s| s.state.season), Some(season));
    w.keys("escape");
    w.at(View::Home, true, Page::History);
    assert_eq!(w.get(|s| s.state.sy), from);

    // A film, with the keyboard.
    let k = w.get(|s| find(s, Page::History, |t| t.title.is_some() && t.episode.is_none())).unwrap();
    let title = w.get(|s| s.history.days.thing(k).unwrap().title.unwrap());
    w.screen.update(w.cx, |s, cx| s.lift_thing(k, cx));
    w.keys("enter");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.keys("escape");
    w.at(View::Home, true, Page::History);
    w.keys("escape");
    w.at(View::Home, true, Page::Home);
}

#[gpui::test]
fn the_arrows_walk_through_the_history(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.keys("h i s t o r i q u e enter");
    w.at(View::Home, true, Page::History);
    w.until("there is more than one line", |s| s.history.days.count() > 8);
    w.keys("down");
    assert_eq!(w.get(|s| s.state.at), Some(0));
    w.keys("right");
    assert_eq!(w.get(|s| s.state.at), Some(1));
    w.keys("down");
    assert!(w.get(|s| s.state.at).unwrap() > 2, "another line");
    w.keys("pagedown");
    assert!(w.get(|s| s.state.sy) > 0.);
    w.keys("up up up up up up up up up up");
    // Over the first line nothing stands out, then the page is left.
    w.until("the page is left", |s| s.state.page == Page::Home);
}

#[gpui::test]
fn what_was_read_shows_without_the_server(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.keys("h i s t o r i q u e enter");
    w.until("the history is read", |s| s.history.days.count() > 0);
    w.keys("escape");
    w.keys("c a l e n d r i e r enter");
    w.until("the calendar is read", |s| s.calendar.days.count() > 0);
    let known = w.get(|s| s.calendar.days.count());
    w.mock.set_offline(true);
    w.screen.update(w.cx, |s, _| s.offline = true);
    // Weeks that nobody read are not said to be empty.
    w.click("weeks-after");
    w.click("weeks-after");
    w.pass();
    assert_eq!(w.get(|s| s.calendar.days.count()), 0);
    w.click("today");
    w.until("these weeks are on disk", move |s| s.calendar.days.count() == known);
    w.keys("escape");
    w.keys("h i s t o r i q u e enter");
    w.at(View::Home, true, Page::History);
    assert!(w.get(|s| s.history.days.count()) > 0);
}
