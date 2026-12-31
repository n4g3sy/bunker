//! Accounts on servers that speak the Xtream API (`player_api.php`). There is no specification:
//! numbers come as text or as numbers, and what is missing may be null, empty or left out.

use std::collections::HashMap;

use reqwest::{Client, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use tv::playlist::{Address, Catchup, Channel, Playlist};
use url::Url;

use crate::fetch::web;
use crate::{Error, Result};

/// Of one answer. A list of 20,000 channels weighs about 10 MB.
const MOST: usize = 256 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Login {
    pub server: Address,
    pub user: Address,
    pub password: Address,
}

/// What the server says of the account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    /// Seconds since 1970. None: it does not end.
    pub expires: Option<i64>,
    /// How many streams may play at once: what limits several channels on one screen.
    pub streams: Option<u32>,
    /// The server sends MPEG-TS. Otherwise it is asked for HLS.
    ts: bool,
}

impl Login {
    /// Takes what people type: `host:8080` as well as `http://host:8080/`.
    pub fn new(server: &str, user: &str, password: &str) -> Result<Self> {
        let server = server.trim();
        let server = if server.contains("://") { server.to_owned() } else { format!("http://{server}") };
        let mut server = web(&Address::new(server))?;
        server.set_query(None);
        server.set_fragment(None);
        // Copied with a page at the end: `http://host:8080/player_api.php`.
        if server.path().ends_with(".php")
            && let Ok(mut path) = server.path_segments_mut()
        {
            path.pop();
        }
        Ok(Self {
            server: Address::new(server.as_str().trim_end_matches('/')),
            user: Address::new(user.trim()),
            password: Address::new(password.trim()),
        })
    }

    /// The account inside a playlist link such as `http://host/get.php?username=a&password=b`.
    pub fn from_link(link: &Address) -> Option<Self> {
        let url = web(link).ok()?;
        if !url.path().ends_with("/get.php") {
            return None;
        }
        let get = |key: &str| url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
        Self::new(url.as_str(), &get("username")?, &get("password")?).ok()
    }

    /// The guide that comes with the account.
    pub fn guide(&self) -> Result<Address> {
        self.page("xmltv.php", &[]).map(Address::new)
    }

    fn page(&self, page: &str, more: &[(&str, &str)]) -> Result<Url> {
        let mut url = self.path(&[page])?;
        url.query_pairs_mut()
            .append_pair("username", self.user.reveal())
            .append_pair("password", self.password.reveal())
            .extend_pairs(more);
        Ok(url)
    }

    fn path(&self, parts: &[&str]) -> Result<Url> {
        let mut url = web(&self.server)?;
        url.path_segments_mut().map_err(|()| Error::BadAddress)?.pop_if_empty().extend(parts);
        Ok(url)
    }

    fn stream(&self, id: u64, account: &Account) -> Result<Address> {
        let file = format!("{id}.{}", if account.ts { "ts" } else { "m3u8" });
        self.path(&["live", self.user.reveal(), self.password.reveal(), &file]).map(Address::new)
    }
}

pub(crate) async fn ask<T: DeserializeOwned>(client: &Client, url: Url) -> Result<T> {
    let mut answer = client.get(url).send().await?;
    match answer.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(Error::Login),
        status if !status.is_success() => return Err(Error::Refused(status.as_u16())),
        _ => {}
    }
    let mut body = Vec::new();
    while let Some(piece) = answer.chunk().await? {
        if body.len() + piece.len() > MOST {
            return Err(Error::TooBig);
        }
        body.extend_from_slice(&piece);
    }
    // The message of the parser could quote the answer, which repeats the login.
    serde_json::from_slice(&body).map_err(|_| Error::Unexpected)
}

/// Signs in, which only means asking what the account may do.
pub async fn account(client: &Client, login: &Login) -> Result<Account> {
    #[derive(Deserialize)]
    struct Answer {
        user_info: User,
    }
    #[derive(Deserialize)]
    struct User {
        #[serde(default, deserialize_with = "number")]
        auth: Option<i64>,
        #[serde(default, deserialize_with = "text")]
        status: Option<String>,
        #[serde(default, deserialize_with = "number")]
        exp_date: Option<i64>,
        #[serde(default, deserialize_with = "number")]
        max_connections: Option<i64>,
        #[serde(default)]
        allowed_output_formats: Value,
    }
    let Answer { user_info: user } = ask(client, login.page("player_api.php", &[])?).await?;
    let status = user.status.unwrap_or_default().to_lowercase();
    if user.auth == Some(0) || matches!(status.as_str(), "expired" | "banned" | "disabled") {
        return Err(Error::Login);
    }
    let formats = user.allowed_output_formats.as_array().cloned().unwrap_or_default();
    Ok(Account {
        expires: user.exp_date.filter(|&at| at > 0),
        // Zero is how servers say that there is no limit.
        streams: user.max_connections.and_then(|n| u32::try_from(n).ok()).filter(|&n| n > 0),
        ts: formats.is_empty() || formats.iter().any(|f| f == "ts"),
    })
}

/// The live channels of the account, in the shape of a playlist.
pub async fn playlist(client: &Client, login: &Login) -> Result<(Account, Playlist)> {
    #[derive(Deserialize)]
    struct Category {
        #[serde(default, deserialize_with = "text")]
        category_id: Option<String>,
        #[serde(default, deserialize_with = "text")]
        category_name: Option<String>,
    }
    let account = account(client, login).await?;
    let list = |action| login.page("player_api.php", &[("action", action)]);
    let categories: Vec<Category> = ask(client, list("get_live_categories")?).await?;
    let categories: HashMap<_, _> =
        categories.into_iter().filter_map(|c| Some((c.category_id?, c.category_name?))).collect();
    // One at a time: a channel that makes no sense must not hide the others.
    let streams: Vec<Value> = ask(client, list("get_live_streams")?).await?;
    let channels = streams
        .into_iter()
        .filter_map(|s| serde_json::from_value::<Stream>(s).ok())
        .filter_map(|s| s.channel(login, &account, &categories))
        .collect();
    Ok((account, Playlist { guides: vec![login.guide()?], channels }))
}

#[derive(Deserialize)]
struct Stream {
    #[serde(default, deserialize_with = "number")]
    num: Option<i64>,
    #[serde(default, deserialize_with = "text")]
    name: Option<String>,
    #[serde(default, deserialize_with = "number")]
    stream_id: Option<i64>,
    #[serde(default, deserialize_with = "text")]
    stream_icon: Option<String>,
    #[serde(default, deserialize_with = "text")]
    epg_channel_id: Option<String>,
    #[serde(default, deserialize_with = "text")]
    category_id: Option<String>,
    #[serde(default, deserialize_with = "number")]
    tv_archive: Option<i64>,
    #[serde(default, deserialize_with = "number")]
    tv_archive_duration: Option<i64>,
}

impl Stream {
    fn channel(self, login: &Login, account: &Account, categories: &HashMap<String, String>) -> Option<Channel> {
        let id = u64::try_from(self.stream_id?).ok()?;
        let catchup = (self.tv_archive == Some(1)).then(|| Catchup {
            kind: "xc".into(),
            source: None,
            days: self.tv_archive_duration.and_then(|d| u32::try_from(d).ok()).filter(|&d| d > 0),
        });
        Some(Channel {
            name: self.name?,
            address: login.stream(id, account).ok()?,
            guide_id: self.epg_channel_id,
            guide_name: None,
            number: self.num.map(|n| n.to_string()),
            logo: self.stream_icon,
            groups: self.category_id.and_then(|id| categories.get(&id).cloned()).into_iter().collect(),
            shift_minutes: 0,
            catchup,
            headers: Vec::new(),
        })
    }
}

fn number<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<Option<i64>, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(b.into()),
        _ => None,
    })
}

fn text<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(s) => Some(s.trim().to_owned()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}
