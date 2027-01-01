//! What is on now, for the home page: the channels that were watched last, then the first ones that show something. It
//! reads a few lines of the database and not the whole playlist, which only the page of the channels needs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use feeds::store::Key;
use feeds::{Origin, Result, Store};
use gpui::prelude::*;
use gpui::{AnyElement, Context, EventEmitter, FontWeight, SharedString, Task, Window, div, px};
use jiff::{SignedDuration, Timestamp};
use library::Art;
use tokio::runtime::Handle;
use tv::guide::{Programme, Window as Hours};
use tv::pair::Finder;
use tv::playlist::{Channel, Role};
use ui::theme::Type;
use ui::{icon, night};

use super::list::{Station, left, picture, share};
use super::look::{self, line, logo, press};
use crate::i18n::tr;

/// Lines of the panel.
const SHOWN: usize = 5;
/// How many channels are looked at to fill them.
const FIRST: usize = 300;
const KNOWN: usize = 60;
/// What is on is looked at again this often.
const LOOK: Duration = Duration::from_secs(30);

pub enum Asked {
    /// The page of the channels.
    Channels,
    /// A channel, by its source and its name.
    Watch(i64, SharedString),
}

#[derive(Debug, PartialEq)]
struct Known {
    source: i64,
    name: SharedString,
    logo: Option<Art>,
    station: Option<Station>,
    /// It was watched before: it shows even when the guide says nothing of it.
    watched: bool,
}

struct Line {
    source: i64,
    name: SharedString,
    logo: Option<Art>,
    programme: Option<Programme>,
}

impl Line {
    fn title(&self) -> Option<&str> {
        self.programme.as_ref().map(|p| p.title.as_str())
    }
}

pub struct Airing {
    handle: Handle,
    file: PathBuf,
    /// The home page is what the window shows.
    open: bool,
    /// The database was read, once at least.
    ready: bool,
    /// None without a playlist.
    known: Option<Arc<Vec<Known>>>,
    lines: Vec<Line>,
    looked: Instant,
    _reading: Task<()>,
    _beat: Task<()>,
}

impl EventEmitter<Asked> for Airing {}

/// What a channel is remembered by, when it is the one at `nth` of those with the same names.
fn key(channel: &Channel, nth: u32) -> Key {
    Key { name: channel.name.clone(), guide: channel.guide_id.clone().unwrap_or_default(), nth }
}

/// The channels that may be shown. None without a playlist.
fn known(store: &Store) -> Result<Option<Vec<Known>>> {
    let sources = store.sources()?;
    let Some(first) = sources.iter().find(|s| !matches!(s.origin, Origin::Guide(_))) else { return Ok(None) };
    let mut guides = Vec::new();
    for source in sources.iter().filter(|s| matches!(s.origin, Origin::Guide(_))) {
        guides.push((source.id, store.stations(source.id)?));
    }
    let finders: Vec<_> = guides.iter().map(|(id, guide)| (*id, Finder::new(guide))).collect();
    let mut own = HashMap::new();
    for source in &sources {
        own.insert(source.id, store.guide_of(source.id)?.flatten());
    }
    let read = |source: i64, channel: Channel, watched: bool| {
        let station = Station::of(&channel, &finders, own.get(&source).copied().flatten());
        Known { source, logo: picture(channel.logo), name: channel.name.into(), station, watched }
    };
    let mut known: Vec<Known> = Vec::new();
    for (id, channel) in store.last_watched(SHOWN)? {
        // It is remembered by its name: the first one that has it.
        let key = key(&channel, 0);
        if !store.hidden(id)?.hides(&key, &channel.groups, store.favourites(id)?.contains(&key)) {
            known.push(read(id, channel, true));
        }
    }
    let (hidden, stars) = (store.hidden(first.id)?, store.favourites(first.id)?);
    // Whole groups can be hidden at the start of the playlist.
    let first_ones = if hidden.is_empty() { FIRST } else { usize::MAX >> 1 };
    let mut same: HashMap<Key, u32> = HashMap::new();
    for channel in store.first_channels(first.id, first_ones)?.into_iter().filter(|c| c.role() == Role::Station) {
        let mut key = key(&channel, 0);
        let count = same.entry(key.clone()).or_default();
        key.nth = std::mem::replace(count, *count + 1);
        if hidden.hides(&key, &channel.groups, stars.contains(&key)) {
            continue;
        }
        let channel = read(first.id, channel, false);
        // The same station often comes in several qualities.
        let new = known.iter().all(|k| k.station != channel.station && k.name != channel.name);
        if channel.station.is_some() && channel.logo.is_some() && new {
            known.push(channel);
        }
        if known.len() >= KNOWN {
            break;
        }
    }
    Ok(Some(known))
}

fn lines(store: &Store, known: &[Known], now: Timestamp) -> Result<Vec<Line>> {
    let mut lines = Vec::new();
    for channel in known {
        if lines.len() == SHOWN {
            break;
        }
        let moment = Hours { from: now, to: now + SignedDuration::from_secs(1) };
        let programme = match &channel.station {
            Some(station) => station.programmes(store, moment)?.into_iter().next(),
            None => None,
        };
        // The channels of one network show the same thing.
        let same = |line: &Line| programme.as_ref().is_some_and(|p| line.title() == Some(p.title.as_str()));
        if channel.watched || programme.is_some() && !lines.iter().any(same) {
            let (name, logo) = (channel.name.clone(), channel.logo.clone());
            lines.push(Line { source: channel.source, name, logo, programme });
        }
    }
    Ok(lines)
}

type Read = (Option<Arc<Vec<Known>>>, Vec<Line>);

fn read(file: &Path, before: Option<Arc<Vec<Known>>>) -> Result<Read> {
    let store = Store::open(file)?;
    let known = match before {
        Some(known) => Some(known),
        None => known(&store)?.map(Arc::new),
    };
    let lines = known.as_ref().map(|known| lines(&store, known, Timestamp::now())).transpose()?;
    Ok((known, lines.unwrap_or_default()))
}

impl Airing {
    pub fn new(handle: Handle, file: PathBuf, cx: &mut Context<Self>) -> Self {
        let beat = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let look = |this: &mut Self, cx: &mut Context<Self>| {
                    if this.open && this.looked.elapsed() >= LOOK / 2 {
                        this.read(false, cx);
                    }
                };
                if this.update(cx, look).is_err() {
                    break;
                }
            }
        });
        Self {
            handle,
            file,
            open: false,
            ready: false,
            known: None,
            lines: Vec::new(),
            looked: Instant::now(),
            _reading: Task::ready(()),
            _beat: beat,
        }
    }

    /// The home page comes or goes. When it comes back, other channels may have been watched.
    pub fn show(&mut self, open: bool, cx: &mut Context<Self>) {
        if open && !std::mem::replace(&mut self.open, open) {
            self.read(true, cx);
        }
        self.open = open;
    }

    fn read(&mut self, whole: bool, cx: &mut Context<Self>) {
        self.looked = Instant::now();
        let file = self.file.clone();
        let before = self.known.clone().filter(|_| !whole);
        let work = self.handle.spawn_blocking(move || read(&file, before));
        self._reading = cx.spawn(async move |this, cx| {
            let read = work.await;
            _ = this.update(cx, |this, cx| {
                this.ready = true;
                match read {
                    Ok(Ok((known, lines))) => (this.known, this.lines) = (known, lines),
                    Ok(Err(error)) => log::warn!("what is on cannot be read: {error}"),
                    Err(error) => log::error!("what is on: {error}"),
                }
                cx.notify();
            });
        });
    }

    fn row(&self, k: usize, now: Timestamp, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Line { source, name, logo: art, programme } = self.lines.get(k)?;
        let picture = logo(art.as_ref(), 50., 38., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 20., night::faint()));
        let title = programme.as_ref().map_or_else(|| name.clone(), |p| p.title.clone().into());
        let below = programme.as_ref().map(|p| format!("{}, {name}", left(p, now)));
        let below = below.unwrap_or_else(|| tr("Pas de programme", "No guide for this channel").to_owned());
        let (source, wanted) = (*source, name.clone());
        let row = press(("airing", k), title.clone())
            .w_full()
            .flex()
            .items_center()
            .gap(px(14.))
            .p(px(10.))
            .rounded(px(14.))
            .hover(|s| s.bg(night::raised()))
            .child(
                div()
                    .w(px(64.))
                    .h(px(52.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.))
                    .bg(night::raised())
                    .children(picture)
                    .children(glyph),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .medium(14.5)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(night::ink())
                            .truncate()
                            .child(title),
                    )
                    .child(div().body(13.).text_color(night::muted()).truncate().child(below))
                    .children(
                        programme
                            .as_ref()
                            .map(|p| div().pt(px(3.)).child(line(share(p, now), 3., night::control(), night::ink()))),
                    ),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Asked::Watch(source, wanted.clone()))));
        Some(row.into_any_element())
    }

    /// What the first channels show, for a picture of the home page: the title, what is under it, the logo and how far
    /// it is.
    pub fn glimpse(&self) -> Vec<(SharedString, SharedString, Option<Art>, f32)> {
        let now = Timestamp::now();
        let line = |l: &Line| match &l.programme {
            Some(p) => {
                (p.title.clone().into(), format!("{}, {}", left(p, now), l.name).into(), l.logo.clone(), share(p, now))
            }
            None => (l.name.clone(), tr("Pas de programme", "No guide for this channel").into(), l.logo.clone(), 0.),
        };
        self.lines.iter().map(line).collect()
    }

    /// Other channels came.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.read(true, cx);
    }

    /// Without a playlist, or when nothing is known to be on.
    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let (text, label) = match self.known {
            None => (
                tr("Ajoute une liste M3U ou un compte Xtream.", "Add an M3U playlist or an Xtream login."),
                tr("Ajouter une liste", "Add a playlist"),
            ),
            Some(_) => (
                tr("Les chaînes que tu regardes seront ici.", "The channels you watch will be here."),
                tr("Voir les chaînes", "See the channels"),
            ),
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .px(px(24.))
            .child(icon("live", 32., night::faint()))
            .child(div().body(14.5).text_center().text_color(night::muted()).child(text))
            .child(
                look::action("airing-open", label, false).on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Channels))),
            )
            .into_any_element()
    }
}

impl Render for Airing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Timestamp::now();
        let rows: Vec<_> = (0..self.lines.len()).filter_map(|k| self.row(k, now, window, cx)).collect();
        let nothing = (self.ready && rows.is_empty()).then(|| self.nothing(cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(22.))
            .bg(night::card())
            .pt(px(18.))
            .px(px(12.))
            .pb(px(8.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .pb(px(8.))
                    .child(div().section().text_color(night::ink()).child(tr("En ce moment", "On now")))
                    .when(!rows.is_empty(), |d| {
                        d.child(
                            press("airing-all", tr("Toutes les chaînes", "All channels"))
                                .rounded(px(6.))
                                .medium(14.)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(night::muted())
                                .hover(|s| s.text_color(night::ink()))
                                .child(tr("Toutes les chaînes", "All channels"))
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Channels))),
                        )
                    }),
            )
            .children(rows)
            .children(nothing)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use feeds::store::Hidden;

    #[test]
    fn what_is_hidden_is_left_out() {
        let (mut store, _) = super::super::list::sample();
        let source = store.sources().unwrap().into_iter().find(|s| !matches!(s.origin, Origin::Guide(_))).unwrap().id;
        store.watched(source, "DW News", Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(known(&store).unwrap().unwrap().len(), 1);
        store.hide(source, &Hidden { groups: ["News".to_owned()].into(), ..Hidden::default() }).unwrap();
        assert_eq!(known(&store).unwrap().unwrap(), []);
        store.hide(source, &Hidden::default()).unwrap();
        assert_eq!(known(&store).unwrap().unwrap().len(), 1);
    }

    #[test]
    fn what_was_watched_comes_first() {
        let (store, _) = super::super::list::sample();
        let now: Timestamp = "2026-12-21T10:09:00Z".parse().unwrap();
        let before = known(&store).unwrap().unwrap();
        assert!(before.iter().all(|k| !k.watched && k.station.is_some() && k.logo.is_some()));
        let source = store.sources().unwrap().into_iter().find(|s| !matches!(s.origin, Origin::Guide(_))).unwrap().id;
        let last = store.channels(source).unwrap().into_iter().rfind(|c| c.role() == Role::Station).unwrap().name;
        store.watched(source, &last, now).unwrap();
        let after = known(&store).unwrap().unwrap();
        assert!(after[0].watched && after[0].name == last);
        assert_eq!(lines(&store, &after, now).unwrap()[0].name, last);
        assert!(known(&Store::in_memory().unwrap()).unwrap().is_none());
    }
}
