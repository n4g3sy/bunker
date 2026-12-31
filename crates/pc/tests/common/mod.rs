#![allow(clippy::unwrap_used)] // helpers of the tests
#![allow(dead_code, reason = "each test file uses some of them")]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use pc::{Index, Probe, Report, Video};
use tempfile::TempDir;

/// Folders of films, and a place apart for the index.
pub struct Disk {
    pub temp: TempDir,
    pub films: PathBuf,
    pub index: PathBuf,
    /// The files examined since the last look.
    probed: RefCell<Vec<PathBuf>>,
}

impl Disk {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let films = temp.path().join("films");
        fs::create_dir(&films).unwrap();
        let index = temp.path().join("data/index.json");
        Self { temp, films, index, probed: RefCell::default() }
    }

    pub fn open(&self) -> Index {
        Index::open(&self.index).unwrap()
    }

    /// Writes a file that was finished an hour ago, each with a date of its own.
    pub fn put(&self, path: &str, content: &str) -> PathBuf {
        let path = self.films.join(path);
        write(&path, content);
        path
    }

    /// A video: the content does not matter.
    pub fn video(&self, path: &str) -> PathBuf {
        self.put(path, "video")
    }

    pub fn scan(&self, index: &mut Index) -> Report {
        self.scan_folders(index, std::slice::from_ref(&self.films))
    }

    pub fn scan_folders(&self, index: &mut Index, folders: &[PathBuf]) -> Report {
        index.scan(folders, &|path| self.probe(path), &AtomicBool::new(false)).unwrap()
    }

    pub fn probe(&self, path: &Path) -> Option<Probe> {
        self.probed.borrow_mut().push(path.into());
        Some(Probe { minutes: 90.0 })
    }

    pub fn probed(&self) -> usize {
        self.probed.take().len()
    }

    /// The videos by their path below the folder of films.
    pub fn videos(&self, index: &Index) -> BTreeMap<String, Video> {
        let name = |p: &Path| p.strip_prefix(&self.films).unwrap_or(p).to_string_lossy().into_owned();
        index.videos().into_iter().map(|v| (name(&v.path), v)).collect()
    }
}

pub fn write(path: &Path, content: &str) {
    static AGE: AtomicU64 = AtomicU64::new(3600);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
    let age = Duration::from_secs(AGE.fetch_add(1, Ordering::Relaxed));
    File::options().write(true).open(path).unwrap().set_modified(SystemTime::now() - age).unwrap();
}

/// `Title (year)`, with ` S1E2` for an episode, or `?` when nobody knows.
pub fn says(video: &Video) -> String {
    let Some(identity) = &video.identity else { return "?".into() };
    let mut out = identity.work.title.clone();
    if let Some(year) = identity.work.year {
        out += &format!(" ({year})");
    }
    if let Some(e) = &identity.episode {
        out += &format!(" S{}E{}", e.season, e.number);
    }
    out
}
