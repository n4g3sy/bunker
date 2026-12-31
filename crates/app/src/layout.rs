//! Where everything is. A pure function of the state and of the window: the motion follows, screens never decide.
//! Numbers are those of docs/design.md at 1440 × 900, anchored to the edge they belong to.

use crate::screen::SUBTITLES;
use crate::state::{Page, Room, State, Strip, View};

/// The menu of a poster: its width, its lines, the room around them and to the edges of the window.
pub const MENU_W: f32 = 236.;
pub const MENU_ROW: f32 = 38.;
pub const MENU_PAD: f32 = 6.;
pub const MENU_EDGE: f32 = 12.;

/// The film in the corner: its width, what is around it and under it, and how far it is from the edges.
pub const CORNER_W: f32 = 320.;
pub const CORNER_PAD: f32 = 7.;
pub const CORNER_BAR: f32 = 48.;
const CORNER_EDGE: f32 = 20.;

/// The room this window is in, over the pages: how far it is from the top right corner, its two widths, its first line.
pub const ROOM_EDGE: f32 = 20.;
pub const ROOM_W: f32 = 340.;
pub const ROOM_FOLDED: f32 = 236.;
pub const ROOM_HEAD: f32 = 52.;

pub const LEFT: f32 = 100.;
pub const RIGHT: f32 = 40.;
pub const POSTER_W: f32 = 132.;
pub const POSTER_H: f32 = 198.;
/// Distance between two posters of the row, at their small size.
pub const ROW_PITCH: f32 = POSTER_W * 0.95 + ROW_GAP;
const ROW_GAP: f32 = 14.;
/// Distance between two posters of the line of the home page.
pub const WALL_PITCH: f32 = 146.;
/// A wall: top of its first line, narrowest poster, what separates two of them, room for the captions under a line.
const WALL_TOP: f32 = 236.;
const WALL_MIN: f32 = 138.;
const WALL_GAP: f32 = 20.;
const WALL_UNDER: f32 = 74.;
/// Height of the name of a group, and what comes before it when it is not the first.
pub const GROUP_HEAD: f32 = 44.;
const GROUP_GAP: f32 = 26.;
/// Height the drawer keeps at rest.
const PEEK: f32 = 232.;
pub const OPEN_TOP: f32 = 148.;
/// The page of a title, once open: its drawer goes up to there, under its small poster and its name.
/// Top of the drawer kept for its handle: what scrolls fades under it.
pub const GRIP: f32 = 16.;
pub const TITLE_TOP: f32 = 200.;
/// Same page: top of the cards, and of what comes under them.
pub const CARDS_TOP: f32 = 70.;
pub const LOW_TOP: f32 = 246.;
const SETTINGS_TOP: f32 = 300.;
/// Settings: height of a section in the list, left edge of the lines, their width and their height.
pub const SETTINGS_TAB: f32 = 40.;
pub const SETTINGS_LEFT: f32 = 290.;
pub const SETTINGS_W: f32 = 800.;
pub const SETTINGS_ROW: f32 = 60.;
/// Collections and people: larger posters, four per row.
pub const SHELF_W: f32 = 190.;
const SHELF_SCALE: f32 = SHELF_W / POSTER_W;
const SHELF_PITCH: f32 = 206.;
const SHELF_ROW: f32 = 340.;
/// Names of the collections: top of the first, height of one.
pub const NAMES_TOP: f32 = 44.;
pub const NAME_H: f32 = 80.;

/// Width of the names of the collections. A small window leaves room for two posters next to them.
pub fn names_w(f: Frame) -> f32 {
    (f.content() - 2. * SHELF_PITCH + 16. - 24.).clamp(300., 460.)
}

/// Size of their letters: a full name fits.
pub fn names_size(f: Frame) -> f32 {
    50. * (names_w(f) / 420.).clamp(0.75, 1.)
}

/// Where the large posters start in the page, and how many stand on a line.
fn shelf(page: Page, f: Frame) -> (f32, f32, usize) {
    let (left, top) = if page == Page::Collections { (names_w(f) + 24., 56.) } else { (310., 158.) };
    (left, top, (((f.content() - left + 16.) / SHELF_PITCH) as usize).max(1))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub w: f32,
    pub h: f32,
}

impl Frame {
    pub fn content(self) -> f32 {
        (self.w - LEFT - RIGHT).max(POSTER_W)
    }

    /// Posters of the line of the home page. The window grows, sizes stay.
    pub fn columns(self) -> usize {
        (((self.content() + ROW_GAP) / WALL_PITCH) as usize).max(1)
    }

    /// Column count and pitch for cards at least as wide as the reference.
    pub fn cards(self, pitch: f32) -> usize {
        (((self.content() + 16.) / pitch) as usize).max(1)
    }

    pub fn drawer_top(self, page: Page) -> f32 {
        // In a small window the lines matter more than the picture.
        if page == Page::Settings { SETTINGS_TOP.min(self.h - 600.).max(OPEN_TOP) } else { OPEN_TOP }
    }

    pub fn drawer_rest(self) -> f32 {
        self.h - PEEK
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

/// Goals of the parts that exist once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goals {
    pub drawer: f32,
    pub picture: Box2,
    pub info_x: f32,
    pub info_y: f32,
    pub info: f32,
    /// Top of the buttons under the title.
    pub actions_y: f32,
    pub overview: f32,
    pub rail_x: f32,
    pub rail_w: f32,
    pub rail_tab: f32,
    /// Top of the visible part of the posters, below the drawer's edge. Far above it when the row stands out.
    pub clip: f32,
    // Opacities.
    pub black: f32,
    pub shade: f32,
    pub wall_head: f32,
    pub scene_head: f32,
    pub back: f32,
    /// Buttons, ratings and overview on the picture, which the open page of a title leaves out.
    pub around: f32,
    pub next: f32,
    pub find: f32,
    pub hello: f32,
    pub grip: f32,
    pub page: f32,
    /// The line that shows what the settings of the subtitles do.
    pub sample: f32,
    /// The room, and what is under its first line.
    pub room: f32,
    pub room_open: f32,
}

/// `aspect` is width over height of the film.
pub fn layout(s: &State, f: Frame, aspect: f32) -> Goals {
    let home = s.view == View::Home;
    let over = matches!(s.view, View::Find | View::Hello);
    let title = s.view == View::Title;
    let play = s.view == View::Play;
    let end = s.view == View::End;
    let show = |on: bool| on as u8 as f32;
    let gone = s.idle || end || over || (play && !s.scenes);
    let drawer = if gone {
        f.h + 62.
    } else if title && s.open {
        TITLE_TOP
    } else if s.open {
        f.drawer_top(s.page)
    } else {
        f.drawer_rest()
    };
    let picture = if play {
        let room = if s.scenes { f.h - 300. } else { f.h };
        let h = match s.fill && !s.scenes {
            true => (f.w / aspect).max(room),
            false => (f.w / aspect).min(room - if s.scenes { 64. } else { 0. }),
        };
        let w = h * aspect;
        Box2 { x: (f.w - w) / 2., y: (room - h) / 2., w, h, r: if s.scenes { 14. } else { 0. } }
    } else if end {
        let w = f.w * 760. / 1440.;
        Box2 { x: 64., y: (f.h - w / aspect) / 2., w, h: w / aspect, r: 16. }
    } else if title {
        Box2 { x: -50., y: -40., w: f.w + 100., h: f.h - 34., r: 0. }
    } else {
        let h = if s.idle || over { f.h } else { f.h - 90. };
        // The search is over the whole picture, whatever page it is opened from.
        Box2 { x: 0., y: if s.open && !over { -70. } else { 0. }, w: f.w, h, r: 0. }
    };
    Goals {
        drawer,
        picture,
        info_x: match (title, s.open) {
            (true, true) => LEFT + 180.,
            (true, false) => LEFT + title_poster_w(f) + 22.,
            _ => LEFT,
        },
        info_y: match (title, s.open) {
            (true, true) => 134.,
            (true, false) => f.h - 480.,
            _ => f.h - 392.,
        },
        info: show(!(s.open && !title || play || end || over || s.idle)),
        actions_y: if title { 166. } else { 44. },
        overview: show(title && !s.open),
        rail_x: if play || end || s.idle || s.view == View::Hello { -220. } else { 16. },
        rail_w: if s.rail_open { 200. } else { 60. },
        rail_tab: 8. + 44. * s.page.tab() as f32,
        clip: if !(home && s.open) {
            -400.
        } else if s.page.is_wall() {
            76.
        } else {
            GRIP
        },
        black: show(play || end),
        shade: show(!(play || end || s.idle)),
        wall_head: show(home && s.open && s.page.is_wall()),
        scene_head: show(title || (play && s.scenes)),
        around: show(!(title && s.open)),
        back: show(title || (home && s.open && s.page == Page::Person)),
        next: show(end),
        find: show(s.view == View::Find),
        hello: show(s.view == View::Hello),
        grip: show(!s.scenes),
        page: show(home && s.open),
        sample: show(home && s.open && s.page == Page::Settings && s.section == SUBTITLES),
        room: show(s.room != Room::None && (home || title) && !s.idle),
        room_open: show(s.room == Room::Open),
    }
}

/// The film, while something else is looked for.
pub fn corner(f: Frame, aspect: f32) -> Box2 {
    // An upright film is not taller than wide.
    let h = (CORNER_W / aspect).min(CORNER_W);
    let edge = CORNER_EDGE + CORNER_PAD;
    let y = f.h - CORNER_EDGE - CORNER_BAR - h;
    Box2 { x: f.w - edge - h * aspect.min(CORNER_W / h), y, w: h * aspect.min(CORNER_W / h), h, r: 9. }
}

/// Goal of one poster. Positions do not include the scroll, which is a spring of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Poster {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub opacity: f32,
    pub caption: f32,
}

/// The poster number `k` of the row.
pub fn row_poster(k: usize, focus: usize, f: Frame) -> Poster {
    let scale = |k: usize| match k.abs_diff(focus) {
        0 => 1.27,
        1 => 1.05,
        _ => 0.95,
    };
    let before: f32 =
        (focus.saturating_sub(1)..=focus + 1).filter(|&j| j < k).map(|j| (scale(j) - 0.95) * POSTER_W).sum();
    let s = scale(k);
    Poster { x: LEFT + k as f32 * ROW_PITCH + before, y: f.h - 18. - POSTER_H * s, scale: s, opacity: 1., caption: 0. }
}

/// The poster number `k` of the open page. `hot` is the number of the one under the pointer, `recent_top` where the
/// home page puts its line of posters.
pub fn page_poster(page: Page, k: usize, hot: Option<usize>, recent_top: f32, f: Frame) -> Poster {
    let up = hot == Some(k);
    let at = |x: f32, y: f32, scale: f32| Poster { x, y, scale, opacity: 1., caption: 1. };
    match page {
        Page::Home => {
            let e = if up { 1.05 } else { 1. };
            at(LEFT + k as f32 * WALL_PITCH - (e - 1.) * 66., OPEN_TOP + recent_top - (e - 1.) * 150., e)
        }
        Page::Collections | Page::Person => {
            let e = if up { 1.05 } else { 1. };
            let (left, top, columns) = shelf(page, f);
            at(
                LEFT + left + (k % columns) as f32 * SHELF_PITCH - (e - 1.) * 95.,
                OPEN_TOP + top + (k / columns) as f32 * SHELF_ROW - (e - 1.) * 285.,
                e * SHELF_SCALE,
            )
        }
        // Walls have their own: see `Wall`.
        _ => at(LEFT, f.h, 1.),
    }
}

/// The numbers of the posters of the open page that can be seen at scroll `sy`.
pub fn visible(page: Page, count: usize, sy: f32, f: Frame) -> std::ops::Range<usize> {
    if page == Page::Home {
        return 0..count.min(f.columns());
    }
    let (columns, row, top) = (shelf(page, f).2, SHELF_ROW, OPEN_TOP);
    // One line more on each side: it is there before it comes in.
    let first = ((sy - row) / row).floor().max(0.) as usize;
    let last = ((sy + f.h - top + row) / row).ceil().max(0.) as usize;
    (first * columns).min(count)..(last * columns).min(count)
}

/// The numbers of the posters of the row that can be seen at scroll `sx`.
pub fn visible_row(count: usize, sx: f32, f: Frame) -> std::ops::Range<usize> {
    let first = ((sx - LEFT) / ROW_PITCH - 2.).max(0.) as usize;
    let last = ((sx + f.w - LEFT) / ROW_PITCH + 2.).max(0.) as usize;
    first.min(count)..last.min(count)
}

/// What the film in the corner hides of the end of the row.
fn taken(mini: bool) -> f32 {
    if mini { CORNER_W + CORNER_EDGE } else { 0. }
}

/// How far the row scrolls.
pub fn row_max(count: usize, mini: bool, f: Frame) -> f32 {
    // The poster in focus and its neighbours are larger and push the end of the row.
    const PUSHED: f32 = (1.27 - 0.95 + 2. * (1.05 - 0.95)) * POSTER_W;
    (count as f32 * ROW_PITCH - ROW_GAP + PUSHED + taken(mini) - f.content()).max(0.)
}

/// Posters of a whole page, in groups that each start a line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wall {
    columns: usize,
    /// Width of a poster: a line goes from one edge of the page to the other.
    width: f32,
    count: usize,
    /// First poster of each group, and the top of its first line.
    groups: Vec<(usize, f32)>,
    /// Under the last line.
    bottom: f32,
}

impl Wall {
    /// `starts` are the first posters of the groups. Without any, all the posters are one group without a name.
    pub fn new(starts: &[usize], count: usize, f: Frame) -> Self {
        let columns = (((f.content() + WALL_GAP) / (WALL_MIN + WALL_GAP)) as usize).max(1);
        let width = (f.content() - WALL_GAP * (columns - 1) as f32) / columns as f32;
        let mut wall = Self { columns, width, count, groups: Vec::new(), bottom: WALL_TOP };
        let (starts, head) = if starts.is_empty() { (&[0][..], 0.) } else { (starts, GROUP_HEAD) };
        for (i, &start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(count);
            let top = wall.bottom + head + if i > 0 { GROUP_GAP } else { 0. };
            wall.groups.push((start, top));
            wall.bottom = top + end.saturating_sub(start).div_ceil(columns) as f32 * wall.row();
        }
        wall
    }

    fn row(&self) -> f32 {
        self.width * POSTER_H / POSTER_W + WALL_UNDER
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    /// Top of the name of each group, in the drawer.
    pub fn heads(&self) -> impl Iterator<Item = f32> {
        self.groups.iter().map(|(_, top)| top - GROUP_HEAD - OPEN_TOP)
    }

    fn group(&self, k: usize) -> (usize, f32) {
        let after = self.groups.partition_point(|(start, _)| *start <= k);
        self.groups.get(after.saturating_sub(1)).copied().unwrap_or((0, WALL_TOP))
    }

    /// Top of the line of the poster number `k`.
    fn line(&self, k: usize) -> f32 {
        let (start, top) = self.group(k);
        top + ((k - start) / self.columns) as f32 * self.row()
    }

    pub fn poster(&self, k: usize, hot: Option<usize>) -> Poster {
        let up = if hot == Some(k) { 1.045 } else { 1. };
        let column = (k - self.group(k).0) % self.columns;
        let (w, h) = (self.width, self.width * POSTER_H / POSTER_W);
        Poster {
            x: LEFT + column as f32 * (w + WALL_GAP) - w * (up - 1.) / 2.,
            y: self.line(k) - h * (up - 1.) / 2.,
            scale: up * w / POSTER_W,
            opacity: 1.,
            caption: 1.,
        }
    }

    /// The posters that can be seen at scroll `sy`, and a line more on each side: it is there before it comes in.
    pub fn visible(&self, sy: f32, f: Frame) -> std::ops::Range<usize> {
        let row = self.row();
        let (high, low) = (sy - row, sy + f.h + row);
        let mut seen = self.count..0;
        for (i, &(start, top)) in self.groups.iter().enumerate() {
            let end = self.groups.get(i + 1).map_or(self.count, |g| g.0);
            let lines = (end - start).div_ceil(self.columns);
            let first = ((high + OPEN_TOP - top) / row).floor().max(0.) as usize;
            let last = (((low - top) / row).ceil().max(0.) as usize).min(lines);
            if first < last {
                seen.start = seen.start.min(start + first * self.columns);
                seen.end = seen.end.max((start + last * self.columns).min(end));
            }
        }
        if seen.is_empty() { 0..0 } else { seen }
    }

    /// The poster above or under the number `k`. None above the first line.
    pub fn next_line(&self, k: usize, down: bool) -> Option<usize> {
        let (start, _) = self.group(k);
        let column = (k - start) % self.columns;
        if down {
            let (to, end) = (k + self.columns, self.end_of(start));
            // From a line that is longer than the next one, its last poster.
            let last_line = (end - 1 - start) / self.columns;
            return Some(match to {
                to if to < end => to,
                _ if (k - start) / self.columns < last_line => end - 1,
                _ if end < self.count => (end + column).min(self.end_of(end) - 1),
                _ => k,
            });
        }
        if k - start >= self.columns {
            return Some(k - self.columns);
        }
        let above = self.group(start.checked_sub(1)?).0;
        let last = above + (start - 1 - above) / self.columns * self.columns;
        Some((last + column).min(start - 1))
    }

    fn end_of(&self, start: usize) -> usize {
        self.groups.iter().map(|g| g.0).find(|&s| s > start).unwrap_or(self.count)
    }

    /// How far it scrolls.
    pub fn max(&self, f: Frame) -> f32 {
        (self.bottom - f.h).max(0.)
    }

    /// The scroll that shows the poster number `k`.
    pub fn follow(&self, sy: f32, k: usize, f: Frame) -> f32 {
        let top = self.line(k) - WALL_TOP;
        let room = f.h - WALL_TOP - self.row();
        let to = if top - GROUP_HEAD < sy { top - GROUP_HEAD } else { sy.max(top - room) };
        to.clamp(0., self.max(f))
    }
}

/// What stays above a page by date when it scrolls, and where its pictures start under it.
pub const DATED_HEAD: f32 = 78.;
pub const DATED_FIRST: f32 = 14.;
/// From the line over a day to its pictures: its name and its date.
pub const DAY_HEAD: f32 = 64.;
const DAY_GAP: f32 = 18.;
const DAY_BETWEEN: f32 = 30.;

/// The pictures of a page by date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Print {
    #[default]
    Poster,
    Scene,
}

impl Print {
    /// Narrowest picture, height for a width of 1, room for the captions.
    fn measures(self) -> (f32, f32, f32) {
        match self {
            Self::Poster => (140., 1.5, 68.),
            Self::Scene => (224., 0.5625, 50.),
        }
    }
}

/// Pictures one after the other, line after line, cut in days. A day starts where the last one ends: most have one or
/// two pictures, and a line for each would be mostly empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dated {
    print: Print,
    columns: usize,
    pitch: f32,
    /// Line and column of each picture.
    places: Vec<(usize, usize)>,
    runs: Vec<Run>,
}

/// The pictures of one day on one line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub day: usize,
    /// It goes on from the line above.
    pub more: bool,
    pub first: usize,
    count: usize,
}

impl Dated {
    /// `days` are the numbers of pictures of each day.
    pub fn new(days: &[usize], print: Print, f: Frame) -> Self {
        let least = print.measures().0;
        let columns = (((f.content() + DAY_GAP) / (least + DAY_GAP)) as usize).max(1);
        let pitch = (f.content() + DAY_GAP) / columns as f32;
        let mut dated = Self { print, columns, pitch, places: Vec::new(), runs: Vec::new() };
        let (mut line, mut column) = (0, 0);
        for (day, &count) in days.iter().enumerate() {
            // A day stays in one piece, unless that leaves half of the line empty.
            let free = columns - column;
            if column > 0 && count > free && free * 2 < columns {
                (line, column) = (line + 1, 0);
            }
            for i in 0..count {
                if column == columns {
                    (line, column) = (line + 1, 0);
                }
                if i == 0 || column == 0 {
                    dated.runs.push(Run { day, more: i > 0, first: dated.places.len(), count: 0 });
                }
                if let Some(run) = dated.runs.last_mut() {
                    run.count += 1;
                }
                dated.places.push((line, column));
                column += 1;
            }
        }
        dated
    }

    /// Width and height of a picture.
    pub fn picture(&self) -> (f32, f32) {
        let width = (self.pitch - DAY_GAP).floor();
        (width, (width * self.print.measures().1).round())
    }

    /// Distance between two lines.
    fn step(&self) -> f32 {
        DAY_HEAD + self.picture().1 + self.print.measures().2 + DAY_BETWEEN
    }

    pub fn line(&self, k: usize) -> usize {
        self.places.get(k).map_or(0, |p| p.0)
    }

    fn x(&self, column: usize) -> f32 {
        (column as f32 * self.pitch).round()
    }

    /// The left and the top of a picture, in the page.
    pub fn place(&self, k: usize) -> (f32, f32) {
        let (line, column) = self.places.get(k).copied().unwrap_or_default();
        (self.x(column), DATED_FIRST + line as f32 * self.step() + DAY_HEAD)
    }

    /// The runs that hold some of these pictures: each with its left, its top and its width.
    pub fn runs(&self, seen: std::ops::Range<usize>) -> impl Iterator<Item = (Run, f32, f32, f32)> {
        let first = self.runs.partition_point(|run| run.first + run.count <= seen.start);
        self.runs[first..].iter().take_while(move |run| run.first < seen.end).map(|&run| {
            let ((x, y), last) = (self.place(run.first), self.place(run.first + run.count - 1).0);
            (run, x, y - DAY_HEAD, last + self.picture().0 - x)
        })
    }

    /// The pictures that show at scroll `sy`.
    pub fn visible(&self, sy: f32, f: Frame) -> std::ops::Range<usize> {
        let first = ((sy - DATED_FIRST) / self.step()).floor().max(0.) as usize;
        let last = ((sy + f.h - OPEN_TOP - DATED_HEAD - DATED_FIRST) / self.step()).ceil().max(0.) as usize;
        self.places.partition_point(|p| p.0 < first)..self.places.partition_point(|p| p.0 < last)
    }

    /// The picture above or under the number `k`: the nearest of that line. None when there is no such line.
    pub fn next_line(&self, k: usize, down: bool) -> Option<usize> {
        let &(line, column) = self.places.get(k)?;
        let line = if down { line + 1 } else { line.checked_sub(1)? };
        let first = self.places.partition_point(|p| p.0 < line);
        let end = self.places.partition_point(|p| p.0 <= line);
        (first < end).then(|| (first + column).min(end - 1))
    }

    pub fn max(&self, f: Frame) -> f32 {
        let lines = self.places.last().map_or(0, |p| p.0 + 1);
        drawer_max(Page::Calendar, DATED_HEAD + DATED_FIRST + lines as f32 * self.step(), f)
    }

    /// The scroll that shows the picture number `k`, and the name of its day.
    pub fn follow(&self, sy: f32, k: usize, f: Frame) -> f32 {
        let top = self.line(k) as f32 * self.step();
        let room = f.h - OPEN_TOP - DATED_HEAD - DATED_FIRST - self.step();
        let to = if top < sy { top } else { sy.max(top - room) };
        to.min(top).clamp(0., self.max(f))
    }
}

/// The scroll of the row that keeps its poster `k` comfortably in view.
pub fn row_follow(sx: f32, k: usize, count: usize, mini: bool, f: Frame) -> f32 {
    let at = k as f32 * ROW_PITCH;
    let edge = (f.content() - 250. - taken(mini)).max(0.);
    let to = match at - sx {
        d if d < 0. => at - 40.,
        d if d > edge => at - edge,
        _ => sx,
    };
    to.clamp(0., row_max(count, mini, f))
}

/// In a low window the poster stays under the way back.
fn title_poster_w(f: Frame) -> f32 {
    ((f.h - 342.) * 2. / 3.).clamp(120., 200.)
}

/// The room of the overview on the title page, which ends with the content of a small window.
pub fn overview_w(f: Frame) -> f32 {
    (f.w - RIGHT - LEFT - title_poster_w(f) - 22.).clamp(200., 560.)
}

/// How much of the picture is dark behind the texts on its left, as a share of the window.
pub fn shaded(f: Frame) -> f32 {
    (605. / f.w).clamp(0.42, 0.76)
}

/// The poster of the title page. It makes itself small when the page opens.
pub fn title_poster(open: bool, f: Frame) -> Poster {
    let (x, y, width) =
        if open { (LEFT + 64., 28., 96.) } else { (LEFT, f.h - 266. - 1.5 * title_poster_w(f), title_poster_w(f)) };
    Poster { x, y, scale: width / POSTER_W, opacity: 1., caption: 0. }
}

/// The line of time of the player: what answers to the pointer, the line itself is in its middle.
pub fn timeline(f: Frame) -> Box2 {
    Box2 { x: 44., y: f.h - 104., w: f.w - 88., h: 26., r: 0. }
}

/// Bars at the top and at the bottom of the player.
pub const PLAYER_SIDE: f32 = 34.;
pub const PLAYER_TOP: f32 = 24.;
pub const PLAYER_BOTTOM: f32 = 22.;
/// Bottom of the menus and of the button that skips, from the bottom of the window.
pub const PLAYER_MENU: f32 = 84.;
pub const PLAYER_SKIP: f32 = 128.;

/// Width of the images that follow the pointer on the line of time, and what separates them when they fan out.
pub const FRAME_W: f32 = 240.;
pub const FRAME_STEP: f32 = 222.;

/// Where the next film is presented: right of the credits.
pub fn next_block(f: Frame) -> Box2 {
    let left = 64. + f.w * 760. / 1440. + 76.;
    Box2 { x: left, y: f.h * 0.3, w: (f.w - left - 64.).clamp(200., 440.), h: 0., r: 0. }
}

pub const CARD_W: f32 = 212.;
pub const CARD_H: f32 = 119.;
/// The photo of somebody, and the card with their name next to it.
pub const FACE_W: f32 = 88.;
pub const FACE_H: f32 = 128.;
pub const MEMBER_W: f32 = 205.;
/// The facts at the right of the story of a title.
pub const ABOUT_FACTS: f32 = 420.;

/// Distance between two cards of the title page.
pub fn card_step(people: bool) -> f32 {
    if people { 222. } else { 226. }
}

/// Top of the cards of the title page. The number `k`, counted from the first that shows, leaves last.
/// `drawer` is the top of the drawer, None when they are not shown.
pub fn card_top(drawer: Option<f32>, k: usize, f: Frame) -> f32 {
    drawer.map_or(f.h + 90. + 12. * k.min(8) as f32, |top| top + CARDS_TOP)
}

/// How far the cards scroll.
pub fn cards_max(strip: Strip, f: Frame) -> f32 {
    (strip.count as f32 * card_step(strip.people) - 14. - f.content()).max(0.)
}

/// How far a page of `count` large posters scrolls: somebody, or a collection.
pub fn shelf_max(page: Page, count: usize, f: Frame) -> f32 {
    let (_, top, columns) = shelf(page, f);
    (top + count.div_ceil(columns) as f32 * SHELF_ROW - (f.h - OPEN_TOP)).max(0.)
}

/// The scroll that shows the large poster number `k`.
pub fn shelf_follow(page: Page, sy: f32, k: usize, f: Frame) -> f32 {
    let (_, top, columns) = shelf(page, f);
    let line = (k / columns) as f32 * SHELF_ROW;
    let room = f.h - OPEN_TOP - top - SHELF_ROW;
    if line < sy { line } else { sy.max(line - room) }
}

/// How far the names of `count` collections scroll.
pub fn names_max(count: usize, f: Frame) -> f32 {
    drawer_max(Page::Collections, NAMES_TOP + count as f32 * NAME_H + 24., f)
}

/// The scroll that shows the name number `k`.
pub fn names_follow(at: f32, k: usize, count: usize, f: Frame) -> f32 {
    let top = k as f32 * NAME_H;
    let room = f.h - OPEN_TOP - NAMES_TOP - NAME_H - 24.;
    let to = if top < at { top } else { at.max(top - room) };
    to.clamp(0., names_max(count, f))
}

/// This PC: lines of files or of copies. What is under the head scrolls.
pub const PC_HEAD: f32 = 78.;
pub const PC_TOP: f32 = 91.;
pub const PC_ROW: f32 = 68.;
/// Share of the width that the names have, before those of the files.
pub const PC_NAME: f32 = 0.323;
pub const PC_FOLDER: f32 = 40.;
/// A title proposed for a file.
pub const PC_HIT: f32 = 40.;

/// Requests: posters on the left, a column on the right for what is asked for.
pub const ASK_W: f32 = 150.;
pub const ASK_H: f32 = 225.;
pub const ASK_PITCH: (f32, f32) = (169., 290.);
/// Top of the first line of posters, and what stays above it when the page scrolls.
pub const ASK_TOP: f32 = 92.;
pub const ASK_HEAD: f32 = 74.;
const ASIDE_W: f32 = 420.;

/// Width of the column. A small window leaves room for two posters next to it.
pub fn aside_w(f: Frame) -> f32 {
    (f.content() * 0.34).clamp(250., ASIDE_W)
}

/// Columns of the requests.
pub fn ask_columns(f: Frame) -> usize {
    let (gap, side) = (ASK_PITCH.0 - ASK_W, 35. + aside_w(f));
    (((f.content() - side + gap) / ASK_PITCH.0) as usize).max(1)
}

/// Space above the posters of a theme, for its name.
pub const ASK_NAME: f32 = 46.;
/// Lines of posters of a theme, until all of it is wanted.
pub const ASK_LINES: usize = 2;

/// Where the posters of the requests are, from the top of the first one.
#[derive(Default)]
pub struct Asks {
    /// The number of a poster, and its place.
    pub spots: Vec<(usize, f32, f32)>,
    /// The top of each theme.
    pub heads: Vec<f32>,
    height: f32,
}

impl Asks {
    /// `groups` are the posters of each theme. Without themes, one group without a name.
    pub fn new(groups: &[usize], named: bool, whole: Option<usize>, f: Frame) -> Self {
        let columns = ask_columns(f);
        let mut asks = Self::default();
        let mut start = 0;
        for (g, &count) in groups.iter().enumerate() {
            asks.heads.push(asks.height);
            asks.height += if named { ASK_NAME } else { 0. };
            let shown = if named && whole != Some(g) { count.min(ASK_LINES * columns) } else { count };
            for k in 0..shown {
                let (column, line) = (k % columns, k / columns);
                asks.spots.push((start + k, column as f32 * ASK_PITCH.0, asks.height + line as f32 * ASK_PITCH.1));
            }
            asks.height += shown.div_ceil(columns) as f32 * ASK_PITCH.1;
            start += count;
        }
        asks
    }

    /// How far they scroll.
    pub fn max(&self, f: Frame) -> f32 {
        drawer_max(Page::Requests, ASK_TOP + self.height, f)
    }

    /// Those that can be seen at scroll `sy`.
    pub fn visible(&self, sy: f32, f: Frame) -> impl Iterator<Item = (usize, f32, f32)> {
        let top = sy - ASK_TOP - ASK_PITCH.1;
        self.spots.iter().copied().filter(move |(_, _, y)| *y > top && *y < sy + f.h)
    }

    /// The poster that an arrow leads to from `k`. None above the first line.
    pub fn next(&self, k: usize, key: &str) -> Option<usize> {
        let at = self.spots.iter().position(|s| s.0 == k)?;
        let (_, x, y) = self.spots[at];
        let line = |y: f32| {
            let near = self.spots.iter().filter(move |s| s.2 == y);
            near.min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map(|s| s.0)
        };
        match key {
            "left" => Some(self.spots[at.saturating_sub(1)].0),
            "right" => Some(self.spots[(at + 1).min(self.spots.len() - 1)].0),
            "up" => line(self.spots[..at].iter().rev().find(|s| s.2 < y)?.2),
            _ => Some(self.spots[at..].iter().find(|s| s.2 > y).and_then(|s| line(s.2)).unwrap_or(k)),
        }
    }

    /// The scroll that shows the poster number `k`.
    pub fn follow(&self, sy: f32, k: usize, f: Frame) -> f32 {
        let Some((_, _, y)) = self.spots.iter().find(|s| s.0 == k) else { return sy };
        let room = f.h - OPEN_TOP - ASK_TOP - ASK_PITCH.1;
        // The name of the theme comes with its first line.
        let above = (y - ASK_NAME).max(0.);
        let to = if above < sy { above } else { sy.max(y - room) };
        to.clamp(0., self.max(f))
    }
}

/// The search: where its panel is, its input, one line of it.
pub const FIND_TOP: f32 = 120.;
pub const FIND_W: f32 = 640.;
pub const FIND_INPUT: f32 = 64.;
pub const FIND_ROW: f32 = 56.;

/// How far a page of this height scrolls in the open drawer.
pub fn drawer_max(page: Page, height: f32, f: Frame) -> f32 {
    (height - (f.h - f.drawer_top(page))).max(0.)
}

/// Past a limit, the finger moves more than the object.
pub fn resist(value: f32, max: f32) -> f32 {
    if value < 0. {
        value * 0.35
    } else if value > max {
        max + (value - max) * 0.35
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: Frame = Frame { w: 1440., h: 900. };

    fn at(view: View, open: bool, page: Page) -> Goals {
        layout(&State { view, open, page, ..Default::default() }, F, 2.4)
    }

    #[test]
    fn the_reference_window_has_the_measures_of_the_design() {
        let rest = at(View::Home, false, Page::Home);
        assert_eq!((rest.drawer, rest.info_x, rest.info_y), (668., 100., 508.));
        assert_eq!(rest.picture, Box2 { x: 0., y: 0., w: 1440., h: 810., r: 0. });
        assert_eq!(at(View::Home, true, Page::Films).drawer, 148.);
        assert_eq!(at(View::Home, true, Page::Settings).drawer, 300.);
        assert!(at(View::Play, false, Page::Home).drawer > 900.);
        assert_eq!(F.columns(), 9);
        let title = at(View::Title, false, Page::Home);
        assert_eq!((title.info_x, title.info_y), (322., 420.));
        assert_eq!((title_poster(false, F).x, title_poster(false, F).y), (100., 334.));
        let low = Frame { w: 900., h: 620. };
        assert!(title_poster(false, low).y >= 76. && overview_w(low) < 560.);
    }

    #[test]
    fn posters_of_the_row_stand_on_one_line() {
        let posters: Vec<_> = (0..6).map(|k| row_poster(k, 2, F)).collect();
        assert!(posters.iter().all(|p| (p.y + POSTER_H * p.scale - 882.).abs() < 0.01));
        for pair in posters.windows(2) {
            assert!((pair[1].x - pair[0].x - pair[0].scale * POSTER_W - 14.).abs() < 0.01, "{pair:?}");
        }
    }

    #[test]
    fn only_a_few_posters_exist_whatever_the_library() {
        let starts: Vec<usize> = (0..200).map(|i| i * 100).collect();
        for wall in [Wall::new(&[], 20_000, F), Wall::new(&starts, 20_000, F)] {
            for sy in [0., 12_345., wall.max(F)] {
                assert!((8..=48).contains(&wall.visible(sy, F).len()), "at {sy}: {:?}", wall.visible(sy, F));
            }
            assert_eq!(wall.visible(wall.max(F), F).end, 20_000);
        }
        assert!(Wall::new(&[], 0, F).visible(0., F).is_empty());
        assert!(visible_row(40, 0., F).len() < 14);
    }

    #[test]
    fn a_wider_window_adds_columns_and_keeps_sizes() {
        let wide = Frame { w: 1920., h: 1080. };
        assert_eq!(wide.columns(), 12);
        assert_eq!(layout(&State::default(), wide, 2.4).drawer, 1080. - 232.);
    }

    #[test]
    fn a_wall_goes_from_edge_to_edge() {
        for w in [900., 1440., 1920., 2560.] {
            let f = Frame { w, h: 900. };
            let wall = Wall::new(&[], 100, f);
            let last = wall.poster(wall.columns - 1, None);
            assert!((last.x + wall.width - (w - RIGHT)).abs() < 0.01, "{last:?}");
            assert!((WALL_MIN..WALL_MIN * 1.3).contains(&wall.width));
        }
    }

    #[test]
    fn the_arrows_reach_every_group() {
        // Eight per line: a line and a half, two posters, then one line.
        let wall = Wall::new(&[0, 12, 14], 22, F);
        assert_eq!(wall.columns, 8);
        assert_eq!(wall.next_line(1, true), Some(9));
        assert_eq!(wall.next_line(6, true), Some(11), "the end of a shorter line");
        assert_eq!(wall.next_line(9, true), Some(13));
        assert_eq!(wall.next_line(13, true), Some(15));
        assert_eq!(wall.next_line(20, true), Some(20));
        assert_eq!(wall.next_line(20, false), Some(13));
        assert_eq!(wall.next_line(12, false), Some(8));
        assert_eq!(wall.next_line(3, false), None);
        assert!(wall.poster(12, None).y > wall.poster(8, None).y && wall.poster(12, None).x == LEFT);
    }

    #[test]
    fn days_share_lines_and_are_not_cut() {
        // Eight on a line.
        let dated = Dated::new(&[1, 2, 3, 4, 20], Print::Poster, F);
        assert_eq!(dated.columns, 8);
        let lines: Vec<_> = dated.runs.iter().map(|r| (r.day, dated.line(r.first), r.count, r.more)).collect();
        // The fourth does not fit after the others. The last is longer than any line: it starts at once.
        let all = [(0, 0, 1, false), (1, 0, 2, false), (2, 0, 3, false), (3, 1, 4, false), (4, 1, 4, false)];
        assert_eq!(lines[..5], all);
        assert_eq!(lines[5..], [(4, 2, 8, true), (4, 3, 8, true)]);
        for w in [820., 1440., 1920., 2560.] {
            let f = Frame { w, h: 900. };
            for print in [Print::Poster, Print::Scene] {
                let dated = Dated::new(&[60], print, f);
                let last = dated.place(dated.columns - 1).0 + dated.picture().0;
                assert!((f.content() - last).abs() <= 1.5, "{print:?} at {w}: {last}");
            }
        }
    }

    #[test]
    fn a_long_history_draws_what_shows() {
        let days = [3; 4000];
        let dated = Dated::new(&days, Print::Scene, F);
        for sy in [0., 54_321., dated.max(F)] {
            let seen = dated.visible(sy, F);
            assert!((9..=20).contains(&seen.len()), "at {sy}: {seen:?}");
            let runs: Vec<_> = dated.runs(seen.clone()).collect();
            assert!(runs.iter().all(|r| seen.contains(&r.0.first)) && runs.len() * 3 == seen.len());
        }
        assert_eq!(dated.visible(dated.max(F), F).end, 12_000);
        let empty = Dated::new(&[], Print::Poster, F);
        assert!(empty.visible(0., F).is_empty() && empty.max(F) == 0. && empty.runs(0..0).next().is_none());
    }

    #[test]
    fn the_arrows_go_through_the_days() {
        let dated = Dated::new(&[6, 6, 2], Print::Poster, F);
        assert_eq!(dated.next_line(5, true), Some(11));
        assert_eq!(dated.next_line(13, false), Some(5), "the end of a shorter line");
        assert_eq!((dated.next_line(2, false), dated.next_line(8, true)), (None, None));
        assert_eq!(dated.follow(0., 0, F), 0.);
        assert!(dated.follow(0., 8, F) <= dated.max(F) && dated.follow(0., 8, F) > 0.);
        assert_eq!(dated.follow(dated.max(F), 0, F), 0.);
    }

    #[test]
    fn dragging_past_the_end_resists() {
        assert_eq!((resist(-100., 50.), resist(20., 50.), resist(150., 50.)), (-35., 20., 85.));
    }
}
