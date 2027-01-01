//! The order of the groups, of their channels and of the favourites: the one of the playlist, or the one they were
//! dragged into.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use feeds::store::{Key, Listed, Order};
use gpui::prelude::*;
use gpui::{
    Context, CursorStyle, Div, Entity, FontWeight, IntoElement, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollStrategy, SharedString, Stateful, Task, UniformListScrollHandle, Window, canvas, div, px,
};
use library::Art;
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::Type;
use ui::{icon, night};

use super::hide::Before;
use super::list::{List, Of};
use super::look::{logo, press};
use super::{CARD_H, EDGE, GAP, GROUP_H, Live, choose, guide};

/// A press that moves less than this is still a press.
const FAR: f64 = 6.;
/// This close to the end of a list, it scrolls.
const NEAR: f32 = 56.;
/// By this much each time, at most.
const STEP: f32 = 16.;
const TICK: Duration = Duration::from_millis(16);
/// The place that what is dragged would take.
const HELD: f32 = 0.3;

/// The lists in the order they are shown, by the numbers of their [`List`].
#[derive(Debug, Default, PartialEq)]
pub struct Lineup {
    pub groups: Vec<usize>,
    all: Vec<usize>,
    favourites: Vec<usize>,
    /// Only the groups that do not follow the playlist.
    of: HashMap<usize, Vec<usize>>,
}

impl Lineup {
    /// The channels of a list, hidden ones too.
    pub fn channels<'a>(&'a self, list: &'a List, of: Of) -> &'a [usize] {
        match of {
            Of::All => &self.all,
            Of::Favourites => &self.favourites,
            Of::Group(g) => match self.of.get(&g) {
                Some(channels) => channels,
                None => list.groups.get(g).map_or(&[], |g| &g.channels),
            },
        }
    }

    fn sequence(&mut self, list: &List, item: Item) -> &mut Vec<usize> {
        match item {
            Item::Group(_) => &mut self.groups,
            Item::Channel(Of::All, _) => &mut self.all,
            Item::Channel(Of::Favourites, _) => &mut self.favourites,
            Item::Channel(Of::Group(g), _) => {
                self.of.entry(g).or_insert_with(|| list.groups.get(g).map(|g| g.channels.clone()).unwrap_or_default())
            }
        }
    }
}

/// Puts `now`, which is in the order of the playlist, in the order of `kept`. What is new comes after the one it follows
/// in the playlist, or at the end when it goes `last`.
fn arranged(now: &[usize], key: impl Fn(usize) -> Key, kept: &[Key], last: bool) -> Vec<usize> {
    let places: HashMap<&Key, usize> = kept.iter().enumerate().map(|(place, key)| (key, place)).collect();
    let mut known = vec![None; kept.len()];
    // First those before everything that is kept.
    let mut new = vec![Vec::new(); kept.len() + 1];
    let mut follows = if last { kept.len() } else { 0 };
    for &k in now {
        match places.get(&key(k)) {
            Some(&place) => {
                known[place] = Some(k);
                if !last {
                    follows = place + 1;
                }
            }
            None => new[follows].push(k),
        }
    }
    let mut new = new.into_iter();
    let first = new.next().unwrap_or_default();
    first.into_iter().chain(known.into_iter().zip(new).flat_map(|(k, new)| k.into_iter().chain(new))).collect()
}

/// Puts `item` where `over` is. Those between the two make room.
fn moved(list: &mut Vec<usize>, item: usize, over: usize) -> bool {
    let place = |of: usize| list.iter().position(|k| *k == of);
    let (Some(from), Some(to)) = (place(item), place(over)) else { return false };
    let item = list.remove(from);
    list.insert(to, item);
    from != to
}

impl List {
    fn group_key(&self, g: usize) -> Key {
        Key { name: self.groups[g].name.to_string(), guide: String::new(), nth: 0 }
    }

    pub fn lineup(&self, order: &Order, stars: &HashSet<usize>) -> Lineup {
        let put = |now: Vec<usize>, list: &Listed, last: bool| match order.get(list) {
            Some(kept) => arranged(&now, |k| self.channels[k].key(), kept, last),
            None => now,
        };
        let groups: Vec<_> = (0..self.groups.len()).collect();
        let groups = match order.get(&Listed::Groups) {
            Some(kept) => arranged(&groups, |g| self.group_key(g), kept, false),
            None => groups,
        };
        let mut lineup = Lineup { groups, ..Lineup::default() };
        for (g, group) in self.groups.iter().enumerate() {
            let list = Listed::Group(group.name.to_string());
            if order.contains_key(&list) {
                lineup.of.insert(g, put(group.channels.clone(), &list, false));
            }
        }
        let every = 0..self.channels.len();
        let all = match order.contains_key(&Listed::Groups) || !lineup.of.is_empty() {
            false => every.collect(),
            // The whole playlist follows its groups. What has none comes last.
            true => {
                let mut met = vec![false; self.channels.len()];
                let grouped = lineup.groups.iter().flat_map(|g| lineup.channels(self, Of::Group(*g)));
                grouped.copied().chain(every).filter(|k| !std::mem::replace(&mut met[*k], true)).collect()
            }
        };
        lineup.all = put(all, &Listed::All, false);
        let starred = lineup.all.iter().copied().filter(|k| stars.contains(k)).collect();
        lineup.favourites = put(starred, &Listed::Favourites, true);
        lineup
    }

    fn listed(&self, item: Item) -> Option<Listed> {
        Some(match item {
            Item::Group(_) => Listed::Groups,
            Item::Channel(Of::All, _) => Listed::All,
            Item::Channel(Of::Favourites, _) => Listed::Favourites,
            Item::Channel(Of::Group(g), _) => Listed::Group(self.groups.get(g)?.name.to_string()),
        })
    }
}

/// What can be dragged: a group, or a channel of a list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Item {
    Group(usize),
    Channel(Of, usize),
}

impl Item {
    fn number(self) -> usize {
        match self {
            Self::Group(k) | Self::Channel(_, k) => k,
        }
    }
}

/// Where it is dragged. It stays there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// The groups, on the left.
    Side,
    /// The cards, or the guide.
    Page,
    /// The window where channels are chosen.
    Picker,
}

pub struct Dragging {
    item: Item,
    place: Place,
    start: Point<Pixels>,
    at: Point<Pixels>,
    /// It went far enough to be no press.
    far: bool,
    before: Vec<usize>,
    _scrolling: Task<()>,
}

/// The value of a drag. What it is about is in [`Dragging`].
struct Held;

/// What goes with the pointer.
pub(super) struct Ghost {
    name: SharedString,
    logo: Option<Art>,
    start: Point<Pixels>,
    offset: Point<Pixels>,
}

impl Ghost {
    pub(super) fn new(name: SharedString, logo: Option<Art>, start: Point<Pixels>, offset: Point<Pixels>) -> Self {
        Self { name, logo, start, offset }
    }
}

impl Render for Ghost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if (window.mouse_position() - self.start).magnitude() < FAR {
            return div();
        }
        let picture = logo(self.logo.as_ref(), 34., 26., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 18., night::faint()));
        // It is drawn from the corner of what was taken, and has to be at the pointer.
        div().pl(self.offset.x + px(10.)).pt(self.offset.y + px(6.)).child(
            div()
                .h(px(48.))
                .max_w(px(280.))
                .pl(px(8.))
                .pr(px(16.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(14.))
                .bg(night::raised())
                .border_1()
                .border_color(night::ring())
                .shadow_lg()
                .child(div().w(px(36.)).flex_none().flex().justify_center().children(picture).children(glyph))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .medium(14.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(night::ink())
                        .child(self.name.clone()),
                ),
        )
    }
}

/// The row under `at`, or the nearest one.
fn row(scroll: &UniformListScrollHandle, high: f32, at: Point<Pixels>) -> usize {
    let state = scroll.0.borrow();
    let (bounds, offset) = (state.base_handle.bounds(), state.base_handle.offset());
    let y = at.y.min(bounds.bottom() - px(1.)).max(bounds.top()) - bounds.top() - offset.y;
    (f32::from(y) / high).max(0.) as usize
}

impl Live {
    /// Looks again at the order: the list, the stars or the order has changed.
    pub(super) fn line_up(&mut self) {
        let order = self.playlist.and_then(|id| self.orders.get(&id));
        self.lineup = self.list.lineup(order.unwrap_or(&Order::new()), &self.stars);
    }

    /// Gives lists another order, or the one of the playlist. It can be taken back.
    fn put_order(&mut self, lists: Vec<(Listed, Option<Arc<[Key]>>)>, cx: &mut Context<Self>) {
        let Some(source) = self.playlist else { return };
        let before = self.orders.get(&source).cloned().unwrap_or_default();
        self.before(source, Before::Order(before));
        self.keep_order(source, lists, cx);
    }

    fn keep_order(&mut self, source: i64, lists: Vec<(Listed, Option<Arc<[Key]>>)>, cx: &mut Context<Self>) {
        let order = self.orders.entry(source).or_default();
        for (list, keys) in &lists {
            match keys {
                Some(keys) => order.insert(list.clone(), keys.clone()),
                None => order.remove(list),
            };
        }
        self.save("The order was not saved.", move |store| store.put_order(source, &lists), cx);
        self.line_up();
        self.pick(cx);
        self.arrange(cx);
    }

    pub(super) fn undo_order(&mut self, source: i64, before: &Order, cx: &mut Context<Self>) {
        let now = self.orders.get(&source).cloned().unwrap_or_default();
        let lists: HashSet<_> = now.keys().chain(before.keys()).collect();
        let changed = lists.into_iter().filter(|list| now.get(list) != before.get(list));
        let changed = changed.map(|list| (list.clone(), before.get(list).cloned())).collect();
        self.keep_order(source, changed, cx);
    }

    fn order(&self) -> Option<&Order> {
        self.orders.get(&self.playlist?).filter(|order| !order.is_empty())
    }

    /// Keeps the order that a list has on screen.
    fn keep_sequence(&mut self, item: Item, cx: &mut Context<Self>) {
        let list = self.list.clone();
        let Some(listed) = list.listed(item) else { return };
        let sequence = self.lineup.sequence(&list, item).iter();
        let keys: Vec<_> = match item {
            Item::Group(_) => sequence.map(|g| list.group_key(*g)).collect(),
            Item::Channel(..) => sequence.map(|k| list.channels[*k].key()).collect(),
        };
        self.put_order(vec![(listed, Some(keys.into()))], cx);
    }

    /// Moves the chosen channel with the keyboard. Returns whether the key does that.
    pub(super) fn nudge(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let line = if self.guide.on { 1 } else { self.columns.max(1) };
        let (back, by) = match key {
            "up" => (true, line),
            "down" => (false, line),
            "left" if !self.guide.on => (true, 1),
            "right" if !self.guide.on => (false, 1),
            _ => return false,
        };
        let Some(hot) = self.hot else { return true };
        let to = if back { hot.checked_sub(by) } else { hot.checked_add(by) };
        let Some((to, over)) = to.and_then(|to| Some((to, *self.shown.get(to)?))) else { return true };
        let item = Item::Channel(self.group, self.shown[hot]);
        let list = self.list.clone();
        if moved(self.lineup.sequence(&list, item), item.number(), over) {
            self.keep_sequence(item, cx);
            self.hot = Some(to);
            match self.guide.on {
                true => self.guide.scroll.scroll_to_item(to, ScrollStrategy::Nearest),
                false => self.scroll.scroll_to_item(to / line, ScrollStrategy::Nearest),
            }
        }
        true
    }

    // ---- dragging ------------------------------------------------------------------------

    fn hold(&mut self, item: Item, place: Place, at: Point<Pixels>, cx: &mut Context<Self>) {
        let list = self.list.clone();
        let before = self.lineup.sequence(&list, item).clone();
        let scrolling = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |this, cx| this.scroll_along(cx)).is_err() {
                    break;
                }
            }
        });
        self.dragging = Some(Dragging { item, place, start: at, at, far: false, before, _scrolling: scrolling });
        cx.notify();
    }

    /// Whether it is what is dragged.
    fn held(&self, item: Item) -> bool {
        self.dragging.as_ref().is_some_and(|d| d.far && d.item == item)
    }

    /// Whether a group is dragged where channels are chosen: then there are only groups.
    pub(super) fn drags_groups(&self) -> bool {
        let groups = |d: &Dragging| d.far && d.place == Place::Picker && matches!(d.item, Item::Group(_));
        self.dragging.as_ref().is_some_and(groups)
    }

    /// The scroll of a place, and the height of its rows.
    fn rows(&self, place: Place) -> (&UniformListScrollHandle, f32) {
        match place {
            Place::Side => (&self.side, GROUP_H),
            Place::Page if self.guide.on => (&self.guide.scroll, guide::ROW),
            Place::Page => (&self.scroll, CARD_H + GAP),
            Place::Picker => (&self.picker.scroll, choose::ROW),
        }
    }

    /// What the dragged item is over, in its own list.
    fn under(&self, dragging: &Dragging) -> Option<usize> {
        let (scroll, high) = self.rows(dragging.place);
        let row = row(scroll, high, dragging.at);
        match (dragging.place, dragging.item) {
            // Under the favourites and the whole list, which stay where they are.
            (Place::Side, _) => self.groups.get(row.saturating_sub(2).min(self.groups.len().checked_sub(1)?)).copied(),
            (Place::Page, _) => {
                let k = if self.guide.on {
                    row
                } else {
                    let (bounds, columns) = (scroll.0.borrow().base_handle.bounds(), self.columns.max(1));
                    let wide = (f32::from(bounds.size.width) - 2. * EDGE + GAP) / columns as f32;
                    let x = f32::from(dragging.at.x - bounds.left()) - EDGE;
                    row * columns + ((x / wide).max(0.) as usize).min(columns - 1)
                };
                self.shown.get(k.min(self.shown.len().checked_sub(1)?)).copied()
            }
            (Place::Picker, item) => self.picker.near(row, item),
        }
    }

    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(dragging) = &mut self.dragging else { return };
        dragging.at = at;
        if !dragging.far {
            if (at - dragging.start).magnitude() < FAR {
                return;
            }
            dragging.far = true;
            self.hot = None;
            self.fold(cx);
        }
        let Some(dragging) = &self.dragging else { return };
        let item = dragging.item;
        let Some(over) = self.under(dragging).filter(|over| *over != item.number()) else { return };
        let list = self.list.clone();
        if moved(self.lineup.sequence(&list, item), item.number(), over) {
            self.pick(cx);
            self.arrange(cx);
        }
    }

    /// Lists again what the window has, with the dragged group where it is on screen.
    fn fold(&mut self, cx: &mut Context<Self>) {
        let held = self.dragging.as_ref().filter(|d| d.place == Place::Picker).map(|d| d.item);
        self.refold(held, cx);
    }

    fn refold(&mut self, held: Option<Item>, cx: &mut Context<Self>) {
        let Some(Item::Group(g)) = held else { return self.arrange(cx) };
        let before = self.picker.row_of(g);
        self.arrange(cx);
        if let Some((before, after)) = before.zip(self.picker.row_of(g)) {
            let scroll = &self.picker.scroll.0.borrow().base_handle;
            let mut offset = scroll.offset();
            offset.y = (offset.y + px((before as f32 - after as f32) * choose::ROW)).min(px(0.));
            scroll.set_offset(offset);
        }
    }

    /// A list goes on when something is held at its end.
    fn scroll_along(&mut self, cx: &mut Context<Self>) {
        let Some(dragging) = self.dragging.as_ref().filter(|d| d.far) else { return };
        let at = dragging.at;
        let scroll = self.rows(dragging.place).0.0.borrow().base_handle.clone();
        let (bounds, mut offset) = (scroll.bounds(), scroll.offset());
        let share = |left: Pixels| (1. - f32::from(left) / NEAR).clamp(0., 1.);
        let by = share(at.y - bounds.top()) - share(bounds.bottom() - at.y);
        let y = (offset.y + px(by * STEP)).clamp(-scroll.max_offset().y, px(0.));
        if y != offset.y {
            offset.y = y;
            scroll.set_offset(offset);
            self.drag_to(at, cx);
            cx.notify();
        }
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dragging { item, place, far, before, .. }) = self.dragging.take() else { return };
        cx.notify();
        if !far {
            return match (place, item) {
                (Place::Picker, Item::Group(g)) => self.unfold(g, cx),
                (Place::Picker, Item::Channel(_, k)) => self.hide(k, cx),
                (_, Item::Group(g)) => self.choose_group(Of::Group(g), window, cx),
                (_, Item::Channel(_, k)) => self.watch(k, window, cx),
            };
        }
        let list = self.list.clone();
        if *self.lineup.sequence(&list, item) != before {
            self.keep_sequence(item, cx);
        }
        self.refold((place == Place::Picker).then_some(item), cx);
    }

    /// Everything goes back where it was. Returns whether something was dragged.
    pub(super) fn drag_nothing(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Dragging { item, place, .. }) = self.dragging.take() else { return false };
        self.line_up();
        self.pick(cx);
        self.refold((place == Place::Picker).then_some(item), cx);
        true
    }

    // ---- drawing -------------------------------------------------------------------------

    /// Lets `row` be dragged.
    pub(super) fn draggable(
        &self,
        row: Stateful<Div>,
        item: Item,
        place: Place,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let about = match item {
            Item::Group(g) => self.list.groups.get(g).map(|g| (g.name.clone(), g.logo.clone())),
            Item::Channel(_, k) => self.list.channels.get(k).map(|c| (c.name.clone(), c.logo.clone())),
        };
        let Some((name, logo)) = about else { return row };
        let live = cx.entity().downgrade();
        row.on_drag(Held, move |_, offset, window, cx| -> Entity<Ghost> {
            let start = window.mouse_position();
            _ = live.update(cx, |this, cx| this.hold(item, place, start, cx));
            cx.new(|_| Ghost { name: name.clone(), logo: logo.clone(), start, offset })
        })
    }

    /// How an item is drawn while something is dragged: how much of it shows, and how many places it still is from its
    /// own, across and down.
    pub(super) fn drawn(
        &self,
        item: Item,
        place: Place,
        (across, down): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (f32, f32, f32) {
        if self.dragging.as_ref().is_none_or(|d| d.place != place) {
            return (1., 0., 0.);
        }
        if self.held(item) {
            return (HELD, 0., 0.);
        }
        let part = |way: &str| SharedString::from(format!("{place:?}-{item:?}-{way}"));
        let x = use_spring(part("across"), across as f32, Tune::PANEL, window, cx) - across as f32;
        let y = use_spring(part("down"), down as f32, Tune::PANEL, window, cx) - down as f32;
        (1., x, y)
    }

    /// Follows the pointer wherever it goes, and wherever the button is let go.
    pub(super) fn drag_watcher(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let live = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moving = live.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    let Some(live) =
                        moving.upgrade().filter(|live| phase.capture() && live.read(cx).dragging.is_some())
                    else {
                        return;
                    };
                    if cx.has_active_drag() {
                        cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                        live.update(cx, |this, cx| this.drag_to(event.position, cx));
                    } else {
                        live.update(cx, |this, cx| _ = this.drag_nothing(cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                    if phase.capture() {
                        _ = live.update(cx, |this, cx| this.let_go(window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Brings back the order of the playlist, when the list on screen has another.
    pub(super) fn order_note(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let listed = self.list.listed(Item::Channel(self.group, 0))?;
        self.order()?.contains_key(&listed).then(|| {
            press("reset-order", "Reset order")
                .body(14.)
                .text_color(night::faint())
                .hover(|s| s.text_color(night::ink()))
                .child("Reset order")
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.put_order(vec![(listed.clone(), None)], cx);
                }))
        })
    }

    /// The same for all the lists, among the rules.
    pub(super) fn order_rule(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let reset = self.order().map(|_| {
            press("reset-all", "Reset the order of everything")
                .h(px(34.))
                .px(px(13.))
                .mr(px(8.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .bg(night::control())
                .hover(|s| s.bg(night::raised()))
                .medium(13.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::ink())
                .child("Reset")
                .on_click(cx.listener(|this, _, _, cx| {
                    let lists = this.order().into_iter().flat_map(|order| order.keys());
                    let lists = lists.map(|list| (list.clone(), None)).collect();
                    this.put_order(lists, cx);
                }))
        });
        let about = match reset {
            Some(_) => "You moved some. Reset brings back the order of your playlist.",
            None => "Drag a category, a channel or a favourite to where you want it.",
        };
        div()
            .px(px(10.))
            .py(px(12.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium(15.).text_color(night::ink()).child("Your own order"))
                    .child(div().mt(px(2.)).body(13.).text_color(night::faint()).child(about)),
            )
            .children(reset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::list::sample;

    fn key(k: usize) -> Key {
        Key { name: k.to_string(), guide: String::new(), nth: 0 }
    }

    #[test]
    fn what_is_new_finds_its_place_in_an_order_that_was_kept() {
        let kept = [key(3), key(1), key(9), key(2)];
        // 9 is gone. 0 was before everything, 4 and 5 come after 3.
        assert_eq!(arranged(&[0, 1, 2, 3, 4, 5], key, &kept, false), [0, 3, 4, 5, 1, 2]);
        assert_eq!(arranged(&[0, 1, 2, 3, 4], key, &kept, true), [3, 1, 2, 0, 4]);
        assert_eq!(arranged(&[1, 2], key, &[], false), [1, 2]);
    }

    #[test]
    fn those_between_make_room() {
        let mut list = vec![0, 1, 2, 3];
        assert!(moved(&mut list, 0, 2));
        assert_eq!(list, [1, 2, 0, 3]);
        assert!(moved(&mut list, 3, 1));
        assert_eq!(list, [3, 1, 2, 0]);
        assert!(!moved(&mut list, 1, 1) && !moved(&mut list, 1, 7));
    }

    #[test]
    fn each_list_follows_its_own_order() {
        let (_, list) = sample();
        // DW News is in News, Sports One in Sport and in News.
        let position = |name: &str| list.groups.iter().position(|g| g.name == name).unwrap();
        let (news, sport, stars) = (position("News"), position("Sport"), HashSet::from([0, 1]));
        let mut order = Order::new();
        let plain = list.lineup(&order, &stars);
        assert_eq!((&plain.groups, &plain.all, &plain.favourites), (&vec![0, 1], &vec![0, 1], &vec![0, 1]));

        order.insert(Listed::Groups, [list.group_key(sport), list.group_key(news)].into());
        let lineup = list.lineup(&order, &stars);
        assert_eq!(lineup.groups, [sport, news]);
        assert_eq!((&lineup.all, lineup.channels(&list, Of::Group(news))), (&vec![1, 0], &[0, 1][..]));

        let keys = |some: [usize; 2]| -> Arc<[Key]> { some.map(|k| list.channels[k].key()).into() };
        order.insert(Listed::Favourites, keys([0, 1]));
        order.insert(Listed::Group("News".into()), keys([1, 0]));
        let lineup = list.lineup(&order, &stars);
        assert_eq!((&lineup.favourites[..], lineup.channels(&list, Of::Group(news))), (&[0, 1][..], &[1, 0][..]));
        assert_eq!(list.lineup(&order, &HashSet::from([1])).favourites, [1]);
    }
}
