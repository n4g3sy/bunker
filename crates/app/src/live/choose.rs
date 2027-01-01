//! The window where one chooses what to see of a playlist: whole groups, single channels, and rules for the rest. What is
//! behind it follows at once.

use std::collections::{BTreeMap, HashSet};

use feeds::store::{Hidden, Rules};
use gpui::accesskit::Toggled;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, ScrollStrategy, SharedString, UniformListScrollHandle, Window,
    div, px, uniform_list,
};
use tv::words::words;
use ui::anim::use_opening;
use ui::theme::Type;
use ui::{TextField, icon, night};

use super::Live;
use super::hide::Away;
use super::list::{List, Of, thousands};
use super::look::{logo, press, search, square, toggle};
use super::order::{Item, Lineup, Place};

const WIDE: f32 = 480.;
pub const ROW: f32 = 52.;
/// A playlist with more channels than this opens the window when it is added.
pub const MANY: usize = 500;
/// What is hidden, in the list.
const DIM: f32 = 0.45;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    All,
    Shown,
    Hidden,
    Rules,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Line {
    /// Whether its channels are under it.
    Group(usize, bool),
    /// A group and one of its channels.
    Channel(usize, usize),
}

pub struct Picker {
    pub open: bool,
    pub find: Entity<TextField>,
    tab: Tab,
    /// The shortcut that is on.
    tag: Option<SharedString>,
    tags: Vec<SharedString>,
    /// Those of each group.
    of: Vec<Vec<SharedString>>,
    unfolded: HashSet<usize>,
    lines: Vec<Line>,
    found: Found,
    pub scroll: UniformListScrollHandle,
}

/// What the search, the shortcut and the tab leave.
#[derive(Debug, Default, PartialEq)]
struct Found {
    /// By their own name, so with all they have.
    groups: Vec<usize>,
    /// By theirs, in other groups.
    channels: Vec<usize>,
}

impl Picker {
    pub fn new(find: Entity<TextField>) -> Self {
        Self {
            open: false,
            find,
            tab: Tab::All,
            tag: None,
            tags: Vec::new(),
            of: Vec::new(),
            unfolded: HashSet::new(),
            lines: Vec::new(),
            found: Found::default(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// The numbers of the groups have changed.
    pub fn forget(&mut self, list: &List) {
        self.unfolded.clear();
        self.of = list.groups.iter().map(|g| tags(&g.name)).collect();
        let mut count: BTreeMap<&SharedString, usize> = BTreeMap::new();
        self.of.iter().flatten().for_each(|tag| *count.entry(tag).or_default() += 1);
        let mut all: Vec<_> = count.into_iter().collect();
        all.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        self.tags = all.into_iter().map(|(tag, _)| tag.clone()).collect();
        self.tag.take_if(|tag| !self.tags.contains(tag));
    }

    /// The line of a group.
    pub fn row_of(&self, group: usize) -> Option<usize> {
        self.lines.iter().position(|line| matches!(line, Line::Group(g, _) if *g == group))
    }

    /// What `item` can take the place of, at the line `row` or the nearest one.
    pub fn near(&self, row: usize, item: Item) -> Option<usize> {
        let number = |line: &Line| match (*line, item) {
            (Line::Group(g, _), Item::Group(_)) => Some(g),
            (Line::Channel(g, k), Item::Channel(of, _)) if of == Of::Group(g) => Some(k),
            _ => None,
        };
        let some = self.lines.iter().enumerate().filter_map(|(at, line)| Some((at, number(line)?)));
        some.min_by_key(|(at, _)| at.abs_diff(row)).map(|(_, number)| number)
    }

    /// With `folded`, only the groups.
    fn arrange(&mut self, list: &List, lineup: &Lineup, away: &Away, query: &str, folded: bool) {
        let query = query.trim().to_lowercase();
        let (lines, found) = (&mut self.lines, &mut self.found);
        (*lines, *found) = Default::default();
        let fits = |k: &usize| match self.tab {
            Tab::Shown => !away.channels.contains(k),
            Tab::Hidden => away.channels.contains(k),
            Tab::All | Tab::Rules => true,
        };
        let tag = |g: usize| self.tag.as_ref().is_none_or(|tag| self.of.get(g).is_some_and(|of| of.contains(tag)));
        for (g, group) in lineup.groups.iter().filter(|g| tag(**g)).map(|g| (*g, &list.groups[*g])) {
            let whole = group.holds(&query);
            let channels = lineup.channels(list, Of::Group(g));
            let mut some = channels.iter().copied().filter(fits).peekable();
            if whole {
                if some.peek().is_none() {
                    continue;
                }
                let unfolded = self.unfolded.contains(&g) && !folded;
                found.groups.push(g);
                lines.push(Line::Group(g, unfolded));
                if unfolded {
                    lines.extend(some.map(|k| Line::Channel(g, k)));
                }
            } else {
                let from = found.channels.len();
                found.channels.extend(some.filter(|k| list.channels[*k].holds(&query)));
                if found.channels.len() > from {
                    lines.push(Line::Group(g, !folded));
                    if !folded {
                        lines.extend(found.channels[from..].iter().map(|k| Line::Channel(g, *k)));
                    }
                }
            }
        }
    }
}

/// The shortcuts that lead to a group: its country, and what it is about.
fn tags(name: &str) -> Vec<SharedString> {
    const ABOUT: [(&str, &[&str]); 6] = [
        (
            "Sport",
            &[
                "sport",
                "sports",
                "football",
                "soccer",
                "basketball",
                "baseball",
                "hockey",
                "cricket",
                "rugby",
                "tennis",
                "golf",
                "boxing",
                "wrestling",
                "racing",
                "nfl",
                "nba",
                "wnba",
                "mlb",
                "nhl",
                "ncaa",
                "afl",
                "nrl",
                "ufc",
                "wwe",
                "f1",
                "motogp",
            ],
        ),
        ("Events", &["ppv", "event", "events"]),
        ("Movies", &["movie", "movies", "film", "films", "cinema"]),
        ("Kids", &["kids", "children", "cartoon", "cartoons"]),
        ("News", &["news"]),
        ("Music", &["music", "radio"]),
    ];
    let words = words(name);
    let country = tv::country::named(name).map(|code| if code == "GB" { "UK".into() } else { code.into() });
    let about = ABOUT.iter().filter(|(_, some)| words.iter().any(|w| some.contains(&w.as_str())));
    let always = name.contains("24/7").then(|| "24/7".into());
    country.into_iter().chain(about.map(|(tag, _)| (*tag).into())).chain(always).collect()
}

/// `3 channels`.
fn channels(n: usize) -> String {
    if n == 1 { "1 channel".into() } else { format!("{} channels", thousands(n)) }
}

impl Live {
    pub fn open_picker(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        (self.picker.open, self.picker.tab, self.picker.tag, self.menu) = (true, tab, None, false);
        self.picker.find.update(cx, |field, cx| field.set_text("", cx));
        window.focus(&self.picker.find.focus_handle(cx), cx);
        self.turn_to(tab, cx);
    }

    pub(super) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.open = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn turn_to(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.picker.tab = tab;
        self.arrange(cx);
        self.picker.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    /// Finds again what the window lists.
    pub(super) fn arrange(&mut self, cx: &mut Context<Self>) {
        if self.picker.open {
            let query = self.picker.find.read(cx).text().clone();
            let folded = self.drags_groups();
            self.picker.arrange(&self.list, &self.lineup, &self.away, &query, folded);
            cx.notify();
        }
    }

    /// Returns whether the window had something to do with the key.
    pub fn picker_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" if !self.picker.find.read(cx).text().is_empty() => {
                self.picker.find.update(cx, |field, cx| field.set_text("", cx));
            }
            "escape" => self.close_picker(window, cx),
            _ => return false,
        }
        true
    }

    /// Shows the channels of a group under it, or no longer.
    pub(super) fn unfold(&mut self, group: usize, cx: &mut Context<Self>) {
        if !self.picker.unfolded.remove(&group) {
            self.picker.unfolded.insert(group);
        }
        self.arrange(cx);
    }

    /// Hides or shows all that is listed.
    fn choose_all(&mut self, hides: bool, cx: &mut Context<Self>) {
        let found = std::mem::take(&mut self.picker.found);
        self.change(
            |list, hidden, stars| {
                list.hide_groups(hidden, &found.groups, hides);
                list.hide_many(hidden, stars, &found.channels, hides);
                // Who starts from nothing does not want what comes later either. It shows in the rules.
                if hides && found.groups.len() == list.groups.len() {
                    hidden.rules.fresh = true;
                }
            },
            cx,
        );
        self.arrange(cx);
    }

    fn rules(&self) -> Rules {
        self.playlist.and_then(|id| self.hidden.get(&id)).map(|hidden| hidden.rules).unwrap_or_default()
    }

    // ---- drawing -------------------------------------------------------------------------

    /// `left` is where it opens.
    pub fn picker_window(&mut self, left: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.picker.open {
            return None;
        }
        let (shown, away) = use_opening("picker", 14., window, cx);
        let rules = self.picker.tab == Tab::Rules;
        let list = match rules {
            true => self.rules_list(cx).into_any_element(),
            false => self.picker_list(cx).into_any_element(),
        };
        let quiet = (night::raised(), night::control(), night::muted());
        let undo = square("picker-undo", "Undo", "undo", 38., quiet);
        let undo = match self.can_undo() {
            false => undo.opacity(0.35).cursor_default(),
            true => undo.on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
        };
        let head = div()
            .flex_none()
            .pt(px(18.))
            .px(px(20.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .medium(20.)
                            .font_weight(FontWeight::BOLD)
                            .text_color(night::ink())
                            .child("Choose channels"),
                    )
                    .child(undo)
                    .child(
                        square("picker-close", "Close", "close", 38., quiet)
                            .on_click(cx.listener(|this, _, window, cx| this.close_picker(window, cx))),
                    ),
            )
            .child(self.picker_tabs(cx))
            .when(!rules, |d| {
                d.child(search(&self.picker.find, 44.).bg(night::raised()))
                    .children(self.picker_tags(cx))
                    .child(self.picker_bulk(cx))
            });
        let (all, seen) = (self.list.channels.len(), self.list.channels.len() - self.away.channels.len());
        let hint = match rules {
            true => "What you choose is kept on this PC",
            false => "Switch on what you watch, drag to reorder",
        };
        let foot = div()
            .flex_none()
            .px(px(20.))
            .py(px(14.))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(night::line())
            .child(
                div()
                    .flex_1()
                    .child(div().medium(16.).font_weight(FontWeight::BOLD).text_color(night::ink()).child(format!(
                        "{} of {} shown",
                        thousands(seen),
                        thousands(all)
                    )))
                    .child(div().body(13.).text_color(night::faint()).child(hint)),
            )
            .child(
                press("picker-done", "Done")
                    .h(px(42.))
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .rounded(px(12.))
                    .bg(night::ink())
                    .hover(|s| s.bg(night::muted()))
                    .medium(14.5)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(night::bg())
                    .child("Done")
                    .on_click(cx.listener(|this, _, window, cx| this.close_picker(window, cx))),
            );
        let panel = div()
            .absolute()
            .left(px(left - away))
            .top(px(16.))
            .bottom(px(16.))
            .w(px(WIDE))
            .flex()
            .flex_col()
            .rounded(px(22.))
            .overflow_hidden()
            .bg(night::card())
            .border_1()
            .border_color(night::control())
            .shadow_lg()
            .occlude()
            .child(head)
            .child(list)
            .child(foot);
        let behind = div()
            .id("picker-behind")
            .absolute()
            .inset_0()
            .bg(night::shade(0.45))
            .occlude()
            .on_click(cx.listener(|this, _, window, cx| this.close_picker(window, cx)));
        Some(div().absolute().inset_0().opacity(shown).child(behind).child(panel).into_any_element())
    }

    fn picker_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tab = |tab: Tab, id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            let on = self.picker.tab == tab;
            press(id, label)
                .flex_1()
                .h(px(34.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .when(on, |d| d.bg(night::ink()))
                .when(!on, |d| d.hover(|s| s.bg(night::raised())))
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on { night::bg() } else { night::muted() })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.turn_to(tab, cx)))
        };
        div()
            .flex()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(13.))
            .bg(night::bg())
            .child(tab(Tab::All, "picker-all", "All", cx))
            .child(tab(Tab::Shown, "picker-shown", "Shown", cx))
            .child(tab(Tab::Hidden, "picker-hidden", "Hidden", cx))
            .child(tab(Tab::Rules, "picker-rules", "Rules", cx))
    }

    /// The shortcuts, when there is more than one.
    fn picker_tags(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let all = std::iter::once(None).chain(self.picker.tags.iter().cloned().map(Some));
        let tags = all.enumerate().map(|(k, tag)| {
            let on = self.picker.tag == tag;
            let label: SharedString = tag.clone().unwrap_or_else(|| "Everything".into());
            press(("picker-tag", k), label.clone())
                .h(px(32.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .bg(if on { night::accent() } else { night::raised() })
                .when(!on, |d| d.hover(|s| s.bg(night::control())))
                .medium(13.)
                .text_color(if on { night::on_accent() } else { night::muted() })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.picker.tag = tag.clone();
                    this.turn_to(this.picker.tab, cx);
                }))
        });
        let tags: Vec<_> = tags.collect();
        (tags.len() > 2).then(|| div().id("picker-tags").flex().gap(px(6.)).overflow_x_scroll().children(tags))
    }

    /// How much is listed, and the buttons for all of it.
    fn picker_bulk(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (found, tab) = (&self.picker.found, self.picker.tab);
        let groups = match found.groups.len() {
            1 => "1 category".to_owned(),
            n => format!("{} categories", thousands(n)),
        };
        let text = match (found.groups.is_empty(), found.channels.len()) {
            (_, 0) => groups,
            (true, n) => channels(n),
            (false, n) => format!("{groups}, {}", channels(n)),
        };
        let whole = found.groups.len() == self.list.groups.len();
        let every = |id, label: &'static str, hides: bool, cx: &mut Context<Self>| {
            press(id, label)
                .h(px(34.))
                .px(px(13.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .bg(night::control())
                .hover(|s| s.bg(night::raised()))
                .medium(13.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::ink())
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_all(hides, cx)))
        };
        let any = !self.picker.lines.is_empty();
        // What is on the other tab is not on screen: it is not changed from here.
        let hide = (any && tab != Tab::Hidden)
            .then(|| every("picker-hide-all", if whole { "Hide all" } else { "Hide these" }, true, cx));
        let show = (any && tab != Tab::Shown)
            .then(|| every("picker-show-all", if whole { "Show all" } else { "Show these" }, false, cx));
        div()
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().body(13.).text_color(night::faint()).child(text))
            .children(hide)
            .children(show)
    }

    fn picker_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rows = uniform_list(
            "picker",
            self.picker.lines.len(),
            cx.processor(|this: &mut Self, range: std::ops::Range<usize>, window, cx| {
                range.filter_map(|k| this.picker_row(k, window, cx)).collect::<Vec<_>>()
            }),
        );
        let searching = !self.picker.find.read(cx).text().trim().is_empty();
        let empty = self.picker.lines.is_empty().then_some(match self.picker.tab {
            _ if searching => "No category or channel has that name.",
            Tab::Hidden => "Nothing is hidden.",
            _ => "Nothing is shown. Switch on a category under All.",
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(px(10.))
            .pt(px(6.))
            .border_t_1()
            .border_color(night::line())
            .children(empty.map(|text| div().p(px(14.)).body(14.).text_color(night::muted()).child(text)))
            .child(rows.track_scroll(&self.picker.scroll).flex_1().min_h_0())
    }

    fn picker_row(&self, k: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        match *self.picker.lines.get(k)? {
            Line::Group(g, unfolded) => self.picker_group(k, g, unfolded, window, cx),
            Line::Channel(g, channel) => self.picker_channel(k, g, channel, window, cx),
        }
    }

    fn picker_group(
        &self,
        k: usize,
        g: usize,
        unfolded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let group = self.list.groups.get(g)?;
        let (all, left) = (group.channels.len(), *self.away.left.get(g)?);
        let on = match *self.away.chosen.get(g)? {
            0 => Toggled::False,
            n if n == all => Toggled::True,
            _ => Toggled::Mixed,
        };
        let dim = self.away.groups.contains(&g);
        let count = match left {
            _ if dim => format!("{} hidden", thousands(all)),
            n if n == all => channels(all),
            n => format!("{} of {}", thousands(n), channels(all)),
        };
        let picture = logo(group.logo.as_ref(), 26., 26., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 18., night::faint()));
        let switch = toggle(("picker-switch", k), &format!("group-{}", group.name), group.name.clone(), on)
            .p(px(8.))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.change(|list, hidden, _| list.hide_groups(hidden, &[g], on == Toggled::True), cx);
            }));
        let row = press(("picker-group", k), group.name.clone())
            .w_full()
            .h(px(ROW))
            .pl(px(8.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(12.))
            .hover(|s| s.bg(night::raised()))
            .child(icon(if unfolded { "fold" } else { "right" }, 16., night::faint()))
            .child(
                div()
                    .size(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(night::raised())
                    .when(dim, |d| d.opacity(DIM))
                    .children(picture)
                    .children(glyph),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .medium(14.5)
                            .text_color(if dim { night::faint() } else { night::ink() })
                            .truncate()
                            .child(group.name.clone()),
                    )
                    .child(div().body(12.5).text_color(night::faint()).child(count)),
            )
            .child(switch)
            .on_click(cx.listener(move |this, _, _, cx| this.unfold(g, cx)));
        Some(self.picker_draggable(row, k, Item::Group(g), window, cx))
    }

    fn picker_channel(
        &self,
        k: usize,
        g: usize,
        channel: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.list.channels.get(channel)?;
        let away = self.away.channels.contains(&channel);
        let picture = logo(item.logo.as_ref(), 30., 22., window, cx);
        let about = match (item.station.is_some(), item.quality.name()) {
            (true, quality) => quality.map(SharedString::from),
            (false, None) => Some("No guide".into()),
            (false, Some(quality)) => Some(format!("No guide, {quality}").into()),
        };
        let (glyph, color) = if away { ("uneye", night::faint()) } else { ("eye", night::ink()) };
        let row = press(("picker-channel", k), item.name.clone())
            .aria_toggled((!away).into())
            .w_full()
            .h(px(ROW))
            .pl(px(36.))
            .pr(px(19.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(12.))
            .hover(|s| s.bg(night::raised()))
            .child(
                div().w(px(32.)).flex_none().flex().justify_center().when(away, |d| d.opacity(DIM)).children(picture),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .medium(14.)
                    .text_color(if away { night::faint() } else { night::ink() })
                    .child(item.name.clone()),
            )
            .children(about.map(|about| div().flex_none().body(12.5).text_color(night::faint()).child(about)))
            .child(icon(glyph, 18., color))
            .on_click(cx.listener(move |this, _, _, cx| this.hide(channel, cx)));
        Some(self.picker_draggable(row, k, Item::Channel(Of::Group(g), channel), window, cx))
    }

    fn picker_draggable(
        &self,
        row: gpui::Stateful<gpui::Div>,
        k: usize,
        item: Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (shows, _, down) = self.drawn(item, Place::Picker, (0, k), window, cx);
        let row = row.relative().top(px(down * ROW)).when(shows < 1., |d| d.opacity(shows));
        self.draggable(row, item, Place::Picker, cx).into_any_element()
    }

    fn rules_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rules = self.rules();
        let rule = |id: &'static str,
                    name: &'static str,
                    about: &'static str,
                    on: bool,
                    turn: fn(&mut Hidden),
                    cx: &mut Context<Self>| {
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
                        .child(div().medium(15.).text_color(night::ink()).child(name))
                        .child(div().mt(px(2.)).body(13.).text_color(night::faint()).child(about)),
                )
                .child(
                    toggle(id, id, name, on)
                        .p(px(8.))
                        .on_click(cx.listener(move |this, _, _, cx| this.change(|_, hidden, _| turn(hidden), cx))),
                )
        };
        div()
            .id("picker-rules-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(10.))
            .border_t_1()
            .border_color(night::line())
            .child(rule(
                "rule-copies",
                "Keep one copy of each channel",
                "Shows the best quality: 4K, then FHD, HD and SD. Turn it off to see them all.",
                rules.copies,
                |hidden| hidden.rules.copies = !hidden.rules.copies,
                cx,
            ))
            .child(rule(
                "rule-guide",
                "Hide channels without a TV guide",
                "They come back once your guide lists them.",
                rules.guide,
                |hidden| hidden.rules.guide = !hidden.rules.guide,
                cx,
            ))
            .child(rule(
                "rule-fresh",
                "Keep new categories hidden",
                "When your provider adds some, they wait here until you switch them on.",
                rules.fresh,
                |hidden| hidden.rules.fresh = !hidden.rules.fresh,
                cx,
            ))
            .child(self.order_rule(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::list::sample;

    #[test]
    fn groups_are_reached_by_country_and_by_subject() {
        for (name, some) in [
            ("🇬🇧 TV Guide (UK)", &["UK"][..]),
            ("US | Sports", &["US", "Sport"]),
            ("🏈 NFL Sunday", &["Sport"]),
            ("🎟 PPV Event ²⁰²⁶", &["Events"]),
            ("24/7 Movies", &["Movies", "24/7"]),
            ("Newsagents", &[]),
        ] {
            assert_eq!(tags(name), some, "{name}");
        }
    }

    #[gpui::test]
    fn the_window_lists_what_is_asked_for(cx: &mut gpui::TestAppContext) {
        let (_, list) = sample();
        let mut picker = Picker::new(cx.new(|cx| TextField::new("", cx)));
        picker.forget(&list);
        let (mut hidden, none) = (Hidden::default(), HashSet::new());
        let (news, sport) = (0, 1);
        let lineup = list.lineup(&feeds::store::Order::new(), &none);
        picker.arrange(&list, &lineup, &list.away(&hidden, &none), "", false);
        assert_eq!(picker.lines, [Line::Group(news, false), Line::Group(sport, false)]);

        // A channel brings its group with it. What was found by itself is not the whole group.
        picker.arrange(&list, &lineup, &list.away(&hidden, &none), " DW", false);
        assert_eq!(picker.lines, [Line::Group(news, true), Line::Channel(news, 0)]);
        assert_eq!(picker.found, Found { groups: vec![], channels: vec![0] });

        list.hide(&mut hidden, &none, 0, true);
        (picker.tab, picker.unfolded) = (Tab::Hidden, HashSet::from([news]));
        picker.arrange(&list, &lineup, &list.away(&hidden, &none), "", false);
        assert_eq!(picker.lines, [Line::Group(news, true), Line::Channel(news, 0)]);

        (picker.tab, picker.tag) = (Tab::All, Some("Sport".into()));
        picker.arrange(&list, &lineup, &list.away(&hidden, &none), "", false);
        assert_eq!(picker.lines, [Line::Group(sport, false)]);
    }
}
