//! Adding a playlist: a link or a file, or the login of a server.

use std::path::PathBuf;

use feeds::xtream::Login;
use feeds::{Error, Origin, Place, Result};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, FontWeight, Rgba, SharedString, Window, div, px};
use tv::playlist::Address;
use ui::theme::Type;
use ui::{TextField, icon, night};

use super::Live;
use super::look::{action, pills, press, square};
use crate::i18n::tr;

pub struct Form {
    /// An Xtream login rather than a playlist.
    pub login: bool,
    /// The playlist that is changed. None adds one.
    pub changes: Option<Changes>,
    name: Entity<TextField>,
    link: Entity<TextField>,
    guide: Entity<TextField>,
    server: Entity<TextField>,
    user: Entity<TextField>,
    password: Entity<TextField>,
    file: Option<PathBuf>,
    guide_file: Option<PathBuf>,
    pub busy: bool,
    pub trouble: Option<SharedString>,
}

/// A playlist that is there, and the guide that came with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Changes {
    pub playlist: i64,
    pub guide: Option<(i64, Origin)>,
}

/// What a filled form adds.
#[derive(Debug, PartialEq)]
pub struct Wanted {
    pub name: String,
    pub list: Origin,
    pub guide: Option<Origin>,
}

/// A link, or the path of a file as a terminal or a file manager gives it.
fn place(text: &str) -> Result<Place> {
    let text = text.trim();
    let low = text.to_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        return Ok(Place::Web(Address::new(text)));
    }
    match text.strip_prefix("file://").unwrap_or(text) {
        path if path.starts_with('/') => Ok(Place::File(path.into())),
        _ => Err(Error::BadAddress),
    }
}

impl Form {
    pub fn new(cx: &mut Context<Live>) -> Self {
        let mut field = |hint: &'static str| cx.new(|cx| TextField::new(hint, cx).tabbed());
        let link = tr("https://, ou un fichier de ce PC", "https://, or a file on this PC");
        let (name, link, guide) = (field(tr("Salon", "Living room")), field(link), field(link));
        let (server, user) = (field("http://"), field(""));
        let password = cx.new(|cx| TextField::new("", cx).secret().tabbed());
        Self {
            login: false,
            changes: None,
            name,
            link,
            guide,
            server,
            user,
            password,
            file: None,
            guide_file: None,
            busy: false,
            trouble: None,
        }
    }

    /// Filled with what a playlist has.
    pub fn filled(name: &str, list: &Origin, changes: Changes, cx: &mut Context<Live>) -> Self {
        let mut form = Self::new(cx);
        let put = |field: &Entity<TextField>, text: &str, cx: &mut Context<Live>| {
            field.update(cx, |field, cx| field.set_text(text.to_owned(), cx));
        };
        put(&form.name, name, cx);
        match list {
            Origin::Xtream(login) => {
                form.login = true;
                put(&form.server, login.server.reveal(), cx);
                put(&form.user, login.user.reveal(), cx);
                put(&form.password, login.password.reveal(), cx);
            }
            Origin::Playlist(Place::Web(link)) | Origin::Guide(Place::Web(link)) => put(&form.link, link.reveal(), cx),
            Origin::Playlist(Place::File(file)) | Origin::Guide(Place::File(file)) => form.file = Some(file.clone()),
        }
        // The guide of an account is found again from its login.
        match &changes.guide {
            Some((_, Origin::Guide(Place::Web(link)))) if !form.login => put(&form.guide, link.reveal(), cx),
            Some((_, Origin::Guide(Place::File(file)))) => form.guide_file = Some(file.clone()),
            _ => {}
        }
        form.changes = Some(changes);
        form
    }

    fn chosen(&mut self, guide: bool) -> &mut Option<PathBuf> {
        if guide { &mut self.guide_file } else { &mut self.file }
    }

    /// The one that has to be filled. The name is optional, and the setup doesn’t ask for it.
    pub fn first(&self) -> &Entity<TextField> {
        if self.login { &self.server } else { &self.link }
    }

    pub fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        [&self.name, &self.link, &self.guide, &self.server, &self.user, &self.password]
            .iter()
            .any(|field| gpui::Focusable::focus_handle(*field, cx).is_focused(window))
    }

    fn wanted(&self, cx: &gpui::App) -> Result<Wanted> {
        let text = |field: &Entity<TextField>| field.read(cx).text().trim().to_owned();
        let name =
            Some(text(&self.name)).filter(|n| !n.is_empty()).unwrap_or_else(|| tr("Ma liste", "My playlist").into());
        if self.login {
            let login = Login::new(&text(&self.server), &text(&self.user), &text(&self.password))?;
            let guide = Some(Origin::Guide(Place::Web(login.guide()?)));
            return Ok(Wanted { name, list: Origin::Xtream(login), guide });
        }
        let list = match &self.file {
            Some(file) => Place::File(file.clone()),
            None => place(&text(&self.link))?,
        };
        let guide = match (&self.guide_file, text(&self.guide)) {
            (Some(file), _) => Some(Place::File(file.clone())),
            (None, guide) if !guide.is_empty() => Some(place(&guide)?),
            // The link of an account says where its guide is.
            _ => match &list {
                Place::Web(link) => Login::from_link(link).and_then(|l| l.guide().ok()).map(Place::Web),
                Place::File(_) => None,
            },
        };
        Ok(Wanted { name, list: Origin::Playlist(list), guide: guide.map(Origin::Guide) })
    }
}

/// A field under its name. What is beside it stays inside, at its end.
fn row(label: &'static str, field: impl IntoElement, beside: Option<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().medium(13.5).font_weight(FontWeight::SEMIBOLD).text_color(night::muted()).child(label))
        .child(
            div()
                .h(px(46.))
                .pl(px(14.))
                .pr(px(if beside.is_some() { 4. } else { 14. }))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(12.))
                .border_1()
                .border_color(night::control())
                .bg(night::bg())
                .medium(14.5)
                .text_color(night::ink())
                .child(div().flex_1().min_w_0().h_full().child(field))
                .children(beside),
        )
        .into_any_element()
}

impl Live {
    pub fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = Form::new(cx);
        window.focus(&gpui::Focusable::focus_handle(form.first(), cx), cx);
        (self.form, self.menu) = (Some(form), false);
        cx.notify();
    }

    pub fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn send_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|f| !f.busy) else { return };
        match form.wanted(cx) {
            Ok(wanted) => {
                (form.busy, form.trouble) = (true, None);
                match form.changes.clone() {
                    Some(changes) => self.change_playlist(changes, wanted, cx),
                    None => self.add(wanted, cx),
                }
            }
            Err(error) => form.trouble = Some(super::sentence(&error)),
        }
        cx.notify();
    }

    /// Of the playlist, or of its guide.
    fn choose_file(&mut self, guide: bool, cx: &mut Context<Self>) {
        let options = gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Choisir", "Choose").into()),
        };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let file = match chosen.await {
                Ok(Ok(files)) => files.and_then(|files| files.into_iter().next()),
                Ok(Err(error)) => {
                    log::warn!("no window to choose a file: {error}");
                    None
                }
                Err(_) => None,
            };
            _ = this.update(cx, |this, cx| {
                if let Some(form) = this.form.as_mut().filter(|_| file.is_some()) {
                    *form.chosen(guide) = file;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A link to type, with a button at its end to choose a file instead. The file takes the place of the link.
    fn link_or_file(
        &self,
        label: &'static str,
        link: &Entity<TextField>,
        file: Option<&PathBuf>,
        guide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inside = |id: &'static str, name: &'static str| {
            press(id, name)
                .h(px(36.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(9.))
                .bg(night::control())
                .hover(|s| s.bg(night::raised()))
                .medium(13.5)
                .font_weight(FontWeight::SEMIBOLD)
        };
        let Some(file) = file.and_then(|f| f.file_name()) else {
            let (id, name) = match guide {
                true => ("add-guide-file", tr("Choisir le fichier du guide", "Choose a guide file")),
                false => ("add-file", tr("Choisir le fichier de la liste", "Choose a playlist file")),
            };
            let choose = inside(id, name)
                .child(icon("folder", 16., night::ink()))
                .child(tr("Fichier", "File"))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_file(guide, cx)));
            return row(label, link.clone(), Some(choose.into_any_element()));
        };
        let id = if guide { "add-guide-link" } else { "add-link" };
        let back = inside(id, tr("Utiliser un lien", "Use a link"))
            .child(tr("Utiliser un lien", "Use a link"))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(form) = &mut this.form {
                    *form.chosen(guide) = None;
                    let field = if guide { &form.guide } else { &form.link };
                    window.focus(&gpui::Focusable::focus_handle(field, cx), cx);
                    cx.notify();
                }
            }));
        let name = div()
            .h_full()
            .flex()
            .items_center()
            .child(div().min_w_0().truncate().child(file.to_string_lossy().into_owned()));
        row(label, name, Some(back.into_any_element()))
    }

    /// What there is to fill. `back` is behind the two kinds of playlist.
    pub fn form_fields(&self, named: bool, back: Rgba, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(form) = &self.form else { return Vec::new() };
        let live = cx.entity().downgrade();
        let items = [
            ("add-m3u", tr("Lien ou fichier M3U", "M3U link or file")),
            ("add-xtream", tr("Identifiants Xtream", "Xtream login")),
        ];
        let kinds = pills(&items, usize::from(form.login), back, window, cx, move |k, _, cx| {
            _ = live.update(cx, |this, cx| {
                if let Some(form) = this.form.as_mut().filter(|f| !f.busy) {
                    (form.login, form.trouble) = (k == 1, None);
                    cx.notify();
                }
            });
        });
        let mut fields = vec![kinds.into_any_element()];
        if named {
            fields.push(row(tr("Nom", "Name"), form.name.clone(), None));
        }
        if form.login {
            fields.push(row(tr("Serveur", "Server"), form.server.clone(), None));
            fields.push(row(tr("Nom d’utilisateur", "Username"), form.user.clone(), None));
            fields.push(row(tr("Mot de passe", "Password"), form.password.clone(), None));
        } else {
            fields.push(self.link_or_file(tr("Liste", "Playlist"), &form.link, form.file.as_ref(), false, cx));
            let label = tr(
                "Guide TV (EPG), si la liste n’en donne pas",
                "TV guide (EPG), if your playlist doesn’t include one",
            );
            fields.push(self.link_or_file(label, &form.guide, form.guide_file.as_ref(), true, cx));
        }
        let trouble = form.trouble.clone();
        fields.extend(trouble.map(|t| div().medium(14.).text_color(night::warning()).child(t).into_any_element()));
        fields
    }

    /// The form in its card.
    pub fn form_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.as_ref()?;
        let (title, send) = match form.changes {
            Some(_) => (tr("Modifier la liste", "Change this playlist"), tr("Enregistrer", "Save")),
            None => (tr("Ajouter une liste", "Add a playlist"), tr("Ajouter la liste", "Add playlist")),
        };
        let send = if form.busy { tr("Lecture de la liste…", "Reading the playlist…") } else { send };
        let (busy, fields) = (form.busy, self.form_fields(true, night::bg(), window, cx));
        let quiet = (night::raised(), night::control(), night::muted());
        let note = tr(
            "Les liens et mots de passe restent sur ce PC, dans un fichier que toi seul peux lire. Ils n’apparaissent \
             jamais dans les journaux.",
            "Links and passwords stay on this PC, in a file only you can read. They never appear in logs.",
        );
        let card = div()
            .w(px(460.))
            .p(px(22.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .rounded(px(20.))
            .bg(night::card())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().section().text_color(night::ink()).child(title))
                    .child(
                        square("add-close", tr("Fermer", "Close"), "close", 36., quiet)
                            .on_click(cx.listener(|this, _, window, cx| this.close_form(window, cx))),
                    ),
            )
            .children(fields)
            .child(
                action("add-send", send, true)
                    .when(busy, |d| d.opacity(0.6).active(|s| s.opacity(0.6)))
                    .on_click(cx.listener(|this, _, _, cx| this.send_form(cx))),
            )
            .child(div().body(13.).text_color(night::muted()).child(note));
        Some(card.into_any_element())
    }

    pub(super) fn form_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.form_card(window, cx)?;
        let page = div().id("add-page").size_full().overflow_y_scroll().p(px(24.)).flex().flex_col().items_center();
        Some(page.child(div().my_auto().child(card)).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_playlist_is_a_link_or_a_path() {
        assert_eq!(place(" HTTP://h/a.m3u ").unwrap(), Place::Web(Address::new("HTTP://h/a.m3u")));
        assert_eq!(place("/home/a/b.m3u").unwrap(), Place::File("/home/a/b.m3u".into()));
        assert_eq!(place("file:///home/a/b.m3u").unwrap(), Place::File("/home/a/b.m3u".into()));
        for wrong in ["", "h/a.m3u", "ftp://h/a.m3u", "edl://x"] {
            assert!(place(wrong).is_err(), "{wrong}");
        }
    }
}
