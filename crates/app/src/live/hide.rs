//! The channels and the groups that are not to be seen, and the eyes that hide them and bring them back.

use std::collections::HashSet;

use feeds::Store;
use feeds::store::Hidden;
use gpui::prelude::*;
use gpui::{Context, ElementId, FontWeight, SharedString, Window, div, px};
use ui::theme::Type;
use ui::{icon, night};

use super::list::{List, Of};
use super::look::{press, search, square};
use super::{Live, sentence};

/// How much is left of what is hidden while one chooses.
pub const DIM: f32 = 0.35;

/// What is hidden of a list, by its numbers.
#[derive(Debug, Default, PartialEq)]
pub struct Away {
    pub channels: HashSet<usize>,
    pub groups: HashSet<usize>,
    /// How many channels each group still shows.
    pub left: Vec<usize>,
}

impl List {
    pub fn away(&self, hidden: &Hidden, stars: &HashSet<usize>) -> Away {
        if *hidden == Hidden::default() {
            return Away { left: self.groups.iter().map(|g| g.channels.len()).collect(), ..Away::default() };
        }
        // Whether a channel has a group, and whether one of them is shown.
        let mut of = vec![(false, false); self.channels.len()];
        for group in &self.groups {
            let shown = !hidden.groups.contains(group.name.as_ref());
            group.channels.iter().for_each(|k| of[*k] = (true, of[*k].1 || shown));
        }
        let own: Vec<_> = match hidden.channels.is_empty() {
            true => vec![None; self.channels.len()],
            false => self.channels.iter().map(|c| hidden.channels.get(&c.key()).copied()).collect(),
        };
        let gone = |k: &usize| own[*k].unwrap_or(of[*k] == (true, false) && !stars.contains(k));
        let channels: HashSet<_> = (0..self.channels.len()).filter(gone).collect();
        let left: Vec<_> =
            self.groups.iter().map(|g| g.channels.iter().filter(|k| !channels.contains(k)).count()).collect();
        let empty = |g: &usize| match hidden.groups.contains(self.groups[*g].name.as_ref()) {
            // What another group or a star still shows does not bring this one back.
            true => self.groups[*g].channels.iter().all(|k| own[*k] != Some(false)),
            false => left[*g] == 0,
        };
        Away { groups: (0..self.groups.len()).filter(empty).collect(), channels, left }
    }

    /// Hides a channel, or shows it, whatever its groups say.
    pub fn hide(&self, hidden: &mut Hidden, stars: &HashSet<usize>, channel: usize, hides: bool) {
        let Some(item) = self.channels.get(channel) else { return };
        let key = item.key();
        hidden.channels.remove(&key);
        if self.away(hidden, stars).channels.contains(&channel) != hides {
            hidden.channels.insert(key, hides);
        }
    }

    /// Hides groups with all they have, or shows them.
    pub fn hide_groups(&self, hidden: &mut Hidden, stars: &HashSet<usize>, groups: &[usize], hides: bool) {
        let some = || groups.iter().filter_map(|g| Some((*g, self.groups.get(*g)?)));
        for (_, group) in some() {
            match hides {
                true => _ = hidden.groups.insert(group.name.to_string()),
                false => _ = hidden.groups.remove(group.name.as_ref()),
            }
        }
        // The word of a channel stays, unless it keeps its group from doing as asked.
        let away = self.away(hidden, stars).groups;
        for (_, group) in some().filter(|(g, _)| away.contains(g) != hides) {
            for channel in &group.channels {
                let key = self.channels[*channel].key();
                if hidden.channels.get(&key) == Some(&!hides) {
                    hidden.channels.remove(&key);
                }
            }
        }
    }

    /// Shows groups and every channel in them, whatever was hidden one by one.
    pub fn show_all(&self, hidden: &mut Hidden, groups: &[usize]) {
        for group in groups.iter().filter_map(|g| self.groups.get(*g)) {
            hidden.groups.remove(group.name.as_ref());
            if !hidden.channels.is_empty() {
                group.channels.iter().for_each(|k| _ = hidden.channels.remove(&self.channels[*k].key()));
            }
        }
    }
}

impl Live {
    /// Looks again at what is hidden: the list, the stars or the choice has changed.
    pub(super) fn sort_out(&mut self) {
        let hidden = self.playlist.and_then(|id| self.hidden.get(&id));
        self.away = hidden.map_or_else(
            || self.list.away(&Hidden::default(), &self.stars),
            |hidden| self.list.away(hidden, &self.stars),
        );
    }

    fn change(&mut self, change: impl FnOnce(&List, &mut Hidden, &HashSet<usize>), cx: &mut Context<Self>) {
        let Some(source) = self.playlist else { return };
        let hidden = self.hidden.entry(source).or_default();
        change(&self.list, hidden, &self.stars);
        let (file, hidden, before) = (self.file.clone(), hidden.clone(), self.saving.take());
        let (tell, told) = tokio::sync::oneshot::channel();
        // One after the other: the last choice has to be the one that stays.
        self.saving = Some(self.handle.spawn(async move {
            if let Some(before) = before {
                _ = before.await;
            }
            let saved = tokio::task::spawn_blocking(move || Store::open(&file)?.hide(source, &hidden)).await;
            _ = tell.send(saved.unwrap_or_else(|e| Err(feeds::Error::Io(std::io::Error::other(e)))));
        }));
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = told.await {
                _ = this.update(cx, |this, cx| {
                    this.trouble = Some(format!("What is hidden was not saved. {}", sentence(&error)).into());
                    cx.notify();
                });
            }
        })
        .detach();
        self.sort_out();
        self.pick(cx);
    }

    /// Hides a channel, or brings it back.
    pub(super) fn hide(&mut self, channel: usize, cx: &mut Context<Self>) {
        let hides = !self.away.channels.contains(&channel);
        self.change(|list, hidden, stars| list.hide(hidden, stars, channel, hides), cx);
    }

    fn hide_groups(&mut self, groups: &[usize], hides: bool, cx: &mut Context<Self>) {
        self.change(|list, hidden, stars| list.hide_groups(hidden, stars, groups, hides), cx);
    }

    /// Shows what is hidden too, to choose, or no longer does.
    pub(super) fn choose_hidden(&mut self, on: bool, cx: &mut Context<Self>) {
        // The same channel stays chosen, when it is still there.
        let hot = self.hot.and_then(|k| self.shown.get(k).copied());
        self.choosing = on;
        self.pick(cx);
        self.hot = hot.and_then(|channel| self.shown.iter().position(|k| *k == channel));
    }

    /// How many channels of the group on screen are hidden.
    fn hidden_here(&self) -> usize {
        match self.group {
            Of::All => self.away.channels.len(),
            Of::Favourites => self.stars.intersection(&self.away.channels).count(),
            Of::Group(g) => {
                let all = self.list.groups.get(g).map_or(0, |g| g.channels.len());
                all - self.away.left.get(g).copied().unwrap_or(all)
            }
        }
    }

    // ---- drawing -------------------------------------------------------------------------

    /// The eye of a channel or of a group, to press.
    fn eye(&self, id: impl Into<ElementId>, name: &'static str, away: bool, side: f32) -> gpui::Stateful<gpui::Div> {
        let (glyph, color) = if away { ("uneye", night::faint()) } else { ("eye", night::muted()) };
        press(id, name)
            .tab_stop(false)
            .size(px(side))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .hover(|s| s.bg(night::control()))
            .child(icon(glyph, 17., color))
    }

    pub(super) fn eye_button(
        &self,
        id: impl Into<ElementId>,
        channel: usize,
        side: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let away = self.away.channels.contains(&channel);
        self.eye(id, if away { "Show channel" } else { "Hide channel" }, away, side).on_click(cx.listener(
            move |this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus, cx);
                this.hide(channel, cx);
            },
        ))
    }

    pub(super) fn group_eye(&self, k: usize, group: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let away = self.away.groups.contains(&group);
        self.eye(("hide-group", k), if away { "Show group" } else { "Hide group" }, away, 32.).on_click(cx.listener(
            move |this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus, cx);
                this.hide_groups(&[group], !away, cx);
            },
        ))
    }

    /// Above the groups: what filters them, and the eye that shows what is hidden.
    pub(super) fn groups_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = self.choosing;
        let colors = match on {
            true => (night::ink(), night::muted(), night::bg()),
            false => (night::card(), night::raised(), night::muted()),
        };
        let name = if on { "Done choosing" } else { "Choose what to hide" };
        let every = |id, label: &'static str, hides: bool, cx: &mut Context<Self>| {
            press(id, label)
                .flex_1()
                .h(px(34.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .bg(night::card())
                .hover(|s| s.bg(night::raised()))
                .medium(13.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::ink())
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    // Those the filter leaves.
                    let groups = this.groups.clone();
                    match hides {
                        true => this.hide_groups(&groups, true, cx),
                        false => this.change(|list, hidden, _| list.show_all(hidden, &groups), cx),
                    }
                }))
        };
        let all = on.then(|| {
            div()
                .flex()
                .gap(px(8.))
                .child(every("hide-all", "Hide all", true, cx))
                .child(every("show-all", "Show all", false, cx))
        });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().flex().gap(px(8.)).child(search(&self.filter, 40.).flex_1().min_w_0()).child(
                square("choose-hidden", name, "eye", 40., colors).on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.choose_hidden(!on, cx);
                })),
            ))
            .children(all)
    }

    /// `3 hidden`, which shows them when it is pressed.
    pub(super) fn hidden_note(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let count = self.hidden_here();
        let text: SharedString = format!("{} hidden", super::thousands(count)).into();
        let on = self.choosing;
        (count > 0).then(|| {
            press("hidden-here", text.clone())
                .body(14.)
                .text_color(night::faint())
                .hover(|s| s.text_color(night::ink()))
                .child(text)
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.choose_hidden(!on, cx);
                }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::list::sample;

    /// DW News is in News, Sports One in Sport and in News.
    fn group(list: &List, name: &str) -> usize {
        list.groups.iter().position(|g| g.name == name).unwrap()
    }

    #[test]
    fn a_group_takes_its_channels_with_it_unless_another_shows_them() {
        let (_, list) = sample();
        let (news, sport, none) = (group(&list, "News"), group(&list, "Sport"), HashSet::new());
        let mut hidden = Hidden::default();
        assert_eq!(list.away(&hidden, &none).left[news], 2);
        list.hide_groups(&mut hidden, &none, &[news], true);
        let away = list.away(&hidden, &none);
        assert_eq!((&away.channels, &away.groups), (&HashSet::from([0]), &HashSet::from([news])));
        // A star keeps its channel, not its group.
        let away = list.away(&hidden, &HashSet::from([0]));
        assert_eq!((away.channels.len(), &away.groups), (0, &HashSet::from([news])));
        list.hide_groups(&mut hidden, &none, &[news, sport], true);
        assert_eq!(list.away(&hidden, &none).channels.len(), 2);
        list.hide_groups(&mut hidden, &none, &[news, sport], false);
        assert_eq!(hidden, Hidden::default());
    }

    #[test]
    fn one_channel_can_differ_from_its_group() {
        let (_, list) = sample();
        let (news, sport, none) = (group(&list, "News"), group(&list, "Sport"), HashSet::new());
        let mut hidden = Hidden::default();
        list.hide(&mut hidden, &none, 0, true);
        let away = list.away(&hidden, &none);
        assert_eq!((away.channels, away.left[news]), (HashSet::from([0]), 1));
        list.hide(&mut hidden, &none, 0, false);
        assert_eq!(hidden, Hidden::default(), "nothing is kept of what is as it was");

        // Everything is hidden, then one is brought back: its groups come back for it alone.
        list.hide_groups(&mut hidden, &none, &[news, sport], true);
        list.hide(&mut hidden, &none, 0, false);
        let away = list.away(&hidden, &none);
        assert_eq!((away.channels, away.groups), (HashSet::from([1]), HashSet::from([sport])));
        list.hide_groups(&mut hidden, &none, &[news], true);
        assert!(list.away(&hidden, &none).groups.contains(&news), "and they leave again when asked");
        assert!(hidden.channels.is_empty());
    }

    #[test]
    fn a_group_whose_channels_were_hidden_one_by_one_comes_back() {
        let (_, list) = sample();
        let (news, sport, none) = (group(&list, "News"), group(&list, "Sport"), HashSet::new());
        let mut hidden = Hidden::default();
        list.hide(&mut hidden, &none, 1, true);
        assert_eq!(list.away(&hidden, &none).groups, HashSet::from([sport]));
        // News still has another: what was hidden in it stays so.
        list.hide_groups(&mut hidden, &none, &[news], false);
        assert_eq!(hidden.channels.len(), 1);
        let mut all = hidden.clone();
        list.show_all(&mut all, &[news]);
        assert_eq!(all, Hidden::default());
        list.hide_groups(&mut hidden, &none, &[sport], false);
        assert_eq!(hidden, Hidden::default());
    }
}
