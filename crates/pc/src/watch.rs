//! Says when the folders change, once things have calmed down.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
use notify::{Config, ErrorKind, Event, EventKind, EventKindMask, RecursiveMode, Watcher as _};

use crate::walk::{IMAGES, PARTIAL, SUBTITLES, VIDEOS, extension};

/// Silence before a change is told.
const QUIET: Duration = Duration::from_secs(2);
/// The same while a video was written to and not closed: a copy or a download may pause without being over.
const STALLED: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error(
        "Too many folders to watch. Raise fs.inotify.max_user_watches; until then they are only scanned at launch."
    )]
    Limit,
    #[error("The folders cannot be watched ({0}). They are only scanned at launch.")]
    Other(String),
}

fn failure(error: notify::Error) -> WatchError {
    match error.kind {
        ErrorKind::MaxFilesWatch => WatchError::Limit,
        _ => WatchError::Other(error.to_string()),
    }
}

/// Keeps the folders watched until it is dropped.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

/// Calls `changed`, from a thread of its own, after videos or what goes with them changed in these folders. A folder
/// that is not there is left out: watch again after it comes back.
pub fn watch(folders: &[PathBuf], changed: impl Fn() + Send + 'static) -> Result<Watcher, WatchError> {
    let (sender, receiver) = mpsc::channel();
    let roots = folders.to_vec();
    let handle = move |event: notify::Result<Event>| match event {
        Ok(event) => {
            if let Some(signal) = signal(&roots, &event) {
                // The receiver only goes when the watcher does.
                let _ = sender.send(signal);
            }
        }
        Err(error) => match error.kind {
            ErrorKind::MaxFilesWatch => log::warn!("{}: {:?}", WatchError::Limit, error.paths),
            _ => log::debug!("watching: {error}"),
        },
    };
    // Not the openings: the scan itself reads these files.
    let config = Config::default().with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE);
    let mut inner = notify::RecommendedWatcher::new(handle, config).map_err(failure)?;
    for folder in folders {
        match inner.watch(folder, RecursiveMode::Recursive).map_err(failure) {
            Ok(()) => {}
            Err(WatchError::Limit) => {
                log::warn!("{}", WatchError::Limit);
                return Err(WatchError::Limit);
            }
            Err(error) => log::warn!("{}: {error}", folder.display()),
        }
    }
    thread::Builder::new()
        .name("pc-watch".into())
        .spawn(move || debounce(&receiver, QUIET, STALLED, changed))
        .map_err(|e| WatchError::Other(e.to_string()))?;
    Ok(Watcher { _inner: inner })
}

#[derive(Debug, PartialEq)]
enum Signal {
    Changed,
    Writing(PathBuf),
    Closed(PathBuf),
}

/// What an event means to the index, if anything.
fn signal(roots: &[PathBuf], event: &Event) -> Option<Signal> {
    if event.need_rescan() {
        return Some(Signal::Changed);
    }
    let visible = |path: &&PathBuf| {
        let below = roots.iter().find_map(|root| path.strip_prefix(root).ok()).unwrap_or(path);
        !below.components().any(|c| c.as_os_str().as_encoded_bytes().starts_with(b"."))
    };
    let mut paths = event.paths.iter().filter(visible);
    let known = |path: &Path| {
        extension(path).is_some_and(|e| {
            let e = e.as_str();
            e == "nfo" || VIDEOS.contains(&e) || SUBTITLES.contains(&e) || IMAGES.contains(&e) || PARTIAL.contains(&e)
        })
    };
    let video = |path: &Path| extension(path).is_some_and(|e| VIDEOS.contains(&e.as_str()));
    match event.kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => {
            paths.find(|p| video(p)).map(|p| Signal::Closed(p.clone()))
        }
        EventKind::Modify(ModifyKind::Data(_)) => {
            let path = paths.find(|p| known(p))?;
            Some(if video(path) { Signal::Writing(path.clone()) } else { Signal::Changed })
        }
        EventKind::Create(CreateKind::File) | EventKind::Remove(RemoveKind::File) => {
            paths.any(|p| known(p)).then_some(Signal::Changed)
        }
        // Renames and the rest may be about a folder, whose name can look like anything.
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_) => {
            // Not `.tmp`: should the index lie in a watched folder, writing it must not ask for another scan.
            let folder = |p: &Path| !p.is_file() && extension(p).as_deref() != Some("tmp");
            paths.any(|p| known(p) || folder(p)).then_some(Signal::Changed)
        }
        _ => None,
    }
}

/// Ends when the sender of the signals is dropped.
fn debounce(signals: &Receiver<Signal>, quiet: Duration, stalled: Duration, changed: impl Fn()) {
    let mut writing: HashSet<PathBuf> = HashSet::new();
    let mut pending = false;
    loop {
        let signal = if pending {
            match signals.recv_timeout(if writing.is_empty() { quiet } else { stalled }) {
                Ok(signal) => Some(signal),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match signals.recv() {
                Ok(signal) => Some(signal),
                Err(_) => return,
            }
        };
        match signal {
            Some(Signal::Changed) => pending = true,
            Some(Signal::Writing(path)) => {
                writing.insert(path);
                pending = true;
            }
            // Closed without having been written to: nothing happened.
            Some(Signal::Closed(path)) => pending |= writing.remove(&path),
            None => {
                writing.clear();
                pending = false;
                changed();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use notify::event::{DataChange, Flag, RenameMode};

    use super::*;

    fn event(kind: EventKind, path: &str) -> Event {
        Event::new(kind).add_path(path.into())
    }

    #[test]
    fn what_matters() {
        let roots = vec![PathBuf::from("/home/.media")];
        let read = |kind, path| signal(&roots, &event(kind, path));
        let written = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        let created = EventKind::Create(CreateKind::File);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::From));
        let video = "/home/.media/Sintel.mkv";

        assert_eq!(read(written, video), Some(Signal::Writing(video.into())));
        assert_eq!(read(created, "/home/.media/a/Sintel.fr.srt"), Some(Signal::Changed));
        assert_eq!(read(created, "/home/.media/notes.txt"), None);
        assert_eq!(read(written, "/home/.media/Sintel.mkv.part"), Some(Signal::Changed));
        assert_eq!(read(created, "/home/.media/.Sintel.mkv.Xyz"), None);
        assert_eq!(read(created, "/home/.media/.cache/x.mkv"), None);
        assert_eq!(read(renamed, "/home/.media/Night.Harbour.S01.WEB-DL"), Some(Signal::Changed));
        assert_eq!(read(renamed, "/home/.media/index.json.12-0.tmp"), None);
        let overflow = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert_eq!(signal(&roots, &overflow), Some(Signal::Changed));
    }

    #[test]
    fn the_limit_is_told_apart() {
        let limit = notify::Error::new(ErrorKind::MaxFilesWatch);
        assert!(matches!(failure(limit), WatchError::Limit));
    }

    #[test]
    fn told_once_and_not_while_copying() {
        let (sender, receiver) = mpsc::channel();
        let told = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&told);
        let (quiet, stalled) = (Duration::from_millis(50), Duration::from_secs(60));
        let thread = thread::spawn(move || {
            debounce(&receiver, quiet, stalled, || {
                count.fetch_add(1, Ordering::SeqCst);
            });
        });
        let pause = || thread::sleep(quiet * 6);

        sender.send(Signal::Changed).unwrap();
        sender.send(Signal::Changed).unwrap();
        pause();
        assert_eq!(told.load(Ordering::SeqCst), 1);

        sender.send(Signal::Writing("/a.mkv".into())).unwrap();
        pause();
        assert_eq!(told.load(Ordering::SeqCst), 1, "a pause in a copy is not its end");

        sender.send(Signal::Closed("/a.mkv".into())).unwrap();
        pause();
        assert_eq!(told.load(Ordering::SeqCst), 2);

        sender.send(Signal::Closed("/b.mkv".into())).unwrap();
        pause();
        assert_eq!(told.load(Ordering::SeqCst), 2);

        drop(sender);
        thread.join().unwrap();
    }
}
