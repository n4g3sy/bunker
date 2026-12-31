//! Copies of the server's films kept on this PC, to watch without it. The table says what the user wants, and this
//! brings the files, one at a time. A cut costs nothing: the rest of the file is asked for later.
//!
//! Only files made here are deleted, by name, in a folder that belongs to the app.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{OptionalExtension, Row, params};
use silo::downloads::{Device, limited};
use silo::types::DownloadEntry;
use silo::{Client, Error};
use tokio::io::AsyncWriteExt;
use tokio::sync::Notify;

use crate::db::{self, Db};
use crate::sync;

/// Every file of a copy starts with this.
const NAME: &str = "film.";
const PART: &str = "film.part";
/// Left free on the disk.
const SPARE: u64 = 2 << 30;
const BUFFER: usize = 1 << 20;
/// Between two looks at what the user wants, and two signs of life, during a transfer.
const TICK: Duration = Duration::from_millis(500);
/// The server may take a copy back: looked at this often.
const ROUND: Duration = Duration::from_secs(3600);
const OFFLINE: Duration = Duration::from_secs(30);
const PREPARING: Duration = Duration::from_secs(10);
const FULL: Duration = Duration::from_secs(300);

/// A film or an episode to keep.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub id: String,
    /// The film again, or the series.
    pub title: String,
    pub episode: Option<(u32, u32)>,
}

/// Why a copy does not come for now. It is tried again by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Not enough room on the disk.
    Space,
    /// The server limits how much is downloaded.
    Limit,
    /// The server makes the file.
    Preparing,
    Refused,
    /// The transfer was cut, or the disk does not take it.
    Stopped,
}

impl Trouble {
    const ALL: [(Self, &str); 5] = [
        (Self::Space, "space"),
        (Self::Limit, "limit"),
        (Self::Preparing, "preparing"),
        (Self::Refused, "refused"),
        (Self::Stopped, "stopped"),
    ];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|t| t.0 == self).map_or("", |t| t.1)
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|t| t.1 == name).map(|t| t.0)
    }
}

/// A copy, whole or on its way.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub id: String,
    pub title: String,
    pub episode: Option<(u32, u32)>,
    /// Bytes: 0 until the server says how much.
    pub size: u64,
    pub done: u64,
    /// The file, once it is whole.
    pub path: Option<PathBuf>,
    pub trouble: Option<Trouble>,
}

/// What the work needs of a row.
#[derive(Clone)]
struct Job {
    id: String,
    title: String,
    episode: bool,
    folder: PathBuf,
    entry: Option<String>,
    revision: u64,
    version: Option<String>,
}

fn job(row: &Row) -> rusqlite::Result<Job> {
    Ok(Job {
        id: row.get(0)?,
        title: row.get(1)?,
        episode: row.get::<_, Option<u32>>(2)?.is_some(),
        folder: row.get::<_, String>(3)?.into(),
        entry: row.get(4)?,
        revision: row.get(5)?,
        version: row.get(6)?,
    })
}

const JOB: &str = "SELECT id, title, season, folder, entry, revision, version FROM kept";

/// Whether this file has the name of a copy: its subtitles are then the files next to it.
pub fn is_copy(file: &Path) -> bool {
    file.file_name().is_some_and(|name| name.to_string_lossy().starts_with(NAME))
}

/// Deletes what was made here in a folder, and the folder if nothing else is in it.
fn clear(folder: &Path) {
    let Ok(files) = std::fs::read_dir(folder) else { return };
    for file in files.flatten() {
        if file.file_name().to_string_lossy().starts_with(NAME)
            && let Err(error) = std::fs::remove_file(file.path())
        {
            log::warn!("a copy cannot be deleted: {error}");
        }
    }
    _ = std::fs::remove_dir(folder);
}

fn now() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

impl Db {
    /// Remembers to keep these, under `dir`. Those that are kept already stay as they are.
    pub fn keep(&self, dir: &Path, wanted: &[Wanted]) -> db::Result<()> {
        self.write(|tx| {
            for w in wanted {
                let name: String = w.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
                let folder = dir.join(name).to_string_lossy().into_owned();
                let (season, number) = w.episode.unzip();
                tx.execute(
                    "INSERT INTO kept (id, title, season, number, folder, since) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT DO UPDATE SET state = 0, trouble = NULL WHERE state = 2",
                    params![w.id, w.title, season, number, folder, now()],
                )?;
            }
            Ok(())
        })
    }

    /// Deletes copies. The server is told when it can be.
    pub fn unkeep(&self, ids: &[String]) -> db::Result<()> {
        let mut folders = Vec::new();
        self.write(|tx| {
            for id in ids {
                let folder: Option<String> =
                    tx.query_row("SELECT folder FROM kept WHERE id = ?1", [id], |row| row.get(0)).optional()?;
                folders.extend(folder);
                tx.execute(
                    "UPDATE kept SET state = 2, path = NULL, size = 0, version = NULL, told = 0, trouble = NULL
                     WHERE id = ?1",
                    [id],
                )?;
            }
            Ok(())
        })?;
        folders.iter().for_each(|folder| clear(Path::new(folder)));
        Ok(())
    }

    /// The copies, in the order they were asked for.
    pub fn kept(&self) -> db::Result<Vec<Kept>> {
        let sql = self.sql();
        let mut all = sql.prepare(
            "SELECT id, title, season, number, size, path, trouble, folder FROM kept WHERE state < 2
             ORDER BY since, title, season, number",
        )?;
        let rows = all.query_map([], |row| {
            let path = row.get::<_, Option<String>>(5)?.map(PathBuf::from);
            let size: u64 = row.get(4)?;
            // The file itself says how much of it there is.
            let part = Path::new(&row.get::<_, String>(7)?).join(PART);
            let done = if path.is_some() { size } else { part.metadata().map_or(0, |m| m.len()) };
            Ok(Kept {
                id: row.get(0)?,
                title: row.get(1)?,
                episode: row.get::<_, Option<u32>>(2)?.zip(row.get(3)?),
                size,
                done,
                path,
                trouble: row.get::<_, Option<String>>(6)?.as_deref().and_then(Trouble::named),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn jobs(&self, which: &str) -> db::Result<Vec<Job>> {
        let sql = self.sql();
        let mut all = sql.prepare(&format!("{JOB} WHERE {which} ORDER BY since, title, season, number"))?;
        Ok(all.query_map([], job)?.collect::<rusqlite::Result<_>>()?)
    }

    fn change(&self, sql: &str, values: impl rusqlite::Params) -> db::Result<bool> {
        Ok(self.sql().execute(sql, values)? > 0)
    }

    fn still_wanted(&self, id: &str) -> db::Result<bool> {
        let state: Option<u32> =
            self.sql().query_row("SELECT state FROM kept WHERE id = ?1", [id], |row| row.get(0)).optional()?;
        Ok(state == Some(0))
    }
}

/// How the work on one copy ended.
enum End {
    /// Whole, or not wanted any more.
    Done,
    Later(Trouble, Duration),
}

type Work<T> = std::result::Result<T, sync::Error>;

fn disk(error: std::io::Error) -> sync::Error {
    sync::Error::Disk(error)
}

struct Keeper<F> {
    client: Client,
    db: Db,
    device: Device,
    changed: F,
    /// What does not come for now, and when to try again.
    later: HashMap<String, Instant>,
}

/// Brings what the user wants to keep, until dropped. `wake` says that there is something new to do, `changed` that
/// there is something new to show.
pub async fn run(client: Client, db: Db, device: Device, wake: Arc<Notify>, changed: impl Fn()) {
    let mut keeper = Keeper { client, db, device, changed, later: HashMap::new() };
    if let Err(error) = keeper.db.change("UPDATE kept SET trouble = NULL WHERE trouble IS NOT NULL", []) {
        log::error!("{error}");
    }
    loop {
        let wait = match keeper.round().await {
            Ok(wait) => wait,
            Err(sync::Error::Silo(Error::SignedOut | Error::Locked)) => return,
            Err(error) => {
                log::debug!("the copies wait: {error}");
                OFFLINE
            }
        };
        tokio::select! {
            () = wake.notified() => {}
            () = tokio::time::sleep(wait) => {}
        }
    }
}

impl<F: Fn()> Keeper<F> {
    /// Does all there is to do. Returns how long to wait before looking again.
    async fn round(&mut self) -> Work<Duration> {
        for gone in self.db.jobs("state = 2")? {
            clear(&gone.folder);
            if let Some(entry) = &gone.entry {
                self.forget(entry).await?;
            }
            self.db.change("DELETE FROM kept WHERE id = ?1 AND state = 2", [&gone.id])?;
        }
        self.take_back(&self.client.downloads(&self.device).await?).await?;
        self.find_again()?;
        for here in self.db.jobs("state = 1 AND told = 0")? {
            self.tell(&here).await?;
        }
        loop {
            // Read again each time: the list changes during a transfer.
            let now = Instant::now();
            let jobs = self.db.jobs("state = 0")?;
            self.later.retain(|id, _| jobs.iter().any(|j| j.id == *id));
            let Some(next) = jobs.iter().find(|j| self.later.get(&j.id).is_none_or(|at| *at <= now)) else {
                let soonest = self.later.values().min().map(|at| at.saturating_duration_since(now));
                return Ok(soonest.unwrap_or(ROUND).min(ROUND));
            };
            let end = match self.fetch(next).await {
                Ok(end) => end,
                Err(sync::Error::Silo(error)) => match (limited(&error), &error) {
                    (Some(wait), _) => End::Later(Trouble::Limit, wait),
                    (_, Error::Refused { .. }) => {
                        log::warn!("a copy is refused: {error}");
                        End::Later(Trouble::Refused, ROUND)
                    }
                    (_, Error::SignedOut | Error::Locked) => return Err(error.into()),
                    _ => {
                        // Without the server nothing comes. With it, this copy does not hold the others back.
                        self.client.downloads(&self.device).await?;
                        log::warn!("a copy stops: {error}");
                        End::Later(Trouble::Stopped, OFFLINE)
                    }
                },
                Err(sync::Error::Disk(error)) if error.kind() == std::io::ErrorKind::StorageFull => {
                    End::Later(Trouble::Space, FULL)
                }
                Err(sync::Error::Disk(error)) => {
                    log::warn!("a copy cannot be written: {error}");
                    End::Later(Trouble::Stopped, FULL)
                }
                Err(error @ sync::Error::Db(_)) => return Err(error),
            };
            match end {
                End::Done => _ = self.later.remove(&next.id),
                End::Later(trouble, wait) => {
                    self.later.insert(next.id.clone(), Instant::now() + wait);
                    let set = "UPDATE kept SET trouble = ?2 WHERE id = ?1 AND state = 0";
                    self.db.change(set, params![next.id, trouble.name()])?;
                }
            }
            (self.changed)();
        }
    }

    /// The administrator took copies back: they are deleted here, which confirms it.
    async fn take_back(&self, registry: &[DownloadEntry]) -> Work<()> {
        for entry in registry.iter().filter(|e| e.status == "revoked") {
            for job in self.db.jobs("state < 2")?.iter().filter(|j| j.entry.as_ref() == Some(&entry.id)) {
                log::info!("the server takes a copy back");
                clear(&job.folder);
                self.db.change("DELETE FROM kept WHERE id = ?1", [&job.id])?;
                (self.changed)();
            }
            self.forget(&entry.id).await?;
        }
        Ok(())
    }

    /// A whole copy that somebody deleted is fetched again.
    fn find_again(&self) -> Work<()> {
        for copy in self.db.kept()?.iter().filter(|c| c.path.as_ref().is_some_and(|path| !path.exists())) {
            let set = "UPDATE kept SET state = 0, path = NULL, version = NULL, told = 0 WHERE id = ?1 AND state = 1";
            self.db.change(set, [&copy.id])?;
        }
        Ok(())
    }

    /// Nothing here depends on an entry that the server wants to keep.
    async fn forget(&self, entry: &str) -> Work<()> {
        match self.client.drop_download(&self.device, entry).await {
            Err(error @ Error::Refused { .. }) => log::warn!("an entry stays in the registry: {error}"),
            done => done?,
        }
        Ok(())
    }

    async fn tell(&self, here: &Job) -> Work<()> {
        let since: Option<String> = self
            .db
            .sql()
            .query_row("SELECT since FROM kept WHERE id = ?1", [&here.id], |row| row.get(0))
            .optional()
            .map_err(db::Error::from)?;
        if let Some((entry, since)) = here.entry.as_ref().zip(since) {
            match self.client.downloaded(&self.device, entry, here.revision, &since).await {
                // It plays all the same when the server forgot about it.
                Ok(()) | Err(Error::Refused { status: 400..=422, .. }) => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.db.change("UPDATE kept SET told = 1 WHERE id = ?1", [&here.id])?;
        Ok(())
    }

    /// The entry of a copy in the registry, made if there is none.
    async fn entry(&self, job: &Job) -> Work<DownloadEntry> {
        let registry = self.client.downloads(&self.device).await?;
        let episode = job.episode.then_some(job.id.as_str());
        let same = |e: &&DownloadEntry| e.content_id == job.title && e.episode_id.as_deref() == episode;
        if let Some(known) = registry.iter().find(same) {
            if !matches!(known.status.as_str(), "failed" | "cancelled" | "revoked") {
                return Ok(known.clone());
            }
            self.forget(&known.id).await?;
        }
        match self.client.download(&self.device, &job.title, episode).await {
            // Made since the registry was read, by a request whose answer was lost.
            Err(Error::Refused { status: 409, .. }) => {
                let registry = self.client.downloads(&self.device).await?;
                let gone = || Error::Unexpected("an entry that is there and is not".into());
                Ok(registry.iter().find(same).cloned().ok_or_else(gone)?)
            }
            made => Ok(made?),
        }
    }

    async fn fetch(&self, job: &Job) -> Work<End> {
        let entry = self.entry(job).await?;
        let known = self.db.change(
            "UPDATE kept SET entry = ?2, revision = ?3, size = ?4 WHERE id = ?1",
            params![job.id, entry.id, entry.revision, entry.file_size],
        )?;
        if !known {
            self.forget(&entry.id).await?;
            return Ok(End::Done);
        }
        if entry.status == "preparing" {
            return Ok(End::Later(Trouble::Preparing, PREPARING));
        }
        let part = job.folder.join(PART);
        tokio::fs::create_dir_all(&job.folder).await.map_err(disk)?;
        // Another file than the one a part of is here.
        let same = job.entry.as_ref() == Some(&entry.id) && job.revision == entry.revision;
        let version = job.version.as_deref().filter(|_| same);
        let start = if version.is_some() { part.metadata().map_or(0, |m| m.len()) } else { 0 };

        let manifest = self.client.download_manifest(&self.device, &entry.id).await?;
        let free = rustix::fs::statvfs(&job.folder).map(|s| s.f_bavail * s.f_frsize);
        if free.is_ok_and(|free| free < entry.file_size.saturating_sub(start) + SPARE) {
            return Ok(End::Later(Trouble::Space, FULL));
        }
        for (i, subtitle) in manifest.subtitles.iter().enumerate() {
            let word = |text: &str| text.chars().filter(char::is_ascii_alphanumeric).take(8).collect::<String>();
            let forced = if subtitle.forced { ".forced" } else { "" };
            let deaf = if subtitle.hearing_impaired { ".sdh" } else { "" };
            let name = format!("{NAME}{i}.{}{forced}{deaf}.{}", word(&subtitle.language), word(&subtitle.format));
            let file = job.folder.join(name);
            if file.exists() {
                continue;
            }
            match self.client.download_asset(&self.device, &subtitle.fetch_url).await {
                Ok(text) => tokio::fs::write(file, text).await.map_err(disk)?,
                // The film is worth keeping without them.
                Err(error @ Error::Refused { .. }) => log::warn!("a subtitle track is not kept: {error}"),
                Err(error) => return Err(error.into()),
            }
        }

        let mut transfer = match self.client.download_file(&self.device, &entry.id, start, version).await {
            Err(Error::Refused { status: 409, kind, .. }) if kind == "prepared_file_expired" => {
                self.client.prepare_download(&self.device, &entry.id).await?;
                return Ok(End::Later(Trouble::Preparing, PREPARING));
            }
            // Nothing is left to ask for: the part is as long as the file, or longer.
            Err(Error::Refused { status: 416, .. }) => {
                self.client.download_file(&self.device, &entry.id, 0, None).await?
            }
            answer => answer?,
        };
        let size = transfer.size.unwrap_or(entry.file_size);
        self.db.change(
            "UPDATE kept SET version = ?2, size = ?3, trouble = NULL WHERE id = ?1",
            params![job.id, transfer.version, size],
        )?;
        let file = tokio::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part).await;
        let mut file = file.map_err(disk)?;
        file.set_len(transfer.from).await.map_err(disk)?;
        tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::End(0)).await.map_err(disk)?;
        let mut here = transfer.from;
        let mut buffer = Vec::with_capacity(BUFFER * 2);
        let mut last = Instant::now();
        loop {
            let more = transfer.next().await;
            if let Ok(Some(bytes)) = &more {
                buffer.extend_from_slice(bytes.as_ref());
            }
            let ended = !matches!(more, Ok(Some(_)));
            if ended || buffer.len() >= BUFFER {
                file.write_all(&buffer).await.map_err(disk)?;
                here += buffer.len() as u64;
                buffer.clear();
            }
            if ended || last.elapsed() >= TICK {
                file.flush().await.map_err(disk)?;
                if !self.db.still_wanted(&job.id)? {
                    drop(file);
                    clear(&job.folder);
                    return Ok(End::Done);
                }
                (self.changed)();
                last = Instant::now();
            }
            // What came before a cut is on the disk.
            if more?.is_none() {
                break;
            }
        }
        if here != size {
            log::warn!("a copy has {here} bytes instead of {size}");
            return Ok(End::Later(Trouble::Stopped, FULL));
        }
        file.sync_all().await.map_err(disk)?;
        drop(file);
        let container = manifest.container.to_ascii_lowercase();
        let end = match container.as_str() {
            c if c.contains("matroska") || c.contains("mkv") => "mkv",
            c if c.contains("mp4") => "mp4",
            c if (2..5).contains(&c.len()) && c.chars().all(|c| c.is_ascii_alphanumeric()) => c,
            _ => "mkv",
        };
        let path = job.folder.join(format!("{NAME}{end}"));
        tokio::fs::rename(&part, &path).await.map_err(disk)?;
        let whole = self.db.change(
            "UPDATE kept SET state = 1, path = ?2, since = ?3, trouble = NULL WHERE id = ?1 AND state = 0",
            params![job.id, path.to_string_lossy(), now()],
        )?;
        if !whole {
            clear(&job.folder);
            return Ok(End::Done);
        }
        (self.changed)();
        let told = Job { entry: Some(entry.id), revision: entry.revision, ..job.clone() };
        self.tell(&told).await?;
        Ok(End::Done)
    }
}

#[cfg(test)]
mod tests {
    use mock_silo::{Mock, Options};
    use silo::Url;

    use super::*;

    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("never: {what}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn copies_come_go_and_come_back() {
        let root = std::env::temp_dir().join(format!("bunker-kept-{}", std::process::id()));
        let (media, dir) = (root.join("media"), root.join("kept"));
        std::fs::create_dir_all(&media).unwrap();
        let film: Vec<u8> = (0..900_000u32).flat_map(u32::to_le_bytes).collect();
        for name in ["h264-4k24.mkv", "hevc10-4k24.mkv"] {
            std::fs::write(media.join(name), &film).unwrap();
        }
        let mock = Mock::start(Options { media_dir: media, ..Default::default() }).unwrap();
        let client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
        client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
        let client = client.acting_as(Some(silo::Proof { id: "pr-camille".into(), token: None }));
        let device = Device { id: "test-kept".into(), name: "Test".into() };
        let db = Db::in_memory().unwrap();
        let film_id = "aiguilles".to_owned();
        db.keep(&dir, &[Wanted { id: film_id.clone(), title: film_id.clone(), episode: None }]).unwrap();

        let wake = Arc::new(Notify::new());
        let work = tokio::spawn(run(client.clone(), db.clone(), device.clone(), wake.clone(), || {}));
        let path = || db.kept().unwrap().first().and_then(|k| k.path.clone());
        until("the copy is whole", || path().is_some()).await;
        let file = path().unwrap();
        assert!(file.starts_with(&dir));
        assert_eq!(std::fs::read(&file).unwrap(), film);
        let mut told = false;
        for _ in 0..100 {
            told = client.downloads(&device).await.unwrap().iter().any(|e| e.status == "completed");
            if told {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(told, "the server does not know that the copy is whole");

        std::fs::remove_file(&file).unwrap();
        wake.notify_one();
        until("the deleted copy is back", || file.exists() && path().is_some()).await;

        // A file of the user in the folder is not ours.
        let own = file.with_file_name("notes.txt");
        std::fs::write(&own, "mine").unwrap();
        db.unkeep(&[film_id]).unwrap();
        assert!(!file.exists() && own.exists() && db.kept().unwrap().is_empty());
        wake.notify_one();
        until("the row is gone", || db.jobs("1").unwrap().is_empty()).await;
        assert!(client.downloads(&device).await.unwrap().iter().all(|e| e.content_id != "aiguilles"));
        work.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
}
