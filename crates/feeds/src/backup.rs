//! The sources and what was chosen for them, as a backup writes them. Unlike the database, a file goes anywhere: it can
//! be made without the links and the logins.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tv::playlist::Address;

use crate::store::{Chosen, Hidden, Key, Listed, Rules, Used, Word};
use crate::xtream::Login;
use crate::{Origin, Place, Result, Store};

/// A channel: its name, its name in the guide, and its place among those that share both.
type Named = (String, String, u32);

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    #[default]
    Playlist,
    Xtream,
    Guide,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Said {
    Shown,
    Hidden,
    Always,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Of {
    Groups,
    All,
    Favourites,
    Group(String),
}

/// A source. It holds secrets, so it never prints itself.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub name: String,
    kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    pub favourites: Vec<Named>,
    hidden_groups: Vec<String>,
    hidden_channels: Vec<(Named, Said)>,
    /// The rules that hide.
    one_copy: bool,
    with_guide: bool,
    new_groups_hidden: bool,
    seen_groups: Vec<String>,
    order: Vec<(Of, Vec<Named>)>,
    /// Of a playlist: its place in the list of what was saved.
    guide: Used,
}

fn named(key: &Key) -> Named {
    (key.name.clone(), key.guide.clone(), key.nth)
}

fn key((name, guide, nth): &Named) -> Key {
    Key { name: name.clone(), guide: guide.clone(), nth: *nth }
}

/// In the same order each time.
fn sorted<T: Ord>(all: impl Iterator<Item = T>) -> Vec<T> {
    let mut all: Vec<T> = all.collect();
    all.sort_unstable();
    all
}

impl Saved {
    pub fn is_guide(&self) -> bool {
        self.kind == Kind::Guide
    }

    /// Something of it is hidden, or in another order.
    pub fn is_arranged(&self) -> bool {
        let rules = self.one_copy || self.with_guide || self.new_groups_hidden;
        rules || !self.hidden_groups.is_empty() || !self.hidden_channels.is_empty() || !self.order.is_empty()
    }

    /// Without what gives access to it.
    pub fn without_login(self) -> Self {
        Self { link: None, user: None, password: None, ..self }
    }

    fn of(chosen: Chosen) -> Self {
        let Chosen { name, origin, favourites, hidden, order, guide } = chosen;
        let text = |address: &Address| Some(address.reveal().to_owned()).filter(|text| !text.is_empty());
        let (kind, place, login) = match origin {
            Origin::Playlist(place) => (Kind::Playlist, Some(place), None),
            Origin::Guide(place) => (Kind::Guide, Some(place), None),
            Origin::Xtream(login) => (Kind::Xtream, None, Some(login)),
        };
        let (link, file) = match place {
            Some(Place::Web(link)) => (text(&link), None),
            Some(Place::File(file)) => (None, Some(file)),
            None => (login.as_ref().and_then(|l| text(&l.server)), None),
        };
        let word = |word: &Word| match word {
            Word::Shown => Said::Shown,
            Word::Hidden => Said::Hidden,
            Word::Always => Said::Always,
        };
        let mut hidden_channels: Vec<_> = hidden.channels.iter().map(|(key, w)| (named(key), word(w))).collect();
        hidden_channels.sort_by(|a, b| a.0.cmp(&b.0));
        let list = |list: &Listed| match list {
            Listed::Groups => Of::Groups,
            Listed::All => Of::All,
            Listed::Favourites => Of::Favourites,
            Listed::Group(name) => Of::Group(name.clone()),
        };
        Self {
            name,
            kind,
            link,
            file,
            user: login.as_ref().and_then(|l| text(&l.user)),
            password: login.as_ref().and_then(|l| text(&l.password)),
            favourites: sorted(favourites.iter().map(named)),
            hidden_groups: sorted(hidden.groups.into_iter()),
            hidden_channels,
            one_copy: hidden.rules.copies,
            with_guide: hidden.rules.guide,
            new_groups_hidden: hidden.rules.fresh,
            seen_groups: sorted(hidden.seen.into_iter()),
            order: order.iter().map(|(of, keys)| (list(of), keys.iter().map(named).collect())).collect(),
            guide,
        }
    }

    fn chosen(&self) -> Chosen {
        let address = |text: &Option<String>| Address::new(text.clone().unwrap_or_default());
        let place = || match &self.file {
            Some(file) => Place::File(file.clone()),
            None => Place::Web(address(&self.link)),
        };
        let origin = match self.kind {
            Kind::Playlist => Origin::Playlist(place()),
            Kind::Guide => Origin::Guide(place()),
            Kind::Xtream => Origin::Xtream(Login {
                server: address(&self.link),
                user: address(&self.user),
                password: address(&self.password),
            }),
        };
        let word = |said: Said| match said {
            Said::Shown => Word::Shown,
            Said::Hidden => Word::Hidden,
            Said::Always => Word::Always,
        };
        let list = |of: &Of| match of {
            Of::Groups => Listed::Groups,
            Of::All => Listed::All,
            Of::Favourites => Listed::Favourites,
            Of::Group(name) => Listed::Group(name.clone()),
        };
        Chosen {
            name: self.name.clone(),
            origin,
            favourites: self.favourites.iter().map(key).collect(),
            hidden: Hidden {
                groups: self.hidden_groups.iter().cloned().collect(),
                channels: self.hidden_channels.iter().map(|(channel, said)| (key(channel), word(*said))).collect(),
                rules: Rules { copies: self.one_copy, guide: self.with_guide, fresh: self.new_groups_hidden },
                seen: self.seen_groups.iter().cloned().collect(),
            },
            order: self.order.iter().map(|(of, keys)| (list(of), keys.iter().map(key).collect())).collect(),
            guide: self.guide,
        }
    }
}

/// Everything there is, with its links and logins.
pub fn save(store: &Store) -> Result<Vec<Saved>> {
    let sources = store.sources()?;
    let ids: Vec<_> = sources.iter().map(|s| s.id).collect();
    let all = sources.into_iter().map(|source| {
        Ok(Saved::of(Chosen {
            favourites: store.favourites(source.id)?,
            hidden: store.hidden(source.id)?,
            order: store.order(source.id)?,
            guide: match store.guide_of(source.id)? {
                None => Used::Unknown,
                Some(guide) => guide.and_then(|id| ids.iter().position(|i| *i == id)).map_or(Used::None, Used::At),
            },
            name: source.name,
            origin: source.origin,
        }))
    });
    all.collect()
}

/// Puts what was saved in the place of what there is, all of it or nothing. Answers with the playlists that cannot be read as they are: they
/// came without their login, or their file is not on this PC.
pub fn restore(store: &mut Store, all: &[Saved]) -> Result<Vec<String>> {
    store.replace(&all.iter().map(Saved::chosen).collect::<Vec<_>>())?;
    let lost = store.sources()?.into_iter().filter(|s| !matches!(s.origin, Origin::Guide(_)) && s.is_lost());
    Ok(lost.map(|s| s.name).collect())
}
