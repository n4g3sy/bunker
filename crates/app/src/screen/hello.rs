//! Signing in: the server, the browser or a password, then who watches.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Focusable, IntoElement, MouseButton, SharedString, Task, Window, div, px};
use library::{Art, Remote};
use silo::together::Rooms;
use silo::types::Profile;
use silo::{Client, Error, Poll, Proof, Url, Waiting};
use ui::anim::{Entrance, use_spring};
use ui::spring::Tune;
use ui::theme::{Type, theme};
use ui::{Button, Look, TextField, art};

use super::Screen;
use crate::NAME;
use crate::backend::{Account, Content, Session, Who};
use crate::i18n::tr;
use crate::state::View;

const WIDTH: f32 = 500.;
const PAD: f32 = 32.;
const TOP: f32 = 28.;
const GAP: f32 = 10.;
/// How long the server has to answer that a session is over.
const SIGN_OUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Server,
    Browser,
    Password,
    Profiles,
    Pin,
}

pub(super) struct Hello {
    pub step: Step,
    pub server: Option<Url>,
    pub address: Entity<TextField>,
    pub user: Entity<TextField>,
    pub password: Entity<TextField>,
    pub pin: Entity<TextField>,
    pub waiting: Option<Waiting>,
    pub profiles: Vec<Profile>,
    /// The profile under the pointer or reached with the arrows.
    picked: Option<usize>,
    pub chosen: Option<Who>,
    /// The server that is left for another one. Giving up leads back to it.
    before: Option<Before>,
    /// It was asked from the settings: they come back if nothing changes.
    from_settings: bool,
    /// The session ended and nobody signed in again: the step to go on with.
    pub ended: Option<Step>,
    pub problem: Option<String>,
    pub busy: bool,
    entered: Entrance,
    /// What was asked to the server. Dropped when the user goes elsewhere.
    task: Option<Task<()>>,
    keeping: Task<()>,
}

struct Before {
    client: Client,
    session: Option<Session>,
}

/// A line of the panel and its height: the panel is as tall as what it holds, and moves when it changes.
type Line = (f32, AnyElement);

impl Hello {
    pub fn new(cx: &mut Context<Screen>) -> Self {
        let field = |fr: &'static str, en: &'static str, cx: &mut Context<Screen>| {
            cx.new(|cx| TextField::new(tr(fr, en).to_owned(), cx))
        };
        let secret = |fr: &'static str, en: &'static str, cx: &mut Context<Screen>| {
            cx.new(|cx| TextField::new(tr(fr, en).to_owned(), cx).secret())
        };
        let address = field("silo.exemple.fr", "silo.example.org", cx);
        if std::env::var_os("BUNKER_MOCK").is_some() {
            address.update(cx, |a, cx| a.set_text("http://127.0.0.1:4300", cx));
        }
        Self {
            step: Step::Server,
            server: None,
            address,
            user: field("Nom d’utilisateur", "User name", cx),
            password: secret("Mot de passe", "Password", cx),
            pin: secret("Code PIN", "PIN", cx),
            waiting: None,
            profiles: Vec::new(),
            picked: None,
            chosen: None,
            before: None,
            from_settings: false,
            ended: None,
            problem: None,
            busy: false,
            entered: Entrance::now(),
            task: None,
            keeping: Task::ready(()),
        }
    }
}

/// What to say, and what to do.
fn explain(error: &Error) -> String {
    let text = match error {
        Error::NotSilo => {
            tr("Pas de serveur Silo à cette adresse. Vérifie-la.", "No Silo server there. Check the address.")
        }
        Error::Offline => tr(
            "Le serveur ne répond pas. Vérifie l’adresse et le réseau.",
            "No answer. Check the address and the network.",
        ),
        Error::Refused { status: 429, .. } => {
            tr("Trop d’essais. Attends quelques minutes.", "Too many tries. Wait a few minutes.")
        }
        Error::Refused { status: 401 | 403, .. } => {
            tr("Nom ou mot de passe incorrect.", "Wrong user name or password.")
        }
        _ => tr("Le serveur a refusé. Réessaie.", "The server refused. Try again."),
    };
    text.to_owned()
}

/// As the user sees it: `silo.example.org`, or with its port.
pub(super) fn host(server: &Url) -> String {
    let name = server.host_str().unwrap_or_default();
    server.port().map_or_else(|| name.to_owned(), |port| format!("{name}:{port}"))
}

impl Screen {
    /// Shows the sign-in from the step that makes sense.
    pub(super) fn greet(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.view != View::Hello {
            self.hello.from_settings = self.state.page == crate::state::Page::Settings;
        }
        self.state.view = View::Hello;
        self.state.close_drawer();
        if self.settings.setting_up {
            self.setup.show_silo();
        }
        if let Some(account) = self.backend.as_ref().and_then(|b| b.account.as_ref()) {
            self.hello.server = account.server.as_ref().and_then(|s| Url::parse(s).ok());
            self.hello.chosen = account.profile.clone();
        }
        self.step(step, window, cx);
        self.changed(cx);
    }

    /// Another server, or the same one at another address. The one of now stays until somebody signed in there.
    pub(super) fn change_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.greet(Step::Server, window, cx);
        if let Some(server) = &self.hello.server {
            let address = host(server);
            self.hello.address.update(cx, |field, cx| {
                field.set_text(address, cx);
                field.select_all(cx);
            });
        }
    }

    /// Nobody signed in on the other server.
    pub(super) fn back_to_server(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self.hello.before.take() else { return };
        let server = before.client.base().clone();
        if let Some(backend) = &mut self.backend {
            match backend.connect(server.clone(), before.session) {
                Ok(_) => backend.serve(),
                Err(error) => log::warn!("the server of before: {error}"),
            }
        }
        self.hello.server = Some(server);
        self.keep_session(cx);
    }

    /// Somebody signed in elsewhere: the session of before is over, there and in the keyring.
    fn leave_before(&mut self, now: Option<&Url>, cx: &mut Context<Self>) {
        let Some(before) = self.hello.before.take().filter(|b| Some(b.client.base()) != now) else { return };
        let Some(backend) = &self.backend else { return };
        if backend.session_file().is_none() {
            cx.delete_credentials(before.client.base().as_ref()).detach();
        }
        let left = backend.run(async move { tokio::time::timeout(SIGN_OUT, before.client.sign_out()).await.is_ok() });
        cx.background_executor().spawn(async move { _ = left.await }).detach();
    }

    pub(super) fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let hello = &mut self.hello;
        (hello.step, hello.problem, hello.busy, hello.task) = (step, None, false, None);
        hello.entered = Entrance::now();
        self.drop_waiting();
        let hello = &self.hello;
        let field = match step {
            Step::Server => Some(&hello.address),
            Step::Password => Some(&hello.user),
            Step::Pin => Some(&hello.pin),
            Step::Browser | Step::Profiles => None,
        };
        let focus = field.map_or(self.focus.clone(), |field| field.focus_handle(cx));
        window.focus(&focus, cx);
        cx.notify();
    }

    /// A code nobody waits for must not be approved later.
    fn drop_waiting(&mut self) {
        if let (Some(waiting), Some(backend)) = (self.hello.waiting.take(), &self.backend)
            && let Some(client) = backend.client.clone()
        {
            drop(backend.run(async move { client.cancel_sign_in(&waiting).await }));
        }
    }

    /// Asks the server something, then does `then` with the answer.
    fn ask<T: Send + 'static>(
        &mut self,
        work: impl Future<Output = silo::Result<T>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(backend) = &self.backend else { return };
        let answer = backend.run(work);
        (self.hello.busy, self.hello.problem) = (true, None);
        self.hello.task = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.hello.busy = false;
                match answer {
                    Some(Ok(answer)) => then(this, answer, window, cx),
                    Some(Err(error)) => {
                        this.hello.problem = Some(explain(&error));
                        // The next try is typed over this one.
                        this.hello.password.update(cx, |field, cx| field.select_all(cx));
                    }
                    None => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Enter: the main button of the step.
    pub(super) fn hello_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hello.busy {
            return;
        }
        match self.hello.step {
            Step::Server => self.find_server(window, cx),
            Step::Browser => self.open_browser(window, cx),
            Step::Password => self.give_password(window, cx),
            Step::Pin => self.give_pin(window, cx),
            Step::Profiles => {
                let picked = self.hello.profiles.get(self.hello.picked.unwrap_or(0)).cloned();
                if let Some(profile) = picked {
                    self.choose(profile, window, cx);
                }
            }
        }
    }

    /// The arrows, in the list of profiles.
    pub(super) fn hello_walk(&mut self, down: bool, cx: &mut Context<Self>) {
        let last = self.hello.profiles.len().saturating_sub(1);
        self.hello.picked = Some(match self.hello.picked {
            None => 0,
            Some(k) if down => (k + 1).min(last),
            Some(k) => k.saturating_sub(1),
        });
        cx.notify();
    }

    /// Tab: the other field.
    pub(super) fn hello_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hello.step == Step::Password {
            let user = self.hello.user.focus_handle(cx);
            let next = if user.is_focused(window) { self.hello.password.focus_handle(cx) } else { user };
            window.focus(&next, cx);
        }
    }

    /// Escape: one step back, or out when there is a library to show.
    pub(super) fn hello_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Somebody already watches, even if their library is empty.
        let watched = self.backend.as_ref().is_some_and(|b| {
            let acting = b.session().and_then(|s| s.profile);
            let account = b.account.as_ref().and_then(|a| a.profile.as_ref());
            account.zip(acting.as_ref()).is_some_and(|(a, b)| a.id == b.id)
        });
        match self.hello.step {
            Step::Password => self.step(Step::Browser, window, cx),
            Step::Pin if !self.hello.profiles.is_empty() => self.step(Step::Profiles, window, cx),
            _ if self.library.titles.is_empty() && !watched && self.hello.before.is_none() => {
                // The list may have failed to load: there has to be a way out.
                if matches!(self.hello.step, Step::Browser | Step::Profiles) {
                    self.step(Step::Server, window, cx);
                }
            }
            _ => {
                self.drop_waiting();
                self.back_to_server(cx);
                self.state.view = View::Home;
                self.motion.restart();
                if std::mem::take(&mut self.hello.from_settings) {
                    self.go(crate::state::Page::Settings, window, cx);
                }
                self.changed(cx);
            }
        }
    }

    fn find_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.hello.address.read(cx).text().to_string();
        let work = async move { Client::discover(&typed).await };
        self.ask(work, window, cx, |this, (server, info), window, cx| {
            log::info!("Silo {}", info.server_version);
            let watched = |b: &&mut crate::backend::Backend| b.account.as_ref().is_some_and(|a| a.profile.is_some());
            if this.hello.before.is_none() {
                let before = this.backend.as_mut().filter(watched);
                let before = before.and_then(|b| Some(Before { client: b.client.clone()?, session: b.session() }));
                this.hello.before = before;
            }
            let connected = this.backend.as_mut().map(|b| b.connect(server.clone(), None));
            if let Some(Err(error)) = connected {
                this.hello.problem = Some(explain(&error));
                return;
            }
            this.hello.server = Some(server);
            this.step(Step::Browser, window, cx);
        });
    }

    fn open_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(waiting) = &self.hello.waiting {
            cx.open_url(&waiting.page);
            return;
        }
        let Some(client) = self.client() else { return };
        let work = async move { client.start_sign_in(&crate::backend::machine_name()).await };
        self.ask(work, window, cx, |this, waiting, window, cx| {
            cx.open_url(&waiting.page);
            this.hello.waiting = Some(waiting.clone());
            this.wait_for_browser(waiting, window, cx);
        });
    }

    fn wait_for_browser(&mut self, waiting: Waiting, window: &mut Window, cx: &mut Context<Self>) {
        let Some((client, backend)) = self.client().zip(self.backend.as_ref()) else { return };
        let answer = backend.run(async move {
            let mut wait = waiting.interval;
            loop {
                tokio::time::sleep(wait).await;
                match client.poll_sign_in(&waiting).await {
                    Ok(Poll::Pending(next)) => wait = next,
                    Ok(over) => return over,
                    // A network that comes and goes does not end the sign-in.
                    Err(error) => {
                        log::debug!("sign-in: {error}");
                        wait = Duration::from_secs(5);
                    }
                }
            }
        });
        self.hello.task = Some(cx.spawn_in(window, async move |this, cx| {
            let Some(answer) = answer.await else { return };
            _ = this.update_in(cx, |this, window, cx| {
                this.hello.waiting = None;
                match answer {
                    Poll::SignedIn => this.list_profiles(window, cx),
                    _ => {
                        let text =
                            tr("La demande n’a pas été acceptée. Recommence.", "It was not approved. Start again.");
                        this.hello.problem = Some(text.to_owned());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn give_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client() else { return };
        let user = self.hello.user.read(cx).text().to_string();
        let password = self.hello.password.read(cx).text().to_string();
        if password.is_empty() {
            window.focus(&self.hello.password.focus_handle(cx), cx);
            return;
        }
        let work = async move { client.sign_in(&user, &password).await };
        self.ask(work, window, cx, |this, (), window, cx| {
            this.hello.password.update(cx, |field, cx| field.set_text("", cx));
            this.list_profiles(window, cx);
        });
    }

    pub(super) fn list_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(backend) = &mut self.backend {
            backend.leave_profile();
        }
        self.keep_session(cx);
        let Some(client) = self.client() else { return };
        self.ask(async move { client.profiles().await }, window, cx, |this, profiles, window, cx| {
            this.hello.profiles = profiles;
            match this.hello.profiles.as_slice() {
                [only] => this.choose(only.clone(), window, cx),
                _ => this.step(Step::Profiles, window, cx),
            }
        });
    }

    /// Lists the profiles while the one that watches stays: giving up leads back to its library.
    pub(super) fn change_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client() else { return };
        self.greet(Step::Profiles, window, cx);
        self.hello.profiles.clear();
        self.ask(async move { client.profiles().await }, window, cx, |this, profiles, _, _| {
            this.hello.profiles = profiles;
            this.hello.entered = Entrance::now();
        });
    }

    /// Ends the session, on the server too when it answers, and forgets it here.
    pub(super) fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((client, backend)) = self.client().zip(self.backend.as_mut()) else { return };
        backend.stop();
        // Their host tells the others before the session is over.
        let room = self.together.farewell();
        let left = backend.run(async move {
            room.await;
            tokio::time::timeout(SIGN_OUT, client.sign_out()).await.is_ok()
        });
        self.leave_room(cx);
        self.change_viewer();
        self.show(Content::default(), cx);
        self.state.close_drawer();
        self.greet(Step::Server, window, cx);
        self.hello.busy = true;
        self.hello.task = Some(cx.spawn_in(window, async move |this, cx| {
            if left.await != Some(true) {
                log::warn!("the server does not know that the session is over");
            }
            // The keyring names its entry after the server: it is erased while the server is still known.
            let erased = this.update(cx, |this, cx| {
                let before = std::mem::replace(&mut this.hello.keeping, Task::ready(()));
                (before, this.erase_session(cx))
            });
            if let Ok((before, erased)) = erased {
                before.await;
                if let Some(Err(error)) = erased.await {
                    log::warn!("the session cannot be erased from the keyring: {error}");
                }
            }
            _ = this.update_in(cx, |this, window, cx| {
                if let Some(backend) = &mut this.backend {
                    backend.forget();
                }
                (this.hello.server, this.hello.chosen, this.hello.ended) = (None, None, None);
                this.offline = false;
                // Something may have been on its way.
                this.show(Content::default(), cx);
                this.step(Step::Server, window, cx);
            });
        }));
    }

    pub(super) fn choose(&mut self, profile: Profile, window: &mut Window, cx: &mut Context<Self>) {
        self.hello.chosen = Some(Who { id: profile.id.clone(), name: profile.name });
        if profile.has_pin {
            self.hello.pin.update(cx, |field, cx| field.set_text("", cx));
            self.step(Step::Pin, window, cx);
        } else {
            self.enter(Proof { id: profile.id, token: None }, cx);
        }
    }

    fn give_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((client, who)) = self.client().zip(self.hello.chosen.clone()) else { return };
        let pin = self.hello.pin.read(cx).text().to_string();
        if pin.is_empty() {
            return;
        }
        self.ask(async move { client.unlock(&who.id, &pin).await }, window, cx, |this, proof, _, cx| {
            this.hello.pin.update(cx, |field, cx| field.set_text("", cx));
            match proof {
                Some(proof) => this.enter(proof, cx),
                None => {
                    this.hello.problem = Some(tr("Ce n’est pas le bon code.", "That is not the right PIN.").to_owned());
                }
            }
        });
    }

    /// Somebody is signed in, here or on the server of before.
    pub(super) fn is_known(&self) -> bool {
        let account = self.backend.as_ref().and_then(|b| b.account.as_ref());
        account.is_some_and(|a| a.server.is_some() && a.profile.is_some())
    }

    /// Only the files of this PC.
    pub(super) fn without_server(&mut self, cx: &mut Context<Self>) {
        self.leave_before(None, cx);
        if let Some(backend) = &mut self.backend {
            backend.leave_server();
        }
        self.arrive(cx);
    }

    fn enter(&mut self, proof: Proof, cx: &mut Context<Self>) {
        let (Some(server), Some(who)) = (self.hello.server.clone(), self.hello.chosen.clone()) else { return };
        if let Some(backend) = &mut self.backend {
            backend.enter(Account { server: Some(server.to_string()), profile: Some(who) }, Some(proof));
        }
        self.leave_before(Some(&server), cx);
        self.keep_session(cx);
        self.arrive(cx);
    }

    /// Somebody else may watch from now on: nothing of the last viewer may be written under their name.
    fn change_viewer(&mut self) {
        self.viewer += 1;
        if let Some(mut p) = self.playing.take() {
            self.preview.keep_engine(p.engine.take());
            self.state.mini = false;
            self.tell_desktop();
        }
        (self.left, self.state.room) = (None, crate::state::Room::None);
        self.page.marking.clear();
        self.settings_page.habits.clear();
        (self.calendar, self.history) = Default::default();
    }

    pub(super) fn arrive(&mut self, cx: &mut Context<Self>) {
        self.leave_room(cx);
        self.together.can = Rooms::default();
        self.change_viewer();
        (self.hello.ended, self.offline) = (None, false);
        self.state.view = View::Home;
        self.state.page = crate::state::Page::Home;
        self.motion.restart();
        self.read_key(cx);
        self.setup.arrived(self.client().is_some());
        self.look_for_extras(cx);
        self.changed(cx);
    }

    pub(super) fn client(&self) -> Option<Client> {
        self.backend.as_ref()?.client.clone()
    }

    // ---- the session, kept ---------------------------------------------------------------

    /// Finds the session of the last time, and goes on with it.
    pub(super) fn resume_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = &self.backend else { return };
        let server = match &backend.account {
            None => return self.begin_setup(window, cx),
            Some(Account { server: None, .. }) => {
                self.resume_setup(window, cx);
                return self.read_key(cx);
            }
            Some(Account { server: Some(server), .. }) => server.clone(),
        };
        let from_file = backend.session_file().map(|file| std::fs::read(file).ok());
        let from_keyring = from_file.is_none().then(|| cx.read_credentials(&server));
        self.hello.task = Some(cx.spawn_in(window, async move |this, cx| {
            let kept = match (from_file, from_keyring) {
                (Some(kept), _) => kept,
                (_, Some(keyring)) => match keyring.await {
                    Ok(kept) => kept.map(|(_, secret)| secret),
                    Err(error) => {
                        log::warn!("the keyring cannot be read: {error}");
                        None
                    }
                },
                _ => None,
            };
            let session = kept.and_then(|kept| serde_json::from_slice::<Session>(&kept).ok());
            _ = this.update_in(cx, |this, window, cx| {
                let signed = session.is_some();
                // The app may have been closed between signing in and choosing who watches.
                let account = this.backend.as_ref().and_then(|b| b.account.as_ref()?.profile.as_ref());
                let acting = session.as_ref().and_then(|s| s.profile.as_ref());
                let known = account.zip(acting).is_some_and(|(a, b)| a.id == b.id);
                let connected =
                    Url::parse(&server).ok().zip(this.backend.as_mut()).map(|(url, b)| b.connect(url, session));
                match connected {
                    Some(Ok(_)) if signed && known => {
                        if let Some(backend) = &mut this.backend {
                            backend.serve();
                        }
                        this.resume_setup(window, cx);
                        this.look_for_extras(cx);
                        cx.notify();
                    }
                    Some(Ok(_)) => {
                        this.greet(Step::Browser, window, cx);
                        if signed {
                            this.list_profiles(window, cx);
                        }
                    }
                    _ => this.greet(Step::Server, window, cx),
                }
            });
        }));
    }

    /// Writes the session. One writing at a time, or an old one could land last.
    pub(super) fn keep_session(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.hello.keeping, Task::ready(()));
        self.hello.keeping = cx.spawn(async move |this, cx| {
            before.await;
            let Ok(Some(written)) = this.update(cx, |this, cx| this.write_session(cx)) else { return };
            if let Err(error) = written.await {
                log::warn!("the session cannot be kept in the keyring: {error}");
            }
        });
    }

    /// Whatever the session became, nothing is left of it.
    fn erase_session(&self, cx: &mut Context<Self>) -> Task<Option<gpui::Result<()>>> {
        let Some(backend) = &self.backend else { return Task::ready(None) };
        if let Some(file) = backend.session_file() {
            if let Err(error) = std::fs::remove_file(file) {
                log::debug!("session file: {error}");
            }
            return Task::ready(None);
        }
        let Some(client) = &backend.client else { return Task::ready(None) };
        let erased = cx.delete_credentials(client.base().as_ref());
        cx.background_executor().spawn(async move { Some(erased.await) })
    }

    fn write_session(&self, cx: &mut Context<Self>) -> Option<Task<gpui::Result<()>>> {
        let backend = self.backend.as_ref()?;
        let server = backend.client.as_ref()?.base().to_string();
        let kept = backend.session().and_then(|session| serde_json::to_vec(&session).ok());
        if let Some(file) = backend.session_file() {
            let written = match kept {
                Some(kept) => write_private(file, &kept),
                None => std::fs::remove_file(file),
            };
            if let Err(error) = written {
                log::debug!("session file: {error}");
            }
            return None;
        }
        Some(match kept {
            Some(kept) => cx.write_credentials(&server, NAME, &kept),
            None => cx.delete_credentials(&server),
        })
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn hello_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opacity = self.motion.hello.alpha();
        if opacity < 0.02 {
            return None;
        }
        let t = theme(cx);
        let lines = self.hello_lines(window, cx);
        let goal = lines.iter().map(|l| l.0).sum::<f32>() + TOP + PAD;
        let height = use_spring("hello-height", goal, Tune::PANEL, window, cx);
        let f = self.motion.frame;
        let width = WIDTH.min(f.w - 48.);
        let reduced = cx.reduce_motion();
        let mut y = TOP;
        let lines = lines.into_iter().enumerate().map(|(i, (tall, line))| {
            let e = if reduced { 1. } else { self.hello.entered.at(i, 40, 480) };
            let top = y;
            y += tall;
            div()
                .absolute()
                .left(px(PAD + 26. * (1. - e)))
                .top(px(top))
                .w(px(width - 2. * PAD))
                .h(px(tall))
                .opacity(e)
                .child(line)
        });
        let panel = div()
            .absolute()
            .left(px((f.w - width) / 2.))
            .top(px((f.h - height) / 2.))
            .w(px(width))
            .h(px(height))
            .rounded(px(22.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_2xl()
            .overflow_hidden()
            .occlude()
            .opacity(opacity)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(lines.collect::<Vec<_>>());
        Some(panel.into_any_element())
    }

    fn hello_lines(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Line> {
        let t = theme(cx);
        let hello = &self.hello;
        let title = |text: String| (40., div().page().text_color(t.fg).truncate().child(text).into_any_element());
        let says = |text: &str| {
            let text = div().body(14.5).text_color(t.muted).truncate().child(text.to_owned());
            (46., text.into_any_element())
        };
        let field = |field: &Entity<TextField>| {
            let field = div()
                .h(px(46.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(12.))
                .bg(t.raised)
                .border_1()
                .border_color(t.line)
                .body(15.)
                .text_color(t.fg)
                .child(div().w_full().child(field.clone()));
            (46. + GAP, field.into_any_element())
        };
        let busy = hello.busy;
        let main = |label: &str, cx: &mut Context<Self>| {
            let button = Button::new("hello-main", Look::Primary)
                .label(label.to_owned())
                .wide()
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.hello_enter(window, cx)));
            (44. + 8., button.into_any_element())
        };
        let server = hello.server.as_ref().map(host).unwrap_or_default();
        let mut lines = match hello.step {
            Step::Server => {
                let mut lines = vec![
                    title(tr("Ton serveur Silo", "Your Silo server").into()),
                    says(tr("L’adresse que tu ouvres dans ton navigateur.", "The address you open in your browser.")),
                    field(&hello.address),
                    main(tr("Continuer", "Continue"), cx),
                ];
                // Somebody signed in removes the server in the settings.
                if !self.is_known() {
                    lines.push((
                        44.,
                        Button::new("hello-pc", Look::Tile)
                            .label(tr("Continuer sans serveur", "Continue without a server"))
                            .wide()
                            // Leaving the server while the session ends would leave the session in the keyring.
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.without_server(cx)))
                            .into_any_element(),
                    ));
                }
                lines
            }
            Step::Browser => {
                let mut lines = vec![title(server)];
                match &hello.waiting {
                    Some(waiting) => {
                        lines.push(says(tr(
                            "Accepte ce code dans ton navigateur.",
                            "Approve this code in your browser.",
                        )));
                        let code = div().mono(34.).text_color(t.fg).child(waiting.shown.clone());
                        lines.push((66., code.into_any_element()));
                        lines.push(main(tr("Rouvrir le navigateur", "Open the browser again"), cx));
                    }
                    None => {
                        lines.push(says(tr(
                            "Ton navigateur s’ouvre pour te connecter, puis te ramène ici.",
                            "Your browser opens to sign you in, then you come back here.",
                        )));
                        lines.push(main(tr("Ouvrir le navigateur", "Open the browser"), cx));
                    }
                }
                let other = Button::new("hello-password", Look::Tile)
                    .label(tr("Utiliser un mot de passe", "Use a password"))
                    .wide()
                    .on_click(cx.listener(|this, _, window, cx| this.step(Step::Password, window, cx)));
                lines.push((44., other.into_any_element()));
                lines
            }
            Step::Password => vec![
                (48., title(server).1),
                field(&hello.user),
                field(&hello.password),
                (44., main(tr("Se connecter", "Sign in"), cx).1),
            ],
            Step::Profiles => {
                let mut lines = vec![(48., title(tr("Qui regarde ?", "Who is watching?").into()).1)];
                lines.extend(hello.profiles.iter().enumerate().map(|(i, p)| (76., self.profile_row(i, p, window, cx))));
                lines
            }
            Step::Pin => vec![
                (48., title(hello.chosen.as_ref().map(|w| w.name.clone()).unwrap_or_default()).1),
                field(&hello.pin),
                (44., main(tr("Entrer", "Enter"), cx).1),
            ],
        };
        if let Some(problem) = &hello.problem {
            let text = div().pt(px(14.)).body(14.).text_color(t.fg).truncate().child(problem.clone());
            lines.push((36., text.into_any_element()));
        }
        lines
    }

    pub(super) fn profile_row(
        &self,
        i: usize,
        profile: &Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let grow =
            use_spring(("profile", i), if self.hello.picked == Some(i) { 1.05 } else { 1. }, Tune::PANEL, window, cx);
        let (w, h) = (112. * grow, 63. * grow);
        let address = profile.avatar_url.clone().filter(|a| !a.is_empty()).map(|a| Art::Silo(Remote(a)));
        let image = address.as_ref().and_then(|a| art::get(a, 112., 112., window, cx));
        let letter: SharedString = profile.name.chars().next().unwrap_or(' ').to_uppercase().to_string().into();
        let chosen = profile.clone();
        div()
            .id(("profile-row", i))
            .role(gpui::accesskit::Role::Button)
            .aria_label(profile.name.clone())
            .tab_index(0)
            .h(px(63.))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                this.hello.picked = on.then_some(i);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(chosen.clone(), window, cx)))
            .child(
                div().relative().flex_none().w(px(112.)).h(px(63.)).child(
                    div()
                        .absolute()
                        .left(px((112. - w) / 2.))
                        .top(px((63. - h) / 2.))
                        .w(px(w))
                        .h(px(h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(image.is_none(), |d| {
                            d.rounded(px(12.)).bg(t.tile).section().text_color(t.muted).child(letter)
                        })
                        .when_some(image, |d, image| d.child(art::bare(image, 12.))),
                ),
            )
            .child(div().ml(px(16.)).flex_1().medium(17.).text_color(t.fg).truncate().child(profile.name.clone()))
            .when(profile.has_pin, |d| {
                d.child(div().flex_none().body(14.).text_color(t.muted).child(tr("Code PIN", "PIN").to_owned()))
            })
            .into_any_element()
    }
}

pub(super) fn write_private(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(file)?.write_all(bytes)
}
