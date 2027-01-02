//! The setup of the first launch: the Silo server, the channels, then the colours. One question at a time on the left,
//! and on the right the home page as it fills.
//!
//! The steps of the server are those of [`super::hello`], drawn here; the form of the channels is the one of
//! [`crate::live`].

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, KeyDownEvent, SharedString, Task, Window, div, px,
};
use silo::types::Profile;
use ui::anim::Entrance;
use ui::theme::{Type, alpha};
use ui::{TextField, icon, night};

use super::Screen;
use super::hello::{Step, host};
use super::themes::bar;
use crate::i18n::tr;
use crate::live::look::{Last, line, press, toggle};
use crate::live::manage::thousands;
use crate::settings::Mode;
use crate::state::{Page, View};

/// Where the guide for who runs the server is.
pub(super) const RATINGS_GUIDE: &str =
    "https://github.com/n4g3sy/bunker/blob/main/docs/more-from-silo.md#rotten-tomatoes-scores";
pub(super) const REQUESTS_GUIDE: &str = "https://github.com/n4g3sy/bunker/blob/main/docs/more-from-silo.md#requests";

/// The column of the questions, and where it starts.
const WIDTH: f32 = 512.;
const LEFT: f32 = 64.;
/// The picture, and its distance from the edges of the window.
const PICTURE: f32 = 640.;
const AWAY: f32 = 24.;
/// Narrower than this, the questions are alone.
const BOTH: f32 = 1040.;
/// The home page in the picture is drawn at least as wide as this, and goes out of it.
const HOME: f32 = 1080.;
const INSIDE: f32 = 60.;
/// How many titles are looked at for the scores of other sites.
const LOOKED: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    Silo,
    /// What the server may have more.
    More,
    Tv,
    /// The channels are there.
    Found,
    Theme,
    Done,
}

pub(super) struct Setup {
    pub on: bool,
    pub stage: Stage,
    /// The form of the channels was sent.
    sent: bool,
    /// One step is done again, from the last page: it leads back there.
    again: bool,
    /// A backup was restored: what it holds is not asked again.
    pub restored: bool,
    /// It has a playlist without its login.
    lacks: bool,
    entered: Entrance,
    /// Whether the server shows the scores of Rotten Tomatoes, and takes requests. None while nobody knows.
    pub ratings: Option<bool>,
    pub requests: Option<bool>,
    /// Their guides were opened: what was done is looked for.
    helped: [bool; 2],
    looking: Option<Task<()>>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            on: false,
            stage: Stage::Silo,
            sent: false,
            again: false,
            restored: false,
            lacks: false,
            entered: Entrance::now(),
            ratings: None,
            requests: None,
            helped: [false; 2],
            looking: None,
        }
    }
}

impl Setup {
    /// The questions about the server.
    pub fn show_silo(&mut self) {
        (self.on, self.stage, self.entered) = (true, Stage::Silo, Entrance::now());
    }

    /// Somebody is signed in, or chose to do without a server.
    pub fn arrived(&mut self, silo: bool) {
        (self.ratings, self.requests, self.looking) = (None, None, None);
        if self.on && silo {
            (self.stage, self.entered) = (Stage::More, Entrance::now());
        }
    }
}

/// A button of the foot.
fn foot(id: &'static str, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    press(id, label.clone())
        .h(px(48.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(13.))
        .medium(15.)
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(label)
}

/// A small button in a line.
pub(super) fn small(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    plain(id, label).bg(night::control()).hover(|s| s.bg(night::raised()))
}

/// The same, with its colours still to choose.
pub(super) fn plain(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    press(id, label.clone())
        .h(px(38.))
        .px(px(14.))
        .flex()
        .items_center()
        .rounded(px(11.))
        .medium(14.)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(night::ink())
        .whitespace_nowrap()
        .child(label)
}

fn field(name: &'static str, field: &Entity<TextField>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().medium(13.5).font_weight(FontWeight::SEMIBOLD).text_color(night::muted()).child(name))
        .child(
            div()
                .h(px(48.))
                .px(px(14.))
                .rounded(px(12.))
                .border_1()
                .border_color(night::control())
                .bg(night::bg())
                .medium(15.)
                .text_color(night::ink())
                .child(field.clone()),
        )
        .into_any_element()
}

/// It works.
pub(super) fn is_on() -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .medium(14.)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(night::good())
        .child(icon("check", 18., night::good()))
        .child(tr("Activé", "On"))
}

/// A line with an icon, something to say, and something to do.
fn row(glyph: &'static str, name: SharedString, about: SharedString, control: AnyElement) -> gpui::Div {
    div()
        .py(px(15.))
        .flex()
        .items_center()
        .gap(px(14.))
        .border_t_1()
        .border_color(night::line())
        .child(icon(glyph, 22., night::muted()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().medium(15.).font_weight(FontWeight::SEMIBOLD).text_color(night::ink()).child(name))
                .child(div().body(13.5).text_color(night::muted()).child(about)),
        )
        .child(control)
}

impl Screen {
    // ---- going through it ----------------------------------------------------------------

    /// Nothing was ever set up, or everything was given up.
    pub(super) fn begin_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = Setup::default();
        self.set(|s| s.setting_up = true, window, cx);
        self.greet(Step::Server, window, cx);
    }

    /// The app was closed before the end.
    pub(super) fn resume_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.setting_up {
            self.setup.on = true;
            self.setup_go(if self.client().is_some() { Stage::More } else { Stage::Tv }, window, cx);
        }
    }

    pub(super) fn setup_go(&mut self, stage: Stage, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.stage == Stage::Tv && stage != Stage::Found {
            self.close_live_form(window, cx);
        }
        (self.setup.stage, self.setup.entered, self.setup.sent) = (stage, Entrance::now(), false);
        window.focus(&self.focus, cx);
        match stage {
            Stage::Silo => self.greet(Step::Server, window, cx),
            Stage::More => self.look_for_extras(cx),
            Stage::Tv => {
                self.make_live(window, cx);
                self.setup_hears(window, cx);
            }
            _ => {}
        }
        self.changed(cx);
    }

    fn close_live_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(live) = self.live.clone() {
            live.update(cx, |live, cx| live.close_form(window, cx));
        }
    }

    /// The step after this one.
    fn setup_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.setup.stage {
            Stage::Silo | Stage::More if !self.setup.again || self.setup.lacks => Stage::Tv,
            Stage::Tv | Stage::Found if !self.setup.again => Stage::Theme,
            _ => Stage::Done,
        };
        if next == Stage::Done {
            (self.setup.again, self.setup.restored, self.setup.lacks) = (false, false, false);
        }
        self.setup_go(next, window, cx);
    }

    /// A backup is in place. Only what it cannot hold is still asked: the sign-in, and the logins it was made without.
    pub(super) fn setup_restored(&mut self, server: bool, lacks: bool, window: &mut Window, cx: &mut Context<Self>) {
        (self.setup.again, self.setup.restored, self.setup.lacks) = (true, true, lacks);
        if server {
            self.step(Step::Server, window, cx);
        } else {
            if !self.is_known() {
                self.without_server(cx);
            }
            self.setup_next(window, cx);
        }
        self.changed(cx);
    }

    fn setup_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let signed = self.client().is_some();
        match (self.setup.stage, self.hello.step) {
            (Stage::Silo, Step::Password) => self.step(Step::Browser, window, cx),
            (Stage::Silo, Step::Pin) if !self.hello.profiles.is_empty() => self.step(Step::Profiles, window, cx),
            (Stage::Silo, Step::Browser | Step::Profiles | Step::Pin) => self.step(Step::Server, window, cx),
            (Stage::Silo, Step::Server) if self.setup.again && !self.setup.restored => {
                self.back_to_server(cx);
                self.state.view = View::Home;
                self.setup_next(window, cx);
            }
            (Stage::Silo, Step::Server) | (Stage::Done, _) => {}
            (Stage::More | Stage::Tv | Stage::Found | Stage::Theme, _) if self.setup.again => {
                self.setup_next(window, cx);
            }
            (Stage::More, _) => {}
            (Stage::Tv | Stage::Found, _) => {
                self.setup_go(if signed { Stage::More } else { Stage::Silo }, window, cx);
            }
            (Stage::Theme, _) => self.setup_go(Stage::Tv, window, cx),
        }
    }

    fn can_go_back(&self) -> bool {
        match self.setup.stage {
            Stage::Silo => self.hello.step != Step::Server || self.setup.again && !self.setup.restored,
            Stage::More => self.setup.again,
            Stage::Done => false,
            _ => true,
        }
    }

    /// What the main button does.
    fn setup_do(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.setup.stage {
            Stage::Silo => self.hello_enter(window, cx),
            Stage::Tv => self.send_channels(cx),
            Stage::Found if self.wants_choice(cx) => self.choose_channels(window, cx),
            Stage::More | Stage::Found | Stage::Theme => self.setup_next(window, cx),
            Stage::Done => self.end_setup(window, cx),
        }
    }

    fn send_channels(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = self.live.clone() {
            self.setup.sent = true;
            live.update(cx, |live, cx| live.send_form(cx));
        }
    }

    /// So many channels that they should be chosen first, and nothing was hidden yet.
    fn wants_choice(&self, cx: &App) -> bool {
        let found = self.live.as_ref().and_then(|live| live.read(cx).found());
        found.is_some_and(|f| f.all > crate::live::MANY && f.shown == f.all)
    }

    fn choose_channels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(live) = self.live.clone() {
            live.update(cx, |live, cx| live.open_picker(Default::default(), window, cx));
        }
    }

    fn end_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup.on = false;
        self.state.view = View::Home;
        self.state.page = Page::Home;
        window.focus(&self.focus, cx);
        self.set(|s| s.setting_up = false, window, cx);
    }

    /// Something moved in the channels.
    pub(super) fn setup_hears(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.setup.on || !matches!(self.setup.stage, Stage::Tv) {
            return;
        }
        let Some(live) = self.live.clone() else { return };
        let (form, known, found, lost) = {
            let live = live.read(cx);
            (live.has_form(), live.has_playlist(), live.found().is_some(), live.lacking())
        };
        match known {
            _ if form => {}
            _ if let Some(id) = lost => live.update(cx, |live, cx| live.open_change(id, window, cx)),
            Some(true) if found => {
                live.update(cx, |live, _| live.greeted());
                if let Some(airing) = self.front.airing.clone() {
                    airing.update(cx, |airing, cx| airing.read_again(cx));
                }
                self.setup_go(Stage::Found, window, cx);
            }
            Some(false) if !self.setup.sent => live.update(cx, |live, cx| live.open_form(window, cx)),
            _ => {}
        }
    }

    // ---- what the server has more ---------------------------------------------------------

    /// Asks the server whether it takes requests and shows the scores of other sites. Anybody may ask.
    pub(super) fn look_for_extras(&mut self, cx: &mut Context<Self>) {
        let settings = self.state.page == Page::Settings && self.state.section == super::settings::SOURCES;
        let wanted = self.setup.on && self.setup.stage == Stage::More || settings;
        let all = self.setup.ratings == Some(true) && self.setup.requests == Some(true);
        if !wanted || all || self.setup.looking.is_some() {
            return;
        }
        let Some((client, backend)) = self.client().zip(self.backend.as_ref()) else { return };
        // The newest films may have no score yet.
        let films = self.library.titles.iter().filter(|t| !t.is_series());
        let films: Vec<String> = films.filter_map(|t| t.silo.clone()).collect();
        let step = (films.len() / LOOKED).max(1);
        let films: Vec<String> = films.into_iter().skip(step / 2).step_by(step).take(LOOKED).collect();
        let asked = backend.run(async move {
            let requests = client.takes_requests().await.ok();
            let mut ratings = None;
            for film in &films {
                match client.item(film).await {
                    Ok(item) => ratings = Some(has_tomatoes(&item)),
                    Err(error) => log::debug!("scores: {error}"),
                }
                if ratings == Some(true) {
                    break;
                }
            }
            (requests, ratings)
        });
        self.setup.looking = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            _ = this.update(cx, |this, cx| {
                this.setup.looking = None;
                if let Some((requests, ratings)) = answer {
                    this.setup.requests = requests.or(this.setup.requests);
                    this.setup.ratings = ratings.or(this.setup.ratings);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Opens a guide, or looks at whether it was followed.
    pub(super) fn extra_control(
        &self,
        k: usize,
        on: Option<bool>,
        guide: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if on == Some(true) {
            return is_on().into_any_element();
        }
        let (open, check) = (["ratings-guide", "requests-guide"][k], ["ratings-check", "requests-check"][k]);
        if !self.setup.helped[k] {
            let button = small(open, tr("Configurer", "Set up"));
            return button
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.setup.helped[k] = true;
                    cx.open_url(guide);
                    cx.notify();
                }))
                .into_any_element();
        }
        let looking = self.setup.looking.is_some();
        let name = if looking { tr("Vérification…", "Checking…") } else { tr("Revérifier", "Check again") };
        div()
            .flex_none()
            .flex()
            .gap(px(6.))
            .child(small(open, tr("Guide", "Guide")).bg(gpui::rgba(0)).on_click(move |_, _, cx| cx.open_url(guide)))
            .child(small(check, name).on_click(cx.listener(|this, _, _, cx| this.look_for_extras(cx))))
            .into_any_element()
    }

    pub(super) fn collections_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.settings.server_collections;
        toggle("server-collections", "server-collections", tr("Collections du serveur", "Server collections"), on)
            .p(px(6.))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set(|s| s.server_collections = !on, window, cx);
                this.arrange(cx);
            }))
            .into_any_element()
    }

    // ---- keyboard ------------------------------------------------------------------------

    fn setup_typing(&self, window: &Window, cx: &App) -> bool {
        let hello = &self.hello;
        let fields = [&hello.address, &hello.user, &hello.password, &hello.pin];
        fields.iter().any(|f| f.focus_handle(cx).is_focused(window))
            || self.live.as_ref().is_some_and(|live| live.read(cx).typing(window, cx))
    }

    pub(super) fn setup_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
            return;
        }
        let choosing = self.live.clone().filter(|live| live.read(cx).is_choosing());
        match stroke.key.as_str() {
            "tab" if self.setup.stage == Stage::Silo && self.hello.step == Step::Password => {
                self.hello_tab(window, cx);
            }
            "tab" if stroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            key if choosing.is_some() => {
                let done = choosing.is_some_and(|live| live.update(cx, |live, cx| live.picker_key(key, window, cx)));
                if !done {
                    return;
                }
            }
            "escape" if self.can_go_back() => self.setup_back(window, cx),
            "up" | "down" if self.setup.stage == Stage::Silo && self.hello.step == Step::Profiles => {
                self.hello_walk(stroke.key == "down", cx);
            }
            // A button that has the keyboard answers by itself.
            "enter" if self.focus.is_focused(window) || self.setup_typing(window, cx) => self.setup_do(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ---- drawing -------------------------------------------------------------------------

    /// What is asked, and why.
    fn setup_lost(&self, cx: &App) -> Option<String> {
        let live = self.live.as_ref()?.read(cx);
        let lost = live.lacking()?;
        live.listed().into_iter().find(|one| one.id == lost).map(|one| one.name.to_string())
    }

    fn setup_words(&self, cx: &App) -> (SharedString, &'static str) {
        match (self.setup.stage, self.hello.step) {
            (Stage::Silo, Step::Server) if self.setup.restored => (
                tr("Ta sauvegarde est restaurée", "Your backup is restored").into(),
                tr(
                    "Il reste à te reconnecter à Silo : ta connexion n’est pas dans la sauvegarde.",
                    "Now sign in to Silo again. Your sign-in isn’t kept in the backup.",
                ),
            ),
            (Stage::Silo, Step::Server) => (
                tr("Connecte ton serveur Silo", "Connect your Silo server").into(),
                tr(
                    "Tes films et séries viennent de là. Donne l’adresse que tu ouvres dans ton navigateur.",
                    "Your films and shows come from here. Use the address you open in your browser.",
                ),
            ),
            (Stage::Silo, Step::Browser) => (
                tr("Connecte-toi à Silo", "Sign in to Silo").into(),
                tr(
                    "Connecte-toi dans ton navigateur : Bunker ne voit jamais ton mot de passe.",
                    "Sign in through your browser, so Bunker never sees your password.",
                ),
            ),
            (Stage::Silo, Step::Password) => (
                tr("Connecte-toi à Silo", "Sign in to Silo").into(),
                tr("Le nom et le mot de passe de ton compte Silo.", "The user name and password of your Silo account."),
            ),
            (Stage::Silo, Step::Profiles) => (
                tr("Qui regarde ?", "Who is watching?").into(),
                tr(
                    "Chaque profil a sa progression et ses titres gardés.",
                    "Each profile keeps its own progress and saved titles.",
                ),
            ),
            (Stage::Silo, Step::Pin) => (
                self.hello.chosen.as_ref().map(|who| who.name.clone().into()).unwrap_or_default(),
                tr("Ce profil est protégé par un code PIN.", "This profile is protected by a PIN."),
            ),
            (Stage::More, _) => (
                tr("Plus avec Silo", "Get more from Silo").into(),
                tr(
                    "Les notes et les demandes s’activent sur le serveur. Tu les retrouves dans les Réglages.",
                    "Ratings and requests are turned on by whoever runs the server. You can come back to them in \
                     Settings.",
                ),
            ),
            (Stage::Tv, _) if let Some(name) = self.setup_lost(cx) => (
                name.into(),
                tr(
                    "Redonne le lien, le fichier ou les identifiants de cette liste. Tes choix sont déjà revenus.",
                    "Enter the link, file or login of this playlist again. What you chose for it is already back.",
                ),
            ),
            (Stage::Tv, _) => (
                tr("Ajoute tes chaînes", "Add your live TV").into(),
                tr(
                    "La liste et le guide TV de ton fournisseur. Bunker n’en apporte pas.",
                    "Use the playlist and TV guide from your provider. Bunker doesn’t come with any.",
                ),
            ),
            (Stage::Found, _) => (
                tr("Tes chaînes sont là", "Your playlist is in").into(),
                tr(
                    "Choisis celles que tu regardes et cache les autres. Tu peux changer d’avis dans Direct.",
                    "Pick the ones you watch and hide the rest. You can change this any time in Live TV.",
                ),
            ),
            (Stage::Theme, _) => (
                tr("À ton goût", "Make it yours").into(),
                tr(
                    "Choisis des couleurs. Tu peux en changer dans les Réglages.",
                    "Pick a colour scheme. You can change it later in Settings.",
                ),
            ),
            (Stage::Done, _) => (tr("Bunker est prêt", "Bunker is ready").into(), ""),
        }
    }

    pub(super) fn setup_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.setup.entered.done(900) && !cx.reduce_motion() {
            window.request_animation_frame();
        }
        let frame = ui::frame::view(window);
        let (w, h): (f32, f32) = (frame.width.into(), frame.height.into());
        let inside = match self.setup.stage {
            Stage::Done => self.setup_done(window, cx),
            _ => {
                let picture = (w >= BOTH).then(|| self.setup_picture(w - PICTURE - AWAY, h - 2. * AWAY, window, cx));
                let left = if w >= BOTH { LEFT } else { ((w - WIDTH) / 2.).max(24.) };
                let picker = self.live.clone().and_then(|live| {
                    let left = if w >= BOTH { PICTURE } else { 16. };
                    live.update(cx, |live, cx| live.choosing(left, window, cx))
                });
                div()
                    .size_full()
                    .child(self.setup_column(left, WIDTH.min(w - 48.), h, window, cx))
                    .children(picture)
                    .children(picker)
                    .into_any_element()
            }
        };
        div()
            .id("setup")
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(night::side())
            .text_color(night::ink())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(inside)
            .children(self.backup_panel(window, cx))
            .child(Last)
            .into_any_element()
    }

    /// How far a part of the page came in.
    fn setup_come(&self, k: usize, cx: &App) -> f32 {
        if cx.reduce_motion() { 1. } else { self.setup.entered.at(k, 60, 480) }
    }

    fn setup_column(
        &self,
        left: f32,
        width: f32,
        h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (title, text) = self.setup_words(cx);
        let done = match self.setup.stage {
            Stage::Silo | Stage::More => 1,
            Stage::Tv | Stage::Found => 2,
            _ => 3,
        };
        let steps = (1..=3).map(|k| {
            let color = if k <= done { night::ink() } else { night::control() };
            div().flex_1().h(px(4.)).rounded(px(2.)).bg(color)
        });
        let body = self.setup_body(window, cx);
        let come = |k: usize, part: gpui::Div| {
            let come = self.setup_come(k, cx);
            part.relative().top(px(10. * (1. - come))).opacity(come)
        };
        let words = come(
            0,
            div()
                .pt(px(if h < 760. { 30. } else { 54. }))
                .child(div().heading(36., "Geist T35").line_height(px(41.)).text_color(night::ink()).child(title))
                .child(
                    div()
                        .mt(px(10.))
                        .mb(px(28.))
                        .body(15.5)
                        .line_height(px(23.))
                        .text_color(night::muted())
                        .child(text),
                ),
        );
        let body = come(1, div().children(body));
        div()
            .absolute()
            .left(px(left))
            .top_0()
            .w(px(width))
            .h(px(h))
            .pt(px(44.))
            .pb(px(36.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .child(icon("logo", 32., night::ink()))
                    .child(div().heading(23., "Geist T25").text_color(night::ink()).child(crate::NAME)),
            )
            .child(div().flex_none().mt(px(30.)).flex().gap(px(8.)).children(steps))
            .child(
                div()
                    .id("setup-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // What has the keyboard has a border.
                    .mx(px(-4.))
                    .px(px(4.))
                    .pb(px(16.))
                    .child(words)
                    .child(body),
            )
            .child(self.setup_foot(cx))
    }

    fn setup_body(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.setup.stage {
            Stage::Silo => self.setup_silo(window, cx),
            Stage::More => vec![self.setup_more(cx)],
            Stage::Tv => {
                let Some(live) = self.live.clone() else { return Vec::new() };
                let fields = live.update(cx, |live, cx| live.form_fields(false, night::bg(), window, cx));
                if fields.is_empty() {
                    let text = tr("Lecture de la liste…", "Reading the playlist…");
                    return vec![div().body(15.).text_color(night::muted()).child(text).into_any_element()];
                }
                vec![div().flex().flex_col().gap(px(16.)).children(fields).into_any_element()]
            }
            Stage::Found => vec![self.setup_found(cx)],
            Stage::Theme => vec![self.theme_list(window, cx).into_any_element()],
            Stage::Done => Vec::new(),
        }
    }

    fn setup_silo(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hello = &self.hello;
        let mut parts = match hello.step {
            Step::Server => {
                let address = field(tr("Adresse du serveur", "Server address"), &hello.address);
                // Only at the very first: nothing is replaced.
                let first = !self.setup.again && !self.setup.restored;
                let restore = first.then(|| {
                    let open = small("setup-restore", tr("Choisir un fichier…", "Choose file…"))
                        .on_click(cx.listener(|this, _, window, cx| this.choose_backup(window, cx)));
                    div().mt(px(18.)).border_b_1().border_color(night::line()).child(row(
                        "history",
                        tr("Tu as déjà utilisé Bunker ?", "Used Bunker before?").into(),
                        tr("Restaure une sauvegarde.", "Restore a backup.").into(),
                        open.into_any_element(),
                    ))
                });
                std::iter::once(address).chain(restore.map(IntoElement::into_any_element)).collect()
            }
            Step::Browser => hello.waiting.iter().map(|w| self.setup_code(w.shown.clone())).collect(),
            Step::Password => vec![
                field(tr("Nom d’utilisateur", "User name"), &hello.user),
                field(tr("Mot de passe", "Password"), &hello.password),
            ],
            Step::Profiles => {
                let profile = |(i, p): (usize, &Profile)| {
                    div().h(px(76.)).child(self.profile_row(i, p, window, cx)).into_any_element()
                };
                hello.profiles.iter().enumerate().map(profile).collect()
            }
            Step::Pin => vec![field(tr("Code PIN", "PIN"), &hello.pin)],
        };
        if let Some(problem) = &hello.problem {
            parts.push(div().medium(14.).text_color(night::warning()).child(problem.clone()).into_any_element());
        }
        vec![div().flex().flex_col().gap(px(14.)).children(parts).into_any_element()]
    }

    fn setup_code(&self, code: String) -> AnyElement {
        let text = tr(
            "Ton navigateur montre le même code. Accepte-le là-bas.",
            "Your browser shows the same code. Approve it there.",
        );
        div()
            .p(px(20.))
            .flex()
            .items_center()
            .gap(px(20.))
            .rounded(px(14.))
            .bg(night::raised())
            .child(div().flex_none().mono(27.).text_color(night::ink()).child(code))
            .child(div().flex_1().min_w_0().body(14.).text_color(night::muted()).child(text))
            .into_any_element()
    }

    fn setup_more(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .border_b_1()
            .border_color(night::line())
            .child(row(
                "stack",
                "Collections".into(),
                tr("Montrer celles faites sur ton serveur.", "Show the collections made on your server.").into(),
                self.collections_switch(cx),
            ))
            .child(row(
                "star",
                tr("Notes", "Ratings").into(),
                tr(
                    "Les scores de Rotten Tomatoes, avec le plugin MDBList.",
                    "Rotten Tomatoes scores, from the MDBList plugin.",
                )
                .into(),
                self.extra_control(0, self.setup.ratings, RATINGS_GUIDE, cx),
            ))
            .child(row(
                "inbox",
                tr("Demandes", "Requests").into(),
                tr(
                    "Demander des titres, avec Sonarr et Radarr.",
                    "Ask for films and shows, through Sonarr and Radarr.",
                )
                .into(),
                self.extra_control(1, self.setup.requests, REQUESTS_GUIDE, cx),
            ))
            .into_any_element()
    }

    fn setup_found(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = self.live.as_ref().map(|live| live.read(cx)) else { return div().into_any_element() };
        let Some(found) = live.found() else { return div().into_any_element() };
        let says = live.says();
        let stat = |n: usize, text: &'static str| {
            div()
                .flex_1()
                .child(div().heading(25., "Geist T25").text_color(night::ink()).child(thousands(n)))
                .child(div().body(13.5).text_color(night::muted()).child(text))
        };
        let numbers = div()
            .p(px(20.))
            .flex()
            .gap(px(12.))
            .rounded(px(14.))
            .bg(night::raised())
            .child(stat(found.shown, tr("chaînes montrées", "channels shown")))
            .child(stat(found.groups, tr("groupes", "groups")))
            .child(stat(found.guided, tr("avec un guide TV", "with a TV guide")));
        let says = says.map(|(text, wrong)| {
            let color = if wrong { night::warning() } else { night::muted() };
            div().body(14.).text_color(color).child(text)
        });
        // The main button is for it when there are many.
        let choose = (!self.wants_choice(cx)).then(|| {
            div().flex().child(
                small("setup-choose", tr("Choisir les chaînes", "Choose channels"))
                    .on_click(cx.listener(|this, _, window, cx| this.choose_channels(window, cx))),
            )
        });
        div().flex().flex_col().gap(px(14.)).child(numbers).children(says).children(choose).into_any_element()
    }

    fn setup_foot(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let stage = self.setup.stage;
        let busy = match stage {
            Stage::Silo => self.hello.busy,
            Stage::Tv => self.live.as_ref().is_some_and(|live| live.read(cx).is_busy()),
            _ => false,
        };
        let main = match (stage, self.hello.step) {
            (Stage::Silo, Step::Server) if busy => Some(tr("Connexion…", "Connecting…")),
            (Stage::Silo, Step::Server) => Some(tr("Se connecter", "Connect")),
            (Stage::Silo, Step::Browser) if self.hello.waiting.is_some() => {
                Some(tr("Rouvrir le navigateur", "Open it again"))
            }
            (Stage::Silo, Step::Browser) => Some(tr("Ouvrir le navigateur", "Open the browser")),
            (Stage::Silo, Step::Password) => Some(tr("Se connecter", "Sign in")),
            (Stage::Silo, Step::Profiles) => None,
            (Stage::Silo, Step::Pin) => Some(tr("Entrer", "Enter")),
            (Stage::Tv, _) if busy => Some(tr("Lecture de la liste…", "Reading the playlist…")),
            (Stage::Tv, _) if self.setup_lost(cx).is_some() => Some(tr("Enregistrer", "Save")),
            (Stage::Tv, _) => Some(tr("Ajouter la liste", "Add playlist")),
            (Stage::Found, _) if self.wants_choice(cx) => Some(tr("Choisir les chaînes", "Choose channels")),
            (Stage::Theme, _) => Some(tr("Terminer", "Finish")),
            _ => Some(tr("Continuer", "Continue")),
        };
        let skip = match (stage, self.hello.step) {
            // Somebody signed in removes the server in the settings.
            (Stage::Silo, Step::Server) if self.is_known() => None,
            (Stage::Silo, Step::Server) => Some(tr("Je n’ai pas Silo", "I don’t use Silo")),
            (Stage::Silo, Step::Browser) => Some(tr("Utiliser un mot de passe", "Use a password")),
            (Stage::Tv, _) => Some(tr("Sans chaînes", "Skip live TV")),
            (Stage::Found, _) if self.wants_choice(cx) => Some(tr("Tout garder", "Keep them all")),
            _ => None,
        };
        let back = self.can_go_back().then(|| {
            foot("setup-back", tr("Retour", "Back"))
                .px(px(22.))
                .bg(night::raised())
                .hover(|s| s.bg(night::control()))
                .text_color(night::ink())
                .on_click(cx.listener(|this, _, window, cx| this.setup_back(window, cx)))
        });
        let main = main.map(|label| {
            foot("setup-main", label)
                .px(px(26.))
                .bg(night::accent())
                .text_color(night::on_accent())
                .when(busy, |d| d.opacity(0.6).cursor_default())
                .when(!busy, |d| d.on_click(cx.listener(|this, _, window, cx| this.setup_do(window, cx))))
        });
        let skip = skip.filter(|_| !busy).map(|label| {
            foot("setup-skip", label)
                .px(px(14.))
                .text_color(night::muted())
                .hover(|s| s.text_color(night::ink()))
                .on_click(cx.listener(|this, _, window, cx| this.setup_skip(window, cx)))
        });
        div()
            .flex_none()
            .pt(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .children(back)
            .children(main)
            .child(div().flex_1())
            .children(skip)
    }

    fn setup_skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.setup.stage, self.hello.step) {
            (Stage::Silo, Step::Browser) => self.step(Step::Password, window, cx),
            (Stage::Silo, _) => {
                self.without_server(cx);
                self.setup_next(window, cx);
            }
            _ => self.setup_next(window, cx),
        }
    }

    /// The home page in a frame, and what the question is about over it.
    fn setup_picture(&self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let wide = HOME.max(w - INSIDE);
        let page = |this: &Self, left: f32, window: &mut Window, cx: &mut Context<Self>| {
            let ring = gpui::BoxShadow {
                color: night::line().into(),
                offset: gpui::point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            };
            div()
                .absolute()
                .left(px(left))
                .top(px(INSIDE))
                .w(px(wide))
                .h(px(h - INSIDE))
                .shadow(vec![ring])
                .child(this.sketch(wide, h - INSIDE, window, cx))
        };
        // On Auto, both sides show: one for the day, one for the night.
        let both = self.setup.stage == Stage::Theme && self.settings.mode == Mode::Auto;
        let first = {
            let _side = both.then(|| night::on_side(false));
            div().absolute().inset_0().bg(night::raised()).child(page(self, INSIDE, window, cx))
        };
        let second = both.then(|| {
            let _side = night::on_side(true);
            let half = (w / 2.).round();
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(half))
                .right_0()
                .overflow_hidden()
                .bg(night::raised())
                .text_color(night::ink())
                .child(page(self, INSIDE - half, window, cx))
        });
        div()
            .absolute()
            .left(px(PICTURE))
            .top(px(AWAY))
            .w(px(w))
            .h(px(h))
            .child(div().absolute().inset_0().overflow_hidden().child(first).children(second))
            // Nothing is cut along a curve here: a frame of the colour behind rounds the corners.
            .child(
                div().absolute().inset(px(-AWAY)).rounded(px(26. + AWAY)).border(px(AWAY)).border_color(night::side()),
            )
            .children(self.setup_light(w, h, window, cx))
    }

    /// What the question brings, in the light.
    fn setup_light(&self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Where it is on a picture of the least width. Wider, it is in the middle.
        let (x, y, wide, inside) = match self.setup.stage {
            Stage::Silo => {
                let scene = 228.;
                let scenes = [0, 1].map(|k| self.sketched_scene(k, scene, window, cx));
                let head = div().mb(px(14.)).heading(18., "Geist T18").child(tr("Reprendre", "Continue watching"));
                (228., 424., 516., div().child(head).child(div().flex().gap(px(16.)).children(scenes)))
            }
            Stage::More => (190., 300., 470., self.setup_example()),
            Stage::Tv | Stage::Found => {
                let head = div().mb(px(18.)).heading(18., "Geist T18").child(tr("En ce moment", "On now"));
                let rows = self.sketched_channels(4, true, window, cx);
                (230., 190., 430., div().child(head).child(div().flex().flex_col().gap(px(18.)).children(rows)))
            }
            Stage::Theme | Stage::Done => return None,
        };
        let x = f32::max(x, (w - wide) / 2.).min(w - wide - 16.).max(0.);
        let y = f32::min(y, h - 330.).max(16.);
        let come = self.setup_come(2, cx);
        let accent = night::accent();
        let halo = |color, spread| gpui::BoxShadow {
            color: gpui::Hsla::from(color),
            offset: gpui::point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(spread),
            inset: false,
        };
        let card = inside
            .absolute()
            .left(px(x))
            .top(px(y + 14. * (1. - come)))
            .w(px(wide))
            .p(px(22.))
            .rounded(px(20.))
            .bg(night::card())
            .text_color(night::ink())
            .opacity(come)
            .shadow(vec![halo(alpha(accent, 0.3), 10.), halo(accent, 2.)]);
        Some(card.into_any_element())
    }

    /// A title as the ratings and the requests make it. None in particular: these numbers are of nothing.
    fn setup_example(&self) -> gpui::Div {
        let score = |glyph: AnyElement, n: &'static str| {
            div()
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(10.))
                .bg(night::control())
                .child(glyph)
                .child(div().medium(15.).font_weight(FontWeight::SEMIBOLD).child(n))
        };
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(bar(150., 22., 7.))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(score(super::page::site("tmdb"), "74%"))
                    .child(score(super::page::site("rt"), "91%")),
            )
            .child(bar(240., 10., 5.))
            .child(bar(200., 10., 5.))
            .child(
                div()
                    .mt(px(8.))
                    .child(
                        div()
                            .mb(px(8.))
                            .flex()
                            .justify_between()
                            .medium(14.)
                            .child(tr("Demandé, en téléchargement", "Requested, downloading"))
                            .child(div().text_color(night::muted()).child("64%")),
                    )
                    .child(line(0.64, 4., night::control(), night::accent())),
            );
        let poster = div()
            .w(px(128.))
            .h(px(192.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(13.))
            .bg(night::raised())
            .child(icon("film", 34., night::faint()));
        div().child(div().flex().gap(px(20.)).child(poster).child(text))
    }

    fn setup_done(&self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let server = self.client().map(|client| host(client.base()));
        let lists = self.live.as_ref().map(|live| live.read(cx).names()).unwrap_or_default();
        let mode = match self.settings.mode {
            Mode::Auto => tr("suit ton PC", "follows your PC"),
            Mode::Dark => tr("sombre", "dark"),
            Mode::Light => tr("clair", "light"),
        };
        let change = |there: bool| if there { tr("Changer", "Change") } else { tr("Ajouter", "Add") };
        let go = |id: &'static str, label: &'static str, stage: Stage, cx: &mut Context<Self>| {
            small(id, label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.setup.again = true;
                    this.setup_go(stage, window, cx);
                }))
                .into_any_element()
        };
        let (signed, listed) = (server.is_some(), !lists.is_empty());
        let silo = match server {
            Some(server) => format!("{} {server}", tr("Connecté à", "Connected to")),
            None => tr("Sans serveur", "Not connected").to_owned(),
        };
        let tv = if listed { lists.join(", ") } else { tr("Pas encore de liste", "No playlist yet").to_owned() };
        let rows = [
            row("film", "Silo".into(), silo.into(), go("again-silo", change(signed), Stage::Silo, cx)),
            row("live", tr("Direct", "Live TV").into(), tv.into(), go("again-tv", change(listed), Stage::Tv, cx)),
            row(
                "eye",
                tr("Thème", "Theme").into(),
                format!("{}, {mode}", self.settings.scheme().name()).into(),
                go("again-theme", change(true), Stage::Theme, cx),
            ),
        ];
        let come = self.setup_come(0, cx);
        let card = div()
            .relative()
            .top(px(14. * (1. - come)))
            .opacity(come)
            .w(px(520.))
            .p(px(40.))
            .rounded(px(26.))
            .bg(night::card())
            .border_1()
            .border_color(night::line())
            .child(
                div()
                    .mb(px(26.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .child(icon("logo", 64., night::ink()))
                    .child(div().heading(30., "Geist T30").child(self.setup_words(cx).0)),
            )
            .children(rows)
            .child(
                foot("setup-main", tr("Ouvrir Bunker", "Open Bunker"))
                    .mt(px(14.))
                    .w_full()
                    .bg(night::accent())
                    .text_color(night::on_accent())
                    .on_click(cx.listener(|this, _, window, cx| this.end_setup(window, cx))),
            );
        div().size_full().flex().items_center().justify_center().child(card).into_any_element()
    }
}

/// Whether what the server says of a title has a score of Rotten Tomatoes.
fn has_tomatoes(item: &serde_json::Value) -> bool {
    let ratings = item["ratings"].as_array().map(Vec::as_slice).unwrap_or_default();
    ratings.iter().any(|r| r["source"].as_str().is_some_and(|s| s.starts_with("rt")))
}
