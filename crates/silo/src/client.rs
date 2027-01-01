use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use reqwest::header::RETRY_AFTER;
use reqwest::{Method, RequestBuilder, Response, StatusCode, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::Host;

use crate::error::{Error, Problem, Result};
use crate::types::{Refreshed, SystemInfo};

/// Refreshed this long before they expire, so that a request does not fail for a second of difference between clocks.
const EARLY: Duration = Duration::from_secs(60);
/// Waited at most when the server asks to come back later.
const PATIENCE: Duration = Duration::from_secs(30);
const TRIES: u32 = 3;

/// What keeps the user signed in. Goes to the keyring, never to a log.
#[derive(Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
}

/// The profile that acts, and the proof that its PIN was given.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Proof {
    pub id: String,
    pub token: Option<String>,
}

type Keep = Box<dyn Fn() + Send + Sync>;

struct Session {
    tokens: Mutex<Option<(Tokens, Instant)>>,
    /// One refresh at a time: the refresh token is used once.
    refreshing: tokio::sync::Mutex<()>,
    /// Told each time the tokens change, to keep them.
    keep: Keep,
}

/// Cheap to clone. All clones share the session. Each keeps its profile: work started for one never goes on as another.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    /// For what may start a conversion.
    patient: reqwest::Client,
    base: Url,
    session: Arc<Session>,
    profile: Option<Proof>,
}

/// In whose name a request is sent.
#[derive(Clone, Copy, PartialEq)]
enum As {
    Profile,
    /// The server checks any profile it is given. Choosing one must work when the last one is locked or gone.
    Account,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether an address can only be on the user's own network, where servers often have no certificate.
fn at_home(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => {
            let [a, b, ..] = ip.octets();
            // The last one is the range of private networks such as NetBird and Tailscale.
            ip.is_private() || ip.is_loopback() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Some(Host::Domain(name)) => {
            !name.contains('.') || [".local", ".lan", ".home.arpa", ".internal"].iter().any(|end| name.ends_with(end))
        }
        None => false,
    }
}

/// The addresses to try for what was typed: `silo.example.org`, `192.168.1.4:8080`, or a whole address. Without
/// encryption only at home, or when it was typed: the password would be readable on the way.
pub fn origin(typed: &str) -> Vec<Url> {
    let typed = typed.trim().trim_end_matches('/');
    let parse = |text: String| {
        let url = Url::parse(&text).ok()?;
        let plain = Url::parse(&url.origin().ascii_serialization()).ok()?;
        url.has_host().then_some(plain)
    };
    if typed.is_empty() {
        return Vec::new();
    }
    if typed.starts_with("http://") || typed.starts_with("https://") {
        return parse(typed.to_owned()).into_iter().collect();
    }
    let plain = parse(format!("http://{typed}")).filter(at_home);
    parse(format!("https://{typed}")).into_iter().chain(plain).collect()
}

/// How long the server may be silent.
const SILENCE: Duration = Duration::from_secs(20);
/// The same when it has to convert a film first: it gives FFmpeg 30 seconds for the start, and stops it when nobody
/// waits any more.
const CONVERSION: Duration = Duration::from_secs(45);

fn http(silence: Duration) -> Result<reqwest::Client> {
    // The session must not follow a redirection to somebody else.
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        let same = attempt.previous().last().is_some_and(|from| from.origin() == attempt.url().origin());
        if same && attempt.previous().len() < 5 { attempt.follow() } else { attempt.stop() }
    });
    reqwest::Client::builder()
        .user_agent(concat!("Bunker/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(6))
        .read_timeout(silence)
        .redirect(policy)
        .build()
        .map_err(|error| Error::Unexpected(error.to_string()))
}

impl Client {
    /// Finds the server behind what was typed. HTTPS first.
    pub async fn discover(typed: &str) -> Result<(Url, SystemInfo)> {
        let http = http(SILENCE)?;
        let mut last = Error::NotSilo;
        for base in origin(typed) {
            let answer = http.get(format!("{base}api/v2/system/info")).send().await;
            last = match answer {
                Ok(answer) if answer.status().is_success() => match answer.json::<SystemInfo>().await {
                    Ok(info) if info.api_major == 2 => return Ok((base, info)),
                    _ => Error::NotSilo,
                },
                Ok(answer) if matches!(answer.status().as_u16(), 502..=504) => Error::Offline,
                Ok(_) => Error::NotSilo,
                Err(error) => error.into(),
            };
        }
        Err(last)
    }

    /// `keep` is told each time the tokens changed and have to be kept.
    pub fn new(
        base: Url,
        tokens: Option<Tokens>,
        profile: Option<Proof>,
        keep: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        // When a kept token expires is not known: the first refusal tells.
        let far = Instant::now() + Duration::from_secs(24 * 3600);
        let session = Session {
            tokens: Mutex::new(tokens.map(|t| (t, far))),
            refreshing: tokio::sync::Mutex::new(()),
            keep: Box::new(keep),
        };
        Ok(Self { http: http(SILENCE)?, patient: http(CONVERSION)?, base, session: Arc::new(session), profile })
    }

    pub fn base(&self) -> &Url {
        &self.base
    }

    pub fn signed_in(&self) -> bool {
        lock(&self.session.tokens).is_some()
    }

    pub fn tokens(&self) -> Option<Tokens> {
        lock(&self.session.tokens).as_ref().map(|(tokens, _)| tokens.clone())
    }

    /// The same session, for another profile.
    pub fn acting_as(&self, profile: Option<Proof>) -> Self {
        Self { profile, ..self.clone() }
    }

    pub fn profile(&self) -> Option<&Proof> {
        self.profile.as_ref()
    }

    pub(crate) fn set_tokens(&self, tokens: Option<Tokens>, expires_in: u64) {
        let until = Instant::now() + Duration::from_secs(expires_in);
        *lock(&self.session.tokens) = tokens.map(|t| (t, until));
        (self.session.keep)();
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}api/v2{path}", self.base)
    }

    pub(crate) fn socket_url(&self, path: &str) -> String {
        self.url(path).replacen("http", "ws", 1)
    }

    /// A media address as the server gives it, often relative.
    pub fn absolute(&self, address: &str) -> Result<Url> {
        self.base.join(address).map_err(|error| Error::Unexpected(error.to_string()))
    }

    /// Bytes of an image. Its address is signed: no session is sent, and it may be on another host.
    pub async fn image(&self, address: &str) -> Result<Vec<u8>> {
        let answer = self.http.get(self.absolute(address)?).send().await?;
        let answer = checked(answer).await?;
        Ok(answer.bytes().await?.to_vec())
    }

    pub(crate) async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let answer = self.send(As::Profile, true, || self.http.get(self.with(path, query))).await?;
        Ok(answer.json().await?)
    }

    pub(crate) async fn get_as_account<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Ok(self.send(As::Account, true, || self.http.get(self.url(path))).await?.json().await?)
    }

    pub(crate) async fn post_as_account<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        Ok(self.send(As::Account, false, || self.http.post(self.url(path)).json(body)).await?.json().await?)
    }

    pub(crate) async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let answer = self.send(As::Profile, false, || self.http.post(self.url(path)).json(body)).await?;
        Ok(answer.json().await?)
    }

    /// For what the server only answers once it converted the start of a film.
    pub(crate) async fn post_patiently<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let answer = self.send(As::Profile, false, || self.patient.post(self.url(path)).json(body)).await?;
        Ok(answer.json().await?)
    }

    /// For the operations that answer nothing.
    pub(crate) async fn tell(&self, method: Method, path: &str) -> Result<()> {
        self.send(As::Profile, false, || self.http.request(method.clone(), self.url(path))).await.map(drop)
    }

    /// Same, with a body.
    pub(crate) async fn tell_with(&self, method: Method, path: &str, body: &impl Serialize) -> Result<()> {
        let build = || self.http.request(method.clone(), self.url(path)).json(body);
        self.send(As::Profile, false, build).await.map(drop)
    }

    /// Same, with an answer.
    pub(crate) async fn answer_with<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let build = || self.http.request(method.clone(), self.url(path)).json(body);
        Ok(self.send(As::Profile, false, build).await?.json().await?)
    }

    /// Any request, with headers of its own.
    pub(crate) async fn with_headers(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
        body: Option<&serde_json::Value>,
    ) -> Result<Response> {
        let build = || {
            let request = self.http.request(method.clone(), self.with(path, query));
            let request = headers.iter().fold(request, |request, (name, value)| request.header(*name, *value));
            match body {
                Some(body) => request.json(body),
                None => request,
            }
        };
        self.send(As::Profile, method == Method::GET, build).await
    }

    /// Bytes that belong to a film being played, at an address the server gave. The session only goes to its own server.
    pub(crate) async fn media(&self, address: &str) -> Result<Vec<u8>> {
        let url = self.absolute(address)?;
        let answer = match url.origin() == self.base.origin() {
            true => self.send(As::Profile, true, || self.http.get(url.clone())).await?,
            false => checked(self.http.get(url).send().await?).await?,
        };
        Ok(answer.bytes().await?.to_vec())
    }

    /// Without a session: signing in.
    pub(crate) async fn post_open<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let answer = self.http.post(self.url(path)).json(body).send().await?;
        Ok(checked(answer).await?.json().await?)
    }

    fn with(&self, path: &str, query: &[(&str, &str)]) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("/api/v2{path}"));
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    /// Sends with the session, renews it once if it was refused, and waits when the server asks to. `again` says that
    /// sending twice is harmless.
    async fn send(&self, who: As, again: bool, build: impl Fn() -> RequestBuilder) -> Result<Response> {
        let mut renewed = false;
        let mut tries = 0;
        loop {
            let access = self.access().await?;
            let mut request = build().bearer_auth(&access);
            if let Some(profile) = self.profile().filter(|_| who == As::Profile) {
                request = request.header("X-Profile-Id", &profile.id);
                if let Some(token) = &profile.token {
                    request = request.header("X-Profile-Token", token);
                }
            }
            let answer = request.send().await?;
            if answer.status() == StatusCode::UNAUTHORIZED && !renewed {
                renewed = true;
                self.renew(&access).await?;
                continue;
            }
            tries += 1;
            let wait = retry_after(&answer);
            let busy = matches!(answer.status(), StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE);
            match wait {
                Some(wait) if again && busy && tries < TRIES && wait <= PATIENCE => tokio::time::sleep(wait).await,
                _ => return checked(answer).await,
            }
        }
    }

    /// A valid access token.
    pub(crate) async fn access(&self) -> Result<String> {
        let (access, late) = match &*lock(&self.session.tokens) {
            Some((tokens, until)) => (tokens.access.clone(), Instant::now() + EARLY >= *until),
            None => return Err(Error::SignedOut),
        };
        if late { self.renew(&access).await } else { Ok(access) }
    }

    pub(crate) async fn renew_now(&self) -> Result<()> {
        let access = lock(&self.session.tokens).as_ref().map(|(tokens, _)| tokens.access.clone());
        self.renew(&access.ok_or(Error::SignedOut)?).await.map(drop)
    }

    /// Replaces the access token `old`. Requests that arrive together share one refresh.
    async fn renew(&self, old: &str) -> Result<String> {
        let _one = self.session.refreshing.lock().await;
        let tokens = lock(&self.session.tokens).as_ref().map(|(tokens, _)| tokens.clone());
        let Some(tokens) = tokens else { return Err(Error::SignedOut) };
        if tokens.access != old {
            return Ok(tokens.access);
        }
        let body = serde_json::json!({ "refresh_token": tokens.refresh });
        match self.post_open::<Refreshed>("/auth/refresh", &body).await {
            Ok(new) => {
                let access = new.access_token.clone();
                self.set_tokens(Some(Tokens { access: new.access_token, refresh: new.refresh_token }), new.expires_in);
                Ok(access)
            }
            // Only a refused refresh ends the session.
            Err(Error::Refused { status: 401, .. }) => {
                self.set_tokens(None, 0);
                Err(Error::SignedOut)
            }
            Err(error) => Err(error),
        }
    }
}

fn retry_after(answer: &Response) -> Option<Duration> {
    let seconds = answer.headers().get(RETRY_AFTER)?.to_str().ok()?.parse().ok()?;
    Some(Duration::from_secs(seconds))
}

async fn checked(answer: Response) -> Result<Response> {
    let status = answer.status();
    if status.is_success() {
        return Ok(answer);
    }
    let retry_after = retry_after(&answer);
    let problem: Problem = answer.json().await.unwrap_or_default();
    Err(problem.into_error(status.as_u16(), retry_after))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With shorter times than the real ones.
    #[tokio::test]
    async fn only_a_conversion_is_waited_for() {
        let mock = mock_silo::Mock::start(mock_silo::Options::default()).unwrap();
        let mut client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
        client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
        client.http = http(Duration::from_millis(300)).unwrap();
        mock.set_slow(Some(Duration::from_millis(900)));
        let body = serde_json::json!({});
        let usual = client.post::<serde_json::Value>("/playback/start", &body).await;
        assert!(matches!(usual, Err(Error::Offline)));
        // The mock does not take an empty question, but it is heard.
        let patient = client.post_patiently::<serde_json::Value>("/playback/start", &body).await;
        assert!(matches!(patient, Ok(_) | Err(Error::Refused { .. })));
    }

    #[test]
    fn an_address_is_completed() {
        let all = |typed: &str| origin(typed).iter().map(Url::to_string).collect::<Vec<_>>();
        assert_eq!(all("http://silo.example.org"), ["http://silo.example.org/"]);
        assert_eq!(all("http://10.0.0.4:8080/activate?x=1"), ["http://10.0.0.4:8080/"]);
        assert_eq!(all("10.0.0.4:8080")[1], "http://10.0.0.4:8080/");
        // A password never goes out in clear because a certificate is wrong.
        assert_eq!(all(" silo.example.org/ "), ["https://silo.example.org/"]);
        assert_eq!(all("8.8.8.8"), ["https://8.8.8.8/"]);
        for home in ["nas:8080", "silo.local", "100.77.1.2", "[fd00::1]"] {
            assert_eq!(all(home).len(), 2, "{home}");
        }
        assert!(all("").is_empty() && all("not an address").is_empty());
    }
}
