//! The playlists and guides as the settings show them: each one can be changed, and removed. The setup asks here what was
//! added.

use feeds::{Origin, Place, Store};
use gpui::{AnyElement, Context, Window};

use super::add::{Changes, Form, Wanted};
use super::{Live, Playlist, Trouble, list, week};
use crate::i18n::tr;

/// A guide, and where it comes from.
pub(super) struct Guide {
    pub id: i64,
    pub name: gpui::SharedString,
    pub origin: Origin,
}

/// A playlist or a guide, for a list.
pub struct Listed {
    pub id: i64,
    pub name: gpui::SharedString,
    /// Without its login.
    pub about: String,
    pub guide: bool,
}

/// What a playlist that was just added brought.
pub struct Found {
    pub shown: usize,
    pub all: usize,
    pub groups: usize,
    /// Channels the guide knows.
    pub guided: usize,
}

/// Where something comes from, as people may see it: a link often holds a password.
fn about(origin: &Origin) -> String {
    match origin {
        Origin::Xtream(_) if origin.is_blank() => {
            return tr("Il manque les identifiants", "Needs its login").to_owned();
        }
        _ if origin.is_blank() => return tr("Il manque le lien", "Needs its link").to_owned(),
        _ => {}
    }
    let host = |link: &str| {
        let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        host.rsplit('@').next().unwrap_or_default().to_owned()
    };
    let file = |path: &std::path::Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match origin {
        Origin::Xtream(login) => format!("Xtream, {}", host(login.server.reveal())),
        Origin::Playlist(Place::Web(link)) => format!("M3U, {}", host(link.reveal())),
        Origin::Playlist(Place::File(path)) => format!("M3U, {}", file(path)),
        Origin::Guide(Place::Web(link)) => format!("{}, {}", tr("Guide TV", "TV guide"), host(link.reveal())),
        Origin::Guide(Place::File(path)) => format!("{}, {}", tr("Guide TV", "TV guide"), file(path)),
    }
}

/// Puts other details in the place of those of a playlist. When they bring nothing, it keeps its own.
async fn change(file: std::path::PathBuf, changes: Changes, wanted: Wanted) -> feeds::Result<Option<i64>> {
    let client = feeds::fetch::client()?;
    let id = changes.playlist;
    let before = Store::open(&file)?.source(id)?;
    let mut named = Vec::new();
    Store::open(&file)?.change(id, &wanted.name, &wanted.list)?;
    if before.origin != wanted.list {
        match feeds::refresh(&client, &file, id, week()).await {
            Ok(feeds::Refreshed::Channels { guides, .. }) => named = guides,
            Ok(_) => {}
            Err(error) => {
                Store::open(&file)?.change(id, &before.name, &before.origin)?;
                return Err(error);
            }
        }
    }
    let store = Store::open(&file)?;
    let named = named.into_iter().next().map(|guide| Origin::Guide(Place::Web(guide)));
    match (changes.guide, wanted.guide.or(named)) {
        (Some((guide, old)), Some(new)) => {
            store.change(guide, &wanted.name, &new)?;
            Ok((old != new).then_some(guide))
        }
        // Its field was emptied.
        (Some((guide, _)), None) => store.remove(guide).map(|()| None),
        (None, None) => Ok(None),
        (None, Some(new)) => {
            let known = store.sources()?.into_iter().any(|s| s.origin == new);
            if known { Ok(None) } else { store.add(&wanted.name, &new).map(Some) }
        }
    }
}

impl Live {
    /// The guide that was added with a playlist: it has its name, and came right after it.
    fn guide_of(&self, playlist: &Playlist) -> Option<&Guide> {
        let next = self.playlists.iter().filter(|p| p.id > playlist.id && p.name == playlist.name).map(|p| p.id).min();
        self.guides
            .iter()
            .filter(|g| g.name == playlist.name && g.id > playlist.id && next.is_none_or(|next| g.id < next))
            .min_by_key(|g| g.id)
    }

    pub fn listed(&self) -> Vec<Listed> {
        let lists = self.playlists.iter().map(|p| Listed {
            id: p.id,
            name: p.name.clone(),
            about: match &p.origin {
                Origin::Playlist(Place::File(_)) if p.lost => {
                    format!("{}, {}", about(&p.origin), tr("fichier introuvable", "file not found"))
                }
                origin => about(origin),
            },
            guide: false,
        });
        let guides =
            self.guides.iter().map(|g| Listed { id: g.id, name: g.name.clone(), about: about(&g.origin), guide: true });
        lists.chain(guides).collect()
    }

    /// The database was read, and there is a playlist.
    pub fn has_playlist(&self) -> Option<bool> {
        self.ready.then_some(!self.playlists.is_empty())
    }

    /// A playlist that a backup brought without its login, or whose file is not on this PC.
    pub fn lacking(&self) -> Option<i64> {
        self.playlists.iter().find(|p| p.lost).map(|p| p.id)
    }

    pub fn names(&self) -> Vec<String> {
        self.playlists.iter().map(|p| p.name.to_string()).collect()
    }

    /// Opens the form with what a playlist has.
    pub fn open_change(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(playlist) = self.playlists.iter().find(|p| p.id == id) else { return };
        let guide = self.guide_of(playlist).map(|g| (g.id, g.origin.clone()));
        let (name, origin) = (playlist.name.clone(), playlist.origin.clone());
        let form = Form::filled(&name, &origin, Changes { playlist: id, guide }, cx);
        window.focus(&gpui::Focusable::focus_handle(form.first(), cx), cx);
        self.form = Some(form);
        cx.notify();
    }

    pub(super) fn change_playlist(&mut self, changes: Changes, wanted: Wanted, cx: &mut Context<Self>) {
        let playlist = changes.playlist;
        let work = self.run(change(self.file.clone(), changes, wanted));
        cx.spawn(async move |this, cx| {
            let changed = work.await;
            _ = this.update(cx, |this, cx| {
                match changed {
                    Ok(guide) => {
                        (this.form, this.trouble) = (None, None);
                        this.playlists.iter_mut().filter(|p| p.id == playlist).for_each(|p| p.lost = false);
                        this.playlist = Some(playlist);
                        this.read(false, cx);
                        if let Some(guide) = guide {
                            this.bring_guide(guide, false, cx);
                        }
                    }
                    Err(error) => {
                        if let Some(form) = &mut this.form {
                            (form.busy, form.trouble) =
                                (false, Some(Trouble::plain("The playlist was not changed.", &error)));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- the setup -----------------------------------------------------------------------

    pub fn has_form(&self) -> bool {
        self.form.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.form.as_ref().is_some_and(|form| form.busy)
    }

    /// What the playlist that shows has. None until it was read.
    pub fn found(&self) -> Option<Found> {
        let all = self.list.channels.len();
        (all > 0).then(|| Found {
            shown: all - self.away.channels.len(),
            all,
            groups: self.away.left.iter().filter(|n| **n > 0).count(),
            guided: self.list.channels.iter().filter(|c| c.station.is_some()).count(),
        })
    }

    /// What runs or went wrong, as words.
    pub fn says(&self) -> Option<(gpui::SharedString, bool)> {
        self.trouble.clone().map(|t| (t.text, true)).or_else(|| self.doing.clone().map(|d| (d, false)))
    }

    #[cfg(test)]
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.read(false, cx);
    }

    pub fn is_choosing(&self) -> bool {
        self.picker.open
    }

    /// The setup has its own button for it.
    pub fn greeted(&mut self) {
        self.greet = None;
    }

    pub fn choosing(&mut self, left: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.picker_window(left, window, cx)
    }
}

/// `12,480`.
pub fn thousands(n: usize) -> String {
    list::thousands(n)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use feeds::xtream::Login;
    use tv::playlist::Address;

    use super::*;

    #[test]
    fn what_is_listed_holds_no_login() {
        let login = Login::new("http://tv.example.org:8080", "me", "secret").unwrap();
        assert_eq!(about(&Origin::Xtream(login)), "Xtream, tv.example.org:8080");
        let link = Place::Web(Address::new("https://me:secret@tv.example.org/get.php?username=me&password=secret"));
        assert_eq!(about(&Origin::Playlist(link)), "M3U, tv.example.org");
        assert_eq!(about(&Origin::Playlist(Place::File("/home/me/tv.m3u".into()))), "M3U, tv.m3u");
    }

    fn playlist(name: &str) -> String {
        format!("#EXTM3U\n#EXTINF:-1 group-title=\"News\",{name}\nhttp://127.0.0.1:1/{name}\n")
    }

    #[test]
    fn a_change_that_brings_nothing_is_taken_back() {
        let dir = std::env::temp_dir().join(format!("bunker-change-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, one, two) = (dir.join("channels.db"), dir.join("one.m3u"), dir.join("two.m3u"));
        std::fs::write(&one, playlist("One")).unwrap();
        std::fs::write(&two, playlist("Two")).unwrap();
        let of = |path: &std::path::Path| Origin::Playlist(Place::File(path.into()));
        let run = tokio::runtime::Runtime::new().unwrap();
        let first = Wanted { name: "Home".into(), list: of(&one), guide: None };
        let (id, _) = run.block_on(super::super::bring(file.clone(), first)).unwrap();
        let changes = Changes { playlist: id, guide: None };
        let to = |list| Wanted { name: "Moved".into(), list, guide: None };
        let store = Store::open(&file).unwrap();
        let has = || (store.source(id).unwrap().name, store.channels(id).unwrap()[0].name.clone());
        assert!(run.block_on(change(file.clone(), changes.clone(), to(of(&dir.join("gone.m3u"))))).is_err());
        assert_eq!(has(), ("Home".into(), "One".into()));
        run.block_on(change(file.clone(), changes, to(of(&two)))).unwrap();
        assert_eq!(has(), ("Moved".into(), "Two".into()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
