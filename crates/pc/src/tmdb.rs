//! The Movie Database, only when the user has given a key. The key is never logged nor part of an error.

use std::fmt;
use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;
use tokio::sync::Mutex;
use tokio::time::Instant;
use url::Url;

use crate::text::fold;
use crate::{Kind, Source, Work};

/// The address of the service. Its images are elsewhere: `https://image.tmdb.org/t/p/<size><path>`.
pub const HOST: &str = "https://api.themoviedb.org/3";
/// Half of what the service tolerates.
const BETWEEN: Duration = Duration::from_millis(50);
const TRIES: u32 = 3;
const LONGEST_WAIT: u64 = 10;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("TMDB cannot be reached. Check the network; nothing was lost.")]
    Offline,
    #[error("TMDB refused the key. Check it in the settings.")]
    BadKey,
    #[error("TMDB asks to slow down. Try again in a few minutes.")]
    RateLimited,
    #[error("TMDB answered with an error ({0}). Try again later.")]
    Server(u16),
    #[error("TMDB sent an answer that cannot be read. Try again later.")]
    Unexpected,
    #[error("The address of TMDB is not valid")]
    Address,
}

/// Something to ask. Taken from [`crate::Index::lookups`].
#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    key: String,
    query: Query,
}

#[derive(Clone, Debug, PartialEq)]
enum Query {
    Id(Kind, u64),
    Imdb(Kind, String),
    Title(Kind, String, u16),
}

/// What TMDB said, to be given to [`crate::Index::record`]. That it knows nothing is an answer too.
#[derive(Clone, Debug)]
pub struct Answer {
    pub(crate) key: String,
    pub(crate) language: String,
    pub(crate) work: Option<Work>,
}

impl Answer {
    pub fn work(&self) -> Option<&Work> {
        self.work.as_ref()
    }
}

impl Lookup {
    pub(crate) fn of(work: &Work, by: Source) -> Option<Self> {
        let kind = work.kind;
        let what = path_of(kind);
        let (key, query) = if let Some(id) = work.tmdb {
            (format!("id:{what}:{id}"), Query::Id(kind, id))
        } else if by == Source::Hand {
            // Typed by hand: the user has said all there is to say.
            return None;
        } else if let Some(imdb) = &work.imdb {
            (format!("imdb:{what}:{imdb}"), Query::Imdb(kind, imdb.clone()))
        } else {
            // Without a year nothing found would be sure enough to be taken.
            let year = work.year?;
            let folded = fold(&work.title);
            if folded.is_empty() {
                return None;
            }
            (format!("title:{what}:{year}:{folded}"), Query::Title(kind, work.title.clone(), year))
        };
        Some(Self { key, query })
    }

    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    pub fn kind(&self) -> Kind {
        match &self.query {
            Query::Id(kind, _) | Query::Imdb(kind, _) | Query::Title(kind, ..) => *kind,
        }
    }

    /// The identifier on TMDB, when it is known.
    pub fn id(&self) -> Option<u64> {
        match &self.query {
            Query::Id(_, id) => Some(*id),
            _ => None,
        }
    }

    /// The title and the year to look for, when there is no identifier.
    pub fn title(&self) -> Option<(&str, u16)> {
        match &self.query {
            Query::Title(_, title, year) => Some((title, *year)),
            _ => None,
        }
    }

    /// What somebody else than [`Tmdb`] found: a server that asks TMDB itself.
    pub fn answer(&self, language: &str, work: Option<Work>) -> Answer {
        Answer { key: self.key.clone(), language: language.to_owned(), work }
    }
}

fn path_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Film => "movie",
        Kind::Series => "tv",
    }
}

enum Key {
    /// A v3 key, sent in the address.
    Short(String),
    /// A v4 token, sent in a header.
    Token(String),
}

pub struct Tmdb {
    http: reqwest::Client,
    base: Url,
    key: Key,
    language: String,
    next: Mutex<Instant>,
}

impl fmt::Debug for Tmdb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tmdb").field("base", &self.base.as_str()).field("language", &self.language).finish()
    }
}

#[derive(Deserialize)]
struct Page {
    results: Vec<Item>,
    #[serde(default)]
    total_pages: u32,
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    movie_results: Vec<Item>,
    #[serde(default)]
    tv_results: Vec<Item>,
}

/// A film or a series, as a search and as its own page say it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Item {
    id: u64,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    runtime: Option<u32>,
    episode_run_time: Vec<u32>,
    imdb_id: Option<String>,
    external_ids: Option<ExternalIds>,
    created_by: Vec<Person>,
    credits: Option<Credits>,
}

#[derive(Deserialize)]
struct ExternalIds {
    imdb_id: Option<String>,
}

#[derive(Deserialize)]
struct Credits {
    #[serde(default)]
    crew: Vec<Person>,
}

#[derive(Deserialize)]
struct Person {
    name: String,
    #[serde(default)]
    job: String,
}

impl Item {
    fn year(&self) -> Option<u16> {
        let date = self.release_date.as_ref().or(self.first_air_date.as_ref())?;
        date.get(..4)?.parse().ok()
    }

    fn work(self, kind: Kind) -> Work {
        let year = self.year();
        let directors =
            self.credits.iter().flat_map(|c| &c.crew).filter(|p| p.job == "Director").map(|p| p.name.as_str());
        let by: Vec<&str> = match kind {
            Kind::Film => directors.collect(),
            Kind::Series => self.created_by.iter().map(|p| p.name.as_str()).collect(),
        };
        let director = by.join(", ");
        let present = |s: Option<String>| s.filter(|s| !s.is_empty());
        Work {
            kind,
            title: self.title.or(self.name).unwrap_or_default(),
            year,
            tmdb: Some(self.id),
            imdb: present(self.imdb_id).or_else(|| present(self.external_ids.and_then(|e| e.imdb_id))),
            overview: self.overview.unwrap_or_default(),
            director,
            runtime: self.runtime.or_else(|| self.episode_run_time.first().copied()).filter(|&m| m > 0),
            poster: present(self.poster_path),
            backdrop: present(self.backdrop_path),
        }
    }

    /// The same folded title, in the language asked or in the original one, and a year at most one off.
    fn is(&self, folded: &str, year: u16) -> bool {
        let titles = [&self.title, &self.name, &self.original_title, &self.original_name];
        titles.into_iter().flatten().any(|t| fold(t) == folded) && self.year().is_some_and(|y| y.abs_diff(year) <= 1)
    }
}

impl Tmdb {
    /// `host` is [`HOST`] outside tests, `language` such as `fr-FR`, `key` a v3 key or a v4 token.
    pub fn new(host: &str, key: &str, language: &str) -> Result<Self, Error> {
        let key = key.trim();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::BadKey);
        }
        let short = key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit());
        let key = if short { Key::Short(key.to_owned()) } else { Key::Token(key.to_owned()) };
        let base = Url::parse(host).ok().filter(|u| u.has_host()).ok_or(Error::Address)?;
        // No redirect: the service makes none, and following one could hand the key to another address.
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| Error::Offline)?;
        Ok(Self { http, base, key, language: language.to_owned(), next: Mutex::new(Instant::now()) })
    }

    pub fn language(&self) -> &str {
        &self.language
    }

    /// Candidates for a match by hand, the most likely first. The year only orders them.
    pub async fn search(&self, kind: Kind, title: &str, year: Option<u16>) -> Result<Vec<Work>, Error> {
        let mut found = self.page(kind, title, None).await?.results;
        if let Some(year) = year {
            found.sort_by_key(|i| i.year().map_or(u16::MAX, |y| y.abs_diff(year)));
        }
        Ok(found.into_iter().map(|i| i.work(kind)).collect())
    }

    /// Everything about one film or series.
    pub async fn details(&self, kind: Kind, id: u64) -> Result<Work, Error> {
        self.item(kind, id).await?.ok_or(Error::Server(404))
    }

    pub async fn look_up(&self, lookup: &Lookup) -> Result<Answer, Error> {
        let work = match &lookup.query {
            Query::Id(kind, id) => self.item(*kind, *id).await?,
            Query::Imdb(kind, imdb) => {
                let found: Option<Found> = self.get(&["find", imdb], &[("external_source", "imdb_id".into())]).await?;
                let item = found.and_then(|f| match kind {
                    Kind::Film => f.movie_results.into_iter().next(),
                    Kind::Series => f.tv_results.into_iter().next(),
                });
                match item {
                    Some(item) => self.item(*kind, item.id).await?,
                    None => None,
                }
            }
            Query::Title(kind, title, year) => match self.sure(*kind, title, *year).await? {
                Some(id) => self.item(*kind, id).await?,
                None => None,
            },
        };
        Ok(Answer { key: lookup.key.clone(), language: self.language.clone(), work })
    }

    /// The one result that can only be this title.
    async fn sure(&self, kind: Kind, title: &str, year: u16) -> Result<Option<u64>, Error> {
        let folded = fold(title);
        let mut page = self.page(kind, title, None).await?;
        // A common word has pages of results: the year brings the right ones to the first.
        if page.total_pages > 1 && !page.results.iter().any(|i| i.is(&folded, year)) {
            page = self.page(kind, title, Some(year)).await?;
        }
        let mut same = page.results.iter().filter(|i| i.is(&folded, year));
        Ok(match (same.next(), same.next()) {
            (Some(one), None) => Some(one.id),
            _ => None,
        })
    }

    async fn page(&self, kind: Kind, title: &str, year: Option<u16>) -> Result<Page, Error> {
        let mut query = vec![("query", title.to_owned())];
        if let Some(year) = year {
            let name = match kind {
                Kind::Film => "year",
                Kind::Series => "first_air_date_year",
            };
            query.push((name, year.to_string()));
        }
        self.get(&["search", path_of(kind)], &query).await?.ok_or(Error::Server(404))
    }

    async fn item(&self, kind: Kind, id: u64) -> Result<Option<Work>, Error> {
        let more = match kind {
            Kind::Film => "credits",
            Kind::Series => "external_ids",
        };
        let id = id.to_string();
        let item: Option<Item> = self.get(&[path_of(kind), &id], &[("append_to_response", more.to_owned())]).await?;
        Ok(item.map(|i| i.work(kind)))
    }

    /// `None` when there is nothing at this address.
    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, String)],
    ) -> Result<Option<T>, Error> {
        let mut url = self.base.clone();
        url.path_segments_mut().map_err(|()| Error::Address)?.pop_if_empty().extend(path);
        url.query_pairs_mut().extend_pairs(query).append_pair("language", &self.language);
        if let Key::Short(key) = &self.key {
            url.query_pairs_mut().append_pair("api_key", key);
        }
        for attempt in 1.. {
            self.turn().await;
            let mut request = self.http.get(url.clone());
            if let Key::Token(token) = &self.key {
                request = request.bearer_auth(token);
            }
            // The errors of the client carry the address, and the address may carry the key: they are dropped.
            let response = request.send().await.map_err(|_| Error::Offline)?;
            match response.status() {
                StatusCode::OK => {
                    let body = response.bytes().await.map_err(|_| Error::Offline)?;
                    return serde_json::from_slice(&body).map(Some).map_err(|_| Error::Unexpected);
                }
                StatusCode::NOT_FOUND => return Ok(None),
                StatusCode::UNAUTHORIZED => return Err(Error::BadKey),
                StatusCode::TOO_MANY_REQUESTS if attempt < TRIES => {
                    let asked = response.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok());
                    let wait = Duration::from_secs(asked.unwrap_or(1u64).min(LONGEST_WAIT));
                    // Every request waits, not only this one.
                    *self.next.lock().await = Instant::now() + wait;
                }
                StatusCode::TOO_MANY_REQUESTS => return Err(Error::RateLimited),
                status => return Err(Error::Server(status.as_u16())),
            }
        }
        Err(Error::RateLimited)
    }

    async fn turn(&self) {
        let mut next = self.next.lock().await;
        tokio::time::sleep_until(*next).await;
        *next = Instant::now() + BETWEEN;
    }
}
