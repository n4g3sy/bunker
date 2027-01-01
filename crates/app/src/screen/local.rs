//! This PC: the video files of the folders the user chose, and the films of the server kept here. Nothing on this page
//! touches a file of the user: "Retirer" on a folder stops listing it, and on a copy deletes what the app downloaded.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Entity, Focusable, PathPromptOptions, ScrollHandle, SharedString, Stateful, Task, Window,
    div, px,
};
use library::offline::{Kept, Trouble, Wanted};
use library::text::{clock, fold};
use library::{Kind, Title};
use pc::{Source, Video, Work};
use ui::theme::{Type, theme};
use ui::{Button, Look, Segments, TextField, art, icon, night};

use super::Screen;
use super::film::What;
use super::front::{EDGE, Shown};
use super::hello::Step;
use crate::data;
use crate::engine::Engine;
use crate::files::{Ask, file_name, likely_folders};
use crate::i18n::{count, tr};
use crate::live::look::{self, press};
use crate::report::Fault;
use crate::state::{Page as Open, View};

/// After the last letter, before the server is asked.
const TYPING: Duration = Duration::from_millis(300);
/// Titles proposed for a file.
const HITS: usize = 5;
/// The most width the lists take, the height of a line, and the one of a proposed title.
const WIDTH: f32 = 1100.;
const ROW: f32 = 68.;
const HIT: f32 = 40.;

pub struct Page {
    files: Vec<Row>,
    pub scanning: bool,
    /// The file being matched by hand, and what it could be.
    pub matching: Option<PathBuf>,
    pub field: Entity<TextField>,
    hits: Vec<Hit>,
    asking: Task<()>,
    /// Folders of the user that hold videos, proposed while none is chosen.
    proposed: Option<Vec<(PathBuf, usize)>>,
    looking: Task<()>,
    pub scroll: ScrollHandle,
}

/// A line of the list.
struct Row {
    path: PathBuf,
    file: SharedString,
    /// None when nobody knows what it is.
    name: Option<String>,
    episode: Option<(u32, u32)>,
    minutes: Option<f32>,
    absent: bool,
    /// The user said what it is.
    by_hand: bool,
}

struct Hit {
    name: String,
    note: String,
    work: Work,
}

impl Page {
    pub fn new(cx: &mut Context<Screen>) -> Self {
        Self {
            files: Vec::new(),
            scanning: false,
            matching: None,
            field: cx.new(|cx| TextField::new(tr("Titre du film ou de la série", "Title of the film or series"), cx)),
            hits: Vec::new(),
            asking: Task::ready(()),
            proposed: None,
            looking: Task::ready(()),
            scroll: ScrollHandle::new(),
        }
    }
}

fn row(video: Video) -> Row {
    let known = video.identity.as_ref();
    Row {
        file: file_name(&video.path).into(),
        name: known.map(|i| i.work.title.clone()),
        episode: known.and_then(|i| i.episode.as_ref()).map(|e| (e.season, e.number)),
        by_hand: known.is_some_and(|i| i.by == Source::Hand),
        minutes: video.minutes,
        absent: video.absent,
        path: video.path,
    }
}

/// The copies of one film, or of one season.
struct Shelf<'a> {
    title: Option<&'a Title>,
    season: Option<u32>,
    copies: Vec<&'a Kept>,
}

impl Shelf<'_> {
    /// From 0 to 1.
    fn done(&self) -> f32 {
        // A copy whose size is not known yet counts for as much as the others.
        let sizes: Vec<u64> = self.copies.iter().map(|c| c.size).filter(|s| *s > 0).collect();
        let usual = sizes.iter().sum::<u64>() / sizes.len().max(1) as u64;
        let all: u64 = self.copies.iter().map(|c| if c.size > 0 { c.size } else { usual }).sum();
        self.copies.iter().map(|c| c.done).sum::<u64>() as f32 / all.max(1) as f32
    }

    fn whole(&self) -> bool {
        self.copies.iter().all(|c| c.path.is_some())
    }

    /// What the button takes away: everything, or only what is still on its way.
    fn ids(&self) -> Vec<String> {
        let whole = self.whole();
        self.copies.iter().filter(|c| whole || c.path.is_none()).map(|c| c.id.clone()).collect()
    }
}

fn why(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::Space => tr("Pas assez de place sur le disque", "Not enough room on the disk"),
        Trouble::Limit => {
            tr("Limite de Silo atteinte, la suite viendra", "Silo’s limit is reached, the rest will come")
        }
        Trouble::Preparing => tr("Silo prépare le fichier", "Silo is preparing the file"),
        Trouble::Stopped => tr("Interrompu, nouvel essai bientôt", "Interrupted, will try again soon"),
        Trouble::Refused => tr("Silo refuse ce téléchargement", "Silo refuses this download"),
    }
}

impl Screen {
    pub(super) fn hear_files(&mut self, files: Vec<Video>, cx: &mut Context<Self>) {
        let mut rows: Vec<Row> = files.into_iter().map(row).collect();
        // What is known first, by title; the rest by name, to be matched.
        rows.sort_by_cached_key(|r| (r.name.is_none(), r.name.as_deref().map(fold), r.episode, fold(&r.file)));
        if self.local.matching.as_ref().is_some_and(|m| !rows.iter().any(|r| r.path == *m)) {
            self.local.matching = None;
        }
        self.local.files = rows;
        self.changed(cx);
    }

    /// Looks for folders to propose, the first time the page is open without any.
    pub(super) fn propose_folders(&mut self, cx: &mut Context<Self>) {
        let wanted = self.state.open && self.state.page == Open::ThisPc && self.settings.folders.is_empty();
        if !wanted || self.local.proposed.is_some() || self.backend.is_none() {
            return;
        }
        self.local.proposed = Some(Vec::new());
        let found = cx.background_executor().spawn(async { likely_folders() });
        self.local.looking = cx.spawn(async move |this, cx| {
            let found = found.await;
            _ = this.update(cx, |this, cx| {
                this.local.proposed = Some(found);
                cx.notify();
            });
        });
    }

    // ---- files ---------------------------------------------------------------------------

    /// Files and folders dropped on the window, or given at launch.
    pub fn open_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let (folders, files): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|p| p.is_dir());
        if !folders.is_empty() {
            self.add_folders(folders, window, cx);
        }
        if files.is_empty() {
            return;
        }
        // Somebody who opens a video wants to see it: which server comes after the film.
        if self.state.view == View::Hello
            && let Some(backend) = self.backend.as_mut().filter(|b| b.account.is_none())
        {
            backend.pass_through();
            self.setup.on = false;
            self.arrive(cx);
            self.hello.ended = Some(Step::Server);
        }
        // Reading what the file is takes about as long as starting mpv: both at once.
        if self.playing.is_none() && !self.preview.has_engine() {
            self.preview.ahead = Some(cx.background_executor().spawn(async { Engine::new() }));
        }
        if let Some(backend) = &self.backend {
            backend.ask_pc(Ask::Open(files));
        }
    }

    fn add_folders(&mut self, folders: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.set(
            |s| {
                for folder in folders {
                    // One inside another would list its films twice.
                    if s.folders.iter().any(|f| folder.starts_with(f)) {
                        continue;
                    }
                    s.folders.retain(|f| !f.starts_with(&folder));
                    s.folders.push(folder);
                }
            },
            window,
            cx,
        );
        self.tell_folders();
    }

    fn remove_folder(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.set(|s| _ = (k < s.folders.len()).then(|| s.folders.remove(k)), window, cx);
        self.tell_folders();
    }

    pub(super) fn tell_folders(&self) {
        if let Some(backend) = &self.backend {
            backend.ask_pc(Ask::Folders(self.settings.folders.clone()));
        }
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: false, directories: true, multiple: true, prompt: None };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(folders))) => this.add_folders(folders, window, cx),
                Ok(Err(error)) => {
                    log::warn!("no file chooser: {error}");
                    let text = tr(
                        "Le choix de dossier ne s’ouvre pas. Dépose le dossier sur la fenêtre.",
                        "The folder chooser does not open. Drop the folder on the window.",
                    );
                    this.fail(Fault::new(text), cx);
                }
                _ => {}
            });
        })
        .detach();
    }

    /// Plays this very file, on the page of its title.
    pub(super) fn play_file(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.library.paths.get(file).and_then(|key| self.library.find(key));
        let Some((k, title)) = title.map(|k| (k, &self.library.titles[k])) else { return };
        let row = self.local.files.iter().find(|r| r.path == file);
        if row.is_some_and(|r| r.absent) {
            let text = tr("Le disque de ce fichier n’est pas branché.", "The disk of this file is not plugged in.");
            return self.complain(text, cx);
        }
        let minutes = row.and_then(|r| r.minutes).unwrap_or(title.minutes);
        let mut what = What {
            id: title.silo.clone().unwrap_or_else(|| title.id.clone()),
            file: Some(file.to_owned()),
            title: title.title.clone(),
            episode: None,
            minutes,
        };
        if title.is_series() {
            what.episode = row.and_then(|r| r.episode);
            // Another file of the same episode: it is the same place in the same story.
            let same = what.episode.map(|(season, number)| format!("{}:s{season}e{number}", title.id));
            let known = self.library.files.iter().find(|(_, path)| *path == file).map(|(id, _)| id.clone());
            let Some(id) = known.or(same) else { return };
            what.id = id;
        }
        // The file is of this PC only: a room goes on without us, and does not take it.
        self.close_film(window, cx);
        self.open_title(k, window, cx);
        self.play_alone(what, None, window, cx);
    }

    fn open_file(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.library.paths.get(file).and_then(|key| self.library.find(key));
        match title {
            Some(k) if self.library.titles[k].kind != Kind::Video => self.open_title(k, window, cx),
            _ => self.play_file(file, window, cx),
        }
    }

    // ---- matching by hand ----------------------------------------------------------------

    fn match_file(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.local.matching.as_deref() == Some(file) {
            return self.leave_match(window, cx);
        }
        let Some(row) = self.local.files.iter().find(|r| r.path == file) else { return };
        let name = row.name.clone().unwrap_or_default();
        self.local.matching = Some(file.to_owned());
        self.local.field.update(cx, |field, cx| {
            field.set_text(name, cx);
            field.select_all(cx);
        });
        window.focus(&self.local.field.focus_handle(cx), cx);
        self.match_typed(cx);
    }

    pub(super) fn leave_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.local.matching, self.local.asking) = (None, Task::ready(()));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn match_typed(&mut self, cx: &mut Context<Self>) {
        if self.local.matching.is_none() {
            return;
        }
        let query = self.local.field.read(cx).text().trim().to_owned();
        self.list_matches(&query, Vec::new());
        cx.notify();
        if let Some(tmdb) = self.key.tmdb.clone().filter(|_| !query.is_empty()) {
            return self.ask_tmdb(tmdb, query, cx);
        }
        let Some(client) = self.client().filter(|_| !query.is_empty() && !self.offline) else {
            self.local.asking = Task::ready(());
            return;
        };
        self.local.asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            let asked = query.clone();
            let work = async move { client.search_requests(&asked).await };
            let Ok(Some(answer)) = this.update(cx, |this, _| Some(this.backend.as_ref()?.run(work))) else { return };
            let found = match answer.await {
                Some(Ok(found)) => found,
                Some(Err(error)) => return log::debug!("no titles from the server: {error}"),
                None => return,
            };
            let works = found
                .into_iter()
                .map(|r| Work {
                    tmdb: u64::try_from(r.tmdb_id).ok(),
                    overview: r.overview.unwrap_or_default(),
                    poster: r.poster_path,
                    ..Work::typed(
                        if r.media_type == "series" { pc::Kind::Series } else { pc::Kind::Film },
                        &r.title,
                        r.year.and_then(|y| y.try_into().ok()),
                    )
                })
                .collect();
            _ = this.update(cx, |this, cx| {
                this.list_matches(&query, works);
                cx.notify();
            });
        });
    }

    /// The same question without a server: films and series are two of them.
    fn ask_tmdb(&mut self, tmdb: Arc<pc::Tmdb>, query: String, cx: &mut Context<Self>) {
        self.local.asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            let asked = query.clone();
            let work = async move {
                let films = tmdb.search(pc::Kind::Film, &asked, None).await?;
                let series = tmdb.search(pc::Kind::Series, &asked, None).await?;
                // The best of each first.
                let count = films.len().max(series.len());
                let (mut films, mut series) = (films.into_iter(), series.into_iter());
                Ok::<_, pc::tmdb::Error>((0..count).flat_map(|_| [films.next(), series.next()]).flatten().collect())
            };
            let Ok(Some(answer)) = this.update(cx, |this, _| Some(this.backend.as_ref()?.run(work))) else { return };
            match answer.await {
                Some(Ok(works)) => {
                    _ = this.update(cx, |this, cx| {
                        this.list_matches(&query, works);
                        cx.notify();
                    });
                }
                Some(Err(error)) => log::debug!("no titles from TMDB: {error}"),
                None => {}
            }
        });
    }

    /// What the file could be: titles of the library, those of the server, and what was typed.
    fn list_matches(&mut self, query: &str, more: Vec<Work>) {
        let folded = fold(query);
        let known = self.library.titles.iter().filter(|t| t.kind != Kind::Video && t.silo.is_some());
        let here = known.filter(|t| !folded.is_empty() && fold(&t.title).contains(&folded)).map(|t| Work {
            tmdb: t.id.rsplit_once(':').filter(|_| t.id.starts_with("tmdb:")).and_then(|(_, id)| id.parse().ok()),
            director: t.by.clone(),
            ..Work::typed(
                if t.is_series() { pc::Kind::Series } else { pc::Kind::Film },
                &t.title,
                t.year.try_into().ok().filter(|y| *y > 0),
            )
        });
        let mut hits: Vec<Hit> = Vec::new();
        for work in here.chain(more) {
            if hits.len() + 1 >= HITS {
                break;
            }
            if hits.iter().any(|h| h.work.kind == work.kind && h.work.tmdb == work.tmdb && h.work.title == work.title) {
                continue;
            }
            let kind = if work.kind == pc::Kind::Series { tr("Série", "Series") } else { tr("Film", "Film") };
            let note = work.year.map_or_else(|| kind.to_owned(), |year| format!("{kind}, {year}"));
            hits.push(Hit { name: work.title.clone(), note, work });
        }
        if !folded.is_empty() {
            let name = format!("{} « {query} »", tr("Nommer", "Name it"));
            hits.push(Hit { name, note: String::new(), work: Work::typed(pc::Kind::Film, query, None) });
        }
        self.local.hits = hits;
    }

    pub(super) fn take_match(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(hit), Some(file)) = (self.local.hits.get(k), self.local.matching.clone()) else { return };
        if let Some(backend) = &self.backend {
            backend.ask_pc(Ask::Match(file, Box::new(hit.work.clone())));
        }
        self.leave_match(window, cx);
    }

    fn forget_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(backend), Some(file)) = (&self.backend, self.local.matching.clone()) {
            backend.ask_pc(Ask::Unmatch(file));
        }
        self.leave_match(window, cx);
    }

    // ---- copies --------------------------------------------------------------------------

    fn shelves_kept(&self) -> Vec<Shelf<'_>> {
        let mut shelves: Vec<Shelf> = Vec::new();
        for copy in &self.library.kept {
            let title = self.library.on_silo(&copy.title).map(|k| &self.library.titles[k]);
            let season = copy.episode.map(|(season, _)| season);
            let same = |s: &&mut Shelf| s.copies[0].title == copy.title && s.season == season;
            match shelves.iter_mut().find(same) {
                Some(shelf) => shelf.copies.push(copy),
                None => shelves.push(Shelf { title, season, copies: vec![copy] }),
            }
        }
        shelves
    }

    /// Keeps the film on this PC, or the season that is on screen. Again, and it goes.
    pub(super) fn keep_button(&self, film: &Title, cx: &mut Context<Self>) -> Option<Button> {
        let id = film.silo.as_ref()?;
        let season = film.is_series().then(|| self.season().map(|s| s.number)).flatten();
        if film.is_series() && season.is_none() {
            return None;
        }
        let shelf = self.shelves_kept().into_iter().find(|s| s.copies[0].title == *id && s.season == season);
        // A file of the user is better than a copy of it.
        if shelf.is_none() && (!self.keeps || !film.is_series() && film.file.is_some()) {
            return None;
        }
        let button = Button::new("keep", Look::Dark).icon("down");
        let Some(shelf) = shelf else {
            let name = match season {
                Some(0) => tr("Garder les bonus hors ligne", "Keep the specials offline").to_owned(),
                Some(n) => format!("{} {n} {}", tr("Garder la saison", "Keep season"), tr("hors ligne", "offline")),
                None => tr("Garder hors ligne", "Keep offline").to_owned(),
            };
            let id = id.clone();
            let episodes = self.page.sheet.episodes.iter().filter(|e| Some(e.season) == season);
            let wanted: Vec<Wanted> = match season {
                None => vec![Wanted { id: id.clone(), title: id, episode: None }],
                Some(_) => episodes
                    // Only this PC has it: there is nothing to bring.
                    .filter(|e| !self.library.files.contains_key(&e.id))
                    .map(|e| Wanted { id: e.id.clone(), title: id.clone(), episode: Some((e.season, e.number)) })
                    .collect(),
            };
            return Some(button.name(name).disabled(self.offline || wanted.is_empty()).on_click(cx.listener(
                move |this, _, _, _| {
                    if let Some(backend) = &this.backend {
                        backend.keep(wanted.clone());
                    }
                },
            )));
        };
        let button = match shelf.whole() {
            true => button.on(true).name(tr("Retirer de ce PC", "Remove from this PC")),
            false => button.label(percent(shelf.done())).name(tr("Annuler le téléchargement", "Cancel the download")),
        };
        let ids = shelf.ids();
        Some(button.on_click(cx.listener(move |this, _, _, _| this.unkeep(ids.clone()))))
    }

    pub(super) fn unkeep(&self, ids: Vec<String>) {
        if let Some(backend) = &self.backend {
            backend.unkeep(ids);
        }
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn pc_front(&self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tabs = Segments::new(
            "pc-tabs",
            [tr("Fichiers", "Files"), tr("Hors ligne", "Offline")],
            usize::from(self.state.copies),
            cx.processor(|this: &mut Self, k: usize, window, cx| {
                this.leave_match(window, cx);
                this.state.copies = k == 1;
                this.local.scroll.set_offset(gpui::point(px(0.), px(0.)));
                this.changed(cx);
            }),
        );
        let busy = self.local.scanning && !self.state.copies;
        let head = div()
            .flex_none()
            .px(px(EDGE))
            .pt(px(8.))
            .pb(px(16.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(div().heading(28., "Geist T25").text_color(night::ink()).child(tr("Ce PC", "This PC")))
            .when(busy, |d| d.child(small(tr("Lecture des dossiers…", "Reading the folders…")).pt(px(6.))))
            .child(div().ml_auto().child(tabs));
        let page = match self.state.copies {
            true => self.copies_shown(window, cx),
            false => self.files_shown(window, cx),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .id("this-pc")
                    .track_scroll(&self.local.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(EDGE))
                    .pb(px(40.))
                    .child(page.w(px(room.min(WIDTH)))),
            )
            .into_any_element()
    }

    fn files_shown(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shown = Shown::new(&self.local.scroll, window);
        let mut top = 0.;
        let mut files = card();
        for (k, row) in self.local.files.iter().enumerate() {
            let line = div().flex_none().h(px(ROW));
            files = files.child(match shown.near(top, ROW) {
                true => line.child(self.file_line(k, row, window, cx)),
                false => line,
            });
            top += ROW;
            if self.local.matching.as_ref() == Some(&row.path) {
                files = files.child(self.match_panel(row, cx));
                top += 58. + self.local.hits.len() as f32 * HIT;
            }
        }
        let folders = &self.settings.folders;
        let add = Button::new("add-folder", Look::Tile)
            .icon("folder")
            .label(tr("Ajouter un dossier", "Add a folder"))
            .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx)));
        let name = |text| div().heading(20., "Geist T18").text_color(night::ink()).child(text);
        let mut page = div().flex().flex_col().gap(px(14.));
        if !self.local.files.is_empty() {
            page = page.child(files);
        }
        let heading =
            div().flex().items_center().justify_between().when(!self.local.files.is_empty(), |d| d.pt(px(14.)));
        page = page.child(heading.child(name(tr("Dossiers", "Folders"))).child(add));
        if !folders.is_empty() {
            let lines = (0..folders.len()).map(|k| self.folder_line(k, cx)).collect::<Vec<_>>();
            return page.child(card().children(lines));
        }
        page = page.child(small(tr(
            "Bunker ajoute à ta bibliothèque les vidéos des dossiers que tu choisis. Il ne touche pas aux fichiers.",
            "Bunker adds the videos of the folders you choose to your library. It never changes your files.",
        )));
        let proposed: Vec<_> = self.local.proposed.iter().flatten().enumerate().collect();
        if proposed.is_empty() {
            return page;
        }
        let proposed = proposed.into_iter().map(|(k, (folder, videos))| {
            let path = folder.clone();
            let add = Button::new(("propose", k), Look::Tile)
                .small()
                .label(tr("Ajouter", "Add"))
                .on_click(cx.listener(move |this, _, window, cx| this.add_folders(vec![path.clone()], window, cx)));
            let videos = count(*videos, ("vidéo", "video"), ("vidéos", "videos"));
            folder_row().child(names(file_name(folder), videos)).child(add)
        });
        page.child(card().children(proposed.collect::<Vec<_>>()))
    }

    fn folder_line(&self, k: usize, cx: &mut Context<Self>) -> Div {
        let folder = &self.settings.folders[k];
        let remove = Button::new(("remove-folder", k), Look::Tile)
            .small()
            .label(tr("Retirer", "Remove"))
            .on_click(cx.listener(move |this, _, window, cx| this.remove_folder(k, window, cx)));
        folder_row().child(names(file_name(folder), folder.display().to_string())).child(remove)
    }

    fn file_line(&self, k: usize, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let open = self.local.matching.as_ref() == Some(&row.path);
        let title = self.library.paths.get(&row.path).and_then(|key| self.library.find(key));
        let title = title.map(|k| &self.library.titles[k]).filter(|t| t.kind != Kind::Video);
        let image = title.and_then(|t| t.backdrop.as_ref().or(t.poster.as_ref()));
        let image = image.and_then(|a| art::get(a, 160., 90., window, cx));
        let thumb = div().flex_none().w(px(78.)).h(px(44.)).rounded(px(8.));
        let thumb = match image {
            Some(image) => thumb.child(art::cover(Some(image), 8., &theme(cx))),
            None => thumb.bg(night::raised()).flex().items_center().justify_center().child(icon(
                "film",
                18.,
                night::muted(),
            )),
        };
        let unknown = row.name.is_none();
        let mut name = row.name.clone().unwrap_or_else(|| tr("Titre inconnu", "Unknown title").to_owned());
        if let Some((season, number)) = row.episode {
            let episode = format!("{} {season}, {} {number}", tr("saison", "season"), tr("épisode", "episode"));
            name = format!("{name}, {episode}");
        }
        let long = match (row.absent, row.minutes) {
            (true, _) => tr("Disque absent", "Disk not here").to_owned(),
            (_, Some(minutes)) => clock(minutes * 60.),
            _ => String::new(),
        };
        let group = SharedString::from(format!("file-group-{k}"));
        let (path, matched) = (row.path.clone(), row.path.clone());
        let label = match (unknown, open) {
            (_, true) => tr("Annuler", "Cancel"),
            (true, _) => tr("Associer", "Match"),
            _ => tr("Corriger", "Correct"),
        };
        // A file that is known only needs it when it is wrong.
        let quiet = !unknown && !open;
        let change = Button::new(("match", k), Look::Tile)
            .small()
            .label(label)
            .when(quiet, |b| b.shy(group.clone()))
            .on_click(cx.listener(move |this, _, window, cx| this.match_file(&matched, window, cx)));
        let act = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_file(&path, window, cx);
        line(("file", k), name.clone())
            .group(group)
            .child(thumb.when(row.absent, |d| d.opacity(0.5)))
            .child(names(name, row.file.clone()).when(row.absent, |d| d.opacity(0.5)))
            .child(small(long).flex_none())
            .child(div().w(px(100.)).flex_none().flex().justify_end().child(change))
            .child(self.spot(("file", k), 12., None, cx, act.clone()))
            .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
            .into_any_element()
    }

    fn match_panel(&self, row: &Row, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let field = div()
            .w(px(460.))
            .h(px(42.))
            .px(px(14.))
            .rounded(px(12.))
            .bg(night::raised())
            .border_1()
            .border_color(night::line())
            .body(15.)
            .text_color(night::ink())
            .child(self.local.field.clone());
        let forget = Button::new("forget-match", Look::Bare)
            .small()
            .label(tr("Oublier ce titre", "Forget this title"))
            .on_click(cx.listener(|this, _, window, cx| this.forget_match(window, cx)));
        let hits = self.local.hits.iter().enumerate().map(|(k, hit)| {
            press(("match-hit", k), hit.name.clone())
                .w(px(460.))
                .h(px(HIT))
                .px(px(14.))
                .rounded(px(10.))
                .flex()
                .items_center()
                .gap(px(12.))
                .hover(|s| s.bg(night::raised()))
                .child(
                    div().flex_1().min_w_0().medium(14.5).truncate().text_color(night::ink()).child(hit.name.clone()),
                )
                .child(small(hit.note.clone()).flex_none())
                .on_click(cx.listener(move |this, _, window, cx| this.take_match(k, window, cx)))
        });
        // Under the name of the file.
        div()
            .pl(px(102.))
            .pt(px(4.))
            .pb(px(12.))
            .child(
                div().mb(px(4.)).flex().items_center().gap(px(12.)).child(field).when(row.by_hand, |d| d.child(forget)),
            )
            .children(hits.collect::<Vec<_>>())
    }

    fn copies_shown(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shelves = self.shelves_kept();
        if shelves.is_empty() {
            return div().child(small(tr(
                "Rien n’est gardé hors ligne. Le bouton de téléchargement est sur la page d’un titre.",
                "Nothing is kept offline. The download button is on the page of a title.",
            )));
        }
        let shown = Shown::new(&self.local.scroll, window);
        let lines = shelves.iter().enumerate().map(|(k, shelf)| {
            let line = div().flex_none().h(px(ROW));
            match shown.near(k as f32 * ROW, ROW) {
                true => line.child(self.copy_line(k, shelf, window, cx)),
                false => line,
            }
        });
        let lines: Vec<_> = lines.collect();
        div().child(card().children(lines))
    }

    fn copy_line(&self, k: usize, shelf: &Shelf, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = shelf.copies[0].title.clone();
        let image = shelf.title.and_then(|t| t.poster.as_ref()).and_then(|a| art::get(a, 108., 162., window, cx));
        let poster = div().flex_none().w(px(36.)).h(px(54.)).child(art::cover(image, 6., &theme(cx)));
        let name = shelf.title.map_or_else(|| tr("Titre inconnu", "Unknown title").to_owned(), |t| t.title.clone());
        let what = match (shelf.season, shelf.title) {
            (Some(season), _) => {
                let episodes = count(shelf.copies.len(), ("épisode", "episode"), ("épisodes", "episodes"));
                match season {
                    0 => format!("{}, {episodes}", tr("Bonus", "Specials")),
                    n => format!("{} {n}, {episodes}", tr("Saison", "Season")),
                }
            }
            (None, Some(title)) => data::facts(title),
            _ => String::new(),
        };
        let trouble = shelf.copies.iter().find_map(|c| c.trouble);
        let state = match (shelf.whole(), trouble) {
            (true, _) => small(tr("Disponible sans réseau", "Available offline")),
            (_, Some(trouble)) => small(why(trouble)),
            _ => {
                let done = shelf.done().clamp(0., 1.);
                let bar = div().w(px(200.)).child(look::line(done, 4., night::track(), night::ink()));
                let share = small(percent(done)).w(px(56.)).flex().justify_end();
                div().flex().items_center().child(bar).child(share)
            }
        };
        let ids = shelf.ids();
        let remove = Button::new(("unkeep", k), Look::Tile)
            .small()
            .label(tr("Retirer", "Remove"))
            .on_click(cx.listener(move |this, _, _, _| this.unkeep(ids.clone())));
        let season = shelf.season;
        let act = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if let Some(title) = this.library.on_silo(&key) {
                this.open_title(title, window, cx);
                this.state.season = season;
                this.changed(cx);
            }
        };
        line(("copy", k), name.clone())
            .child(poster)
            .child(names(name, what))
            .child(state.flex_none())
            .child(remove)
            .child(self.spot(("copy", k), 12., None, cx, act.clone()))
            .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
            .into_any_element()
    }
}

/// What holds the lines of a list.
fn card() -> Div {
    div().p(px(8.)).flex().flex_col().rounded(px(18.)).bg(night::card())
}

/// A line of a list that opens something.
fn line(id: (&'static str, usize), name: String) -> Stateful<Div> {
    press(id, name)
        .relative()
        .h(px(ROW))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(14.))
        .rounded(px(12.))
        .hover(|s| s.bg(night::raised()))
}

fn folder_row() -> Div {
    let glyph = icon("folder", 20., night::muted());
    div().h(px(ROW)).px(px(14.)).flex().items_center().gap(px(16.)).child(glyph)
}

/// A name, and what is said of it under it.
fn names(name: impl Into<SharedString>, note: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().medium(15.).truncate().text_color(night::ink()).child(name.into()))
        .child(small(note).truncate())
}

fn small(text: impl Into<SharedString>) -> Div {
    div().body(13.5).text_color(night::muted()).child(text.into())
}

/// `41 %`.
fn percent(share: f32) -> String {
    let whole = (share.clamp(0., 1.) * 100.) as u32;
    if crate::i18n::french() { format!("{whole}\u{a0}%") } else { format!("{whole}%") }
}

#[cfg(test)]
impl Page {
    pub fn names(&self) -> Vec<Option<String>> {
        self.files.iter().map(|r| r.name.clone()).collect()
    }
}
