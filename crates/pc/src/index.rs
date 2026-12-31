//! What is known of the videos, and the two files it is kept in.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::names::{self, Place, season_of};
use crate::nfo::{self, Nfo, Root};
use crate::tmdb::{Answer, Lookup};
use crate::walk::{self, Folder, Stamp, VideoFile};
use crate::{Artwork, Episode, Error, Identity, Kind, Probe, Source, Video, Work};

const VERSION: u32 = 1;
/// A file written to this recently may still be growing: it is looked at twice.
const FRESH: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_secs(2);

/// The outcome of a scan.
#[derive(Debug, Default)]
pub struct Report {
    /// Chosen folders that are not there. Their videos are kept, marked absent.
    pub missing: Vec<PathBuf>,
    /// Folders that could not be read. Same.
    pub unreadable: Vec<PathBuf>,
    /// Still being written, so not examined: a later scan will.
    pub unsettled: Vec<PathBuf>,
    /// Stopped before the end: what was examined is kept, nothing was forgotten.
    pub cancelled: bool,
}

pub struct Index {
    path: PathBuf,
    matches_path: PathBuf,
    folders: Vec<PathBuf>,
    /// Mount points seen below the folders: an unplugged disk may leave nothing of them.
    mounts: BTreeSet<PathBuf>,
    videos: BTreeMap<PathBuf, Entry>,
    answers: BTreeMap<String, Cached>,
    matches: BTreeMap<PathBuf, Match>,
}

impl Index {
    /// Opens the index kept at `path`. An unreadable index starts again from empty; hand matches are in a file of
    /// their own, which is set aside and never written over when it cannot be understood.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, Error> {
        let path = path.into();
        let mut matches_path = OsString::from(&path);
        matches_path.push(".matches");
        let matches_path = PathBuf::from(matches_path);

        let matches = match fs::read(&matches_path) {
            Ok(bytes) => match parse::<Matches>(&bytes) {
                Some(file) => file.matches,
                None => {
                    set_aside(&matches_path)?;
                    Vec::new()
                }
            },
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(source) => return Err(Error::Io { path: matches_path, source }),
        };
        let data = match fs::read(&path) {
            Ok(bytes) => parse::<Data>(&bytes).unwrap_or_else(|| {
                log::warn!("the index of this PC is unreadable, starting again");
                Data::default()
            }),
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    log::warn!("cannot read {}: {e}", path.display());
                }
                Data::default()
            }
        };
        Ok(Self {
            path,
            matches_path,
            folders: data.folders.into_iter().map(|p| p.0).collect(),
            mounts: data.mounts.into_iter().map(|p| p.0).collect(),
            videos: data.videos.into_iter().map(|e| (e.path.0.clone(), e)).collect(),
            answers: data.answers,
            matches: matches.into_iter().map(|m| (m.path.0.clone(), m)).collect(),
        })
    }

    /// Brings the index up to date with these folders, which replace the ones of the last scan. Blocks.
    /// `probe` is only called for files that are new or changed.
    pub fn scan(
        &mut self,
        folders: &[PathBuf],
        probe: &dyn Fn(&Path) -> Option<Probe>,
        cancel: &AtomicBool,
    ) -> Result<Report, Error> {
        let walk = walk::walk(folders, cancel);
        let mut report = Report { cancelled: walk.cancelled, ..Report::default() };
        if walk.cancelled {
            return Ok(report);
        }
        report.missing = walk.missing;
        report.unreadable = walk.unreadable;
        // What an unplugged disk leaves behind: a chosen folder or a mount point that is empty, or a mount point that
        // is gone. A folder the user emptied or removed elsewhere is forgotten.
        let emptied = walk.empty.iter().filter(|p| folders.contains(p) || self.mounts.contains(*p));
        let gone = self.mounts.iter().filter(|m| !m.exists() && folders.iter().any(|f| m.starts_with(f)));
        let unplugged: BTreeSet<&PathBuf> =
            emptied.chain(gone).filter(|root| self.videos.keys().any(|p| p.starts_with(root))).collect();
        // Parents come first: what is inside a missing folder is not named again.
        for root in unplugged {
            if !report.missing.iter().any(|p| root.starts_with(p)) {
                report.missing.push(root.clone());
            }
        }
        let mut mounts = walk.mounts;
        mounts.extend(self.mounts.iter().filter(|m| report.missing.iter().any(|p| m.starts_with(p))).cloned());

        let found: HashSet<&Path> = walk.folders.values().flat_map(|f| &f.videos).map(|v| v.path.as_path()).collect();
        // A link into an unplugged disk keeps what it led to, like a chosen folder that is not there.
        let protected: Vec<&PathBuf> = report.missing.iter().chain(&report.unreadable).chain(&walk.broken).collect();
        let is_protected = |path: &Path| protected.iter().any(|p| path.starts_with(p));

        // What a renamed file takes with it: its duration and the date it was added.
        let moved: HashMap<Stamp, (Option<f32>, u64)> = self
            .videos
            .values()
            .filter(|e| !found.contains(e.path.0.as_path()))
            .map(|e| (e.stamp, (e.minutes, e.added)))
            .collect();
        let known = |video: &VideoFile| match self.videos.get(&video.path) {
            Some(e) if e.stamp == video.stamp => Some((e.minutes, e.added)),
            Some(_) => None,
            None => moved.get(&video.stamp).copied(),
        };

        let new: Vec<&VideoFile> =
            walk.folders.values().flat_map(|f| &f.videos).filter(|v| known(v).is_none()).collect();
        let unsettled = still_growing(&new, cancel);
        let mut probed: HashMap<&Path, (Option<f32>, u64)> = HashMap::new();
        for video in new {
            if cancel.load(Ordering::Relaxed) {
                report.cancelled = true;
                break;
            }
            if unsettled.contains(video.path.as_path()) {
                continue;
            }
            let added = self.videos.get(&video.path).map_or_else(now, |e| e.added);
            let minutes = probe(&video.path).map(|p| p.minutes);
            probed.insert(&video.path, (minutes, added));
        }

        let chosen: HashSet<&Path> = folders.iter().map(PathBuf::as_path).collect();
        let mut videos: BTreeMap<PathBuf, Entry> = BTreeMap::new();
        let mut shows = Shows::default();
        for (dir, folder) in &walk.folders {
            let keys: HashSet<&str> = folder.videos.iter().map(|v| v.key.as_str()).collect();
            for video in &folder.videos {
                let Some((minutes, added)) = probed.get(video.path.as_path()).copied().or_else(|| known(video)) else {
                    // Not examined yet: what was known stays.
                    if let Some(old) = self.videos.get(&video.path) {
                        videos.insert(video.path.clone(), old.clone());
                    }
                    continue;
                };
                let context = Context {
                    dir,
                    folder,
                    keys: &keys,
                    series: series_folder(dir, &chosen).map(|s| (s, walk.folders.get(s))),
                    chosen: chosen.contains(dir.as_path()),
                };
                let cache = self.videos.get(&video.path).and_then(|e| e.nfo.as_ref());
                let entry = describe(video, &context, &mut shows, cache, minutes, added);
                videos.insert(video.path.clone(), entry);
            }
        }
        report.unsettled = unsettled.iter().map(|p| p.to_path_buf()).collect();
        report.unsettled.sort();

        for (path, old) in &self.videos {
            if videos.contains_key(path) {
                continue;
            }
            if report.cancelled {
                videos.insert(path.clone(), old.clone());
            } else if is_protected(path) {
                videos.insert(path.clone(), Entry { absent: true, ..old.clone() });
            }
        }
        let followed = !report.cancelled && follow(&mut self.matches, &videos, &self.videos, &is_protected);

        self.videos = videos;
        self.folders = folders.to_vec();
        self.mounts = mounts;
        self.save()?;
        if followed {
            self.save_matches()?;
        }
        Ok(report)
    }

    /// Every video, in the order of the paths.
    pub fn videos(&self) -> Vec<Video> {
        self.videos.values().map(|e| self.present(e, self.matches.get(&e.path.0))).collect()
    }

    /// One file, opened from the file manager or dropped on the window, without taking its folder in. Blocks.
    pub fn describe(&self, path: &Path, probe: &dyn Fn(&Path) -> Option<Probe>) -> Result<Video, Error> {
        let path = &absolute(path);
        let meta = fs::metadata(path).map_err(|source| Error::Io { path: path.into(), source })?;
        if !meta.is_file() {
            return Err(Error::NotAFile(path.into()));
        }
        let name = path.file_name().map(walk::lower).unwrap_or_default();
        let video = VideoFile { path: path.into(), key: walk::stem(&name).to_owned(), stamp: Stamp::of(&meta) };
        let dir = path.parent().unwrap_or(Path::new("/"));
        let chosen: HashSet<&Path> = self.folders.iter().map(PathBuf::as_path).collect();
        let list = |dir: &Path| walk::list(dir, chosen.contains(dir)).map(|l| l.folder).unwrap_or_default();
        let folder = list(dir);
        let mut keys: HashSet<&str> = folder.videos.iter().map(|v| v.key.as_str()).collect();
        keys.insert(&video.key);
        let series = series_folder(dir, &chosen);
        let above = series.filter(|s| *s != dir).map(list);
        let context = Context {
            dir,
            folder: &folder,
            keys: &keys,
            series: series.map(|s| (s, above.as_ref().or(Some(&folder)))),
            chosen: chosen.contains(dir),
        };

        let old = self.videos.get(path).filter(|e| e.stamp == video.stamp);
        let (minutes, added) = match old {
            Some(e) => (e.minutes, e.added),
            None => (probe(path).map(|p| p.minutes), now()),
        };
        let entry = describe(&video, &context, &mut Shows::default(), None, minutes, added);
        let renamed = || self.matches.values().find(|m| m.stamp == video.stamp && !m.path.0.exists());
        Ok(self.present(&entry, self.matches.get(path).or_else(renamed)))
    }

    /// Says what a file is, over everything else. Kept until removed, and follows the file when it is renamed.
    pub fn set_match(&mut self, path: &Path, mut work: Work) -> Result<(), Error> {
        work.title = work.title.trim().to_owned();
        if work.title.is_empty() {
            return Err(Error::NoTitle);
        }
        let path = &absolute(path);
        let stamp = Stamp::read(path)
            .or_else(|| self.videos.get(path).map(|e| e.stamp))
            .ok_or_else(|| Error::NotAFile(path.into()))?;
        self.matches.insert(path.into(), Match { path: RawPath(path.into()), stamp, work });
        self.save_matches()
    }

    pub fn remove_match(&mut self, path: &Path) -> Result<(), Error> {
        match self.matches.remove(&absolute(path)) {
            Some(_) => self.save_matches(),
            None => Ok(()),
        }
    }

    /// What TMDB has not yet been asked, or was asked in another language.
    pub fn lookups(&self, language: &str) -> Vec<Lookup> {
        let mut lookups = BTreeMap::new();
        for (path, entry) in &self.videos {
            let (work, by) = chosen_work(entry, self.matches.get(path));
            if let Some(lookup) = Lookup::of(&work, by)
                && self.answers.get(lookup.key()).is_none_or(|c| c.language != language)
            {
                lookups.insert(lookup.key().to_owned(), lookup);
            }
        }
        lookups.into_values().collect()
    }

    /// Keeps answers of TMDB and writes the index once: give them by the handful.
    pub fn record(&mut self, answers: impl IntoIterator<Item = Answer>) -> Result<(), Error> {
        for Answer { key, language, work } in answers {
            self.answers.insert(key, Cached { language, work });
        }
        self.save()
    }

    fn present(&self, entry: &Entry, hand: Option<&Match>) -> Video {
        let (mut work, by) = chosen_work(entry, hand);
        if let Some(lookup) = Lookup::of(&work, by)
            && let Some(found) = self.answers.get(lookup.key()).and_then(|c| c.work.as_ref())
        {
            // A title read in a name is a guess; the one of TMDB is better. What a person wrote stays.
            complete(&mut work, found, matches!(by, Source::Name | Source::Id));
        }
        let episode = entry.episode.clone().filter(|_| work.kind == Kind::Series);
        let known = by == Source::Hand || work.kind == Kind::Film || episode.is_some();
        let identity = (known && !work.title.is_empty()).then_some(Identity { work, episode, by });
        let path = |p: &Option<RawPath>| p.as_ref().map(|p| p.0.clone());
        Video {
            path: entry.path.0.clone(),
            size: entry.stamp.size,
            modified: entry.stamp.modified(),
            added: UNIX_EPOCH + Duration::from_secs(entry.added),
            minutes: entry.minutes,
            subtitles: entry.subtitles.iter().map(|p| p.0.clone()).collect(),
            artwork: Artwork {
                poster: path(&entry.poster),
                backdrop: path(&entry.backdrop),
                thumb: path(&entry.thumb),
            },
            identity,
            absent: entry.absent,
        }
    }

    fn save(&self) -> Result<(), Error> {
        let data = Borrowed {
            version: VERSION,
            folders: self.folders.iter().cloned().map(RawPath).collect(),
            mounts: self.mounts.iter().cloned().map(RawPath).collect(),
            videos: self.videos.values().collect(),
            answers: &self.answers,
        };
        write(&self.path, &data)
    }

    fn save_matches(&self) -> Result<(), Error> {
        write(&self.matches_path, &Matches { version: VERSION, matches: self.matches.values().cloned().collect() })
    }
}

/// The command line may give a path relative to the current folder.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.into())
}

fn chosen_work(entry: &Entry, hand: Option<&Match>) -> (Work, Source) {
    match hand {
        Some(m) => (m.work.clone(), Source::Hand),
        None => (entry.work.clone(), entry.by),
    }
}

fn complete(work: &mut Work, found: &Work, replace: bool) {
    if (replace && !found.title.is_empty()) || work.title.is_empty() {
        work.title.clone_from(&found.title);
        work.year = found.year.or(work.year);
    }
    work.year = work.year.or(found.year);
    work.tmdb = work.tmdb.or(found.tmdb);
    work.imdb = work.imdb.take().or_else(|| found.imdb.clone());
    work.runtime = work.runtime.or(found.runtime);
    work.poster = work.poster.take().or_else(|| found.poster.clone());
    work.backdrop = work.backdrop.take().or_else(|| found.backdrop.clone());
    if work.overview.is_empty() {
        work.overview.clone_from(&found.overview);
    }
    if work.director.is_empty() {
        work.director.clone_from(&found.director);
    }
}

/// Moves hand matches after the files that were renamed. A match follows the one file that has its size and date,
/// when that file is no longer where it was.
fn follow(
    matches: &mut BTreeMap<PathBuf, Match>,
    videos: &BTreeMap<PathBuf, Entry>,
    before: &BTreeMap<PathBuf, Entry>,
    is_protected: &dyn Fn(&Path) -> bool,
) -> bool {
    let here = |path: &Path| videos.get(path).filter(|e| !e.absent);
    let settled: BTreeSet<PathBuf> = matches
        .values()
        .filter(|m| here(&m.path.0).is_some_and(|e| e.stamp == m.stamp))
        .map(|m| m.path.0.clone())
        .collect();
    let mut moves = Vec::new();
    let mut changed = false;
    let mut taken = settled.clone();
    for (path, m) in matches.iter() {
        if settled.contains(path) || is_protected(path) {
            continue;
        }
        let same: Vec<&PathBuf> = videos
            .iter()
            .filter(|(p, e)| !e.absent && e.stamp == m.stamp && !taken.contains(*p))
            .map(|(p, _)| p)
            .collect();
        let new: Vec<&PathBuf> = same.iter().copied().filter(|p| !before.contains_key(*p)).collect();
        let target = match (new.as_slice(), same.as_slice()) {
            ([one], _) | (_, [one]) => Some((*one).clone()),
            _ => None,
        };
        // A file that is still at its path, only not listed, keeps its match.
        if let Some(target) = target.filter(|_| here(path).is_some() || !path.exists()) {
            taken.insert(target.clone());
            moves.push((path.clone(), target));
        }
    }
    let mut lifted: Vec<(PathBuf, Match)> = Vec::new();
    for (from, to) in moves {
        if let Some(mut m) = matches.remove(&from) {
            m.path = RawPath(to.clone());
            lifted.push((to, m));
        }
    }
    changed |= !lifted.is_empty();
    matches.extend(lifted);
    // Another file of the same name, such as a better copy: the match is for that name.
    for (path, m) in matches.iter_mut() {
        if let Some(entry) = here(path).filter(|e| e.stamp != m.stamp) {
            m.stamp = entry.stamp;
            changed = true;
        }
    }
    changed
}

/// The folder that stands for a series: the one of the file, or the one above a season.
fn series_folder<'a>(dir: &'a Path, chosen: &HashSet<&Path>) -> Option<&'a Path> {
    let name = dir.file_name()?.to_string_lossy();
    if season_of(&name).is_some() {
        return dir.parent();
    }
    // Images in a chosen folder are not those of whatever series lies loose in it.
    (!chosen.contains(dir)).then_some(dir)
}

struct Context<'a> {
    dir: &'a Path,
    folder: &'a Folder,
    keys: &'a HashSet<&'a str>,
    series: Option<(&'a Path, Option<&'a Folder>)>,
    /// `dir` is one the user chose.
    chosen: bool,
}

/// `tvshow.nfo` is read once for all the episodes.
#[derive(Default)]
struct Shows(HashMap<PathBuf, Nfo>);

impl Shows {
    fn read(&mut self, folder: &Folder) -> Option<Nfo> {
        let path = folder.files.get("tvshow.nfo")?;
        if let Some(nfo) = self.0.get(path) {
            return Some(nfo.clone());
        }
        let nfo = nfo::read(path)?;
        self.0.insert(path.clone(), nfo.clone());
        Some(nfo)
    }
}

fn describe(
    video: &VideoFile,
    context: &Context<'_>,
    shows: &mut Shows,
    cache: Option<&NfoCache>,
    minutes: Option<f32>,
    added: u64,
) -> Entry {
    let Context { dir, folder, keys, series, chosen } = *context;
    let alone = folder.videos.len() <= 1;
    let stem = video.path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let folder_name = name(dir).filter(|_| !chosen);
    let above = dir.parent().and_then(name);
    let guess = names::guess(Place { stem: &stem, folder: folder_name.as_deref(), above: above.as_deref(), alone });

    // Parsed again only when the NFO itself changed.
    let mut own_cache = None;
    let own_name = format!("{}.nfo", video.key);
    let own_path = folder.files.get(&own_name).or_else(|| folder.files.get("movie.nfo").filter(|_| alone));
    let own = own_path.and_then(|path| {
        let stamp = Stamp::read(path)?;
        let cached = cache.filter(|c| c.path.0 == *path && c.stamp == stamp);
        let nfo = cached.map(|c| c.nfo.clone()).or_else(|| nfo::read(path))?;
        own_cache = Some(NfoCache { path: RawPath(path.clone()), stamp, nfo: nfo.clone() });
        Some(nfo)
    });
    let show = series.and_then(|(_, folder)| folder).and_then(|f| shows.read(f));

    let mut work = guess.work;
    let mut episode = guess.episode;
    let mut by = if work.tmdb.is_some() || work.imdb.is_some() { Source::Id } else { Source::Name };
    let in_series =
        work.kind == Kind::Series || show.is_some() || own.as_ref().is_some_and(|n| n.root == Root::Episode);
    let about_work = if in_series {
        work.kind = Kind::Series;
        if let Some(own) = own.as_ref().filter(|n| n.root == Root::Episode) {
            episode = episode_of(own, episode.take());
            if work.title.is_empty() && !own.showtitle.is_empty() {
                work.title.clone_from(&own.showtitle);
                by = Source::Nfo;
            }
        }
        show.as_ref()
    } else {
        // The identifiers of a series are not those of a film.
        own.as_ref().filter(|n| n.root != Root::Show)
    };
    if let Some(nfo) = about_work {
        let identified = nfo.tmdb.is_some() || nfo.imdb.is_some();
        work.tmdb = nfo.tmdb.or(work.tmdb);
        work.imdb = nfo.imdb.clone().or(work.imdb);
        if !nfo.title.is_empty() {
            by = Source::Nfo;
            work.title.clone_from(&nfo.title);
            work.year = nfo.year.or(work.year);
            work.overview.clone_from(&nfo.plot);
            work.director.clone_from(&nfo.director);
            work.runtime = nfo.runtime;
        } else if identified {
            by = Source::Id;
        }
    }

    let keyed = |suffix: &str| format!("{}{suffix}", video.key);
    let image = |folder: &Folder, names: &[&str]| walk::image(folder, names);
    let thumb = image(folder, &[&keyed("-thumb")]);
    let (poster, backdrop, thumb) = if in_series {
        let shared = series.and_then(|(path, f)| Some((path, f?)));
        let numbered = episode.as_ref().map(|e| format!("season{:02}-poster", e.season));
        let of_season = || {
            let season = shared.filter(|(path, _)| *path != dir);
            season.and_then(|_| image(folder, &["poster", "folder"]))
        };
        let of_series = |names: &[&str]| shared.and_then(|(_, f)| image(f, names));
        (
            of_season()
                .or_else(|| numbered.and_then(|n| of_series(&[&n])))
                .or_else(|| of_series(&["poster", "folder", "cover"])),
            of_series(&["fanart", "backdrop"]),
            thumb.or_else(|| image(folder, &[&video.key])),
        )
    } else {
        // `poster.jpg` in a folder of many films is none of theirs.
        let general = |names: &[&str]| image(folder, names).filter(|_| alone && !chosen);
        (
            image(folder, &[&keyed("-poster")])
                .or_else(|| general(&["poster", "folder", "cover", "movie"]))
                .or_else(|| image(folder, &[&video.key])),
            image(folder, &[&keyed("-fanart"), &keyed("-backdrop")]).or_else(|| general(&["fanart", "backdrop"])),
            thumb,
        )
    };

    Entry {
        path: RawPath(video.path.clone()),
        stamp: video.stamp,
        added,
        minutes,
        subtitles: walk::subtitles(folder, keys, &video.key, alone).into_iter().map(RawPath).collect(),
        poster: poster.map(RawPath),
        backdrop: backdrop.map(RawPath),
        thumb: thumb.map(RawPath),
        nfo: own_cache,
        work,
        episode,
        by,
        absent: false,
    }
}

/// The NFO of an episode over what its name said.
fn episode_of(nfo: &Nfo, named: Option<Episode>) -> Option<Episode> {
    let known = named.clone().unwrap_or_default();
    let season = nfo.season.or(named.as_ref().map(|e| e.season))?;
    let number = nfo.episode.or(named.as_ref().map(|e| e.number))?;
    let title = if nfo.title.is_empty() { known.title } else { nfo.title.clone() };
    Some(Episode { season, number, last: nfo.last.or(known.last), title, overview: nfo.plot.clone() })
}

/// The files written to recently that are still changing.
fn still_growing<'a>(new: &[&'a VideoFile], cancel: &AtomicBool) -> HashSet<&'a Path> {
    let fresh = |v: &&&VideoFile| v.stamp.modified().elapsed().map_or(true, |age| age < FRESH);
    let recent: Vec<&&VideoFile> = new.iter().filter(fresh).collect();
    if recent.is_empty() {
        return HashSet::new();
    }
    let mut waited = Duration::ZERO;
    let slice = Duration::from_millis(100);
    while waited < SETTLE && !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(slice);
        waited += slice;
    }
    let changed = recent.into_iter().filter(|v| Stamp::read(&v.path) != Some(v.stamp));
    changed.map(|v| v.path.as_path()).collect()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn parse<T: DeserializeOwned + Versioned>(bytes: &[u8]) -> Option<T> {
    serde_json::from_slice::<T>(bytes).ok().filter(|data| data.version() == VERSION)
}

fn set_aside(path: &Path) -> Result<(), Error> {
    let mut aside = OsString::from(path);
    aside.push(format!(".unreadable-{}", now()));
    log::warn!("the hand matches are unreadable, kept as {}", Path::new(&aside).display());
    fs::rename(path, aside).map_err(|source| Error::Io { path: path.into(), source })
}

/// Whole or not at all: a temporary file beside it, then a rename.
fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), Error> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let failed = |source| Error::Io { path: path.into(), source };
    let bytes = serde_json::to_vec(value).map_err(|e| failed(e.into()))?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    let mut temporary = OsString::from(path);
    temporary.push(format!(".{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let written = File::create_new(&temporary)
        .and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    written.map_err(|source| {
        // Best effort: the failure to report is the first one.
        let _ = fs::remove_file(&temporary);
        failed(source)
    })
}

/// A path as it is, also when it is not UTF-8.
#[derive(Clone, Debug)]
struct RawPath(PathBuf);

impl Serialize for RawPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0.to_str() {
            Some(text) => serializer.serialize_str(text),
            None => serializer.collect_seq(self.0.as_os_str().as_bytes()),
        }
    }
}

impl<'de> Deserialize<'de> for RawPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            Text(String),
            Bytes(Vec<u8>),
        }
        Ok(Self(match Either::deserialize(deserializer)? {
            Either::Text(text) => text.into(),
            Either::Bytes(bytes) => OsString::from_vec(bytes).into(),
        }))
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct NfoCache {
    path: RawPath,
    stamp: Stamp,
    nfo: Nfo,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    path: RawPath,
    stamp: Stamp,
    added: u64,
    minutes: Option<f32>,
    subtitles: Vec<RawPath>,
    poster: Option<RawPath>,
    backdrop: Option<RawPath>,
    thumb: Option<RawPath>,
    nfo: Option<NfoCache>,
    /// What the files say. TMDB and hand matches are laid over it when read.
    work: Work,
    episode: Option<Episode>,
    by: Source,
    absent: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Cached {
    language: String,
    work: Option<Work>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Match {
    path: RawPath,
    stamp: Stamp,
    work: Work,
}

trait Versioned {
    fn version(&self) -> u32;
}

#[derive(Default, Deserialize)]
struct Data {
    version: u32,
    folders: Vec<RawPath>,
    mounts: Vec<RawPath>,
    videos: Vec<Entry>,
    answers: BTreeMap<String, Cached>,
}

/// [`Data`] as it is written, without copying the index.
#[derive(Serialize)]
struct Borrowed<'a> {
    version: u32,
    folders: Vec<RawPath>,
    mounts: Vec<RawPath>,
    videos: Vec<&'a Entry>,
    answers: &'a BTreeMap<String, Cached>,
}

#[derive(Serialize, Deserialize)]
struct Matches {
    version: u32,
    matches: Vec<Match>,
}

impl Versioned for Data {
    fn version(&self) -> u32 {
        self.version
    }
}

impl Versioned for Matches {
    fn version(&self) -> u32 {
        self.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real mount cannot be made in a test: the index is told that this folder was one.
    #[test]
    fn a_disk_unplugged_below_a_chosen_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("films");
        let disk = root.join("disk");
        let film = disk.join("Sintel (2010).mkv");
        fs::create_dir_all(&disk).unwrap();
        // Without the disk, the chosen folder is still not empty.
        fs::write(root.join("notes.txt"), "x").unwrap();
        let mut index = Index::open(temp.path().join("index")).unwrap();
        let mut scan = |mounted: bool| {
            if mounted {
                index.mounts.insert(disk.clone());
            }
            let report = index.scan(std::slice::from_ref(&root), &|_| None, &AtomicBool::new(false)).unwrap();
            (report.missing, index.videos().iter().map(|v| v.absent).collect::<Vec<_>>())
        };

        fs::write(&film, "film").unwrap();
        File::options().write(true).open(&film).unwrap().set_modified(UNIX_EPOCH).unwrap();
        assert_eq!(scan(false), (vec![], vec![false]));

        // The mount point stays, empty.
        fs::remove_file(&film).unwrap();
        assert_eq!(scan(true), (vec![disk.clone()], vec![true]));

        // It goes away with the disk, and stays known until the disk comes back.
        fs::remove_dir(&disk).unwrap();
        assert_eq!(scan(false), (vec![disk.clone()], vec![true]));
        assert_eq!(scan(false), (vec![disk.clone()], vec![true]));
    }
}
