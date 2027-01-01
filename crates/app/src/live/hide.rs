//! The channels and the groups that are not to be seen: what is chosen, what the rules add, and how it is kept.

use std::collections::{HashMap, HashSet};

use feeds::Store;
use feeds::store::{Hidden, Order, Word};
use gpui::prelude::*;
use gpui::{Context, ElementId, SharedString, px};
use ui::theme::Type;
use ui::{icon, night};

use super::list::{List, Of};
use super::look::press;
use super::{Live, sentence};

/// Changes that can be taken back.
const PAST: usize = 50;
/// And the channels they may hold together: the order of a whole playlist is long.
const HEAVY: usize = 200_000;

/// What was before a change.
pub enum Before {
    Hidden(Hidden),
    Order(Order),
}

impl Before {
    fn weight(&self) -> usize {
        match self {
            Self::Hidden(hidden) => hidden.channels.len(),
            Self::Order(order) => order.values().map(|keys| keys.len()).sum(),
        }
    }
}

/// What is hidden of a list, by its numbers.
#[derive(Debug, Default, PartialEq)]
pub struct Away {
    pub channels: HashSet<usize>,
    pub groups: HashSet<usize>,
    /// How many channels each group still shows.
    pub left: Vec<usize>,
    /// How many channels of each group were chosen, whatever the rules leave of them.
    pub chosen: Vec<usize>,
}

impl List {
    /// What was said of each channel.
    fn words(&self, hidden: &Hidden) -> Vec<Option<Word>> {
        match hidden.channels.is_empty() {
            true => vec![None; self.channels.len()],
            false => self.channels.iter().map(|c| hidden.channels.get(&c.key()).copied()).collect(),
        }
    }

    /// Whether each channel is shown when nothing is said of it, leaving the rules aside: one of its groups is, or it
    /// has a star.
    fn by_group(&self, hidden: &Hidden, stars: &HashSet<usize>) -> Vec<bool> {
        let mut of = vec![(false, false); self.channels.len()];
        for group in &self.groups {
            let shown = !hidden.groups.contains(group.name.as_ref());
            group.channels.iter().for_each(|k| of[*k] = (true, of[*k].1 || shown));
        }
        of.into_iter().enumerate().map(|(k, (grouped, shown))| shown || !grouped || stars.contains(&k)).collect()
    }

    pub fn away(&self, hidden: &Hidden, stars: &HashSet<usize>) -> Away {
        if hidden.is_empty() {
            let all: Vec<_> = self.groups.iter().map(|g| g.channels.len()).collect();
            return Away { left: all.clone(), chosen: all, ..Away::default() };
        }
        let words = self.words(hidden);
        let mut shown = self.by_group(hidden, stars);
        for (shown, word) in shown.iter_mut().zip(&words) {
            *shown = word.map_or(*shown, |word| word != Word::Hidden);
        }
        let always = |k: usize| words[k] == Some(Word::Always) || stars.contains(&k);
        // Without any guide, the rule would leave nothing.
        if hidden.rules.guide && self.channels.iter().any(|c| c.station.is_some()) {
            for (k, channel) in self.channels.iter().enumerate() {
                shown[k] &= channel.station.is_some() || always(k);
            }
        }
        if hidden.rules.copies {
            let mut best: HashMap<usize, usize> = HashMap::new();
            for (k, channel) in self.channels.iter().enumerate().filter(|(k, _)| shown[*k]) {
                let first = best.entry(channel.copy).or_insert(k);
                if channel.rank > self.channels[*first].rank {
                    *first = k;
                }
            }
            for (k, channel) in self.channels.iter().enumerate() {
                shown[k] &= best.get(&channel.copy) == Some(&k) || always(k);
            }
        }
        let count = |of: &dyn Fn(usize, usize) -> bool| -> Vec<usize> {
            let groups = self.groups.iter().enumerate();
            groups.map(|(g, group)| group.channels.iter().filter(|k| of(g, **k)).count()).collect()
        };
        let closed: Vec<_> = self.groups.iter().map(|g| hidden.groups.contains(g.name.as_ref())).collect();
        let left = count(&|_, k| shown[k]);
        let chosen = count(&|g, k| words[k].map_or(!closed[g], |word| word != Word::Hidden));
        // What another group or a star still shows does not bring back one that is hidden.
        let gone = |g: &usize| if closed[*g] { chosen[*g] == 0 } else { left[*g] == 0 };
        Away {
            groups: (0..self.groups.len()).filter(gone).collect(),
            channels: (0..self.channels.len()).filter(|k| !shown[*k]).collect(),
            left,
            chosen,
        }
    }

    /// Hides a channel, or shows it, whatever its groups and the rules say.
    pub fn hide(&self, hidden: &mut Hidden, stars: &HashSet<usize>, channel: usize, hides: bool) {
        let Some(item) = self.channels.get(channel) else { return };
        if hidden.rules.copies {
            // The next best copy would take the place of this one.
            let away = self.away(hidden, stars).channels;
            let copies = self.channels.iter().enumerate().filter(|(k, c)| c.copy == item.copy && *k != channel);
            for (k, copy) in copies {
                let key = copy.key();
                match hidden.channels.get(&key) {
                    Some(Word::Hidden) if !hides && copy.rank <= item.rank => _ = hidden.channels.remove(&key),
                    _ if hides && away.contains(&k) => _ = hidden.channels.insert(key, Word::Hidden),
                    _ => {}
                }
            }
        }
        let words: &[_] = if hides { &[Word::Hidden] } else { &[Word::Shown, Word::Always] };
        hidden.channels.remove(&item.key());
        for word in words {
            if self.away(hidden, stars).channels.contains(&channel) == hides {
                break;
            }
            hidden.channels.insert(item.key(), *word);
        }
    }

    /// Chooses many channels at once. The rules still apply to them.
    pub fn hide_many(&self, hidden: &mut Hidden, stars: &HashSet<usize>, channels: &[usize], hides: bool) {
        let shown = self.by_group(hidden, stars);
        for (k, channel) in channels.iter().filter_map(|k| Some((*k, self.channels.get(*k)?))) {
            match (hides, shown[k]) {
                (true, true) => _ = hidden.channels.insert(channel.key(), Word::Hidden),
                (false, false) => _ = hidden.channels.insert(channel.key(), Word::Shown),
                _ => _ = hidden.channels.remove(&channel.key()),
            }
        }
    }

    /// Hides groups, or shows them, with all they have: what was said of their channels is forgotten.
    pub fn hide_groups(&self, hidden: &mut Hidden, groups: &[usize], hides: bool) {
        for group in groups.iter().filter_map(|g| self.groups.get(*g)) {
            match hides {
                true => _ = hidden.groups.insert(group.name.to_string()),
                false => _ = hidden.groups.remove(group.name.as_ref()),
            }
            if !hidden.channels.is_empty() {
                group.channels.iter().for_each(|k| _ = hidden.channels.remove(&self.channels[*k].key()));
            }
        }
    }
}

impl Live {
    /// Looks again at what is hidden: the list, the stars or the choice has changed.
    pub(super) fn sort_out(&mut self, cx: &mut Context<Self>) {
        let hidden = self.playlist.and_then(|id| self.hidden.get(&id));
        self.away = self.list.away(hidden.unwrap_or(&Hidden::default()), &self.stars);
        self.arrange(cx);
    }

    /// Changes what is hidden. It can be taken back.
    pub(super) fn change(&mut self, change: impl FnOnce(&List, &mut Hidden, &HashSet<usize>), cx: &mut Context<Self>) {
        let Some(source) = self.playlist else { return };
        let hidden = self.hidden.entry(source).or_default();
        let before = hidden.clone();
        change(&self.list, hidden, &self.stars);
        if *hidden == before {
            return;
        }
        self.before(source, Before::Hidden(before));
        self.keep_hidden(source, cx);
    }

    /// Keeps what was before a change, to go back to it.
    pub(super) fn before(&mut self, source: i64, before: Before) {
        self.past.retain(|(of, _)| *of == source);
        self.past.push((source, before));
        while self.past.len() > PAST
            || self.past.len() > 1 && self.past.iter().map(|(_, b)| b.weight()).sum::<usize>() > HEAVY
        {
            self.past.remove(0);
        }
    }

    pub(super) fn can_undo(&self) -> bool {
        self.past.last().is_some_and(|(of, _)| Some(*of) == self.playlist)
    }

    /// Takes back the last change.
    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        if !self.can_undo() {
            return;
        }
        let Some((source, before)) = self.past.pop() else { return };
        let before = match before {
            Before::Hidden(before) => before,
            Before::Order(before) => return self.undo_order(source, &before, cx),
        };
        let hidden = self.hidden.entry(source).or_default();
        let seen = std::mem::take(&mut hidden.seen);
        *hidden = Hidden { seen, ..before };
        self.keep_hidden(source, cx);
    }

    /// The groups of a playlist that was just read.
    pub(super) fn meet_groups(&mut self, source: i64, cx: &mut Context<Self>) {
        let hidden = self.hidden.entry(source).or_default();
        if hidden.meet(self.list.groups.iter().map(|g| g.name.as_ref())) {
            self.save_hidden(source, cx);
        }
    }

    fn keep_hidden(&mut self, source: i64, cx: &mut Context<Self>) {
        self.save_hidden(source, cx);
        self.sort_out(cx);
        self.pick(cx);
    }

    fn save_hidden(&mut self, source: i64, cx: &mut Context<Self>) {
        let Some(hidden) = self.hidden.get(&source).cloned() else { return };
        self.save("What is hidden was not saved.", move |store| store.hide(source, &hidden), cx);
    }

    /// Writes in the database. `wrong` is what to say when it cannot.
    pub(super) fn save(
        &mut self,
        wrong: &'static str,
        work: impl FnOnce(&mut Store) -> feeds::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let (file, before) = (self.file.clone(), self.saving.take());
        let (tell, told) = tokio::sync::oneshot::channel();
        // One after the other: the last choice has to be the one that stays.
        self.saving = Some(self.handle.spawn(async move {
            if let Some(before) = before {
                _ = before.await;
            }
            let saved = tokio::task::spawn_blocking(move || work(&mut Store::open(&file)?)).await;
            _ = tell.send(saved.unwrap_or_else(|e| Err(feeds::Error::Io(std::io::Error::other(e)))));
        }));
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = told.await {
                _ = this.update(cx, |this, cx| {
                    this.trouble = Some(format!("{wrong} {}", sentence(&error)).into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Hides a channel, or brings it back.
    pub(super) fn hide(&mut self, channel: usize, cx: &mut Context<Self>) {
        let hides = !self.away.channels.contains(&channel);
        self.change(|list, hidden, stars| list.hide(hidden, stars, channel, hides), cx);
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

    /// The eye of a channel or of a group, to hide it.
    fn eye(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        hide: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        press(id, name)
            .tab_stop(false)
            .size(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .hover(|s| s.bg(night::control()))
            .child(icon("eye", 17., night::muted()))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus, cx);
                hide(this, cx);
            }))
    }

    pub(super) fn channel_eye(&self, k: usize, channel: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        self.eye(("hide", k), "Hide channel", move |this, cx| this.hide(channel, cx), cx)
    }

    pub(super) fn group_eye(&self, k: usize, group: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let hide = move |this: &mut Self, cx: &mut Context<Self>| {
            this.change(|list, hidden, _| list.hide_groups(hidden, &[group], true), cx);
        };
        self.eye(("hide-group", k), "Hide group", hide, cx)
    }

    /// `3 hidden`, which shows them when it is pressed.
    pub(super) fn hidden_note(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let count = self.hidden_here();
        let text: SharedString = format!("{} hidden", super::thousands(count)).into();
        (count > 0).then(|| {
            press("hidden-here", text.clone())
                .body(14.)
                .text_color(night::faint())
                .hover(|s| s.text_color(night::ink()))
                .child(text)
                .on_click(cx.listener(|this, _, window, cx| this.open_picker(super::choose::Tab::Hidden, window, cx)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::list::sample;
    use feeds::store::Rules;
    use feeds::{Origin, Place};

    /// DW News is in News, Sports One in Sport and in News.
    fn group(list: &List, name: &str) -> usize {
        list.groups.iter().position(|g| g.name == name).unwrap()
    }

    /// The names that are shown.
    fn shown<'a>(list: &'a List, hidden: &Hidden, stars: &HashSet<usize>) -> Vec<&'a str> {
        let away = list.away(hidden, stars);
        let left = list.channels.iter().enumerate().filter(|(k, _)| !away.channels.contains(k));
        left.map(|(_, c)| c.name.as_ref()).collect()
    }

    fn read(text: &str) -> List {
        let mut store = Store::in_memory().unwrap();
        let id = store.add("l", &Origin::Playlist(Place::File("l".into()))).unwrap();
        store.put_channels(id, &tv::playlist::parse(text), &feeds::fetch::Version::default()).unwrap();
        List::read(&store, id).unwrap()
    }

    #[test]
    fn a_group_takes_its_channels_with_it_unless_another_shows_them() {
        let (_, list) = sample();
        let (news, sport, none) = (group(&list, "News"), group(&list, "Sport"), HashSet::new());
        let mut hidden = Hidden::default();
        assert_eq!(list.away(&hidden, &none).left[news], 2);
        list.hide_groups(&mut hidden, &[news], true);
        let away = list.away(&hidden, &none);
        assert_eq!((&away.channels, &away.groups), (&HashSet::from([0]), &HashSet::from([news])));
        // A star keeps its channel, not its group.
        let away = list.away(&hidden, &HashSet::from([0]));
        assert_eq!((away.channels.len(), &away.groups), (0, &HashSet::from([news])));
        list.hide_groups(&mut hidden, &[news, sport], true);
        assert!(shown(&list, &hidden, &none).is_empty());
        list.hide_groups(&mut hidden, &[news, sport], false);
        assert_eq!(hidden, Hidden::default());
    }

    #[test]
    fn one_channel_can_differ_from_its_group() {
        let (_, list) = sample();
        let (news, sport, none) = (group(&list, "News"), group(&list, "Sport"), HashSet::new());
        let mut hidden = Hidden::default();
        list.hide(&mut hidden, &none, 0, true);
        let away = list.away(&hidden, &none);
        assert_eq!((away.channels, away.left[news], away.chosen[news]), (HashSet::from([0]), 1, 1));
        list.hide(&mut hidden, &none, 0, false);
        assert_eq!(hidden, Hidden::default(), "nothing is kept of what is as it was");

        // Everything is hidden, then one is brought back: its group comes back for it alone.
        list.hide_groups(&mut hidden, &[news, sport], true);
        list.hide(&mut hidden, &none, 0, false);
        let away = list.away(&hidden, &none);
        assert_eq!((away.channels, away.groups), (HashSet::from([1]), HashSet::from([sport])));
        list.hide_groups(&mut hidden, &[news], true);
        assert!(hidden.channels.is_empty() && list.away(&hidden, &none).groups.contains(&news));

        // The same with many at once.
        list.hide_many(&mut hidden, &none, &[0, 1], false);
        assert_eq!((shown(&list, &hidden, &none).len(), hidden.groups.len()), (2, 2));
        list.hide_many(&mut hidden, &none, &[0, 1], true);
        assert!(hidden.channels.is_empty(), "their groups hide them already");
    }

    const COPIES: &str = "#EXTM3U
#EXTINF:-1 tvg-id=\"a.uk\" group-title=\"UK | Sport HD\",UK: Arena HD
http://h/1
#EXTINF:-1 tvg-id=\"a.uk\" group-title=\"UK | Sport FHD\",UK: Arena FHD
http://h/2
#EXTINF:-1 group-title=\"UK | Sport HD\",UK: Arena SD
http://h/3
#EXTINF:-1 group-title=\"US | Sport HD\",US: Arena 4K
http://h/4
#EXTINF:-1 group-title=\"UK | Sport HD\",UK: Arena 2 HD
http://h/5
";

    #[test]
    fn only_the_best_copy_of_a_channel_is_shown_when_asked() {
        let (list, none) = (read(COPIES), HashSet::new());
        let mut hidden = Hidden { rules: Rules { copies: true, ..Rules::default() }, ..Hidden::default() };
        let best = ["UK: Arena FHD", "US: Arena 4K", "UK: Arena 2 HD"];
        assert_eq!(shown(&list, &hidden, &none), best, "another country and another number are other channels");
        assert_eq!(shown(&list, &hidden, &HashSet::from([2])).len(), 4, "a star keeps its copy");

        // The next one does not take the place of one that is hidden.
        list.hide(&mut hidden, &none, 1, true);
        assert_eq!(shown(&list, &hidden, &none), best[1..]);
        list.hide(&mut hidden, &none, 1, false);
        assert!(hidden.channels.is_empty());

        // Another copy can be asked for, and the best one left out.
        list.hide(&mut hidden, &none, 0, false);
        assert_eq!(shown(&list, &hidden, &none).len(), 4);
        list.hide(&mut hidden, &none, 1, true);
        assert_eq!(shown(&list, &hidden, &none), ["UK: Arena HD", best[1], best[2]]);

        // The same for copies that were asked for, in groups that are hidden.
        let mut hidden = Hidden { rules: hidden.rules, ..Hidden::default() };
        list.hide_groups(&mut hidden, &(0..list.groups.len()).collect::<Vec<_>>(), true);
        list.hide_many(&mut hidden, &none, &[0, 1, 2], false);
        assert_eq!(shown(&list, &hidden, &none), best[..1]);
        list.hide(&mut hidden, &none, 1, true);
        assert!(shown(&list, &hidden, &none).is_empty());

        // When the group of the best one is hidden, the next one is shown.
        let mut hidden = Hidden { rules: hidden.rules, ..Hidden::default() };
        list.hide_groups(&mut hidden, &[group(&list, "UK | Sport FHD")], true);
        assert_eq!(shown(&list, &hidden, &none), ["UK: Arena HD", best[1], best[2]]);
    }

    #[test]
    fn channels_without_a_guide_are_hidden_when_asked_and_when_there_is_one() {
        let (_, list) = sample();
        let (mut hidden, none) = (Hidden::default(), HashSet::new());
        hidden.rules.guide = true;
        assert_eq!(shown(&list, &hidden, &none), ["DW News"]);
        list.hide(&mut hidden, &none, 1, false);
        assert_eq!(shown(&list, &hidden, &none).len(), 2);
        let bare = read(COPIES);
        assert_eq!(shown(&bare, &Hidden { rules: hidden.rules, ..Hidden::default() }, &none).len(), 5);
    }
}
