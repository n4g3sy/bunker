//! Brings the local copy of a source up to date.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use reqwest::Client;
use tv::guide::Window;
use tv::playlist::{Address, Playlist, parse};

use crate::fetch::{Fetched, Version, fetch, reader};
use crate::store::{Kept, Source, Store};
use crate::xtream::{self, Account};
use crate::{Error, Origin, Place, Result};

/// Of a playlist, which is read in memory.
const MOST: u64 = 256 << 20;

#[derive(Debug, PartialEq)]
pub enum Refreshed {
    /// `guides` are the ones the provider names, to offer to the user.
    Channels {
        count: usize,
        guides: Vec<Address>,
        account: Option<Account>,
    },
    Guide(Kept),
    /// The copy is already the latest.
    Same,
}

/// What a source has now, before anything of it is written.
enum Fresh {
    Channels { list: Playlist, version: Version, account: Option<Account> },
    Guide(File, Version),
    Same,
}

/// Downloads a source and replaces its copy in the database at `store`. When anything goes wrong the
/// old copy stays. `window` says which programmes of a guide to keep.
///
/// A source that was changed or removed meanwhile is [`Error::Gone`]: what was downloaded is of another place.
///
/// The database is read and written away from the thread that waits, so this can run next to a screen.
pub async fn refresh(client: &Client, store: &Path, id: i64, window: Window) -> Result<Refreshed> {
    let at = store.to_owned();
    let source = blocking(move || Store::open(&at)?.source(id)).await?;
    let Source { origin, version: have, .. } = source;
    let fresh = download(client, store, &origin, &have).await?;
    let store = store.to_owned();
    blocking(move || match fresh {
        Fresh::Same => Store::open(&store)?.still(id, &origin, &have).map(|()| Refreshed::Same),
        Fresh::Guide(file, version) => {
            Store::open(&store)?.put_guide_of(id, Some(&origin), reader(file)?, window, &version).map(Refreshed::Guide)
        }
        Fresh::Channels { list, version, account } => {
            let count = Store::open(&store)?.put_channels_of(id, Some(&origin), &list, &version)?;
            Ok(Refreshed::Channels { count, guides: list.guides, account })
        }
    })
    .await
}

/// Gives a playlist another name and another place, with the channels found there. Until they are all there nothing is
/// written, so when they do not come, or the app closes before, the playlist stays as it was.
pub async fn change(client: &Client, store: &Path, id: i64, name: &str, origin: Origin) -> Result<Refreshed> {
    let Fresh::Channels { list, version, account } = download(client, store, &origin, &Version::default()).await?
    else {
        return Err(Error::Unexpected);
    };
    let (store, name) = (store.to_owned(), name.to_owned());
    blocking(move || {
        let count = Store::open(&store)?.change_with_channels(id, &name, &origin, &list, &version)?;
        Ok(Refreshed::Channels { count, guides: list.guides, account })
    })
    .await
}

/// Reads what is at `origin`. `have` is the copy that is already here.
async fn download(client: &Client, store: &Path, origin: &Origin, have: &Version) -> Result<Fresh> {
    let (place, guide) = match origin {
        Origin::Xtream(login) => {
            let (account, list) = xtream::playlist(client, login).await?;
            return Ok(Fresh::Channels { list, version: Version::default(), account: Some(account) });
        }
        Origin::Playlist(place) => (place, false),
        Origin::Guide(place) => (place, true),
    };
    let (file, version) = match place {
        Place::File(path) => (File::open(path)?, Version::default()),
        Place::Web(address) => {
            let mut file = scratch(store)?;
            match fetch(client, address, have, &mut file).await? {
                Fetched::Same => return Ok(Fresh::Same),
                Fetched::New(version) => {
                    file.rewind()?;
                    (file, version)
                }
            }
        }
    };
    if guide {
        return Ok(Fresh::Guide(file, version));
    }
    blocking(move || {
        let mut bytes = Vec::new();
        reader(file)?.take(MOST + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MOST {
            return Err(Error::TooBig);
        }
        Ok(Fresh::Channels { list: parse(&String::from_utf8_lossy(&bytes)), version, account: None })
    })
    .await
}

/// A file without a name, next to the database: it disappears with its handle, even after a crash.
/// `/tmp` is often in memory.
fn scratch(store: &Path) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let name = format!(".download-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let path: PathBuf = store.with_file_name(name);
    let file = File::options().read(true).write(true).create(true).truncate(true).mode(0o600).open(&path)?;
    std::fs::remove_file(&path)?;
    Ok(file)
}

pub(crate) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| Error::Io(std::io::Error::other(e)))?
}
