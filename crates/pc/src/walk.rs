//! Reading folders: the videos, and the files that go with them. Read only.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub(crate) const VIDEOS: &[&str] =
    &["mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "wmv", "mpg", "mpeg", "ogv", "flv"];
pub(crate) const SUBTITLES: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup"];
pub(crate) const IMAGES: &[&str] = &["jpg", "jpeg", "png", "webp", "tbn"];
/// What downloaders call a file that is not whole, after its name or next to it.
pub(crate) const PARTIAL: &[&str] = &["part", "crdownload", "aria2", "!qb"];

/// What tells that a file changed, and what it keeps when it is renamed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub size: u64,
    pub secs: i64,
    pub nanos: u32,
}

impl Stamp {
    pub fn of(meta: &Metadata) -> Self {
        Self { size: meta.len(), secs: meta.mtime(), nanos: meta.mtime_nsec() as u32 }
    }

    pub fn read(path: &Path) -> Option<Self> {
        fs::metadata(path).ok().filter(Metadata::is_file).map(|m| Self::of(&m))
    }

    pub fn modified(&self) -> SystemTime {
        let secs = Duration::from_secs(self.secs.unsigned_abs());
        let whole = if self.secs < 0 { UNIX_EPOCH.checked_sub(secs) } else { UNIX_EPOCH.checked_add(secs) };
        let nanos = Duration::from_nanos(self.nanos.into());
        whole.and_then(|t| t.checked_add(nanos)).unwrap_or(UNIX_EPOCH)
    }
}

/// Files by their name in lower case, sorted so that those that start alike are together.
pub(crate) type Names = BTreeMap<String, PathBuf>;

#[derive(Debug)]
pub(crate) struct VideoFile {
    pub path: PathBuf,
    /// Name without extension, in lower case, to find what goes with it.
    pub key: String,
    pub stamp: Stamp,
}

#[derive(Debug, Default)]
pub(crate) struct Folder {
    pub videos: Vec<VideoFile>,
    /// Images, subtitles and NFOs.
    pub files: Names,
    /// Subtitles of a `Subs` folder inside this one.
    pub subs: Names,
}

#[derive(Debug, Default)]
pub(crate) struct Listing {
    pub folder: Folder,
    /// Folders to go into, and whether each is a link.
    pub inside: Vec<(PathBuf, bool)>,
    /// Links that lead nowhere for now, such as to an unplugged disk.
    pub broken: Vec<PathBuf>,
    pub empty: bool,
    pub partly_read: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Walk {
    pub folders: BTreeMap<PathBuf, Folder>,
    /// Chosen folders that are not there.
    pub missing: Vec<PathBuf>,
    pub broken: Vec<PathBuf>,
    pub unreadable: Vec<PathBuf>,
    /// Folders without a single entry.
    pub empty: BTreeSet<PathBuf>,
    /// Folders below a chosen one that are on another device than their parent: disks and shares mounted there.
    pub mounts: BTreeSet<PathBuf>,
    pub cancelled: bool,
}

pub(crate) fn walk(chosen: &[PathBuf], cancel: &AtomicBool) -> Walk {
    let mut walk = Walk::default();
    // Each folder to read, and the device of its parent.
    let mut queue: VecDeque<(PathBuf, Option<u64>)> = VecDeque::new();
    for root in chosen {
        match fs::metadata(root) {
            Ok(meta) if meta.is_dir() => queue.push_back((root.clone(), None)),
            Ok(_) => walk.missing.push(root.clone()),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => walk.unreadable.push(root.clone()),
            Err(_) => walk.missing.push(root.clone()),
        }
    }
    // Links wait until the real folders are done, so that a file keeps its real path. Each folder is read once:
    // that ends loops, and folders chosen inside one another.
    let mut links: VecDeque<(PathBuf, Option<u64>)> = VecDeque::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    while let Some((path, parent)) = queue.pop_front().or_else(|| links.pop_front()) {
        if cancel.load(Ordering::Relaxed) {
            walk.cancelled = true;
            break;
        }
        let mut device = None;
        let listing = fs::metadata(&path).and_then(|meta| {
            device = Some(meta.dev());
            let new = seen.insert((meta.dev(), meta.ino()));
            if new { list(&path, chosen.contains(&path)).map(Some) } else { Ok(None) }
        });
        if parent.is_some() && parent != device && device.is_some() {
            walk.mounts.insert(path.clone());
        }
        match listing {
            Ok(Some(listing)) => {
                for (inside, link) in listing.inside {
                    if link { links.push_back((inside, device)) } else { queue.push_back((inside, device)) }
                }
                walk.broken.extend(listing.broken);
                if listing.empty {
                    walk.empty.insert(path.clone());
                }
                if listing.partly_read {
                    walk.unreadable.push(path.clone());
                }
                walk.folders.insert(path, listing.folder);
            }
            Ok(None) => {}
            Err(error) => {
                log::warn!("cannot read {}: {error}", path.display());
                walk.unreadable.push(path);
            }
        }
    }
    walk
}

/// `chosen` says that the user chose this folder: it is not the folder of one film.
pub(crate) fn list(path: &Path, chosen: bool) -> std::io::Result<Listing> {
    let mut listing = Listing { empty: true, ..Listing::default() };
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        match entry {
            Ok(entry) => entries.push(entry),
            Err(_) => listing.partly_read = true,
        }
    }
    entries.sort_by_key(|e| e.file_name());
    listing.empty = entries.is_empty() && !listing.partly_read;
    let names: HashSet<String> = entries.iter().map(|e| lower(&e.file_name())).collect();

    let mut folders = Vec::new();
    for entry in entries {
        let name = lower(&entry.file_name());
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            listing.partly_read = true;
            continue;
        };
        let link = kind.is_symlink();
        let video = extension(&path).is_some_and(|e| VIDEOS.contains(&e.as_str()));
        // Asking for the size of every file would slow a large folder down for nothing.
        let meta = (link || video).then(|| fs::metadata(&path));
        let folder = match &meta {
            Some(Ok(meta)) => meta.is_dir(),
            Some(Err(_)) if link => {
                listing.broken.push(path);
                continue;
            }
            Some(Err(_)) => {
                listing.partly_read = true;
                continue;
            }
            None => kind.is_dir(),
        };
        if folder {
            folders.push((name, path, link));
        } else if let Some(Ok(meta)) = meta.filter(|_| video) {
            let key = stem(&name).to_owned();
            let unfinished = PARTIAL.iter().any(|p| names.contains(&format!("{name}.{p}")));
            if meta.is_file() && meta.len() > 0 && !unfinished && !is_extra(&key) {
                listing.folder.videos.push(VideoFile { path, key, stamp: Stamp::of(&meta) });
            }
        } else if is_sidecar(&path) {
            listing.folder.files.insert(name, path);
        }
    }

    // `Extras` and the like only mean that inside the folder of a film or of a series.
    let of_a_work =
        !listing.folder.videos.is_empty() || folders.iter().any(|f| crate::names::season_of(&f.0).is_some());
    for (name, path, link) in folders {
        let extras = match name.as_str() {
            "trailers" | "trailer" | "extras" | "featurettes" | "behind the scenes" | "deleted scenes" => true,
            // A folder of films may well be called like this.
            "interviews" | "scenes" | "shorts" | "other" | "bonus" => !chosen,
            _ => false,
        };
        if name == "sample" || name == "samples" || (extras && of_a_work) {
            continue;
        }
        if name == "subs" || name == "subtitles" {
            add_subtitles(&path, &mut listing.folder.subs);
        }
        listing.inside.push((path, link));
    }
    Ok(listing)
}

fn add_subtitles(path: &Path, subs: &mut Names) {
    let Ok(entries) = fs::read_dir(path) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = lower(&entry.file_name());
        if !name.starts_with('.') && extension(&path).is_some_and(|e| SUBTITLES.contains(&e.as_str())) {
            subs.insert(name, path);
        }
    }
}

fn is_sidecar(path: &Path) -> bool {
    extension(path).is_some_and(|e| {
        let e = e.as_str();
        e == "nfo" || IMAGES.contains(&e) || SUBTITLES.contains(&e)
    })
}

fn is_extra(key: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "-trailer",
        ".trailer",
        "_trailer",
        "-sample",
        ".sample",
        "_sample",
        "-behindthescenes",
        "-deleted",
        "-featurette",
        "-interview",
    ];
    matches!(key, "sample" | "trailer")
        || key.starts_with("sample-")
        || key.starts_with("sample_")
        || SUFFIXES.iter().any(|s| key.ends_with(s))
}

pub(crate) fn lower(name: &OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

pub(crate) fn extension(path: &Path) -> Option<String> {
    path.extension().map(lower)
}

pub(crate) fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// The subtitles of one video. `keys` are the videos of the folder: `film 2.srt` is not for `film`.
pub(crate) fn subtitles(folder: &Folder, keys: &HashSet<&str>, key: &str, alone: bool) -> Vec<PathBuf> {
    let belongs = |name: &str| {
        let base = stem(name);
        let Some(rest) = base.strip_prefix(key) else { return false };
        let separated = rest.is_empty() || rest.starts_with(['.', ' ', '-', '_']);
        let longer = base
            .match_indices(['.', ' ', '-', '_'])
            .map(|(at, _)| at)
            .chain([base.len()])
            .any(|at| at > key.len() && keys.contains(&base[..at]));
        separated && !longer
    };
    let mut found = Vec::new();
    for names in [&folder.files, &folder.subs] {
        let all = alone && std::ptr::eq(names, &folder.subs);
        let from = if all { "" } else { key };
        for (name, path) in names.range(from.to_owned()..).take_while(|(name, _)| name.starts_with(from)) {
            let kind = extension(path).unwrap_or_default();
            // A `.sub` that has an `.idx` is opened through it.
            let through = kind == "sub" && names.contains_key(&format!("{}.idx", stem(name)));
            if SUBTITLES.contains(&kind.as_str()) && !through && (all || belongs(name)) {
                found.push(path.clone());
            }
        }
    }
    found
}

/// The first of these images that the folder has.
pub(crate) fn image(folder: &Folder, names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(|name| IMAGES.iter().find_map(|e| folder.files.get(&format!("{name}.{e}")).cloned()))
}
/// How many videos a folder holds, in it and just below, up to `most`. For a folder that was not chosen: it is not read
/// further than that.
pub fn count_videos(folder: &Path, most: usize) -> usize {
    let mut found = 0;
    let mut waiting = vec![(folder.to_path_buf(), 0)];
    while let Some((folder, depth)) = waiting.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, kind) = (entry.path(), entry.file_type());
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if kind.as_ref().is_ok_and(|k| k.is_dir()) && depth < 2 {
                waiting.push((path, depth + 1));
            } else if extension(&path).is_some_and(|e| VIDEOS.contains(&e.as_str())) {
                found += 1;
                if found >= most {
                    return found;
                }
            }
        }
    }
    found
}
