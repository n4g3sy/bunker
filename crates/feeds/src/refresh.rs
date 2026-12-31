//! Brings the local copy of a source up to date.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use reqwest::Client;
use tv::guide::Window;
use tv::playlist::{Address, parse};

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

/// Downloads a source and replaces its copy in the database at `store`. When anything goes wrong the
/// old copy stays. `window` says which programmes of a guide to keep.
///
/// The database is read and written away from the thread that waits, so this can run next to a screen.
pub async fn refresh(client: &Client, store: &Path, id: i64, window: Window) -> Result<Refreshed> {
    let at = store.to_owned();
    let source = blocking(move || Store::open(&at)?.source(id)).await?;
    let Source { origin, version: have, .. } = source;
    let store = store.to_owned();
    let (place, guide) = match origin {
        Origin::Xtream(login) => {
            let (account, list) = xtream::playlist(client, &login).await?;
            return blocking(move || {
                let count = Store::open(&store)?.put_channels(id, &list, &Version::default())?;
                Ok(Refreshed::Channels { count, guides: list.guides, account: Some(account) })
            })
            .await;
        }
        Origin::Playlist(place) => (place, false),
        Origin::Guide(place) => (place, true),
    };
    let (file, version) = match place {
        Place::File(path) => (File::open(path)?, Version::default()),
        Place::Web(address) => {
            let mut file = scratch(&store)?;
            match fetch(client, &address, &have, &mut file).await? {
                Fetched::Same => return Ok(Refreshed::Same),
                Fetched::New(version) => {
                    file.rewind()?;
                    (file, version)
                }
            }
        }
    };
    blocking(move || {
        let mut input = reader(file)?;
        if guide {
            return Store::open(&store)?.put_guide(id, input, window, &version).map(Refreshed::Guide);
        }
        let mut bytes = Vec::new();
        input.by_ref().take(MOST + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MOST {
            return Err(Error::TooBig);
        }
        let list = parse(&String::from_utf8_lossy(&bytes));
        drop(bytes);
        let count = Store::open(&store)?.put_channels(id, &list, &version)?;
        Ok(Refreshed::Channels { count, guides: list.guides, account: None })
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
