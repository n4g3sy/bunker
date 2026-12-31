//! The collections: their names in large on the left, the titles of the chosen one on the right.

use gpui::prelude::*;
use gpui::{AnyElement, Context, MouseMoveEvent, Window, div, px};
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::{Type, alpha, mix, theme};

use super::{HOVER, Screen};
use crate::layout::{self, LEFT, NAME_H, NAMES_TOP};
use crate::state::{Page, View};

impl Screen {
    /// The titles of the chosen collection.
    pub(super) fn refresh_shelf(&mut self) {
        let last = self.home.collections.len().saturating_sub(1);
        self.state.collection = self.state.collection.min(last);
        self.state.shelf =
            self.home.collections.get(self.state.collection).map(|c| c.titles.clone()).unwrap_or_default();
    }

    pub(super) fn pick_collection(&mut self, k: usize, cx: &mut Context<Self>) {
        self.hover = None;
        if k == self.state.collection || k >= self.home.collections.len() {
            return;
        }
        (self.state.collection, self.state.sy, self.state.hot) = (k, 0., None);
        self.changed(cx);
    }

    /// Brings the name of the chosen collection into view.
    pub(super) fn follow_collection(&mut self, cx: &mut Context<Self>) {
        let (k, count) = (self.state.collection, self.home.collections.len());
        self.state.aside = layout::names_follow(self.state.aside, k, count, self.motion.frame);
        self.changed(cx);
    }

    pub(super) fn open_collection(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.state.collection = k;
        self.go(Page::Collections, window, cx);
        self.follow_collection(cx);
    }

    pub(super) fn collections_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let k = self.state.collection;
        let at = self.state.hot.and_then(|t| self.state.list.iter().position(|&l| l == t));
        let to = match (key, at) {
            ("up", _) if k == 0 => return self.close(window, cx),
            ("up" | "down", _) => {
                self.pick_collection(if key == "up" { k - 1 } else { k + 1 }, cx);
                return self.follow_collection(cx);
            }
            ("enter", Some(at)) => return self.open_title(self.state.list[at], window, cx),
            ("right", None) => 0,
            ("right", Some(at)) => at + 1,
            ("left", Some(at)) if at > 0 => at - 1,
            _ => return,
        };
        let Some(&title) = self.state.list.get(to) else { return };
        self.state.hot = Some(title);
        let sy = layout::shelf_follow(Page::Collections, self.state.sy, to, self.motion.frame);
        self.state.sy = sy.clamp(0., self.page_max());
        self.changed(cx);
    }

    pub(super) fn collections_page(&self, opacity: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let reduced = cx.reduce_motion();
        let top = NAMES_TOP - self.motion.aside_scroll();
        let seen = -NAME_H..self.motion.frame.h;
        let names = self.home.collections.iter().enumerate().filter_map(|(k, c)| {
            let y = top + k as f32 * NAME_H;
            if !seen.contains(&y) {
                return None;
            }
            let goal = if k == self.state.collection { 1. } else { 0. };
            let on = use_spring(("collection-on", k), goal, Tune::NAV, window, cx);
            let e = if reduced { 1. } else { self.page_in.at(k.min(12) + 2, 18, 620) };
            let name = div()
                .id(("collection", k))
                .debug_selector(|| format!("collection-{k}"))
                .role(gpui::accesskit::Role::Tab)
                .aria_label(c.name.clone())
                .absolute()
                .left_0()
                .top(px(y + 26. * (1. - e)))
                .w(px(layout::names_w(self.motion.frame)))
                .h(px(NAME_H))
                .opacity(e)
                .cursor_pointer()
                .heading(layout::names_size(self.motion.frame), "Geist T35")
                .line_height(px(NAME_H))
                .truncate()
                .text_color(mix(alpha(t.muted, 0.75), t.fg, on.clamp(0., 1.)))
                .child(c.name.clone())
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    // A name that comes under a still pointer does not take the choice from the keyboard.
                    if event.position == this.pointer || this.hovered == Some(k) {
                        return;
                    }
                    this.hovered = Some(k);
                    // Crossing a name on the way to a poster does not choose it.
                    this.hover = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(HOVER).await;
                        _ = this.update(cx, |this, cx| {
                            let here = this.state.view == View::Home && this.state.page == Page::Collections;
                            if here && this.hovered == Some(k) {
                                this.pick_collection(k, cx);
                            }
                        });
                    }));
                }))
                .on_hover(cx.listener(move |this, on: &bool, _, _| {
                    if !on && this.hovered == Some(k) {
                        this.hovered = None;
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.dragged() {
                        this.pick_collection(k, cx);
                    }
                }));
            Some(name)
        });
        let names: Vec<_> = names.collect();
        div()
            .absolute()
            .left(px(LEFT))
            .top_0()
            .w(px(layout::names_w(self.motion.frame)))
            .h_full()
            .opacity(opacity)
            .children(names)
            .into_any_element()
    }
}
