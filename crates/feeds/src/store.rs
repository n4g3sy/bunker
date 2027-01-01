//! The local copy of playlists and guides. The screens read nothing else, so they open at once and
//! work while a refresh runs or when the provider is down.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use tv::guide::{Entry, Guide, Programme, Station, Window, read_each};
use tv::playlist::{Address, Catchup, Channel, Playlist};

use crate::fetch::Version;
use crate::xtream::Login;
use crate::{Error, Origin, Place, Result};

/// Each step brings the schema from its index to the next version. Never edit one that was released.
const STEPS: [&str; 2] = [include_str!("schema.sql"), include_str!("watched.sql")];
/// Tables that came later and change none of the others. They leave the version alone, so that an older build still opens
/// the file.
const BESIDE: [&str; 5] = [
    include_str!("favourite.sql"),
    include_str!("hidden.sql"),
    include_str!("rules.sql"),
    include_str!("order.sql"),
    GUIDE_OF,
];
/// It also finds the guides of the playlists that say nothing of theirs.
const GUIDE_OF: &str = include_str!("guide_of.sql");

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub id: i64,
    pub name: String,
    pub origin: Origin,
    pub version: Version,
    /// When the copy was made. None: never.
    pub refreshed: Option<Timestamp>,
}

impl Source {
    /// Nothing was ever read of it, and nothing can be: it has no address, or its file is not there.
    pub fn is_lost(&self) -> bool {
        let gone = match &self.origin {
            Origin::Playlist(Place::File(file)) | Origin::Guide(Place::File(file)) => !file.exists(),
            _ => self.origin.is_blank(),
        };
        gone && self.refreshed.is_none()
    }
}

/// A channel, in a way that outlives a new copy of its playlist.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub name: String,
    /// Its name in the guide, or nothing.
    pub guide: String,
    /// Its place among the channels of the playlist with the same names.
    pub nth: u32,
}

/// A list that the user can put in another order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Listed {
    Groups,
    All,
    Favourites,
    Group(String),
}

/// The lists that have an order of their own, each one whole. A group is known by its name alone.
pub type Order = HashMap<Listed, Arc<[Key]>>;

impl Listed {
    fn written(&self) -> (u32, &str) {
        match self {
            Self::Groups => (0, ""),
            Self::All => (1, ""),
            Self::Favourites => (2, ""),
            Self::Group(name) => (3, name),
        }
    }
}

/// What was said of one channel, against what its groups say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    Shown,
    Hidden,
    /// Shown, even when a rule would hide it.
    Always,
}

/// What is hidden without being chosen one by one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rules {
    /// Only the best copy of each channel is shown.
    pub copies: bool,
    /// The channels without a guide are hidden.
    pub guide: bool,
    /// The groups a provider adds are hidden until they are asked for.
    pub fresh: bool,
}

/// What the user does not want to see of a playlist.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hidden {
    pub groups: HashSet<String>,
    /// The channels that differ from their groups.
    pub channels: HashMap<Key, Word>,
    pub rules: Rules,
    /// The groups the playlist had once. Any other is new.
    pub seen: HashSet<String>,
}

impl Hidden {
    /// Everything is shown.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.channels.is_empty() && !self.rules.copies && !self.rules.guide
    }

    /// Takes note of the groups a playlist has. Returns whether some were new: those are hidden when the rules say so,
    /// unless the playlist itself is.
    pub fn meet<'a>(&mut self, groups: impl Iterator<Item = &'a str>) -> bool {
        let first = self.seen.is_empty();
        let new: Vec<_> = groups.filter(|g| !self.seen.contains(*g)).map(str::to_owned).collect();
        if self.rules.fresh && !first {
            self.groups.extend(new.iter().cloned());
        }
        let met = !new.is_empty();
        self.seen.extend(new);
        met
    }

    /// Whether a channel was chosen not to be seen, leaving the rules aside. One without a word of its own goes with its groups: it is hidden when all
    /// of them are, unless it has a star.
    pub fn hides(&self, channel: &Key, groups: &[String], star: bool) -> bool {
        let own = || self.channels.get(channel).map(|word| *word == Word::Hidden);
        let all = || !star && !groups.is_empty() && groups.iter().all(|g| self.groups.contains(g));
        own().unwrap_or_else(all)
    }
}

/// A source, and everything that was chosen for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    pub name: String,
    pub origin: Origin,
    pub favourites: HashSet<Key>,
    pub hidden: Hidden,
    pub order: Order,
    pub guide: Used,
}

/// The guide of a playlist, among sources that are written together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Used {
    #[default]
    Unknown,
    None,
    /// Its place among them.
    At(usize),
}

/// What a guide left in the database.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    pub stations: usize,
    pub programmes: usize,
    /// Programmes whose times could not be read.
    pub skipped: usize,
}

/// One connection. Open another on the same file to read while this one writes.
pub struct Store(Connection);

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Before SQLite makes it, and its journals, readable by everyone.
        let file = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(path)?;
        file.set_permissions(PermissionsExt::from_mode(0o600))?;
        drop(file);
        Self::prepare(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut sql: Connection) -> Result<Self> {
        sql.busy_timeout(Duration::from_secs(30))?;
        sql.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;
             PRAGMA journal_size_limit = 0;",
        )?;
        // Nothing to prepare: a refresh that writes for a while does not hold up who only reads.
        let version: u32 = sql.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let beside = "SELECT count(*) FROM sqlite_master WHERE type = 'table'
                      AND name IN ('favourite', 'hidden_group', 'hidden_channel', 'hidden_rule', 'seen_group', 'placed',
                                   'guide_of')";
        if version as usize == STEPS.len() && sql.query_row(beside, [], |row| row.get::<_, u32>(0))? == 7 {
            return Ok(Self(sql));
        }
        let tx = sql.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: u32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version as usize > STEPS.len() {
            return Err(Error::TooNew);
        }
        for step in &STEPS[version as usize..] {
            tx.execute_batch(step)?;
        }
        for tables in BESIDE {
            tx.execute_batch(tables)?;
        }
        tx.pragma_update(None, "user_version", STEPS.len() as u32)?;
        tx.commit()?;
        Ok(Self(sql))
    }

    // ---- sources -------------------------------------------------------------------------

    pub fn add(&self, name: &str, origin: &Origin) -> Result<i64> {
        self.0.execute(ADD, written(name, origin)?)?;
        Ok(self.0.last_insert_rowid())
    }

    /// Another name or another place for a source. It keeps its channels until it is refreshed, and what was said of
    /// them: the stars and what is hidden.
    pub fn change(&self, id: i64, name: &str, origin: &Origin) -> Result<()> {
        put_source(&self.0, id, name, origin)
    }

    /// [`Self::change`], with the channels of the new place: both, or nothing.
    pub fn change_with_channels(
        &mut self,
        id: i64,
        name: &str,
        origin: &Origin,
        list: &Playlist,
        version: &Version,
    ) -> Result<usize> {
        let tx = self.0.transaction()?;
        put_source(&tx, id, name, origin)?;
        let count = put_list(&tx, id, None, list, version)?;
        tx.commit()?;
        Ok(count)
    }

    pub fn sources(&self) -> Result<Vec<Source>> {
        let mut all = self.0.prepare_cached(&format!("SELECT {SOURCE} FROM source ORDER BY id"))?;
        all.query_map([], source)?.collect::<rusqlite::Result<Vec<_>>>().map_err(Error::from)
    }

    pub fn source(&self, id: i64) -> Result<Source> {
        self.sources()?.into_iter().find(|s| s.id == id).ok_or(Error::Gone)
    }

    /// The server says that the copy of a source, which is of this `version`, is the latest: it is as good as a new one.
    pub(crate) fn still(&mut self, id: i64, origin: &Origin, version: &Version) -> Result<()> {
        let tx = self.0.transaction()?;
        stamp(&tx, id, Some(origin), version)?;
        tx.commit()?;
        Ok(())
    }

    /// Forgets a source with its channels or its programmes, and the guide that nobody else uses.
    pub fn remove(&mut self, id: i64) -> Result<()> {
        let tx = self.0.transaction()?;
        let guide = guide_of(&tx, id)?.flatten();
        tx.execute("DELETE FROM source WHERE id = ?1", [id])?;
        drop_unused(&tx, guide)?;
        tx.commit()?;
        Ok(())
    }

    /// The guide that came with a playlist. None when it has none, and a second None when that is not known.
    pub fn guide_of(&self, playlist: i64) -> Result<Option<Option<i64>>> {
        guide_of(&self.0, playlist)
    }

    /// Gives a playlist the guide at `origin`, or none. The guide it had changes its place, unless another playlist
    /// uses it too, and one that nobody uses any more is removed. Answers with the guide when it has to be read.
    pub fn use_guide(&mut self, playlist: i64, name: &str, origin: Option<&Origin>) -> Result<Option<i64>> {
        let known = self.sources()?.into_iter().find(|s| Some(&s.origin) == origin).map(|s| s.id);
        let tx = self.0.transaction()?;
        let before = guide_of(&tx, playlist)?.flatten();
        let own = match before {
            Some(guide) if !is_used(&tx, guide, Some(playlist))? => Some(guide),
            _ => None,
        };
        let (guide, new) = match (origin, known, own) {
            (None, ..) => (None, false),
            (Some(_), Some(known), own) => {
                if own == Some(known) {
                    tx.execute("UPDATE source SET name = ?2 WHERE id = ?1", params![known, name])?;
                }
                (Some(known), false)
            }
            (Some(origin), None, Some(own)) => {
                put_source(&tx, own, name, origin)?;
                (Some(own), true)
            }
            (Some(origin), None, None) => {
                tx.execute(ADD, written(name, origin)?)?;
                (Some(tx.last_insert_rowid()), true)
            }
        };
        tx.execute("INSERT OR REPLACE INTO guide_of VALUES (?1, ?2)", params![playlist, guide])?;
        drop_unused(&tx, before)?;
        tx.commit()?;
        Ok(guide.filter(|_| new))
    }

    /// Puts other sources, with all that was chosen for them, in the place of those that are there: all of it, or nothing.
    /// One that was there already keeps its channels and its programmes. So does one without an address that has the
    /// name of one that was there, which then keeps its address too.
    pub fn replace(&mut self, all: &[Chosen]) -> Result<()> {
        let mut before = self.sources()?;
        let tx = self.0.transaction()?;
        let mut ids = Vec::with_capacity(all.len());
        for one in all {
            let same = before.iter().position(|old| old.origin == one.origin).or_else(|| {
                let kind = std::mem::discriminant(&one.origin);
                let like = |old: &Source| old.name == one.name && std::mem::discriminant(&old.origin) == kind;
                before.iter().position(|old| one.origin.is_blank() && like(old))
            });
            // It is only its link, and comes back with the one of its playlist.
            if same.is_none() && one.origin.is_blank() && matches!(one.origin, Origin::Guide(_)) {
                ids.push(None);
                continue;
            }
            let old = same.map(|k| before.remove(k));
            let origin = old.as_ref().map_or(&one.origin, |old| &old.origin);
            tx.execute(ADD, written(&one.name, origin)?)?;
            let new = tx.last_insert_rowid();
            ids.push(Some(new));
            if let Some(old) = old {
                for table in ["channel", "station", "watched"] {
                    tx.execute(&format!("UPDATE {table} SET source = ?1 WHERE source = ?2"), [new, old.id])?;
                }
                tx.execute(
                    "UPDATE source SET (etag, modified, refreshed) =
                       (SELECT etag, modified, refreshed FROM source WHERE id = ?2) WHERE id = ?1",
                    [new, old.id],
                )?;
                tx.execute("DELETE FROM source WHERE id = ?1", [old.id])?;
            }
            for key in &one.favourites {
                tx.execute(
                    "INSERT OR IGNORE INTO favourite VALUES (?1, ?2, ?3, ?4)",
                    params![new, key.name, key.guide, key.nth],
                )?;
            }
            put_hidden(&tx, new, &one.hidden)?;
            let order: Vec<_> = one.order.iter().map(|(list, keys)| (list.clone(), Some(keys.clone()))).collect();
            put_lists(&tx, new, &order)?;
        }
        for old in before {
            tx.execute("DELETE FROM source WHERE id = ?1", [old.id])?;
        }
        for (one, id) in all.iter().zip(&ids) {
            let guide = match one.guide {
                Used::Unknown => continue,
                Used::None => None,
                Used::At(place) => ids.get(place).copied().flatten(),
            };
            tx.execute("INSERT OR REPLACE INTO guide_of VALUES (?1, ?2)", params![id, guide])?;
        }
        // A backup of an older build does not say it.
        tx.execute_batch(GUIDE_OF)?;
        tx.commit()?;
        Ok(())
    }

    // ---- playlists -----------------------------------------------------------------------

    /// Puts the channels in the place of the ones this source had. An empty playlist changes nothing.
    pub fn put_channels(&mut self, source: i64, list: &Playlist, version: &Version) -> Result<usize> {
        self.put_channels_of(source, None, list, version)
    }

    /// [`Self::put_channels`], unless the source is no longer the `origin` they were read from.
    pub(crate) fn put_channels_of(
        &mut self,
        source: i64,
        origin: Option<&Origin>,
        list: &Playlist,
        version: &Version,
    ) -> Result<usize> {
        let tx = self.0.transaction()?;
        let count = put_list(&tx, source, origin, list, version)?;
        tx.commit()?;
        Ok(count)
    }

    /// The channels of a source, in the order of its playlist.
    pub fn channels(&self, source: i64) -> Result<Vec<Channel>> {
        self.some_channels("WHERE source = ?1 ORDER BY place", params![source])
    }

    fn some_channels(&self, which: &str, with: &[&dyn rusqlite::ToSql]) -> Result<Vec<Channel>> {
        let mut all = self.0.prepare_cached(&format!(
            "SELECT name, address, guide_id, guide_name, number, logo, groups, shift,
                    catchup, catchup_source, catchup_days, headers
             FROM channel {which}"
        ))?;
        let channels = all.query_map(with, |row| {
            let headers: Vec<(String, String)> = list(row, 11)?;
            let source: Option<String> = row.get(9)?;
            let days = row.get(10)?;
            Ok(Channel {
                name: row.get(0)?,
                address: Address::new(row.get::<_, String>(1)?),
                guide_id: row.get(2)?,
                guide_name: row.get(3)?,
                number: row.get(4)?,
                logo: row.get(5)?,
                groups: list(row, 6)?,
                shift_minutes: row.get(7)?,
                catchup: row.get::<_, Option<String>>(8)?.map(|kind| Catchup {
                    kind,
                    source: source.map(Address::new),
                    days,
                }),
                headers: headers.into_iter().map(|(name, value)| (name, Address::new(value))).collect(),
            })
        })?;
        channels.collect::<rusqlite::Result<Vec<_>>>().map_err(Error::from)
    }

    /// The first `count` channels of a source.
    pub fn first_channels(&self, source: i64, count: usize) -> Result<Vec<Channel>> {
        self.some_channels("WHERE source = ?1 ORDER BY place LIMIT ?2", params![source, count as i64])
    }

    /// Remembers that a channel was watched. By its name: a playlist that is refreshed gives new places.
    pub fn watched(&self, source: i64, name: &str, at: Timestamp) -> Result<()> {
        self.0.execute(
            "INSERT INTO watched VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET at = excluded.at",
            params![source, name, at.as_second()],
        )?;
        Ok(())
    }

    /// The channels watched last that are still in their playlist, with their source.
    pub fn last_watched(&self, count: usize) -> Result<Vec<(i64, Channel)>> {
        let mut all = self.0.prepare_cached("SELECT source, name FROM watched ORDER BY at DESC, name LIMIT ?1")?;
        let names = all.query_map([count as i64], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut found = Vec::new();
        for (source, name) in names.collect::<rusqlite::Result<Vec<(i64, String)>>>()? {
            let same = "WHERE source = ?1 AND name = ?2 ORDER BY place LIMIT 1";
            found.extend(self.some_channels(same, params![source, name])?.into_iter().map(|c| (source, c)));
        }
        Ok(found)
    }

    // ---- favourites ----------------------------------------------------------------------

    /// The channels of a source with a star.
    pub fn favourites(&self, source: i64) -> Result<HashSet<Key>> {
        let mut all = self.0.prepare_cached("SELECT name, guide, nth FROM favourite WHERE source = ?1")?;
        let keys =
            all.query_map([source], |row| Ok(Key { name: row.get(0)?, guide: row.get(1)?, nth: row.get(2)? }))?;
        keys.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// Gives a channel a star, or takes it back.
    pub fn favour(&self, source: i64, channel: &Key, on: bool) -> Result<()> {
        let what = match on {
            true => "INSERT OR IGNORE INTO favourite VALUES (?1, ?2, ?3, ?4)",
            false => "DELETE FROM favourite WHERE source = ?1 AND name = ?2 AND guide = ?3 AND nth = ?4",
        };
        self.0.execute(what, params![source, channel.name, channel.guide, channel.nth])?;
        Ok(())
    }

    // ---- hidden --------------------------------------------------------------------------

    pub fn hidden(&self, source: i64) -> Result<Hidden> {
        let mut groups = self.0.prepare_cached("SELECT name FROM hidden_group WHERE source = ?1")?;
        let mut channels =
            self.0.prepare_cached("SELECT name, guide, nth, hidden FROM hidden_channel WHERE source = ?1")?;
        let channels = channels.query_map([source], |row| {
            let word = match row.get(3)? {
                0 => Word::Shown,
                1 => Word::Hidden,
                _ => Word::Always,
            };
            Ok((Key { name: row.get(0)?, guide: row.get(1)?, nth: row.get(2)? }, word))
        })?;
        let mut rules = self.0.prepare_cached("SELECT copies, guide, fresh FROM hidden_rule WHERE source = ?1")?;
        let rules =
            rules.query_row([source], |row| Ok(Rules { copies: row.get(0)?, guide: row.get(1)?, fresh: row.get(2)? }));
        let mut seen = self.0.prepare_cached("SELECT name FROM seen_group WHERE source = ?1")?;
        Ok(Hidden {
            rules: rules.optional()?.unwrap_or_default(),
            seen: seen.query_map([source], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?,
            groups: groups.query_map([source], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?,
            channels: channels.collect::<rusqlite::Result<_>>()?,
        })
    }

    /// Puts what is hidden of a source in the place of what was.
    pub fn hide(&mut self, source: i64, hidden: &Hidden) -> Result<()> {
        let tx = self.0.transaction()?;
        put_hidden(&tx, source, hidden)?;
        tx.commit()?;
        Ok(())
    }

    // ---- order ---------------------------------------------------------------------------

    pub fn order(&self, source: i64) -> Result<Order> {
        let mut all = self.0.prepare_cached(
            "SELECT kind, list, name, guide, nth FROM placed WHERE source = ?1 ORDER BY kind, list, place",
        )?;
        let rows = all.query_map([source], |row| {
            let list = match row.get(0)? {
                0 => Listed::Groups,
                1 => Listed::All,
                2 => Listed::Favourites,
                _ => Listed::Group(row.get(1)?),
            };
            Ok((list, Key { name: row.get(2)?, guide: row.get(3)?, nth: row.get(4)? }))
        })?;
        let mut lists: HashMap<Listed, Vec<Key>> = HashMap::new();
        for row in rows {
            let (list, key) = row?;
            lists.entry(list).or_default().push(key);
        }
        Ok(lists.into_iter().map(|(list, keys)| (list, keys.into())).collect())
    }

    /// Gives lists of a source another order. One without any goes back to the order of the playlist.
    pub fn put_order(&mut self, source: i64, lists: &[(Listed, Option<Arc<[Key]>>)]) -> Result<()> {
        let tx = self.0.transaction()?;
        put_lists(&tx, source, lists)?;
        tx.commit()?;
        Ok(())
    }

    // ---- guides --------------------------------------------------------------------------

    /// Reads a guide into the place of the one this source had, keeping the programmes of
    /// `window`. The old one stays until the new one is whole, and for good if it turns out broken
    /// or empty.
    pub fn put_guide(&mut self, source: i64, input: impl BufRead, window: Window, version: &Version) -> Result<Kept> {
        self.put_guide_of(source, None, input, window, version)
    }

    /// [`Self::put_guide`], unless the source is no longer the `origin` it was read from.
    pub(crate) fn put_guide_of(
        &mut self,
        source: i64,
        origin: Option<&Origin>,
        input: impl BufRead,
        window: Window,
        version: &Version,
    ) -> Result<Kept> {
        let tx = self.0.transaction()?;
        stamp(&tx, source, origin, version)?;
        tx.execute("DELETE FROM station WHERE source = ?1", [source])?;
        let skipped = {
            let mut find = tx.prepare(
                "INSERT INTO station (source, name) VALUES (?1, ?2)
                 ON CONFLICT DO UPDATE SET name = excluded.name RETURNING id",
            )?;
            let mut describe = tx.prepare(
                "UPDATE station SET icon = coalesce(icon, ?3),
                        names = CASE names WHEN '[]' THEN ?2 ELSE names END WHERE id = ?1",
            )?;
            // Two programmes that start together: the first one counts.
            let mut put = tx.prepare("INSERT OR IGNORE INTO programme VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
            let mut known: HashMap<String, i64> = HashMap::new();
            let mut id = |name: &str| -> Result<i64> {
                if let Some(id) = known.get(name) {
                    return Ok(*id);
                }
                let id = find.query_row(params![source, name], |row| row.get(0))?;
                known.insert(name.to_owned(), id);
                Ok(id)
            };
            // One that starts just after the window can be the end of the one before it.
            let last = window.to + SignedDuration::from_hours(24);
            read_each(input, |entry| -> Result<()> {
                match entry {
                    Entry::Station(name, station) => {
                        describe.execute(params![id(&name)?, json(&station.names)?, station.icon])?;
                    }
                    Entry::Programme(p) => {
                        if p.start >= last || p.stop.is_some_and(|stop| stop <= window.from) {
                            return Ok(());
                        }
                        let categories = (!p.categories.is_empty()).then(|| json(&p.categories)).transpose()?;
                        put.execute(params![
                            id(&p.station)?,
                            p.start.as_second(),
                            p.stop.map(Timestamp::as_second),
                            p.title,
                            p.subtitle,
                            p.about,
                            categories,
                            p.icon,
                        ])?;
                    }
                }
                Ok(())
            })?
        };
        // One without an end stops when the next starts, and one that runs over the next is cut there.
        tx.execute(
            "UPDATE programme AS p SET stop = n.next
             FROM (SELECT station, start, lead(start) OVER (PARTITION BY station ORDER BY start) AS next
                   FROM programme WHERE station IN (SELECT id FROM station WHERE source = ?1)) AS n
             WHERE p.station = n.station AND p.start = n.start AND (p.stop IS NULL OR p.stop > n.next)",
            [source],
        )?;
        tx.execute(
            "DELETE FROM programme WHERE station IN (SELECT id FROM station WHERE source = ?1)
               AND (stop IS NULL OR stop <= start OR stop <= ?2 OR start >= ?3)",
            params![source, window.from.as_second(), window.to.as_second()],
        )?;
        let count = |what: &str| tx.query_row(what, [source], |row| row.get::<_, i64>(0)).map(|n| n as usize);
        let kept = Kept {
            stations: count("SELECT count(*) FROM station WHERE source = ?1")?,
            programmes: count(
                "SELECT count(*) FROM programme WHERE station IN (SELECT id FROM station WHERE source = ?1)",
            )?,
            skipped,
        };
        if kept.programmes == 0 {
            return Err(Error::NoProgrammes);
        }
        tx.commit()?;
        Ok(kept)
    }

    /// The stations of a guide, without programmes: enough to pair channels with them.
    pub fn stations(&self, source: i64) -> Result<Guide> {
        let mut all = self.0.prepare_cached("SELECT name, names, icon FROM station WHERE source = ?1")?;
        let stations = all.query_map([source], |row| {
            Ok((row.get(0)?, Station { names: list(row, 1)?, icon: row.get(2)?, programmes: Vec::new() }))
        })?;
        Ok(Guide { stations: stations.collect::<rusqlite::Result<_>>()?, skipped: 0 })
    }

    /// What every station of a guide shows at `at`, by station.
    pub fn on_at(&self, source: i64, at: Timestamp) -> Result<HashMap<String, Programme>> {
        let mut some = self.0.prepare_cached(
            "SELECT p.start, p.stop, p.title, p.subtitle, p.about, p.categories, p.icon, s.name
             FROM programme AS p JOIN station AS s ON s.id = p.station
             WHERE s.source = ?1 AND p.start <= ?2 AND p.stop > ?2",
        )?;
        let rows = some.query_map(params![source, at.as_second()], |row| Ok((row.get(7)?, programme(row)?)))?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// What a station shows during `window`, in order.
    pub fn programmes(&self, source: i64, station: &str, window: Window) -> Result<Vec<Programme>> {
        let mut some = self.0.prepare_cached(
            "SELECT start, stop, title, subtitle, about, categories, icon FROM programme
             WHERE station = (SELECT id FROM station WHERE source = ?1 AND name = ?2) AND start < ?4 AND stop > ?3
             ORDER BY start",
        )?;
        let rows =
            some.query_map(params![source, station, window.from.as_second(), window.to.as_second()], programme)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Error::from)
    }
}

/// Puts what is hidden of a source in the place of what was.
fn put_hidden(tx: &Transaction, source: i64, hidden: &Hidden) -> Result<()> {
    for table in ["hidden_group", "hidden_channel", "seen_group"] {
        tx.execute(&format!("DELETE FROM {table} WHERE source = ?1"), [source])?;
    }
    let Rules { copies, guide, fresh } = hidden.rules;
    tx.execute("INSERT OR REPLACE INTO hidden_rule VALUES (?1, ?2, ?3, ?4)", params![source, copies, guide, fresh])?;
    {
        let mut group = tx.prepare("INSERT INTO hidden_group VALUES (?1, ?2)")?;
        for name in &hidden.groups {
            group.execute(params![source, name])?;
        }
        let mut channel = tx.prepare("INSERT INTO hidden_channel VALUES (?1, ?2, ?3, ?4, ?5)")?;
        for (key, word) in &hidden.channels {
            let word = match word {
                Word::Shown => 0,
                Word::Hidden => 1,
                Word::Always => 2,
            };
            channel.execute(params![source, key.name, key.guide, key.nth, word])?;
        }
        let mut seen = tx.prepare("INSERT INTO seen_group VALUES (?1, ?2)")?;
        for name in &hidden.seen {
            seen.execute(params![source, name])?;
        }
    }
    Ok(())
}

fn put_lists(tx: &Transaction, source: i64, lists: &[(Listed, Option<Arc<[Key]>>)]) -> Result<()> {
    for (list, keys) in lists {
        let (kind, list) = list.written();
        tx.execute("DELETE FROM placed WHERE source = ?1 AND kind = ?2 AND list = ?3", params![source, kind, list])?;
        let mut put = tx.prepare_cached("INSERT INTO placed VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
        for (place, key) in keys.iter().flat_map(|keys| keys.iter()).enumerate() {
            put.execute(params![source, kind, list, place as i64, key.name, key.guide, key.nth])?;
        }
    }
    Ok(())
}

type Written<'a> = (u8, &'a str, &'a str, bool, Option<&'a str>, Option<&'a str>);

/// A source, as its table has it.
fn written<'a>(name: &'a str, origin: &'a Origin) -> Result<Written<'a>> {
    let at = |place: &'a Place| match place {
        Place::File(path) => path.to_str().map(|path| (path, true)).ok_or(Error::BadAddress),
        Place::Web(address) => Ok((address.reveal(), false)),
    };
    Ok(match origin {
        Origin::Playlist(place) => at(place).map(|(place, file)| (0, name, place, file, None, None))?,
        Origin::Xtream(l) => (1, name, l.server.reveal(), false, Some(l.user.reveal()), Some(l.password.reveal())),
        Origin::Guide(place) => at(place).map(|(place, file)| (2, name, place, file, None, None))?,
    })
}

const ADD: &str = "INSERT INTO source (kind, name, place, file, user, password) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
/// What [`source`] reads.
const SOURCE: &str = "id, kind, name, place, file, user, password, etag, modified, refreshed";

fn source(row: &Row) -> rusqlite::Result<Source> {
    let secret = |i| row.get::<_, Option<String>>(i).map(|s| Address::new(s.unwrap_or_default()));
    let place = || -> rusqlite::Result<Place> {
        let place: String = row.get(3)?;
        Ok(if row.get(4)? { Place::File(PathBuf::from(place)) } else { Place::Web(Address::new(place)) })
    };
    let from = match row.get::<_, u8>(1)? {
        0 => Origin::Playlist(place()?),
        1 => Origin::Xtream(Login { server: secret(3)?, user: secret(5)?, password: secret(6)? }),
        _ => Origin::Guide(place()?),
    };
    Ok(Source {
        id: row.get(0)?,
        name: row.get(2)?,
        origin: from,
        version: Version { etag: row.get(7)?, modified: row.get(8)? },
        refreshed: row.get::<_, Option<i64>>(9)?.and_then(|s| Timestamp::from_second(s).ok()),
    })
}

fn programme(row: &Row) -> rusqlite::Result<Programme> {
    let time = |i| {
        Timestamp::from_second(row.get(i)?)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Integer, e.into()))
    };
    Ok(Programme {
        start: time(0)?,
        stop: time(1)?,
        title: row.get(2)?,
        subtitle: row.get(3)?,
        about: row.get(4)?,
        categories: list(row, 5)?,
        icon: row.get(6)?,
    })
}

/// The channels of a source in the place of the ones it had.
fn put_list(
    tx: &Transaction,
    source: i64,
    origin: Option<&Origin>,
    list: &Playlist,
    version: &Version,
) -> Result<usize> {
    if list.channels.is_empty() {
        return Err(Error::NoChannels);
    }
    stamp(tx, source, origin, version)?;
    tx.execute("DELETE FROM channel WHERE source = ?1", [source])?;
    {
        let mut put =
            tx.prepare("INSERT INTO channel VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)")?;
        for (place, c) in list.channels.iter().enumerate() {
            let headers: Vec<_> = c.headers.iter().map(|(name, value)| (name, value.reveal())).collect();
            put.execute(params![
                source,
                place as i64,
                c.name,
                c.address.reveal(),
                c.guide_id,
                c.guide_name,
                c.number,
                c.logo,
                json(&c.groups)?,
                c.shift_minutes,
                c.catchup.as_ref().map(|k| &k.kind),
                c.catchup.as_ref().and_then(|k| k.source.as_ref()).map(Address::reveal),
                c.catchup.as_ref().and_then(|k| k.days),
                json(&headers)?,
            ])?;
        }
    }
    Ok(list.channels.len())
}

fn guide_of(sql: &Connection, playlist: i64) -> Result<Option<Option<i64>>> {
    let mut find = sql.prepare_cached("SELECT guide FROM guide_of WHERE source = ?1")?;
    Ok(find.query_row([playlist], |row| row.get(0)).optional()?)
}

/// Whether a guide serves a playlist, `but` for one. Those of which nobody knows may use any.
fn is_used(sql: &Connection, guide: i64, but: Option<i64>) -> Result<bool> {
    let mut find = sql.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM source LEFT JOIN guide_of ON guide_of.source = source.id
         WHERE kind <> 2 AND source.id IS NOT ?2 AND (guide_of.source IS NULL OR guide = ?1))",
    )?;
    Ok(find.query_row(params![guide, but], |row| row.get(0))?)
}

fn drop_unused(tx: &Transaction, guide: Option<i64>) -> Result<()> {
    if let Some(guide) = guide
        && !is_used(tx, guide, None)?
    {
        tx.execute("DELETE FROM source WHERE id = ?1", [guide])?;
    }
    Ok(())
}

/// The name and the place of a source. What the server said was of the other place, and is forgotten.
fn put_source(sql: &Connection, id: i64, name: &str, origin: &Origin) -> Result<()> {
    let (kind, name, place, file, user, password) = written(name, origin)?;
    sql.execute(
        "UPDATE source SET kind = ?2, name = ?3, place = ?4, file = ?5, user = ?6, password = ?7,
         etag = NULL, modified = NULL WHERE id = ?1",
        params![id, kind, name, place, file, user, password],
    )?;
    Ok(())
}

/// Says that the copy of a source is of now. When the source is not at `origin` any more, or is not there, it is
/// [`Error::Gone`], and the transaction must not go on.
fn stamp(tx: &Transaction, id: i64, origin: Option<&Origin>, version: &Version) -> Result<()> {
    // Written before it is read: who reads first may have to give up the transaction to another writer.
    let known = tx
        .query_row(
            &format!("UPDATE source SET etag = ?2, modified = ?3, refreshed = ?4 WHERE id = ?1 RETURNING {SOURCE}"),
            params![id, version.etag, version.modified, Timestamp::now().as_second()],
            source,
        )
        .optional()?;
    match known {
        Some(now) if origin.is_none_or(|origin| *origin == now.origin) => Ok(()),
        _ => Err(Error::Gone),
    }
}

pub(crate) fn json(value: &impl serde::Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| Error::Unexpected)
}

pub(crate) fn list<T: serde::de::DeserializeOwned>(row: &Row, i: usize) -> rusqlite::Result<Vec<T>> {
    let Some(text) = row.get::<_, Option<String>>(i)? else { return Ok(Vec::new()) };
    serde_json::from_str(&text)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, e.into()))
}
