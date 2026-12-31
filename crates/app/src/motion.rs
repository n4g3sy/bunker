//! The springs that follow `layout()`. Goals change at any time, positions and speeds never jump.

use std::collections::HashMap;
use std::time::Instant;

use ui::anim::MAX_STEP;
use ui::spring::{Spring, Tune};

use crate::layout::{self, Box2, Frame, Goals, POSTER_H, POSTER_W, Wall};
use crate::state::{State, Strip, View};

/// A poster that is on screen, or leaving it.
pub struct Poster {
    pub x: Spring,
    pub y: Spring,
    pub scale: Spring,
    pub opacity: Spring,
    pub caption: Spring,
    /// Removed once at rest.
    leaving: bool,
}

/// Where a poster comes from.
#[derive(Clone, Copy, PartialEq)]
enum Birth {
    /// From under the window, with the drawer.
    Rise,
    /// In place, growing: the list changed.
    Appear,
    /// Already there: it scrolled in.
    Rest,
}

impl Poster {
    fn new(goal: layout::Poster, birth: Birth, index: usize, f: Frame) -> Self {
        let tune = Tune::poster(index);
        let (y, scale, opacity) = match birth {
            Birth::Rise => (f.h + 68., goal.scale, 1.),
            Birth::Appear => (goal.y, goal.scale * 0.8, 0.),
            Birth::Rest => (goal.y, goal.scale, goal.opacity),
        };
        Self {
            x: Spring::px(goal.x, tune),
            y: Spring::px(y, tune),
            scale: Spring::unit(scale, tune),
            opacity: Spring::unit(opacity, tune),
            caption: Spring::unit(if birth == Birth::Rest { goal.caption } else { 0. }, tune),
            leaving: false,
        }
    }

    fn aim(&mut self, goal: layout::Poster) {
        self.x.goal = goal.x;
        self.y.goal = goal.y;
        self.scale.goal = goal.scale;
        self.opacity.goal = goal.opacity;
        self.opacity.tune = Tune::FADE;
        self.caption.goal = goal.caption;
        self.leaving = false;
    }

    pub fn moving(&self) -> bool {
        !(self.x.at_rest() && self.y.at_rest() && self.scale.at_rest())
    }

    fn step(&mut self, dt: f32, reduced: bool) -> bool {
        let springs = [&mut self.x, &mut self.y, &mut self.scale, &mut self.opacity, &mut self.caption];
        // All of them step: `any` would stop at the first one that moves.
        springs.into_iter().map(|spring| spring.step(dt, reduced)).filter(|moving| *moving).count() > 0
    }
}

/// A card under a title. Its place in the line is known: only its height and its size move.
pub struct Card {
    pub y: Spring,
    pub scale: Spring,
}

pub struct Motion {
    pub drawer: Spring,
    pub picture: [Spring; 5],
    /// The film in the corner, and the bar under it.
    corner: [Spring; 5],
    corner_bar: Spring,
    pub info_x: Spring,
    pub info_y: Spring,
    pub info: Spring,
    pub actions_y: Spring,
    pub overview: Spring,
    pub rail_x: Spring,
    pub rail_w: Spring,
    pub rail_tab: Spring,
    pub rail_mark: Spring,
    pub clip: Spring,
    pub black: Spring,
    pub shade: Spring,
    pub wall_head: Spring,
    pub scene_head: Spring,
    pub back: Spring,
    pub around: Spring,
    pub next: Spring,
    pub find: Spring,
    pub hello: Spring,
    pub grip: Spring,
    pub page: Spring,
    pub sample: Spring,
    pub room: Spring,
    pub room_open: Spring,
    pub sx: Spring,
    pub sy: Spring,
    pub aside: Spring,
    /// Scroll of the open page of a title.
    pub ly: Spring,
    /// How far the closed drawer is dragged: posters of the row ride on it.
    pub lift: Spring,
    pub posters: HashMap<usize, Poster>,
    pub cards: Vec<Card>,
    /// Scroll of the cards.
    pub tx: Spring,
    strip: Strip,
    pub frame: Frame,
    /// Where the posters of the films or of the series are.
    pub wall: Wall,
    /// Pixels of the screen in one of the layout: what moves comes to rest on whole ones.
    pub density: f32,
    last: Option<Instant>,
    seen: Seen,
}

/// What the posters were aimed at last, to tell a scroll from a change of content.
#[derive(Default, PartialEq, Clone, Copy)]
struct Seen {
    open: bool,
    home: bool,
    version: u64,
}

impl Motion {
    pub fn new(state: &State, frame: Frame, aspect: f32) -> Self {
        let g = layout::layout(state, frame, aspect);
        let b = g.picture;
        let fade = |v| Spring::unit(v, Tune::FADE);
        let rail = |v| Spring::px(v, Tune::RAIL);
        let mut motion = Self {
            drawer: Spring::px(frame.h + 60., Tune::DRAWER),
            picture: [b.x, b.y, b.w, b.h, b.r].map(|v| Spring::px(v, Tune::PICTURE)),
            corner: [0.; 5].map(|v| Spring::px(v, Tune::PICTURE)),
            corner_bar: Spring::unit(0., Tune::PICTURE),
            info_x: Spring::px(g.info_x, Tune::TITLE),
            info_y: Spring::px(g.info_y, Tune::TITLE),
            info: Spring::unit(g.info, Tune::TITLE),
            actions_y: Spring::px(g.actions_y, Tune::TITLE),
            overview: Spring::unit(g.overview, Tune::TITLE),
            rail_x: rail(-90.),
            rail_w: rail(g.rail_w),
            rail_tab: rail(g.rail_tab),
            rail_mark: rail(44.),
            clip: Spring::px(g.clip, Tune::DRAWER),
            black: fade(g.black),
            shade: fade(g.shade),
            wall_head: fade(g.wall_head),
            scene_head: fade(g.scene_head),
            back: fade(g.back),
            around: fade(g.around),
            next: fade(g.next),
            find: fade(g.find),
            hello: fade(g.hello),
            grip: fade(g.grip),
            page: fade(g.page),
            sample: fade(g.sample),
            room: fade(g.room),
            room_open: Spring::unit(g.room_open, Tune::PANEL),
            sx: Spring::px(state.sx, Tune::SCROLL),
            sy: Spring::px(state.sy, Tune::SCROLL),
            aside: Spring::px(state.aside, Tune::SCROLL),
            ly: Spring::px(state.ly, Tune::SCROLL),
            wall: Wall::default(),
            lift: Spring::px(0., Tune::DRAWER),
            posters: HashMap::new(),
            cards: Vec::new(),
            tx: Spring::px(0., Tune::SCROLL),
            strip: Strip::default(),
            frame,
            density: 1.,
            last: None,
            seen: Seen::default(),
        };
        motion.aim(state, frame, aspect);
        motion
    }

    /// The library was read again: see `State::renumber`.
    pub fn renumber(&mut self, to: impl Fn(usize) -> Option<usize>) {
        self.posters = self.posters.drain().filter_map(|(title, poster)| Some((to(title)?, poster))).collect();
    }

    /// Forgets the posters, to make the next ones come in with the drawer.
    pub fn restart(&mut self) {
        self.posters.clear();
        self.seen = Seen::default();
    }

    /// Points every spring at what `state` asks for.
    pub fn aim(&mut self, state: &State, frame: Frame, aspect: f32) {
        let resized = frame != self.frame;
        self.frame = frame;
        let g = layout::layout(state, frame, aspect);
        self.aside.goal = state.aside;
        self.ly.goal = state.ly;
        if state.page.is_wall() {
            self.wall = Wall::new(&state.groups, state.list.len(), frame);
        }
        self.aim_parts(&g, resized);
        if state.mini {
            let Box2 { x, y, w, h, r } = layout::corner(frame, aspect);
            for (spring, goal) in self.corner.iter_mut().zip([x, y, w, h, r]) {
                spring.goal = goal;
                if resized {
                    spring.jump(goal);
                }
            }
            self.corner_bar.goal = 1.;
        }
        self.aim_posters(state, frame);
        self.aim_cards(state, frame);
    }

    fn aim_cards(&mut self, s: &State, f: Frame) {
        let shown = s.view == View::Title || s.view == View::Play && s.scenes;
        let drawer = shown.then(|| if s.open && s.view == View::Title { layout::TITLE_TOP } else { f.drawer_rest() });
        if self.strip.version != s.strip.version {
            self.cards.clear();
            self.tx.jump(s.tx);
        }
        self.strip = s.strip;
        self.tx.goal = s.tx;
        let first = (self.tx.get() / layout::card_step(s.strip.people)).max(0.) as usize;
        self.cards.truncate(s.strip.count);
        while shown && self.cards.len() < s.strip.count {
            let k = self.cards.len();
            let tune = Tune::scene(k.saturating_sub(first));
            let y = Spring::px(layout::card_top(None, k.saturating_sub(first), f), tune);
            self.cards.push(Card { y, scale: Spring::unit(1., Tune::PANEL) });
        }
        for (k, card) in self.cards.iter_mut().enumerate() {
            // Under the window however far the page was scrolled: that is taken out when they are drawn.
            let scrolled = if shown { 0. } else { s.ly };
            card.y.goal = layout::card_top(drawer, k.saturating_sub(first), f) + scrolled;
            if drawer == Some(layout::TITLE_TOP) {
                // They came in one after the other. From now on they are part of the page, and what is under them too.
                card.y.tune = Tune::DRAWER;
            }
            card.scale.goal = if shown && s.hot_card == Some(k) { 1.04 } else { 1. };
        }
    }

    /// Left edge of a card in the window.
    pub fn card_x(&self, k: usize) -> f32 {
        layout::LEFT + k as f32 * layout::card_step(self.strip.people) - self.on_pixels(self.tx.get())
    }

    /// Its top.
    pub fn card_y(&self, k: usize) -> Option<f32> {
        Some(self.cards.get(k)?.y.get() - self.low())
    }

    /// The card under a point of the window.
    pub fn card_at(&self, x: f32, y: f32) -> Option<usize> {
        let (w, h) = match self.strip.people {
            true => (layout::MEMBER_W, layout::FACE_H),
            false => (layout::CARD_W, layout::CARD_H),
        };
        let k = (x - self.card_x(0)) / layout::card_step(self.strip.people);
        let k = (k >= 0.).then_some(k as usize)?;
        let top = self.card_y(k)?;
        (x < self.card_x(k) + w && (top..top + h).contains(&y)).then_some(k)
    }

    fn aim_parts(&mut self, g: &Goals, resized: bool) {
        let Box2 { x, y, w, h, r } = g.picture;
        for (spring, goal) in self.picture.iter_mut().zip([x, y, w, h, r]) {
            spring.goal = goal;
        }
        if (self.rail_tab.goal - g.rail_tab).abs() > 0.5 {
            // The mark stretches with the distance it covers.
            self.rail_mark.kick(((g.rail_tab - self.rail_tab.goal).abs() * 2.).min(240.));
        }
        for (spring, goal) in [
            (&mut self.drawer, g.drawer),
            (&mut self.info_x, g.info_x),
            (&mut self.info_y, g.info_y),
            (&mut self.info, g.info),
            (&mut self.actions_y, g.actions_y),
            (&mut self.overview, g.overview),
            (&mut self.rail_x, g.rail_x),
            (&mut self.rail_w, g.rail_w),
            (&mut self.rail_tab, g.rail_tab),
            (&mut self.clip, g.clip),
            (&mut self.black, g.black),
            (&mut self.shade, g.shade),
            (&mut self.wall_head, g.wall_head),
            (&mut self.scene_head, g.scene_head),
            (&mut self.back, g.back),
            (&mut self.around, g.around),
            (&mut self.next, g.next),
            (&mut self.find, g.find),
            (&mut self.hello, g.hello),
            (&mut self.grip, g.grip),
            (&mut self.page, g.page),
            (&mut self.sample, g.sample),
            (&mut self.room, g.room),
            (&mut self.room_open, g.room_open),
        ] {
            spring.goal = goal;
        }
        if resized {
            // The window follows the hand of the user: what fills it does too.
            for spring in self.picture.iter_mut().chain([&mut self.drawer, &mut self.info_y]) {
                spring.jump(spring.goal);
            }
        }
    }

    fn aim_posters(&mut self, s: &State, f: Frame) {
        let home = s.view == View::Home && !s.idle;
        let seen = Seen { open: s.open, home, version: s.list_version };
        let before = std::mem::replace(&mut self.seen, seen);
        // Away from the home page the row stays where it is: posters are written with its scroll.
        if home {
            self.sx.goal = if s.open { 0. } else { s.sx };
        }
        self.sy.goal = if s.open && home { s.sy } else { 0. };
        for poster in self.posters.values_mut() {
            poster.leaving = true;
        }
        if home && s.open {
            let hot = s.hot.and_then(|t| s.list.iter().position(|&l| l == t));
            // What is on screen now, and what will be once the scroll has settled.
            let wall = s.page.is_wall().then(|| self.wall.clone());
            let now = match &wall {
                Some(wall) => wall.visible(self.sy.get(), f),
                None => layout::visible(s.page, s.list.len(), self.sy.get(), f),
            };
            let birth = if !before.home || !before.open {
                Birth::Rise
            } else if before.version != s.list_version {
                Birth::Appear
            } else {
                Birth::Rest
            };
            let first = now.start;
            for k in now {
                let goal = match &wall {
                    Some(wall) => wall.poster(k, hot),
                    None => layout::page_poster(s.page, k, hot, s.recent_top, f),
                };
                self.place(s.list[k], goal, birth, k - first, f);
            }
        } else if home {
            let birth = if before.home && !before.open { Birth::Rest } else { Birth::Rise };
            let now = layout::visible_row(s.row.len(), self.sx.get(), f);
            for k in now {
                let goal = layout::row_poster(k, s.focus, f);
                self.place(s.row[k], goal, birth, k, f);
            }
        } else if s.view == View::Title {
            let goal = layout::title_poster(s.open, f);
            let x = goal.x + self.on_pixels(self.sx.goal);
            self.place(s.current, layout::Poster { x, ..goal }, Birth::Rise, 0, f);
        }
        let away = matches!(s.view, View::Play | View::End);
        for (_, poster) in self.posters.iter_mut().filter(|(_, p)| p.leaving) {
            poster.caption.goal = 0.;
            if home && s.open {
                poster.scale.goal = 0.8;
                poster.opacity.goal = 0.;
                poster.opacity.tune = Tune::LEAVE;
            } else {
                // They sink with the drawer.
                poster.y.goal = f.h + 78. + self.sy.goal;
                poster.scale.goal = 1.;
                poster.opacity.goal = if away { 0. } else { 1. };
            }
        }
    }

    /// How dark the picture is behind the small heading of an open page, where text runs over all of it.
    pub fn head_shade(&self) -> Option<f32> {
        let dark = 0.45 * (1. - self.around.alpha());
        (dark > 0.005).then_some(dark)
    }

    /// The nearest place on whole pixels of the screen.
    pub fn on_pixels(&self, at: f32) -> f32 {
        (at * self.density).round() / self.density
    }

    /// The top of the drawer and the scrolls of the pages, on whole pixels: what they carry moves in one piece.
    pub fn drawer_top(&self) -> f32 {
        self.on_pixels(self.drawer.get())
    }

    pub fn scroll(&self) -> f32 {
        self.on_pixels(self.sy.get())
    }

    pub fn low(&self) -> f32 {
        self.on_pixels(self.ly.get())
    }

    pub fn aside_scroll(&self) -> f32 {
        self.on_pixels(self.aside.get())
    }

    /// A poster comes to rest with its edges on whole pixels.
    fn settled(&self, goal: layout::Poster) -> layout::Poster {
        // An even width gives a whole height: posters are two by three.
        let width = (goal.scale * POSTER_W * self.density / 2.).round() * 2. / self.density;
        let bottom = self.on_pixels(goal.y + POSTER_H * goal.scale);
        let scale = width / POSTER_W;
        layout::Poster { x: self.on_pixels(goal.x), y: bottom - POSTER_H * scale, scale, ..goal }
    }

    fn place(&mut self, title: usize, goal: layout::Poster, birth: Birth, index: usize, f: Frame) {
        let goal = self.settled(goal);
        let (sx, sy) = (self.sx.get(), self.sy.get());
        let poster = self.posters.entry(title).or_insert_with(|| {
            let mut poster = Poster::new(goal, birth, index.min(30), f);
            if birth == Birth::Rise {
                // Written in the coordinates of the page: the scroll is taken out when it is drawn.
                poster.y.shift(sy);
                poster.x.shift(if goal.caption > 0. { sx } else { 0. });
            }
            poster
        });
        poster.aim(goal);
    }

    /// Advances to now. Returns whether something still moves.
    pub fn step(&mut self, state: &State, now: Instant, reduced: bool) -> bool {
        let dt = self.last.map_or(0., |last| (now - last).as_secs_f32()).min(MAX_STEP);
        let moving = self.advance(state, dt, reduced);
        self.last = moving.then_some(now);
        moving
    }

    fn advance(&mut self, state: &State, dt: f32, reduced: bool) -> bool {
        let mut moving = self.tx.step(dt, reduced) | self.aside.step(dt, reduced) | self.ly.step(dt, reduced);
        for card in &mut self.cards {
            moving |= card.y.step(dt, reduced) | card.scale.step(dt, reduced);
        }
        let scrolling = self.sx.step(dt, reduced) | self.sy.step(dt, reduced);
        if scrolling {
            // Posters come and go with the scroll.
            self.aim_posters(state, self.frame);
        }
        for spring in self.picture.iter_mut().chain(&mut self.corner).chain([
            &mut self.corner_bar,
            &mut self.drawer,
            &mut self.info_x,
            &mut self.info_y,
            &mut self.info,
            &mut self.actions_y,
            &mut self.overview,
            &mut self.rail_x,
            &mut self.rail_w,
            &mut self.rail_tab,
            &mut self.rail_mark,
            &mut self.clip,
            &mut self.black,
            &mut self.shade,
            &mut self.wall_head,
            &mut self.scene_head,
            &mut self.back,
            &mut self.around,
            &mut self.next,
            &mut self.find,
            &mut self.hello,
            &mut self.grip,
            &mut self.page,
            &mut self.sample,
            &mut self.room,
            &mut self.room_open,
            &mut self.lift,
        ]) {
            moving |= spring.step(dt, reduced);
        }
        let (sy, f) = (self.sy.get(), self.frame);
        let range = -WALL_MARGIN..f.h + WALL_MARGIN;
        self.posters.retain(|_, poster| {
            let still = poster.step(dt, reduced);
            moving |= still;
            // Far out of the window there is nothing to finish.
            let out = !range.contains(&(poster.y.get() - sy));
            !(poster.leaving && (!still || out))
        });
        moving | scrolling
    }

    pub fn picture(&self) -> Box2 {
        let [x, y, w, h, r] = [0, 1, 2, 3, 4].map(|i| self.picture[i].get());
        Box2 { x, y, w: w.max(1.), h: h.max(1.), r: r.max(0.) }
    }

    /// The picture swells a little when the film starts, and shrinks when it stops.
    pub fn nudge_picture(&mut self, playing: bool) {
        let push = if playing { 160. } else { -160. };
        self.picture[0].kick(-push / 2.);
        self.picture[2].kick(push);
    }

    /// The film leaves the picture, from where it is.
    pub fn film_to_corner(&mut self) {
        for (corner, picture) in self.corner.iter_mut().zip(&self.picture) {
            corner.jump(picture.get());
        }
        self.corner_bar.jump(0.);
    }

    /// The picture takes the film from where it is.
    pub fn film_from_corner(&mut self) {
        for (picture, corner) in self.picture.iter_mut().zip(&self.corner) {
            picture.jump(corner.get());
        }
    }

    /// Where the film in the corner is, and how much of its bar is there.
    pub fn corner(&self) -> (Box2, f32) {
        let [x, y, w, h, r] = [0, 1, 2, 3, 4].map(|i| self.corner[i].get());
        (Box2 { x, y, w: w.max(1.), h: h.max(1.), r: r.max(0.) }, self.corner_bar.alpha())
    }

    pub fn corner_at_rest(&self) -> bool {
        self.corner.iter().all(Spring::at_rest)
    }

    pub fn tune_picture(&mut self, tune: Tune) {
        for spring in &mut self.picture {
            spring.tune = tune;
        }
    }

    pub fn picture_at_rest(&self) -> bool {
        self.picture.iter().all(Spring::at_rest)
    }

    /// Where a poster is in the window.
    pub fn poster_box(&self, poster: &Poster) -> Box2 {
        let s = poster.scale.get().max(0.01);
        Box2 {
            x: poster.x.get() - self.on_pixels(self.sx.get()),
            y: poster.y.get() - self.scroll() + self.lift.get(),
            w: POSTER_W * s,
            h: POSTER_H * s,
            r: 10. * s,
        }
    }

    /// The poster under a point of the window. Those that stand out come first.
    pub fn poster_at(&self, x: f32, y: f32) -> Option<usize> {
        let clip = self.drawer.get() + self.clip.get();
        if y < clip {
            return None;
        }
        let under = self.posters.iter().filter(|(_, p)| !p.leaving && p.opacity.get() > 0.5).filter(|(_, p)| {
            let b = self.poster_box(p);
            (b.x..b.x + b.w).contains(&x) && (b.y..b.y + b.h).contains(&y)
        });
        under.max_by(|a, b| a.1.scale.get().total_cmp(&b.1.scale.get())).map(|(&title, _)| title)
    }

    /// A picture of a page becomes the poster that travels to the page of its title.
    pub fn lift_off(&mut self, title: usize, [x, y, w, _]: [f32; 4]) {
        let at = layout::Poster {
            x: x + self.on_pixels(self.sx.get()),
            y: y + self.scroll(),
            scale: w / POSTER_W,
            opacity: 1.,
            caption: 0.,
        };
        self.posters.insert(title, Poster::new(at, Birth::Rest, 0, self.frame));
    }

    /// The hand holds the closed drawer: it follows exactly, and the posters with it.
    pub fn hold_drawer(&mut self, by: f32) {
        let top = self.drawer.goal;
        self.drawer.jump(top + by);
        self.drawer.goal = top;
        self.lift.jump(by);
    }

    /// The hand lets go at `velocity` pixels per second.
    pub fn release_drawer(&mut self, velocity: f32) {
        let lift = self.lift.get();
        self.lift.jump(0.);
        self.drawer.kick(velocity);
        for poster in self.posters.values_mut() {
            // Same place on screen, but carried by the poster itself: it has its own way to go now.
            let goal = poster.y.goal;
            poster.y.shift(lift);
            poster.y.goal = goal;
            poster.y.kick(velocity);
        }
    }
}

const WALL_MARGIN: f32 = 600.;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Page, Strip};

    const F: Frame = Frame { w: 1440., h: 900. };
    const DT: f32 = 1. / 60.;

    fn state(count: usize) -> State {
        State { row: (0..count.min(40)).collect(), list: (0..count).collect(), ..Default::default() }
    }

    fn settle(m: &mut Motion, s: &State) {
        assert!((0..600).any(|_| !m.advance(s, DT, false)), "never at rest");
    }

    fn boxes(m: &Motion) -> HashMap<usize, Box2> {
        m.posters.iter().map(|(&t, p)| (t, m.poster_box(p))).collect()
    }

    #[test]
    fn pointing_at_a_poster_does_not_push_it_away() {
        for open in [false, true] {
            let mut s = state(60);
            if open {
                s.go(Page::Films);
            }
            let mut m = Motion::new(&s, F, 2.4);
            settle(&mut m, &s);
            for step in 0..260 {
                let (x, y) = (100. + step as f32 * 5., if open { 400. } else { 800. });
                let Some(under) = m.poster_at(x, y) else { continue };
                if open {
                    s.hot = Some(under);
                } else {
                    s.focus = under;
                }
                m.aim(&s, F, 2.4);
                settle(&mut m, &s);
                assert_eq!(m.poster_at(x, y), Some(under), "at {x}, open: {open}");
            }
        }
    }

    /// Everything the user can go to from everywhere, turned back after a few frames: a new goal moves nothing by itself.
    #[test]
    fn a_change_halfway_moves_nothing_at_once() {
        let place = |view, open, page| {
            let mut s = state(60);
            (s.view, s.open, s.page) = (view, open, page);
            s.strip = Strip { version: 1, count: 12, people: false };
            (s.current, s.recent_top) = (3, 300.);
            s
        };
        let mut places = vec![place(View::Home, false, Page::Home), place(View::Home, true, Page::Home)];
        places.extend([Page::Films, Page::Requests, Page::Settings].map(|page| place(View::Home, true, page)));
        places.extend([false, true].map(|open| place(View::Title, open, Page::Home)));
        places.extend([View::Play, View::End, View::Find].map(|view| place(view, false, Page::Home)));
        places.push(State { mini: true, ..place(View::Home, true, Page::Films) });
        places.push(State { idle: true, ..place(View::Home, false, Page::Home) });
        let near = |a: Box2, b: Box2| {
            [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(a, b)| (a - b).abs() < 1.01)
        };
        for (i, from) in places.iter().enumerate() {
            for (j, to) in places.iter().enumerate().filter(|(j, _)| *j != i) {
                let mut m = Motion::new(from, F, 2.4);
                settle(&mut m, from);
                for (wait, next) in [(0, to), (9, from), (7, to), (5, from)] {
                    let now = if std::ptr::eq(next, to) { from } else { to };
                    (0..wait).for_each(|_| _ = m.advance(now, DT, false));
                    let (posters, picture, drawer) = (boxes(&m), m.picture.map(|s| s.get()), m.drawer.get());
                    let cards: Vec<_> = m.cards.iter().map(|c| c.y.get()).collect();
                    m.aim(next, F, 2.4);
                    assert_eq!((picture, drawer), (m.picture.map(|s| s.get()), m.drawer.get()), "{i} to {j}");
                    let after = boxes(&m);
                    for (title, b) in posters {
                        let a = after[&title];
                        assert!(near(a, b), "poster {title}, {i} to {j} after {wait}: {b:?} then {a:?}");
                    }
                    assert!(m.cards.iter().zip(cards).all(|(c, y)| c.y.get() == y), "cards, {i} to {j}");
                }
                settle(&mut m, from);
            }
        }
    }

    #[test]
    fn posters_come_to_rest_on_whole_pixels() {
        for density in [1., 1.25, 1.5, 2.] {
            let mut s = state(60);
            let mut m = Motion::new(&s, F, 2.4);
            m.density = density;
            s.go(Page::Films);
            s.hot = Some(4);
            m.aim(&s, F, 2.4);
            settle(&mut m, &s);
            for b in boxes(&m).values() {
                for edge in [b.x, b.y, b.x + b.w, b.y + b.h] {
                    assert!(((edge * density).round() - edge * density).abs() < 0.01, "{b:?} at {density}");
                }
            }
        }
    }

    #[test]
    fn opening_and_turning_back_never_jumps() {
        let mut s = state(100);
        let mut m = Motion::new(&s, F, 2.4);
        settle(&mut m, &s);
        let mut before = boxes(&m);
        let mut drawer = m.drawer.get();
        for i in 0..240 {
            if i % 11 == 0 {
                if s.open {
                    s.close_drawer()
                } else {
                    s.go(Page::Films)
                }
                m.aim(&s, F, 2.4);
            }
            m.advance(&s, DT, false);
            let now = boxes(&m);
            for (title, b) in &now {
                if let Some(a) = before.get(title) {
                    assert!((a.x - b.x).abs() < 130. && (a.y - b.y).abs() < 130., "poster {title}: {a:?} then {b:?}");
                }
            }
            assert!((drawer - m.drawer.get()).abs() < 80.);
            (before, drawer) = (now, m.drawer.get());
        }
    }

    #[test]
    fn letting_go_of_the_drawer_keeps_every_poster_in_place() {
        let mut s = state(100);
        let mut m = Motion::new(&s, F, 2.4);
        settle(&mut m, &s);
        m.hold_drawer(-200.);
        let held = boxes(&m);
        assert_eq!(m.drawer.get(), 468.);
        s.go(Page::Home);
        s.go(Page::Home);
        m.release_drawer(-900.);
        m.aim(&s, F, 2.4);
        for (title, b) in boxes(&m) {
            assert!(held.get(&title).is_none_or(|a| (a.y - b.y).abs() < 0.01), "poster {title}");
        }
    }

    #[test]
    fn scrolling_a_long_wall_keeps_few_posters() {
        let mut s = state(20_000);
        s.go(Page::Films);
        let mut m = Motion::new(&s, F, 2.4);
        for step in 0..300 {
            s.sy = (step * 400) as f32;
            m.aim(&s, F, 2.4);
            m.advance(&s, DT, false);
            assert!(m.posters.len() < 130, "{} posters at step {step}", m.posters.len());
        }
        settle(&mut m, &s);
        assert!(m.posters.len() <= 48, "{}", m.posters.len());
    }

    #[test]
    fn cards_come_and_go_without_a_jump() {
        let mut s = state(100);
        let mut m = Motion::new(&s, F, 2.4);
        settle(&mut m, &s);
        s.strip = Strip { version: 1, count: 40, people: false };
        let mut tops: Vec<f32> = Vec::new();
        for i in 0..200 {
            if i % 9 == 0 {
                if s.view == View::Title {
                    s.back()
                } else {
                    s.open_title(3)
                }
                m.aim(&s, F, 2.4);
            }
            m.advance(&s, DT, false);
            let now: Vec<f32> = m.cards.iter().map(|c| c.y.get()).collect();
            assert!(tops.iter().zip(&now).all(|(a, b)| (a - b).abs() < 90.));
            tops = now;
        }
        if s.view != View::Title {
            s.open_title(3);
        }
        m.aim(&s, F, 2.4);
        settle(&mut m, &s);
        assert_eq!((m.card_at(110., 750.), m.card_at(350., 750.), m.card_at(320., 750.)), (Some(0), Some(1), None));
        s.back();
        m.aim(&s, F, 2.4);
        settle(&mut m, &s);
        assert!(m.cards.iter().all(|c| c.y.get() > F.h));
    }

    #[test]
    fn cards_leave_with_a_page_that_was_scrolled() {
        let mut s = state(100);
        s.open_title(3);
        (s.open, s.ly) = (true, 600.);
        s.strip = Strip { count: 6, ..s.strip };
        let mut m = Motion::new(&s, F, 2.4);
        settle(&mut m, &s);
        s.open_person("p".into());
        m.aim(&s, F, 2.4);
        settle(&mut m, &s);
        let tops: Vec<f32> = (0..6).map(|k| m.card_y(k).unwrap()).collect();
        assert!(tops.iter().all(|y| *y > F.h - 1.), "they stay in the window: {tops:?}");
    }

    #[test]
    fn cards_go_with_the_page_that_unfolds() {
        let mut s = state(100);
        s.open_title(3);
        s.strip = Strip { count: 6, ..s.strip };
        let mut m = Motion::new(&s, F, 2.4);
        settle(&mut m, &s);
        for open in [true, false] {
            s.open = open;
            m.aim(&s, F, 2.4);
            for _ in 0..40 {
                m.advance(&s, DT, false);
                let from = |k: usize| m.card_y(k).unwrap() - m.drawer_top();
                assert!((0..6).all(|k| (from(k) - layout::CARDS_TOP).abs() < 1.5), "{:?}", [0, 5].map(from));
            }
        }
    }

    #[test]
    fn the_poster_travels_to_the_title_page() {
        let mut s = state(100);
        let mut m = Motion::new(&s, F, 2.4);
        settle(&mut m, &s);
        let from = boxes(&m)[&3];
        s.open_title(3);
        m.aim(&s, F, 2.4);
        assert_eq!(boxes(&m)[&3], from);
        settle(&mut m, &s);
        let b = boxes(&m);
        assert!((b[&3].x - 100.).abs() < 0.1 && (b[&3].y - 334.).abs() < 0.1 && (b[&3].w - 200.).abs() < 0.3);
        assert_eq!(b.len(), 1, "the others are gone");
        // From a row that was scrolled, and back from a film, during which the row may change.
        for before in [View::Home, View::Play] {
            let mut s = state(100);
            (s.focus, s.sx) = (12, 1080.);
            let mut m = Motion::new(&s, F, 2.4);
            settle(&mut m, &s);
            let from = boxes(&m)[&12];
            s.open_title(12);
            m.aim(&s, F, 2.4);
            assert_eq!(boxes(&m)[&12], from);
            settle(&mut m, &s);
            if before == View::Play {
                s.view = View::Play;
                settle(&mut m, &s);
                (s.view, s.sx) = (View::Title, 40.);
                settle(&mut m, &s);
            }
            assert!((boxes(&m)[&12].x - 100.).abs() < 0.1, "{before:?}");
        }
    }
}
