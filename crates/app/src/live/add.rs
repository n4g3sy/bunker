//! Adding a playlist: a link or a file, or the login of a server.

use std::path::PathBuf;

use feeds::xtream::Login;
use feeds::{Error, Origin, Place, Result};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, FontWeight, SharedString, Window, div, px};
use tv::playlist::Address;
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::{Type, mix};
use ui::{TextField, night};

use super::Live;
use super::look::{action, press};

pub struct Form {
    /// An Xtream login rather than a playlist.
    pub login: bool,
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
        let (name, link, guide) = (field("Living room"), field("https://"), field("https://"));
        let (server, user) = (field("http://"), field(""));
        let password = cx.new(|cx| TextField::new("", cx).secret().tabbed());
        Self {
            login: false,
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

    fn chosen(&mut self, guide: bool) -> &mut Option<PathBuf> {
        if guide { &mut self.guide_file } else { &mut self.file }
    }

    pub fn first(&self) -> &Entity<TextField> {
        &self.name
    }

    pub fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        [&self.name, &self.link, &self.guide, &self.server, &self.user, &self.password]
            .iter()
            .any(|field| gpui::Focusable::focus_handle(*field, cx).is_focused(window))
    }

    fn wanted(&self, cx: &gpui::App) -> Result<Wanted> {
        let text = |field: &Entity<TextField>| field.read(cx).text().trim().to_owned();
        let name = Some(text(&self.name)).filter(|n| !n.is_empty()).unwrap_or_else(|| "My playlist".into());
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

fn row(label: &'static str, field: &Entity<TextField>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().medium(13.5).font_weight(FontWeight::SEMIBOLD).text_color(night::muted()).child(label))
        .child(
            div()
                .h(px(46.))
                .px(px(14.))
                .rounded(px(12.))
                .border_1()
                .border_color(night::control())
                .bg(night::bg())
                .medium(14.5)
                .text_color(night::ink())
                .child(field.clone()),
        )
}

impl Live {
    pub(super) fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = Form::new(cx);
        window.focus(&gpui::Focusable::focus_handle(form.first(), cx), cx);
        (self.form, self.menu) = (Some(form), false);
        cx.notify();
    }

    pub(super) fn send_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|f| !f.busy) else { return };
        match form.wanted(cx) {
            Ok(wanted) => {
                (form.busy, form.trouble) = (true, None);
                self.add(wanted, cx);
            }
            Err(error) => form.trouble = Some(super::sentence(&error)),
        }
        cx.notify();
    }

    /// Of the playlist, or of its guide.
    fn choose_file(&mut self, guide: bool, cx: &mut Context<Self>) {
        let options =
            gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) };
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

    fn link_or_file(
        &self,
        label: &'static str,
        link: &Entity<TextField>,
        file: Option<&PathBuf>,
        guide: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(file) = file.and_then(|f| f.file_name()) else {
            let (id, name) = match guide {
                true => ("add-guide-file", "Choose a guide file instead"),
                false => ("add-file", "Choose a file instead"),
            };
            let choose =
                action(id, name, false).on_click(cx.listener(move |this, _, _, cx| this.choose_file(guide, cx)));
            return vec![row(label, link).into_any_element(), choose.into_any_element()];
        };
        let back = action(if guide { "add-guide-link" } else { "add-link" }, "Use a link", false).on_click(
            cx.listener(move |this, _, _, cx| {
                if let Some(form) = &mut this.form {
                    *form.chosen(guide) = None;
                    cx.notify();
                }
            }),
        );
        let line = div().flex().items_center().gap(px(10.)).medium(14.5).text_color(night::ink());
        vec![
            line.child(div().flex_1().min_w_0().truncate().child(file.to_string_lossy().into_owned()))
                .child(back)
                .into_any_element(),
        ]
    }

    pub(super) fn form_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.as_ref()?;
        let at = use_spring("kind-at", f32::from(form.login), Tune::PANEL, window, cx);
        // The light part goes from one half to the other.
        let light = div().absolute().inset_0().p(px(4.)).child(
            div().relative().size_full().child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(0.5 * at))
                    .w(gpui::relative(0.5))
                    .rounded(px(10.))
                    .bg(night::ink()),
            ),
        );
        let kind = |id: &'static str, label: &'static str, login: bool, cx: &mut Context<Self>| {
            let under = if login { at } else { 1. - at }.clamp(0., 1.);
            press(id, label)
                .flex_1()
                .h(px(38.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(mix(night::muted(), night::bg(), under))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = this.form.as_mut().filter(|f| !f.busy) {
                        (form.login, form.trouble) = (login, None);
                        cx.notify();
                    }
                }))
        };
        let kinds = div()
            .relative()
            .flex()
            .p(px(4.))
            .rounded(px(13.))
            .bg(night::bg())
            .child(light)
            .child(kind("add-m3u", "M3U link or file", false, cx))
            .child(kind("add-xtream", "Xtream login", true, cx));
        let mut fields: Vec<AnyElement> = vec![row("Name", &form.name).into_any_element()];
        if form.login {
            fields.push(row("Server", &form.server).into_any_element());
            fields.push(row("Username", &form.user).into_any_element());
            fields.push(row("Password", &form.password).into_any_element());
        } else {
            fields.extend(self.link_or_file("Playlist link", &form.link, form.file.as_ref(), false, cx));
            let label = "Guide link, if the playlist does not name one";
            fields.extend(self.link_or_file(label, &form.guide, form.guide_file.as_ref(), true, cx));
        }
        let panel =
            div()
                .w(px(440.))
                .p(px(22.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .rounded(px(20.))
                .bg(night::card())
                .child(div().section().text_color(night::ink()).child("Add a playlist"))
                .child(kinds)
                .children(fields)
                .children(form.trouble.clone().map(|t| div().medium(14.).text_color(night::warning()).child(t)))
                .child(
                    action("add-send", if form.busy { "Reading the playlist…" } else { "Add playlist" }, true)
                        .when(form.busy, |d| d.opacity(0.6).active(|s| s.opacity(0.6)))
                        .on_click(cx.listener(|this, _, _, cx| this.send_form(cx))),
                )
                .child(div().body(13.).text_color(night::muted()).child(
                    "Links and passwords stay on this PC, in a file only you can read. They never appear in logs.",
                ));
        let page = div().id("add-page").size_full().overflow_y_scroll().p(px(24.)).flex().flex_col().items_center();
        Some(page.child(div().my_auto().child(panel)).into_any_element())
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
