//! Which guide belongs to which channel, and how sure we are.

use std::collections::{BTreeSet, HashMap};

use crate::guide::Guide;
use crate::playlist::Channel;
use crate::words::channel_key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pairing {
    /// The user said so. Nothing changes it but the user.
    Chosen(String),
    /// The playlist names this station.
    SameId(String),
    /// The names agree once prefixes and qualities are gone.
    SameName(String),
    /// More than one station fits: ask.
    Unsure(Vec<String>),
    None,
}

impl Pairing {
    /// The station to show, if there is one.
    pub fn station(&self) -> Option<&str> {
        match self {
            Self::Chosen(id) | Self::SameId(id) | Self::SameName(id) => Some(id),
            Self::Unsure(_) | Self::None => None,
        }
    }
}

/// Finds stations by their identifier and by their names. Built once for a guide, asked for
/// every channel of a playlist.
pub struct Finder<'a> {
    ids: HashMap<String, &'a str>,
    names: HashMap<String, BTreeSet<&'a str>>,
}

impl<'a> Finder<'a> {
    pub fn new(guide: &'a Guide) -> Self {
        let mut ids = HashMap::new();
        let mut names: HashMap<String, BTreeSet<&str>> = HashMap::new();
        for (id, station) in &guide.stations {
            ids.entry(id.to_lowercase()).or_insert(id.as_str());
            for name in &station.names {
                let key = channel_key(name);
                if !key.is_empty() {
                    names.entry(key).or_default().insert(id);
                }
            }
        }
        Self { ids, names }
    }

    pub fn find(&self, channel: &Channel, chosen: Option<&str>) -> Pairing {
        if let Some(id) = chosen {
            return Pairing::Chosen(id.to_owned());
        }
        if let Some(id) = channel
            .guide_id
            .as_ref()
            .and_then(|id| self.ids.get(&id.to_lowercase()))
        {
            return Pairing::SameId((*id).to_owned());
        }
        for name in [Some(&channel.name), channel.guide_name.as_ref()]
            .into_iter()
            .flatten()
        {
            if let Some(found) = self.names.get(&channel_key(name)) {
                let mut found: Vec<_> = found.iter().map(|id| (*id).to_owned()).collect();
                return if found.len() == 1 {
                    Pairing::SameName(found.remove(0))
                } else {
                    Pairing::Unsure(found)
                };
            }
        }
        Pairing::None
    }
}
