//! Everything slow, away from the window: the network, the database, the files. The window sends work with
//! [`Backend::run`] and hears about changes as [`News`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::NAME;
use library::db::Mark;
use library::offline::{self, Kept, Wanted};
use library::sync::{self, Hidden};
use library::{Art, Db, Library, Remote};
use serde::{Deserialize, Serialize};
use silo::downloads::Device;
use silo::events::Notice;
use silo::settings::{AUDIO_LANGUAGE, SUBTITLE_MODE};
use silo::types::{EffectiveSettingValue, MediaRequest};
use silo::{Change, Client, Proof, Tokens, Url};
use tokio::runtime::Runtime;
use tokio::sync::{Notify, mpsc, watch};

use crate::files::{Ask, Service};

/// The whole catalog is listed again after this long: events do not tell what was removed.
const LISTING: Duration = Duration::from_secs(2 * 3600);
/// The requests are read this often while the user looks at them, while one downloads, and while one waits.
const LOOKED_AT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });
const DOWNLOADING: Duration = Duration::from_secs(60);
const WAITING: Duration = Duration::from_secs(5 * 60);
/// Going back and forth does not ask again.
const AGAIN: Duration = Duration::from_secs(3);
/// Events come in bursts.
const CALM: Duration = Duration::from_millis(1500);
/// Between two pages read ahead: the server has other things to do.
const GENTLE: Duration = Duration::from_millis(if cfg!(test) { 2 } else { 250 });
const BETWEEN_POSTERS: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 30 });
/// A shot of Tears of Steel, (CC) Blender Foundation.
pub const WELCOME: &[u8] = include_bytes!("../assets/welcome.jpg");
const LISTED: &str = "listed";
/// Whether the server lets this profile keep copies.
const KEEPS: &str = "keeps";
/// Before asking again whether it does.
const KEEPS_AGAIN: Duration = Duration::from_secs(60);
/// Images kept on disk.
const PICTURES: u64 = 1 << 30;

/// What the window has to know, and for which library it was read: news of a library that was left is dropped.
pub type Told = (u32, News);

pub enum News {
    Content(Box<Content>),
    /// The server answers, or stopped.
    Online(bool),
    /// The session changed and has to be kept.
    Session,
    /// The user has to sign in again.
    SignedOut,
    /// The profile asks for its PIN again.
    Locked,
    /// The library of this PC cannot be opened.
    Unreadable,
    /// What the server knows of how the profile listens and reads.
    Habits(Instant, Vec<EffectiveSettingValue>),
    /// What was asked for moved.
    Requests(Asked),
    /// The copies on their way.
    Kept(Vec<Kept>),
    /// Something the profile waited for is there.
    Told(Notice),
    /// The video files of this PC.
    Files(Vec<pc::Video>),
    Scanning(bool),
    /// None of the files opened from elsewhere can be read.
    Unopened,
    /// A file that was opened from elsewhere is in the library now.
    Opened(PathBuf),
}

/// Where the work for one library tells its news.
#[derive(Clone)]
pub struct Teller {
    news: flume::Sender<Told>,
    library: u32,
}

impl Teller {
    pub fn send(&self, news: News) {
        _ = self.news.send((self.library, news));
    }
}

/// What the profile asked for, and what it does not want to see of it.
#[derive(Default)]
pub struct Asked {
    pub all: Vec<MediaRequest>,
    pub hidden: Hidden,
}

#[derive(Default)]
pub struct Content {
    pub library: Library,
    pub requests: Asked,
    pub collections: Vec<sync::Collection>,
    /// The server gave its whole catalog, once at least: an empty library is really empty.
    pub whole: bool,
    /// Films can be kept on this PC.
    pub keeps: bool,
}

/// Who the app belongs to. No secret here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    /// `https://silo.example.org/`. None when only the files of this PC are used.
    pub server: Option<String>,
    pub profile: Option<Who>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Who {
    pub id: String,
    pub name: String,
}

/// What goes to the keyring.
#[derive(Serialize, Deserialize)]
pub struct Session {
    pub tokens: Tokens,
    pub profile: Option<Proof>,
}

struct Paths {
    data: PathBuf,
    cache: PathBuf,
    /// Where the session is kept instead of the keyring, for development only.
    session: Option<PathBuf>,
}

pub struct Backend {
    runtime: Option<Runtime>,
    paths: Paths,
    news: Teller,
    /// None on the first launch.
    pub account: Option<Account>,
    pub client: Option<Client>,
    device: Device,
    db: Option<Db>,
    /// For the images, which are asked for from other threads.
    images: Arc<Images>,
    service: Option<tokio::task::JoinHandle<()>>,
    /// The last film played, until the server knows where it was left.
    film: Option<tokio::task::JoinHandle<()>>,
    /// The streams behind the pages, until the server has closed them.
    previews: Vec<tokio::task::JoinHandle<()>>,
    pc: Option<Service>,
    /// There are copies to bring, or to give back.
    wake: Arc<Notify>,
    /// The requests are on screen.
    eager: watch::Sender<bool>,
}

/// How long closing the app waits for the server to be told where the film was left.
const GOODBYE: Duration = Duration::from_secs(1);

async fn over(all: Vec<tokio::task::JoinHandle<()>>) {
    for one in all {
        _ = one.await;
    }
}

impl Paths {
    /// Everything in one directory, the session too: for development and tests.
    fn within(root: &Path) -> Self {
        Self { data: root.join("data"), cache: root.join("cache"), session: Some(root.join("session.json")) }
    }

    fn find() -> Self {
        let xdg = |name: &str, default: &str| {
            let home = || std::env::home_dir().unwrap_or_default().join(default);
            std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(home).join("bunker")
        };
        let mock = || std::env::var_os("BUNKER_MOCK").map(|_| std::env::temp_dir().join("bunker-mock"));
        match std::env::var_os("BUNKER_DATA").map(PathBuf::from).or_else(mock) {
            Some(root) => Self::within(&root),
            None => Self {
                data: xdg("XDG_DATA_HOME", ".local/share"),
                cache: xdg("XDG_CACHE_HOME", ".cache"),
                session: None,
            },
        }
    }

    /// One database per profile of a server.
    fn database(&self, account: &Account) -> PathBuf {
        self.data.join(format!("{}.db", Self::name(account)))
    }

    /// The copies of the films of a server, next to it.
    fn copies(&self, account: &Account) -> PathBuf {
        self.data.join("offline").join(Self::name(account))
    }

    fn name(account: &Account) -> String {
        let name = match (&account.server, &account.profile) {
            (Some(server), Some(profile)) => format!("{server}-{}", profile.id),
            _ => "pc".to_owned(),
        };
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
    }
}

impl Backend {
    /// Reads who the user is, and starts reading what they have.
    pub fn open(news: flume::Sender<Told>) -> std::io::Result<Self> {
        Self::open_with(Paths::find(), news)
    }

    #[cfg(test)]
    pub fn open_within(root: &Path, news: flume::Sender<Told>) -> std::io::Result<Self> {
        Self::open_with(Paths::within(root), news)
    }

    fn open_with(paths: Paths, news: flume::Sender<Told>) -> std::io::Result<Self> {
        let news = Teller { news, library: 0 };
        std::fs::create_dir_all(&paths.data)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("bunker-net")
            .enable_all()
            .build()?;
        let account = std::fs::read(paths.data.join("account.json")).ok();
        let account = account.and_then(|text| serde_json::from_slice::<Account>(&text).ok());
        let images = Arc::new(Images {
            dir: paths.cache.join("art"),
            handle: runtime.handle().clone(),
            client: Mutex::default(),
            web: feeds::fetch::client().map_err(|error| log::error!("no logo of a channel: {error}")).ok(),
        });
        let device = Device { id: device(&paths.data)?, name: machine_name() };
        let pc = Service::start(paths.data.join("files.json"), runtime.handle().clone());
        let pc = pc.map_err(|error| log::error!("no thread for the files of this PC: {error}")).ok();
        let mut backend = Self {
            runtime: Some(runtime),
            paths,
            news,
            account,
            client: None,
            device,
            db: None,
            images,
            service: None,
            film: None,
            previews: Vec::new(),
            pc,
            wake: Arc::default(),
            eager: watch::Sender::new(false),
        };
        backend.open_database();
        let dir = backend.images.dir.clone();
        backend.spawn_blocking(move || prune(&dir));
        Ok(backend)
    }

    fn open_database(&mut self) {
        // Nothing of the last library may reach the next one, even if that one cannot be opened.
        self.db = None;
        self.news.library += 1;
        self.ask_pc(Ask::Library(None));
        let Some(account) = self.account.as_ref().filter(|a| a.server.is_none() || a.profile.is_some()) else { return };
        match Db::open(&self.paths.database(account)) {
            Ok(db) => {
                self.db = Some(db.clone());
                let news = self.news.clone();
                self.ask_pc(Ask::Library(Some((db.clone(), news.clone()))));
                self.spawn_blocking(move || show(&db, &news));
            }
            Err(error) => {
                log::error!("{error}");
                self.news.send(News::Content(Box::default()));
                self.news.send(News::Unreadable);
            }
        }
    }

    pub fn fetcher(&self) -> impl Fn(&Art) -> Result<Vec<u8>, artwork::Error> + Send + Sync + use<> {
        let images = self.images.clone();
        move |art| match art {
            Art::File(path) => Ok(std::fs::read(path)?),
            Art::Silo(address) | Art::Part(address, _) => images.get(address),
            Art::Web(address) => images.logo(address),
            Art::Welcome => Ok(WELCOME.to_vec()),
        }
    }

    /// Where the work of the channels runs. They have a database of their own, and need no server.
    pub fn handle(&self) -> Option<tokio::runtime::Handle> {
        self.runtime.as_ref().map(|runtime| runtime.handle().clone())
    }

    /// Where an update waits until it is installed.
    pub fn update_dir(&self) -> PathBuf {
        self.paths.cache.join("update")
    }

    pub fn channels_file(&self) -> PathBuf {
        self.paths.data.join("channels.db")
    }

    pub fn ask_pc(&self, ask: Ask) {
        if let Some(pc) = &self.pc {
            pc.ask(ask);
        }
    }

    /// Keeps copies of films or episodes on this PC.
    pub fn keep(&self, wanted: Vec<Wanted>) {
        let Some(account) = &self.account else { return };
        let dir = self.paths.copies(account);
        self.change_kept(move |db| db.keep(&dir, &wanted));
    }

    /// Deletes copies.
    pub fn unkeep(&self, ids: Vec<String>) {
        self.change_kept(move |db| db.unkeep(&ids));
    }

    /// Writes something small that only this PC has to know.
    pub fn change(&self, change: impl FnOnce(&Db) -> library::db::Result<()> + Send + 'static) {
        let Some(db) = self.db.clone() else { return };
        self.spawn_blocking(move || {
            if let Err(error) = change(&db) {
                log::error!("{error}");
            }
        });
    }

    fn change_kept(&self, change: impl FnOnce(&Db) -> library::db::Result<()> + Send + 'static) {
        let Some(db) = self.db.clone() else { return };
        let (news, wake) = (self.news.clone(), self.wake.clone());
        self.spawn_blocking(move || {
            if let Err(error) = change(&db) {
                log::error!("{error}");
            }
            show(&db, &news);
            wake.notify_one();
        });
    }

    fn spawn_blocking(&self, work: impl FnOnce() + Send + 'static) {
        if let Some(runtime) = &self.runtime {
            runtime.spawn_blocking(work);
        }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.paths.data.join("settings.json")
    }

    /// Whether `news` are about the library on screen.
    pub fn is_current(&self, library: u32) -> bool {
        library == self.news.library
    }

    /// Runs `work` away from the window. The answer can be awaited there. None if the app is closing.
    pub fn run<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        work: F,
    ) -> impl Future<Output = Option<T>> + use<T, F> {
        let (send, receive) = tokio::sync::oneshot::channel();
        if let Some(runtime) = &self.runtime {
            runtime.spawn(async move { _ = send.send(work.await) });
        }
        async move { receive.await.ok() }
    }

    /// Same as [`Backend::run`], for a film: closing the app gives it the time to end.
    pub fn run_film<F: Future<Output = ()> + Send + 'static>(&mut self, film: F) -> impl Future<Output = ()> + use<F> {
        let (send, receive) = tokio::sync::oneshot::channel();
        let previews = std::mem::take(&mut self.previews);
        self.film = self.runtime.as_ref().map(|runtime| {
            runtime.spawn(async move {
                // The server counts its streams: the preview must not be the one too many.
                _ = tokio::time::timeout(GOODBYE, over(previews)).await;
                film.await;
                _ = send.send(());
            })
        });
        async move { _ = receive.await }
    }

    /// Same as [`Backend::run_film`], for what runs behind the pages.
    pub fn run_preview(&mut self, preview: impl Future<Output = ()> + Send + 'static) {
        self.previews.retain(|p| !p.is_finished());
        self.previews.extend(self.runtime.as_ref().map(|runtime| runtime.spawn(preview)));
    }

    /// Waits for the film that was just left, not for long.
    pub fn say_goodbye(&mut self) {
        let mut last = std::mem::take(&mut self.previews);
        last.extend(self.film.take());
        if let Some(runtime) = self.runtime.as_ref().filter(|_| !last.is_empty()) {
            _ = runtime.block_on(async { tokio::time::timeout(GOODBYE, over(last)).await });
        }
    }

    /// Reads the library again and shows it.
    pub fn show_again(&self) {
        if let Some(db) = self.db.clone() {
            let news = self.news.clone();
            self.spawn_blocking(move || show(&db, &news));
        }
    }

    /// What the window reads and marks. None with the sample content.
    pub fn db(&self) -> Option<Db> {
        self.db.clone()
    }

    // ---- account -------------------------------------------------------------------------

    pub fn session_file(&self) -> Option<&Path> {
        self.paths.session.as_deref()
    }

    /// The session as it has to be kept, None when there is nothing to keep.
    pub fn session(&self) -> Option<Session> {
        let client = self.client.as_ref()?;
        Some(Session { tokens: client.tokens()?, profile: client.profile().cloned() })
    }

    pub fn set_account(&mut self, account: Option<Account>) {
        let file = self.paths.data.join("account.json");
        let written = match &account {
            Some(account) => {
                serde_json::to_vec_pretty(account).map_err(Into::into).and_then(|text| std::fs::write(&file, text))
            }
            None => std::fs::remove_file(&file),
        };
        if let Err(error) = written {
            log::error!("the account cannot be written: {error}");
        }
        self.account = account;
    }

    /// A client for `server`, not signed in unless a session is given.
    pub fn connect(&mut self, server: Url, session: Option<Session>) -> silo::Result<Client> {
        self.stop();
        let news = self.news.clone();
        let (tokens, profile) = session.map_or((None, None), |s| (Some(s.tokens), s.profile));
        let client = Client::new(server, tokens, profile, move || news.send(News::Session))?;
        self.set_client(Some(client.clone()));
        Ok(client)
    }

    fn set_client(&mut self, client: Option<Client>) {
        self.ask_pc(Ask::Client(client.clone()));
        *self.images.client.lock().unwrap_or_else(PoisonError::into_inner) = client.clone();
        self.client = client;
    }

    /// Somebody signed in, and did not say yet who watches.
    pub fn leave_profile(&mut self) {
        self.stop();
        self.set_client(self.client.as_ref().map(|client| client.acting_as(None)));
    }

    /// The user signed out: nothing is known any more. What was read stays on the disk for the next time.
    pub fn forget(&mut self) {
        self.stop();
        self.set_client(None);
        self.set_account(None);
        self.open_database();
    }

    /// The files of this PC for the time of a film: nobody chose yet, and nothing is written down.
    pub fn pass_through(&mut self) {
        self.account = Some(Account::default());
        self.open_database();
    }

    /// Only the files of this PC from now on.
    pub fn leave_server(&mut self) {
        self.stop();
        self.set_client(None);
        // It may only have been for a film until now.
        self.account = None;
        self.enter(Account::default(), None);
    }

    /// The profile was chosen: opens its library and keeps it up to date from now on.
    pub fn enter(&mut self, account: Account, proof: Option<Proof>) {
        self.stop();
        self.set_client(self.client.as_ref().map(|client| client.acting_as(proof)));
        if self.account.as_ref() != Some(&account) || self.db.is_none() {
            self.set_account(Some(account));
            self.open_database();
        }
        self.serve();
    }

    /// Keeps the library up to date.
    pub fn serve(&mut self) {
        self.stop();
        let (Some(client), Some(db), Some(runtime)) = (&self.client, &self.db, &self.runtime) else { return };
        let requests = follow_requests(client.clone(), db.clone(), self.news.clone(), self.eager.subscribe());
        let service = serve(
            client.clone(),
            self.device.clone(),
            db.clone(),
            self.news.clone(),
            self.images.clone(),
            self.wake.clone(),
            self.pc.as_ref().map(Service::asker),
        );
        self.service = Some(runtime.spawn(async move {
            let _requests = AbortOnDrop(tokio::spawn(requests));
            service.await;
        }));
    }

    /// Somebody looks at the requests, or no longer does.
    pub fn watch_requests(&self, on: bool) {
        self.eager.send_if_modified(|eager| std::mem::replace(eager, on) != on);
    }

    /// The list of requests was changed here.
    pub fn show_requests(&self) {
        if let Some(db) = self.db.clone() {
            let news = self.news.clone();
            self.spawn_blocking(move || show_requests(&db, &news));
        }
    }

    /// Nothing is read from the server any more.
    pub fn stop(&mut self) {
        if let Some(service) = self.service.take() {
            service.abort();
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        // Never wait for a request when the window closes.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// How this computer is named in the list of devices of the server.
pub fn machine_name() -> String {
    let name = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
    match name.trim() {
        "" => NAME.to_owned(),
        name => format!("{NAME} ({name})"),
    }
}

/// The name of this installation on every server, made once. A copy kept offline belongs to it.
fn device(data: &Path) -> std::io::Result<String> {
    let file = data.join("device");
    if let Ok(id) = std::fs::read_to_string(&file)
        && !id.trim().is_empty()
    {
        return Ok(id.trim().to_owned());
    }
    let id = silo::playback::uuid().map_err(std::io::Error::other)?;
    std::fs::write(&file, &id)?;
    Ok(id)
}

fn asked(db: &Db) -> library::db::Result<Asked> {
    Ok(Asked { all: db.note(sync::REQUESTS)?.unwrap_or_default(), hidden: db.note(sync::HIDDEN)?.unwrap_or_default() })
}

/// Same as `show`, for the requests alone: they move often, and the library does not.
pub fn show_requests(db: &Db, news: &Teller) {
    match asked(db) {
        Ok(asked) => news.send(News::Requests(asked)),
        Err(error) => log::error!("{error}"),
    }
}

/// Reads the database and shows it.
pub fn show(db: &Db, news: &Teller) {
    let started = Instant::now();
    let read = || -> library::db::Result<Content> {
        let mut library = db.read()?;
        library.folders = db.note(sync::FOLDERS)?.unwrap_or_default();
        Ok(Content {
            library,
            requests: asked(db)?,
            collections: db.note(sync::COLLECTIONS)?.unwrap_or_default(),
            whole: db.note::<Option<SystemTime>>(LISTED)?.is_some(),
            keeps: db.note(KEEPS)?.unwrap_or(false),
        })
    };
    match read() {
        Ok(content) => {
            log::debug!("{} titles read in {:?}", content.library.titles.len(), started.elapsed());
            news.send(News::Content(Box::new(content)));
        }
        Err(error) => log::error!("{error}"),
    }
}

/// What is out of date.
#[derive(Default)]
struct Stale {
    progress: bool,
    lists: bool,
    /// Something was written already: only to be shown.
    shown: bool,
    news: bool,
    catalog: bool,
    all: bool,
}

/// Follows the server until the session ends.
async fn serve(
    client: Client,
    device: Device,
    db: Db,
    news: Teller,
    images: Arc<Images>,
    wake: Arc<Notify>,
    pc: Option<std::sync::mpsc::Sender<Ask>>,
) {
    let (tell, mut changes) = mpsc::unbounded_channel();
    let listening = tokio::spawn(silo::listen(client.clone(), move |change| tell.send(change).is_ok()));
    // Stops with this task.
    let _listening = AbortOnDrop(listening);
    let _copies =
        AbortOnDrop(tokio::spawn(copies(client.clone(), device.clone(), db.clone(), news.clone(), wake.clone())));
    let mut ahead: Option<AbortOnDrop<()>> = None;
    let mut relist = false;
    // The connection is renewed every few minutes: that is no reason to read every collection again.
    let mut collected: Option<Instant> = None;
    loop {
        let first = tokio::select! {
            change = changes.recv() => match change {
                Some(change) => change,
                // The listener only ends with the session.
                None => {
                    let locked = matches!(sync::marks(&client, &db).await, Err(sync::Error::Silo(silo::Error::Locked)));
                    news.send(if locked { News::Locked } else { News::SignedOut });
                    return;
                }
            },
            () = tokio::time::sleep(LISTING) => Change::Connected,
        };
        let at_once = matches!(first, Change::Connected | Change::Lost);
        let mut stale = Stale::default();
        let mut access = false;
        let mut note = |change| match change {
            Change::Connected => {
                stale = Stale { progress: true, lists: true, shown: true, news: true, catalog: true, all: true };
                news.send(News::Online(true));
            }
            Change::Lost => news.send(News::Online(false)),
            Change::Access => access = true,
            Change::Catalog => stale.catalog = true,
            Change::Progress => stale.progress = true,
            Change::Mark(mark) => {
                let marks =
                    [(Mark::Wanted, mark.in_watchlist), (Mark::Liked, mark.is_favorite), (Mark::Seen, mark.played)];
                for (which, on) in marks.into_iter().filter_map(|(which, on)| Some((which, on?))) {
                    if let Err(error) = db.mark(&mark.content_id, which, on) {
                        log::error!("{error}");
                    }
                    stale.shown = true;
                    // What to go on with depends on what was seen.
                    stale.progress |= which == Mark::Seen;
                }
            }
            Change::News => stale.news = true,
            Change::Told(notice) => {
                stale.news = true;
                news.send(News::Told(notice));
            }
        };
        note(first);
        if !at_once {
            tokio::time::sleep(CALM).await;
        }
        while let Ok(change) = changes.try_recv() {
            note(change);
        }
        if access {
            // Kept until a listing succeeds, even across a launch.
            relist = true;
            if let Err(error) = db.set_note(LISTED, &None::<SystemTime>) {
                log::error!("{error}");
            }
        }
        let all = relist || stale.all && listed_ago(&db).is_none_or(|ago| ago >= LISTING);
        match refresh(&client, &device, &db, &news, &stale, all).await {
            Ok(()) => {
                relist = false;
                if stale.catalog || all {
                    // A file of this PC may be one of the new titles.
                    if let Some(pc) = &pc {
                        _ = pc.send(Ask::Again);
                    }
                    ahead = Some(AbortOnDrop(tokio::spawn(read_ahead(
                        client.clone(),
                        db.clone(),
                        news.clone(),
                        images.clone(),
                    ))));
                }
            }
            Err(error) => log::warn!("the catalog is not up to date: {error}"),
        }
        // Read again what is on disk even after a failure: a part of it is new.
        if stale.progress || stale.lists || stale.shown || stale.news || stale.catalog || all {
            let (db, news) = (db.clone(), news.clone());
            _ = tokio::task::spawn_blocking(move || show(&db, &news)).await;
        }
        // Last: they are many requests, and need the titles of the catalog.
        if all || stale.lists && collected.is_none_or(|at| at.elapsed() >= LISTING) {
            match sync::collections(&client, &db).await {
                Ok(()) => {
                    collected = Some(Instant::now());
                    let (db, news) = (db.clone(), news.clone());
                    _ = tokio::task::spawn_blocking(move || show(&db, &news)).await;
                }
                Err(error) => log::warn!("collections not up to date: {error}"),
            }
        }
        _ = &ahead;
    }
}

/// Reads the requests again while they move. The server says when one arrives, not how far it is: it asks what
/// downloads once a minute itself.
async fn follow_requests(client: Client, db: Db, news: Teller, mut eager: watch::Receiver<bool>) {
    let mut read: Option<Instant> = None;
    loop {
        let known: Vec<MediaRequest> = db.note(sync::REQUESTS).ok().flatten().unwrap_or_default();
        let wait = match *eager.borrow_and_update() {
            true => LOOKED_AT,
            false if known.iter().any(|r| r.download.is_some()) => DOWNLOADING,
            false if known.iter().any(|r| matches!(r.state.as_str(), "pending" | "approved" | "processing")) => WAITING,
            false => LISTING,
        };
        tokio::select! {
            changed = eager.changed() => {
                if changed.is_err() {
                    return;
                }
                if !*eager.borrow() || read.is_some_and(|at| at.elapsed() < AGAIN) {
                    continue;
                }
            }
            () = tokio::time::sleep(wait) => {}
        }
        read = Some(Instant::now());
        match sync::requests(&client, &db).await {
            Ok(true) => show_requests(&db, &news),
            Ok(false) => {}
            Err(error) => log::debug!("requests: {error}"),
        }
    }
}

/// Brings the films that the user wants to keep, when the server allows it.
async fn copies(client: Client, device: Device, db: Db, news: Teller, wake: Arc<Notify>) {
    loop {
        let wait = match client.may_download().await {
            Ok(can) => {
                if db.note::<bool>(KEEPS).ok().flatten() != Some(can) {
                    if let Err(error) = db.set_note(KEEPS, &can) {
                        log::error!("{error}");
                    }
                    show(&db, &news);
                }
                if can {
                    break;
                }
                LISTING
            }
            Err(error) => {
                log::debug!("copies: {error}");
                KEEPS_AGAIN
            }
        };
        tokio::time::sleep(wait).await;
    }
    let count = |kept: &[Kept]| kept.iter().filter(|k| k.path.is_some()).count();
    let whole = std::sync::atomic::AtomicUsize::new(db.kept().map_or(0, |kept| count(&kept)));
    let shown = db.clone();
    let changed = move || match shown.kept() {
        Ok(kept) => {
            let now = count(&kept);
            // Whole, a film plays without the server: that changes more than its line.
            if whole.swap(now, std::sync::atomic::Ordering::Relaxed) != now {
                show(&shown, &news);
            } else {
                news.send(News::Kept(kept));
            }
        }
        Err(error) => log::error!("{error}"),
    };
    offline::run(client, db, device, wake, changed).await;
}

/// Time since the last full listing, kept across launches.
fn listed_ago(db: &Db) -> Option<Duration> {
    let at = db.note::<Option<SystemTime>>(LISTED).ok().flatten().flatten()?;
    at.elapsed().ok()
}

struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Reads what is out of date. The answer is about the catalog: one part that a server refuses, such as requests that
/// are turned off, does not keep the others from being read.
async fn refresh(
    client: &Client,
    device: &Device,
    db: &Db,
    news: &Teller,
    stale: &Stale,
    all: bool,
) -> library::sync::Result<()> {
    let warn = |part: &str, done: library::sync::Result<()>| {
        if let Err(error) = done {
            log::warn!("{part} not up to date: {error}");
        }
    };
    if stale.progress {
        warn("progress", sync::marks(client, db).await);
    }
    if stale.lists {
        warn("lists", sync::lists(client, db).await);
        let asked = Instant::now();
        match client.settings(device, &[AUDIO_LANGUAGE, SUBTITLE_MODE]).await {
            Ok(habits) => news.send(News::Habits(asked, habits)),
            Err(error) => log::warn!("habits not up to date: {error}"),
        }
    }
    if stale.news {
        warn("requests", sync::requests(client, db).await.map(drop));
        warn("calendar", sync::calendar(client, db).await);
    }
    if stale.catalog && !all {
        sync::latest(client, db).await?;
        warn("libraries", sync::folders(client, db, false).await);
    }
    if all {
        warn("libraries", sync::folders(client, db, true).await);
        sync::catalog(client, db, || show(db, news)).await?;
        db.set_note(LISTED, &Some(SystemTime::now()))?;
    }
    Ok(())
}

/// Reads the pages of the titles one after the other, for the filter by director and for the offline mode.
async fn read_ahead(client: Client, db: Db, news: Teller, images: Arc<Images>) {
    images.posters(&db).await;
    const BATCH: usize = 40;
    // Refused this time: the others must still be read.
    let mut failed: HashSet<String> = HashSet::new();
    loop {
        let Ok(mut ids) = db.without_detail(BATCH + failed.len()) else { return };
        ids.retain(|id| !failed.contains(id));
        for id in &ids {
            match sync::detail(&client, &db, id).await {
                Ok(()) => {}
                Err(sync::Error::Silo(silo::Error::Refused { status: 404, .. } | silo::Error::Unexpected(_))) => {
                    _ = db.skip_detail(id);
                }
                Err(sync::Error::Silo(
                    error @ (silo::Error::Offline | silo::Error::SignedOut | silo::Error::Locked),
                )) => {
                    log::debug!("reading ahead stops: {error}");
                    return;
                }
                Err(error) => {
                    log::debug!("a title cannot be read ahead: {error}");
                    failed.insert(id.clone());
                }
            }
            tokio::time::sleep(GENTLE).await;
        }
        if !ids.is_empty() {
            show(&db, &news);
        }
        if ids.len() < BATCH {
            return;
        }
    }
}

// ---- images ------------------------------------------------------------------------------

struct Images {
    dir: PathBuf,
    handle: tokio::runtime::Handle,
    client: Mutex<Option<Client>>,
    /// For the logos of channels. It knows nothing of the session.
    web: Option<feeds::fetch::Client>,
}

impl Images {
    /// From the disk, or from the server. Called on a thread that may wait.
    fn get(&self, address: &Remote) -> Result<Vec<u8>, artwork::Error> {
        let file = self.dir.join(file_name(address.path()));
        if let Ok(bytes) = std::fs::read(&file) {
            return Ok(bytes);
        }
        self.handle.block_on(self.fetch(address))
    }

    async fn fetch(&self, address: &Remote) -> Result<Vec<u8>, artwork::Error> {
        let file = self.dir.join(file_name(address.path()));
        let client = self.client.lock().unwrap_or_else(PoisonError::into_inner).clone();
        // Without a server, there are the posters of the files of this PC, which anybody may read.
        let alone = || {
            let host = Url::parse(&silo::requests::posters()).ok().filter(|_| address.0.starts_with("http"))?;
            Client::new(host, None, None, || {}).ok()
        };
        let client = client.or_else(alone);
        let bytes = client.ok_or(artwork::Error::Missing)?.image(&address.0).await.map_err(|error| {
            log::debug!("image: {error}");
            artwork::Error::Missing
        })?;
        self.keep(&file, &bytes);
        Ok(bytes)
    }

    /// Written aside, then moved: a cut leaves no half image.
    fn keep(&self, file: &Path, bytes: &[u8]) {
        let part = file.with_extension(format!("part{:?}", std::thread::current().id()));
        let written = std::fs::create_dir_all(&self.dir)
            .and_then(|()| std::fs::write(&part, bytes))
            .and_then(|()| std::fs::rename(&part, file));
        if let Err(error) = written {
            log::warn!("an image cannot be kept: {error}");
        }
    }

    /// The logo of a channel. What follows the `?` can be what names the picture, so all of the address counts.
    fn logo(&self, address: &str) -> Result<Vec<u8>, artwork::Error> {
        let file = self.dir.join(file_name(address));
        if let Ok(bytes) = std::fs::read(&file) {
            return Ok(bytes);
        }
        let client = self.web.as_ref().ok_or(artwork::Error::Missing)?;
        let bytes = self.handle.block_on(feeds::fetch::small(client, address)).map_err(|error| {
            log::debug!("logo: {error}");
            artwork::Error::Missing
        })?;
        self.keep(&file, &bytes);
        Ok(bytes)
    }

    /// Brings the posters that were never shown, the newest titles first: a wall has to be there when it is scrolled.
    async fn posters(&self, db: &Db) {
        /// About a tenth of the space images may take.
        const MOST: usize = 1500;
        let Ok(library) = db.read() else { return };
        for poster in library.titles.iter().filter_map(|title| title.poster.as_ref()).take(MOST) {
            let Art::Silo(address) = poster else { continue };
            if !self.dir.join(file_name(address.path())).exists() {
                _ = self.fetch(address).await;
                // What is on screen goes first.
                tokio::time::sleep(BETWEEN_POSTERS).await;
            }
        }
    }
}

/// FNV-1a over 128 bits: short, stable across versions, and no collision to fear for a few thousand names.
fn file_name(path: &str) -> String {
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for byte in path.bytes() {
        hash = (hash ^ u128::from(byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    format!("{hash:032x}")
}

/// Forgets the images read the longest ago, past the space they may take.
fn prune(dir: &Path) {
    let Ok(files) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = files
        .flatten()
        .filter_map(|file| {
            let data = file.metadata().ok()?;
            Some((data.accessed().or_else(|_| data.modified()).ok()?, data.len(), file.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, size, path) in files {
        if total <= PICTURES {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_name_when_its_signature_changes() {
        let name = |address: &str| file_name(Remote(address.into()).path());
        assert_eq!(name("/a/b.jpg?sig=1"), name("/a/b.jpg?sig=2"));
        assert_ne!(name("/a/b.jpg"), name("/a/c.jpg"));
    }

    #[test]
    fn each_profile_has_its_database() {
        let paths = Paths { data: "/d".into(), cache: "/c".into(), session: None };
        let account = |server: &str, id: &str| Account {
            server: Some(server.into()),
            profile: Some(Who { id: id.into(), name: String::new() }),
        };
        let a = paths.database(&account("https://a.org/", "1"));
        assert_ne!(a, paths.database(&account("https://a.org/", "2")));
        assert_eq!(a, Path::new("/d/https---a-org--1.db"));
        assert_eq!(paths.database(&Account::default()), Path::new("/d/pc.db"));
    }
}
