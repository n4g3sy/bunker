//! What is open, focused and typed. The only thing that decides what is on screen: `layout()` reads it, nothing else.

use library::model::{Only, Sort};
use library::{Kind, Library};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Home,
    Title,
    Play,
    End,
    Find,
    Hello,
}

/// What the drawer holds when it is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Films,
    Series,
    Collections,
    Requests,
    ThisPc,
    Settings,
    Person,
    /// What comes out.
    Calendar,
    /// What was watched.
    History,
}

impl Page {
    pub fn is_wall(self) -> bool {
        matches!(self, Self::Films | Self::Series)
    }

    /// Its pictures are arranged by day.
    pub fn is_dated(self) -> bool {
        matches!(self, Self::Calendar | Self::History)
    }

    /// Position in the rail, where 0 is the search.
    pub fn tab(self) -> usize {
        match self {
            Self::Home | Self::Person | Self::Calendar | Self::History => 1,
            Self::Films => 2,
            Self::Series => 3,
            Self::Collections => 4,
            Self::Requests => 5,
            Self::ThisPc => 6,
            Self::Settings => 7,
        }
    }

    pub fn from_tab(tab: usize) -> Self {
        match tab {
            2 => Self::Films,
            3 => Self::Series,
            4 => Self::Collections,
            5 => Self::Requests,
            6 => Self::ThisPc,
            7 => Self::Settings,
            _ => Self::Home,
        }
    }
}

/// The room this window is in, as the pages show it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Room {
    #[default]
    None,
    /// One line.
    Folded,
    Open,
}

/// A place the user went on from, to go back there as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub view: View,
    pub open: bool,
    pub page: Page,
    pub sy: f32,
    /// The title, its season, how far its cards and its page were scrolled.
    pub current: usize,
    pub season: Option<u32>,
    pub tx: f32,
    pub ly: f32,
    pub only: Option<Only>,
    pub person: Option<String>,
    pub at: Option<usize>,
}

/// What the cards of a title are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Episodes,
    Scenes,
    Cast,
}

/// The cards under a title: scenes, people or episodes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Strip {
    /// Changes with what the cards show, so that new ones come in.
    pub version: u64,
    pub count: usize,
    pub people: bool,
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub view: View,
    pub open: bool,
    /// The film that plays is in the corner of the window.
    pub mini: bool,
    pub room: Room,
    /// The strip of scenes is up during playback.
    pub scenes: bool,
    /// The title in the picture.
    pub current: usize,
    /// Titles of the row, and the one that stands out.
    pub row: Vec<usize>,
    pub focus: usize,
    pub page: Page,
    /// Titles whose posters the open page shows.
    pub list: Vec<usize>,
    /// The first poster of each group of a wall.
    pub groups: Vec<usize>,
    /// Changes when `list` does, so that new posters appear instead of scrolling in.
    pub list_version: u64,
    pub query: String,
    /// What the wall of the films or of the series is narrowed to. None shows their front page instead.
    pub only: Option<Only>,
    pub sort: Sort,
    /// Scroll of the row and of the open page.
    pub sx: f32,
    pub sy: f32,
    /// Everything left, only the film stays.
    pub idle: bool,
    /// Title under the pointer in an open page.
    pub hot: Option<usize>,
    /// Number of the picture that stands out in a page by day.
    pub at: Option<usize>,
    pub rail_open: bool,
    /// The way back, the last place on top.
    pub trail: Vec<Place>,
    /// Top of the line of recent posters in the home page.
    pub recent_top: f32,
    /// Season of the title page. None is the one to go on with.
    pub season: Option<u32>,
    pub strip: Strip,
    /// Scroll of the cards of the title page, and the one under the pointer.
    pub tx: f32,
    /// Scroll of the page of a title, once open.
    pub ly: f32,
    pub hot_card: Option<usize>,
    /// The page of this PC shows the copies kept offline, rather than the files.
    pub copies: bool,
    /// Section of the settings.
    pub section: usize,
    /// The film covers the window, without black bars.
    pub fill: bool,
    /// Whose page is open, and their titles.
    pub person: Option<String>,
    pub starring: Vec<usize>,
    /// The collection that is chosen, and its titles.
    pub collection: usize,
    pub shelf: Vec<usize>,
    /// Scroll of the column next to the posters: names of the collections, side of the requests.
    pub aside: f32,
}

impl State {
    pub fn focus(&mut self, k: usize) {
        self.focus = k.min(self.row.len().saturating_sub(1));
        if let Some(&title) = self.row.get(self.focus) {
            self.current = title;
        }
    }

    /// Opens a page of the drawer. Choosing the page that is already at rest opens it.
    pub fn go(&mut self, page: Page) {
        let again = self.view == View::Home && !self.open && self.page == Page::Home;
        self.view = View::Home;
        self.scenes = false;
        self.page = page;
        self.open = page != Page::Home || again;
        (self.sy, self.aside) = (0., 0.);
        self.query.clear();
        self.only = None;
        self.hot = None;
        self.trail.clear();
        self.idle = false;
        if !self.open {
            // The picture is again the one of the poster that stands out.
            self.focus(self.focus);
        }
    }

    /// The library was read again: titles have new numbers. `to` says which, or None for one that is gone.
    pub fn renumber(&mut self, to: impl Fn(usize) -> Option<usize>, row: Vec<usize>) {
        let current = to(self.current);
        // The poster that stands out stays the same film, wherever it went in the row and whatever page is open.
        let out = self.row.get(self.focus).copied().and_then(&to);
        self.row = row;
        self.focus = out.and_then(|c| self.row.iter().position(|&t| t == c)).unwrap_or(self.focus);
        self.focus = self.focus.min(self.row.len().saturating_sub(1));
        self.current = match current {
            Some(title) => title,
            None => self.row.get(self.focus).copied().unwrap_or(0),
        };
        if current.is_none() && self.view == View::Title {
            self.view = View::Home;
        }
        self.hot = self.hot.and_then(&to);
        self.starring = self.starring.iter().filter_map(|&t| to(t)).collect();
        self.trail.retain_mut(|place| match to(place.current) {
            Some(title) => {
                place.current = title;
                true
            }
            None => place.view == View::Home && place.person.is_none(),
        });
        // The same posters in the same places must not appear again.
        self.list = self.list.iter().filter_map(|&t| to(t)).collect();
    }

    pub fn close_drawer(&mut self) {
        self.open = false;
        self.page = Page::Home;
        self.sy = 0.;
        self.hot = None;
        self.query.clear();
        self.only = None;
        self.trail.clear();
        // The picture is again the one of the poster that stands out.
        self.focus(self.focus);
    }

    fn here(&self) -> Place {
        Place {
            view: self.view,
            open: self.open,
            page: self.page,
            sy: self.sy,
            current: self.current,
            season: self.season,
            tx: self.tx,
            ly: self.ly,
            only: self.only.clone(),
            person: self.person.clone(),
            at: self.at,
        }
    }

    pub fn open_title(&mut self, title: usize) {
        self.trail.push(self.here());
        self.current = title;
        if let Some(k) = self.row.iter().position(|&t| t == title) {
            self.focus = k;
        }
        self.view = View::Title;
        self.open = false;
        self.idle = false;
        self.hot = None;
        (self.season, self.tx, self.ly, self.hot_card) = (None, 0., 0., None);
    }

    /// Opens the page of somebody, from a title.
    pub fn open_person(&mut self, person: String) {
        self.open_over(Page::Person);
        self.person = Some(person);
    }

    /// Opens a page that is not in the rail, over where the user is.
    pub fn open_over(&mut self, page: Page) {
        self.trail.push(self.here());
        self.view = View::Home;
        self.open = true;
        self.page = page;
        self.sy = 0.;
        (self.hot, self.hot_card, self.at) = (None, None, None);
    }

    /// Back to where this title or this person was opened from.
    pub fn back(&mut self) {
        self.scenes = false;
        (self.hot, self.hot_card) = (None, None);
        let Some(place) = self.trail.pop() else {
            self.view = View::Home;
            return self.close_drawer();
        };
        (self.view, self.open, self.page, self.sy) = (place.view, place.open, place.page, place.sy);
        (self.season, self.tx, self.ly, self.person) = (place.season, place.tx, place.ly, place.person);
        (self.only, self.at) = (place.only, place.at);
        if self.view == View::Title || self.page == Page::Person {
            self.current = place.current;
        } else if !self.open {
            self.focus(self.focus);
        }
    }

    /// Whether the page of the films or of the series shows a wall, and not its front page.
    pub fn walled(&self) -> bool {
        self.page.is_wall() && (self.only.is_some() || !self.query.is_empty())
    }

    /// Recomputes the posters of the open page.
    pub fn refresh(&mut self, library: &Library, recent: &[usize]) {
        let list = match self.page {
            _ if self.walled() => {
                let kind = if self.page == Page::Films { Kind::Film } else { Kind::Series };
                library.wall(kind, &self.query, self.only.as_ref().unwrap_or(&Only::default()), self.sort)
            }
            Page::Home => recent.to_vec(),
            Page::Person => self.starring.clone(),
            Page::Collections => self.shelf.clone(),
            _ => Vec::new(),
        };
        if list != self.list {
            self.list = list;
            self.list_version += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> State {
        State { row: vec![4, 5, 6], ..Default::default() }
    }

    #[test]
    fn a_title_opened_from_a_wall_returns_to_it() {
        let mut s = home();
        s.go(Page::Films);
        s.sy = 500.;
        s.open_title(9);
        assert_eq!((s.view, s.open, s.current), (View::Title, false, 9));
        s.back();
        assert_eq!((s.view, s.open, s.page, s.sy), (View::Home, true, Page::Films, 500.));
        s.open_title(9);
        s.go(Page::Home);
        assert_eq!((s.open, s.current), (false, 4), "the picture goes with the poster that stands out");
        s.open_title(9);
        s.renumber(Some, vec![5, 6, 4]);
        s.go(Page::Home);
        assert_eq!((s.focus, s.current), (2, 4), "also when the library was read again meanwhile");
    }

    #[test]
    fn a_title_opened_from_the_row_returns_to_it() {
        let mut s = home();
        s.focus(1);
        s.open_title(5);
        s.back();
        assert_eq!((s.view, s.open, s.current, s.focus), (View::Home, false, 5, 1));
    }

    #[test]
    fn every_step_of_the_way_is_undone() {
        let mut s = home();
        s.go(Page::Films);
        s.sy = 500.;
        s.open_title(9);
        (s.open, s.ly, s.tx) = (true, 120., 300.);
        s.open_person("p".into());
        assert_eq!((s.view, s.open, s.page), (View::Home, true, Page::Person));
        s.open_title(12);
        s.back();
        assert_eq!((s.page, s.person.as_deref(), s.current), (Page::Person, Some("p"), 9));
        s.back();
        assert_eq!((s.view, s.open, s.current, s.ly, s.tx), (View::Title, true, 9, 120., 300.));
        s.back();
        assert_eq!((s.view, s.open, s.page, s.sy), (View::Home, true, Page::Films, 500.));
        s.close_drawer();
        assert_eq!(s.current, 4, "the picture is the one of the row again");
    }

    #[test]
    fn a_page_by_day_is_found_again_as_it_was() {
        let mut s = home();
        s.go(Page::Home);
        s.sy = 300.;
        s.open_over(Page::History);
        (s.sy, s.at) = (900., Some(12));
        s.open_title(9);
        s.back();
        assert_eq!((s.page, s.open, s.sy, s.at), (Page::History, true, 900., Some(12)));
        s.back();
        assert_eq!((s.page, s.open, s.sy), (Page::Home, true, 300.));
    }

    #[test]
    fn home_opens_on_the_second_press() {
        let mut s = home();
        s.go(Page::Series);
        s.go(Page::Home);
        assert!(!s.open);
        s.go(Page::Home);
        assert!(s.open);
    }
}
