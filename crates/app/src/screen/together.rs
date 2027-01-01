//! Watching with others: the room this window is in, what it makes the film do, and the panel that says who is there.
//! When the film moves is decided in [`crate::together`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyElement, ClipboardItem, Context, KeyDownEvent, MouseButton, Task, Window, div, px};
use library::Title;
use library::text::clock;
use silo::Error;
use silo::together::{Deed, Guests, Heard, Invite, Moment, Over, Room, Rooms, Say};
use silo::types::{RoomPhase, RoomPlayback, WatchDetail, WatchTogetherRoomMember, WatchTogetherRoomSnapshot};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::oneshot::{self, Receiver};
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::{Type, theme};
use ui::{Button, Look, icon};

use super::Screen;
use super::film::{Playing, Shared, Sleep, What, heading};
use super::player_menu::{Ink, Line, Panel, Pick};
use crate::i18n::tr;
use crate::layout::{ROOM_EDGE, ROOM_FOLDED, ROOM_HEAD, ROOM_W};
use crate::state::{self, View};
use crate::together::{Act, Answer, Together, Want};

/// What was copied is said for this long.
const COPIED: Duration = Duration::from_millis(1600);
/// A connection that comes back sooner than this was not missed.
const LOST: Duration = Duration::from_secs(3);
/// Leaving does not wait longer than this for a room that was being opened.
const GIVE_UP: Duration = Duration::from_secs(5);
/// Before the name of a title is asked again.
const NAME_AGAIN: Duration = Duration::from_secs(5);
/// Nobody goes back to a film they had just started.
const BEGUN: f64 = 5.;
const PAD: f32 = 8.;

/// What the server lets this profile do, and where it is.
#[derive(Default)]
pub(super) struct Company {
    pub can: Rooms,
    pub party: Option<Party>,
    entering: Option<Entering>,
}

/// A room is being opened or joined.
struct Entering {
    /// Dropped, nobody comes in any more.
    _task: Task<()>,
    /// The server was told, if there was something to tell.
    over: Receiver<()>,
}

pub(super) struct Party {
    pub sync: Together,
    room: Arc<Room>,
    /// Closed, it leaves the room.
    says: UnboundedSender<Say>,
    /// What everyone watches, once its name is known, and its title in the library.
    what: Option<What>,
    key: Option<String>,
    /// The title whose name is being read.
    asked: Option<String>,
    naming: Task<()>,
    /// The start of the room the film was last opened for.
    opened: Option<i64>,
    /// Where its host wants the film, once the room takes orders.
    then: Option<f64>,
    lost: Option<Instant>,
    copied: Option<(Wish, Instant)>,
    /// Line of the panel the arrows are on.
    row: Option<usize>,
    _tasks: [Task<()>; 2],
}

/// What the lines of the panel do.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Wish {
    /// A room for the film that plays.
    Open,
    /// Starts what was chosen, there.
    Start(Option<f64>),
    Copy,
    Invite,
    Let(Guests),
    /// Back to the film, which this window left.
    Film,
    /// The film stops for everyone, who stay in the room.
    Stop,
    Leave,
}

impl Company {
    fn hosts(&self) -> bool {
        self.party.as_ref().is_some_and(|p| p.sync.room.self_can_manage_room)
    }

    /// Leaves the room. Without its host it is over: the others learn it at once.
    pub fn farewell(&mut self) -> impl Future<Output = ()> + Send + use<> {
        let entering = self.entering.take().map(|entering| entering.over);
        let hosted = self.hosts();
        let room = self.party.take().filter(|_| hosted).map(|party| party.room);
        async move {
            if let Some(over) = entering {
                _ = tokio::time::timeout(GIVE_UP, over).await;
            }
            let Some(room) = room else { return };
            if let Err(error) = room.close().await {
                log::warn!("the room is not closed: {error}");
            }
        }
    }
}

impl Party {
    fn say(&self, say: Say) {
        _ = self.says.send(say);
    }

    /// The others who keep everyone waiting.
    fn late(&self) -> Vec<&str> {
        let members = self.sync.room.members.iter();
        let late = members.filter(|m| !m.is_self && m.connected && !m.is_ready);
        late.map(|m| m.display_name.as_str()).collect()
    }

    fn others(&self) -> Vec<&str> {
        self.sync.room.members.iter().filter(|m| !m.is_self).map(|m| m.display_name.as_str()).collect()
    }

    fn host(&self) -> &str {
        let host = self.sync.room.members.iter().find(|m| m.is_host);
        host.map_or(tr("l’hôte", "the host"), |m| m.display_name.as_str())
    }

    /// `K7QM 2XRD`
    fn code(&self) -> String {
        let code = &self.sync.room.code;
        match code.split_at_checked(code.len() / 2) {
            Some((first, second)) => format!("{first} {second}"),
            None => code.clone(),
        }
    }

    #[cfg(test)]
    pub fn title(&self) -> Option<&str> {
        self.what.as_ref().map(|w| w.title.as_str())
    }

    /// As if the library did not have the film.
    #[cfg(test)]
    pub fn lacks_title(&mut self) {
        self.key = None;
    }

    fn just_copied(&self, wish: &Wish) -> bool {
        self.copied.as_ref().is_some_and(|(copied, since)| copied == wish && since.elapsed() < COPIED)
    }

    fn does(&self, member: &WatchTogetherRoomMember) -> &'static str {
        let room = &self.sync.room;
        match room.playback_state {
            _ if !member.connected => tr("Hors ligne", "Offline"),
            _ if !self.sync.plays() => match member.is_host {
                true => tr("Hôte", "Host"),
                false => "",
            },
            _ if member.is_buffering => tr("Charge", "Loading"),
            RoomPlayback::Waiting if !member.is_ready => tr("Charge", "Loading"),
            RoomPlayback::Waiting => tr("Attend", "Waiting"),
            RoomPlayback::Paused => tr("En pause", "Paused"),
            RoomPlayback::Playing => tr("Regarde", "Watching"),
            RoomPlayback::Idle => "",
        }
    }
}

fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [name] => (*name).to_owned(),
        [first @ .., last] => format!("{} {} {last}", first.join(", "), tr("et", "and")),
    }
}

/// What to say of a request the room did not take.
fn refused(error: &Error) -> &'static str {
    match error {
        Error::Offline => tr("Silo ne répond pas.", "Silo does not answer."),
        Error::Refused { status: 404, .. } => {
            tr("Ce titre ne se regarde pas ensemble : il n’est pas sur Silo.", "Silo does not have this title.")
        }
        _ => tr("Silo a refusé. Réessaie.", "Silo refused. Try again."),
    }
}

/// The name of a title that is not in the library, or of an episode.
fn named(detail: WatchDetail) -> What {
    let number = |n: Option<i64>| n.and_then(|n| u32::try_from(n).ok());
    let length = detail.versions.first().map_or(0., |v| v.duration_seconds);
    What {
        id: detail.content_id,
        file: None,
        title: detail.series_title.or(detail.title).unwrap_or_default(),
        episode: number(detail.season_number).zip(number(detail.episode_number)),
        minutes: (length / 60.) as f32,
    }
}

impl Screen {
    // ---- in and out ----------------------------------------------------------------------

    /// Asks what this server lets this profile do. Without an answer nothing is offered.
    pub(super) fn read_rooms(&mut self, cx: &mut Context<Self>) {
        let Some((client, backend)) = self.client().zip(self.backend.as_ref()) else { return };
        let (viewer, read) = (self.viewer, backend.run(async move { client.rooms().await }));
        cx.spawn(async move |this, cx| match read.await {
            Some(Ok(can)) => {
                _ = this.update(cx, |this, cx| {
                    if this.viewer == viewer {
                        this.together.can = can;
                        cx.notify();
                    }
                });
            }
            Some(Err(error)) => log::debug!("rooms: {error}"),
            None => {}
        })
        .detach();
    }

    fn open_room(&mut self, what: &What, window: &mut Window, cx: &mut Context<Self>) {
        let id = what.id.clone();
        self.enter_room(window, cx, refused, move |client| async move {
            let (room, _) = client.open_room().await?;
            match room.stage(&id, None).await {
                Ok(staged) => Ok((room, staged)),
                Err(error) => {
                    _ = room.close().await;
                    Err(error)
                }
            }
        });
    }

    pub(super) fn join_room(&mut self, invite: Invite, window: &mut Window, cx: &mut Context<Self>) {
        let refused = |error: &Error| match error {
            Error::Offline => tr("Silo ne répond pas.", "Silo does not answer."),
            Error::Refused { status: 429, .. } => {
                tr("Trop d’essais. Attends quelques minutes.", "Too many tries. Wait a few minutes.")
            }
            _ => tr("Ce code ne mène à aucune séance.", "This code leads nowhere."),
        };
        self.enter_room(window, cx, refused, move |client| async move { client.join_room(&invite).await });
    }

    fn enter_room<F>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        refused: fn(&Error) -> &'static str,
        enter: impl FnOnce(silo::Client) -> F,
    ) where
        F: Future<Output = silo::Result<(Room, WatchTogetherRoomSnapshot)>> + Send + 'static,
    {
        if self.together.entering.is_some() || self.together.party.is_some() {
            return;
        }
        let Some((client, backend)) = self.client().zip(self.backend.as_ref()) else { return };
        let (hand, entered) = oneshot::channel();
        let (taken, settled) = oneshot::channel();
        let (done, over) = oneshot::channel();
        let enter = enter(client);
        drop(backend.run(async move {
            let entered = enter.await.map(|(room, seen)| (Arc::new(room), seen));
            let ours = entered.as_ref().ok().filter(|(_, seen)| seen.self_can_manage_room);
            let ours = ours.map(|(room, _)| room.clone());
            _ = hand.send(entered);
            // Nobody took it: a room its host never came to stays open for a day.
            if settled.await.is_err()
                && let Some(Err(error)) = async { Some(ours?.close().await) }.await
            {
                log::warn!("the room is not closed: {error}");
            }
            _ = done.send(());
        }));
        let task = cx.spawn_in(window, async move |this, cx| {
            let entered = entered.await;
            _ = this.update_in(cx, |this, window, cx| {
                match entered {
                    Ok(Ok((room, seen))) => {
                        this.settle_in(room, seen, window, cx);
                        _ = taken.send(());
                    }
                    Ok(Err(error)) => {
                        log::debug!("room: {error}");
                        this.silo_failed(refused(&error), &error, cx);
                    }
                    Err(_) => {}
                }
                this.together.entering = None;
            });
        });
        self.together.entering = Some(Entering { _task: task, over });
    }

    fn settle_in(
        &mut self,
        room: Arc<Room>,
        seen: WatchTogetherRoomSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(backend) = &self.backend else { return };
        let ((says, said), (tell, heard)) = (unbounded_channel(), flume::unbounded());
        let attended = {
            let room = room.clone();
            backend.run(async move { room.attend(said, move |heard| tell.send(heard).is_ok()).await })
        };
        let ears = cx.spawn_in(window, async move |this, cx| {
            while let Ok(heard) = heard.recv_async().await {
                if this.update_in(cx, |this, window, cx| this.room_said(heard, window, cx)).is_err() {
                    return;
                }
            }
            if let Some(over) = attended.await {
                _ = this.update_in(cx, |this, window, cx| this.room_over(over, window, cx));
            }
        });
        let pulse = cx.spawn_in(window, async move |this, cx| {
            loop {
                let next = this.update_in(cx, |this, window, cx| {
                    this.follow_room(window, cx);
                    this.together.party.as_ref().map(|p| p.sync.pulse(Instant::now()))
                });
                let Ok(Some(pause)) = next else { return };
                cx.background_executor().timer(pause).await;
            }
        });
        self.together.party = Some(Party {
            sync: Together::new(seen, Moment::now()),
            room,
            says,
            what: None,
            key: None,
            asked: None,
            naming: Task::ready(()),
            opened: None,
            then: None,
            lost: None,
            copied: None,
            row: None,
            _tasks: [ears, pulse],
        });
        if self.state.view == View::Find {
            self.close_find(window, cx);
        }
        self.unfold_company(cx);
    }

    /// The room goes on without this window, or ends with it. The film stays, for us alone.
    pub(super) fn leave_room(&mut self, cx: &mut Context<Self>) {
        if self.together.party.is_none() && self.together.entering.is_none() {
            return;
        }
        let bye = self.together.farewell();
        if let Some(backend) = &self.backend {
            drop(backend.run(bye));
        }
        self.state.room = state::Room::None;
        if let Some(p) = self.playing.as_mut().filter(|p| p.shared) {
            (p.shared, p.wanted) = (false, None);
            p.set_rate(1.);
            if p.menu == Some(Panel::Company) {
                p.menu = None;
            }
        }
        self.changed(cx);
    }

    fn room_over(&mut self, over: Over, window: &mut Window, cx: &mut Context<Self>) {
        let text = match over {
            Over::Ended => tr("La séance est terminée.", "The session is over."),
            Over::HostLeft => tr("L’hôte a quitté la séance.", "The host left the session."),
            Over::Replaced => tr("La séance continue sur un autre appareil.", "The session goes on on another device."),
            Over::Refused => tr("Tu n’as plus accès à cette séance.", "You no longer have access to this session."),
            Over::SignedOut | Over::Left => "",
        };
        // It is over on the server too: there is nothing to close.
        if let Some(party) = &mut self.together.party {
            party.sync.room.self_can_manage_room = false;
        }
        self.leave_room(cx);
        if !text.is_empty() {
            self.complain(text, cx);
        }
        window.refresh();
    }

    pub(super) fn hosts(&self) -> bool {
        self.together.hosts()
    }

    // ---- the film ------------------------------------------------------------------------

    fn room_said(&mut self, heard: Heard, window: &mut Window, cx: &mut Context<Self>) {
        let Some(party) = &mut self.together.party else { return };
        let mut deed = None;
        match &heard {
            Heard::Connected => party.lost = None,
            Heard::Lost => _ = party.lost.get_or_insert(Instant::now()),
            Heard::Did { who, what } => deed = Some((who.clone(), *what)),
            _ => {}
        }
        party.sync.hear(heard, Moment::now());
        if let Some((who, what)) = deed.filter(|_| self.playing.as_ref().is_some_and(|p| p.shared)) {
            let (icon, text) = match what {
                Deed::Joined => ("people", format!("{who} {}", tr("arrive", "joined"))),
                Deed::Left => ("people", format!("{who} {}", tr("s’en va", "left"))),
                Deed::Play => ("play", who),
                Deed::Pause => ("pause", who),
                Deed::Seek => ("fwd", who),
            };
            self.flash(icon, text, cx);
        }
        self.follow_room(window, cx);
        cx.notify();
    }

    /// Makes the window and its film follow the room.
    fn follow_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name_choice(window, cx);
        self.open_or_close(window, cx);
        self.keep_together(window, cx);
    }

    /// Finds what the title of the room is called here.
    fn name_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(party) = &mut self.together.party else { return };
        let Some(id) = party.sync.room.selected_content_id.clone() else {
            return (party.what, party.asked) = (None, None);
        };
        if party.what.as_ref().is_some_and(|w| w.id == id) || party.asked.as_ref() == Some(&id) {
            return;
        }
        (party.what, party.key) = (None, None);
        let film = self.library.titles.iter().position(|t| t.silo.as_ref() == Some(&id) && !t.is_series());
        if let Some(k) = film {
            // The file of the room, even when this PC has its own.
            let what = self.what(k).map(|what| What { file: None, ..what });
            if let Some(party) = &mut self.together.party {
                (party.key, party.what) = (Some(self.library.titles[k].id.clone()), what);
            }
            return cx.notify();
        }
        party.asked = Some(id.clone());
        let Some((client, backend)) = self.client().zip(self.backend.as_ref()) else { return };
        let read = backend.run(async move { client.watch(&id).await });
        let naming = cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            if let Some(Err(error)) = &read {
                log::debug!("the title of the room: {error}");
                cx.background_executor().timer(NAME_AGAIN).await;
            }
            _ = this.update_in(cx, |this, window, cx| {
                let Some(party) = &mut this.together.party else { return };
                party.asked = None;
                let Some(Ok(detail)) = read else { return };
                let of = detail.series_id.clone().unwrap_or_else(|| detail.content_id.clone());
                let title = this.library.titles.iter().find(|t| t.silo.as_ref() == Some(&of));
                (party.key, party.what) = (title.map(|t| t.id.clone()), Some(named(detail)));
                this.follow_room(window, cx);
                cx.notify();
            });
        });
        if let Some(party) = &mut self.together.party {
            party.naming = naming;
        }
    }

    fn open_or_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(party) = &self.together.party else { return };
        let room = &party.sync.room;
        if room.phase == RoomPhase::Playing {
            let known = party.what.as_ref().is_some_and(|w| Some(&w.id) == room.selected_content_id.as_ref());
            // Whoever is choosing their profile is not there yet.
            if known && party.opened != Some(room.selection_revision) && self.state.view != View::Hello {
                self.open_shared(window, cx);
            }
            return;
        }
        let Some(p) = self.playing.as_ref().filter(|p| p.shared) else { return };
        let asleep = p.sleep == Some(Sleep::End);
        self.close_film(window, cx);
        if asleep {
            return self.leave_room(cx);
        }
        self.unfold_company(cx);
    }

    /// Opens the film of the room, where the room is.
    pub(super) fn open_shared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(party) = &mut self.together.party else { return };
        let Some(what) = party.what.clone() else { return };
        let room = &party.sync.room;
        party.opened = Some(room.selection_revision);
        let shared = Shared {
            key: party.key.clone(),
            file: room.selected_file_id.clone(),
            on: room.playback_state == RoomPlayback::Playing,
        };
        let from = party.sync.place(Moment::now());
        // Another session than the one the room knows.
        party.sync.close();
        let title = party.key.as_ref().and_then(|key| self.library.find(key));
        if self.state.view == View::Find {
            self.close_find(window, cx);
        }
        self.quick = None;
        let browsing = !matches!(self.state.view, View::Title | View::Play | View::End);
        if let Some(title) = title.filter(|&t| browsing || t != self.state.current) {
            self.open_title(title, window, cx);
        }
        if self.state.room == state::Room::Open {
            self.state.room = state::Room::Folded;
        }
        self.play_here(what, Some(from), Some(shared), window, cx);
    }

    /// Lets the film do what the room wants, and tells the room where it is.
    fn keep_together(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(party) = &mut self.together.party else { return };
        let Some(p) = self.playing.as_mut().filter(|p| p.shared) else { return party.sync.close() };
        if let Some(session) = p.load.as_ref().and_then(|l| l.session.as_deref()) {
            party.sync.open(session);
        }
        let (now, before) = (Moment::now(), p.wanted);
        let here = p.beside_others(now.at);
        let acts = party.sync.step(&here, now);
        if let Some(to) = party.then {
            match party.sync.ask(Want::Seek(to), &here, now) {
                Answer::Room(say) => {
                    party.then = None;
                    party.say(say);
                }
                Answer::No => party.then = None,
                Answer::Wait | Answer::Alone => {}
            }
        }
        p.wanted = party.sync.asked();
        if p.wanted != before {
            cx.notify();
        }
        for act in acts {
            match act {
                Act::Say(say) => {
                    if let Some(party) = &self.together.party {
                        party.say(say);
                    }
                }
                Act::Play | Act::Pause => self.set_playing_here(act == Act::Play, window, cx),
                Act::Seek(to) => self.seek_here(to, false, cx),
                Act::Rate(rate) => {
                    if let Some(p) = &mut self.playing {
                        p.set_rate(rate);
                    }
                }
            }
        }
    }

    // ---- what the user does with it ------------------------------------------------------

    /// Plays or pauses for everyone.
    pub(super) fn ask_company(&mut self, want: Want, window: &mut Window, cx: &mut Context<Self>) {
        match self.ask_room_for(want) {
            Answer::Room(say) => {
                self.motion.nudge_picture(want == Want::Play);
                self.last_input = Instant::now();
                if let Some(party) = &self.together.party {
                    party.say(say);
                }
                cx.notify();
            }
            Answer::Alone => self.set_playing_here(want == Want::Play, window, cx),
            Answer::Wait => {}
            Answer::No => self.not_ours(tr("met en pause", "can pause"), cx),
        }
    }

    pub(super) fn ask_company_to_seek(&mut self, to: f64, cx: &mut Context<Self>) {
        match self.ask_room_for(Want::Seek(to)) {
            Answer::Room(say) => {
                let Some(party) = &self.together.party else { return };
                party.say(say);
                if let Some(p) = &mut self.playing {
                    p.wanted = party.sync.asked();
                }
                cx.notify();
            }
            Answer::Alone => self.seek_here(to, false, cx),
            Answer::Wait => {}
            Answer::No => self.not_ours(tr("change de moment", "can move the film"), cx),
        }
    }

    fn ask_room_for(&mut self, want: Want) -> Answer {
        let now = Moment::now();
        let Some((party, p)) = self.together.party.as_mut().zip(self.playing.as_ref()) else { return Answer::Alone };
        party.sync.ask(want, &p.beside_others(now.at), now)
    }

    /// Says who may do this.
    fn not_ours(&mut self, what: &str, cx: &mut Context<Self>) {
        let Some(party) = &self.together.party else { return };
        let text = format!("{} {} {what}", tr("Seul", "Only"), party.host());
        // The jump that was asked for says nothing.
        match self.state.view {
            View::Play => self.flash("people", text, cx),
            _ => self.complain(&text, cx),
        }
    }

    /// Plays a film outside of any room.
    pub(super) fn play_alone(&mut self, what: What, from: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        (self.page.play, self.page.strip) = (false, false);
        self.play_here(what, from, None, window, cx);
    }

    /// Plays a film: alone, or for everyone when this window hosts a room.
    pub(super) fn play(&mut self, what: What, from: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        // Only this PC has it: a room has no use for it.
        let ours = self.library.titles.get(self.state.current).is_some_and(|t| t.silo.is_none());
        let Some(party) = self.together.party.as_ref().filter(|_| !ours) else {
            return self.play_alone(what, from, window, cx);
        };
        (self.page.play, self.page.strip) = (false, false);
        let same = party.what.as_ref().is_some_and(|w| w.id == what.id);
        let shared = self.playing.as_ref().is_some_and(|p| p.shared);
        if party.sync.plays() && same {
            if !shared {
                return self.open_shared(window, cx);
            }
            self.grow_film(window, cx);
            return from.into_iter().for_each(|at| self.seek(at, cx));
        }
        if self.together.hosts() {
            return self.choose_for_all(&what, from, true, window, cx);
        }
        if shared && self.state.view == View::Play {
            self.flight = None;
            return self.not_ours(tr("choisit", "can choose"), cx);
        }
        // Until the room starts, what one watches alone is their own business.
        if self.together.party.as_ref().is_some_and(|p| p.sync.plays()) {
            self.leave_room(cx);
        }
        self.play_here(what, from, None, window, cx);
    }

    /// Asks the room for something, as its host.
    fn ask_room<F>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        ask: impl FnOnce(Arc<Room>) -> F,
        done: impl FnOnce(&mut Self, Option<Error>, &mut Window, &mut Context<Self>) + 'static,
    ) where
        F: Future<Output = silo::Result<WatchTogetherRoomSnapshot>> + Send + 'static,
    {
        let Some((party, backend)) = self.together.party.as_ref().zip(self.backend.as_ref()) else { return };
        let room = party.room.clone();
        let answer = backend.run(ask(room.clone()));
        cx.spawn_in(window, async move |this, cx| {
            let Some(answer) = answer.await else { return };
            _ = this.update_in(cx, |this, window, cx| {
                let Some(party) = this.together.party.as_mut().filter(|p| Arc::ptr_eq(&p.room, &room)) else { return };
                let error = match answer {
                    Ok(seen) => {
                        party.sync.update(seen, Moment::now());
                        None
                    }
                    Err(error) => Some(error),
                };
                done(this, error, window, cx);
                this.follow_room(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn or_complain(&mut self, error: Option<Error>, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(error) = error {
            log::debug!("room: {error}");
            self.silo_failed(refused(&error), &error, cx);
        }
    }

    /// Puts another title forward, and starts it when `start`.
    fn choose_for_all(
        &mut self,
        what: &What,
        from: Option<f64>,
        start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = from.or_else(|| self.place_of(what));
        let Some(party) = &mut self.together.party else { return };
        let (id, plays) = (what.id.clone(), party.sync.plays());
        party.then = None;
        self.flight = None;
        let ask = async move |room: Arc<Room>| match plays {
            true => room.play(&id, None).await,
            false => room.stage(&id, None).await,
        };
        self.ask_room(window, cx, ask, move |this, error, window, cx| {
            let Some(party) = this.together.party.as_mut().filter(|_| error.is_none()) else {
                return this.or_complain(error, window, cx);
            };
            if plays {
                party.then = place;
            } else if start {
                let place = from.or(party.sync.room.resume_position_seconds).or(place);
                this.start_for_all(place, window, cx);
            }
        });
    }

    /// Starts what was chosen.
    fn start_for_all(&mut self, at: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(party) = &mut self.together.party else { return };
        if at.is_some() && at == party.sync.room.resume_position_seconds && party.sync.linked {
            return party.say(Say::PartyStart { resume: true });
        }
        // The server only knows the place of the party: ours is asked for once everyone is there.
        party.then = at;
        self.ask_room(
            window,
            cx,
            async move |room: Arc<Room>| room.start().await,
            |this, error, window, cx| {
                if let Some(party) = this.together.party.as_mut().filter(|_| error.is_some()) {
                    party.then = None;
                }
                this.or_complain(error, window, cx);
            },
        );
    }

    /// Where we left it, alone.
    fn place_of(&self, what: &What) -> Option<f64> {
        if !self.settings.resume {
            return None;
        }
        let playing = self.playing.as_ref().filter(|p| p.what.id == what.id).map(Playing::position);
        let left = || self.left.as_ref().filter(|(id, _)| *id == what.id).map(|(_, at)| *at);
        let kept = || {
            let titles = &self.library.titles;
            let of = |t: &&Title| match &t.next {
                Some(next) if t.is_series() => next.id == what.id,
                _ => t.silo.as_ref() == Some(&what.id),
            };
            titles.iter().find(of).map(|t| f64::from(t.progress * t.minutes) * 60.)
        };
        playing.or_else(left).or_else(kept).filter(|at| *at > BEGUN)
    }

    /// The film is closed here: for everyone when we host, and for us alone otherwise.
    pub(super) fn stop_company(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.together.hosts() {
            return self.leave_room(cx);
        }
        if self.together.party.as_ref().is_some_and(|p| p.sync.plays()) {
            self.ask_room(window, cx, async move |room: Arc<Room>| room.stop().await, Self::or_complain);
        }
    }

    /// The file of the room does not play here, for a reason that another one may not have. Returns whether the room is
    /// asked for another.
    pub(super) fn ask_another_file(&mut self, reason: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        const REASONS: [&str; 4] = [
            "no_alternate_version",
            "hdr_transcode_unsupported",
            "subtitle_conversion_unsupported",
            "transcoding_disabled",
        ];
        let Some(reason) = REASONS.into_iter().find(|r| *r == reason) else { return false };
        let Some(party) = &self.together.party else { return false };
        let (revision, file) = (party.sync.room.selection_revision, party.sync.room.selected_file_id.clone());
        let Some(file) = file else { return false };
        let ask = async move |room: Arc<Room>| room.fall_back(revision, &file, reason).await;
        self.ask_room(window, cx, ask, |this, error, window, cx| {
            if let Some(error) = error {
                log::warn!("no other file for the room: {error}");
                if this.playing.as_ref().is_none_or(|p| !p.shared) {
                    return;
                }
                this.close_film(window, cx);
                let text = tr("Ce film ne se lit pas sur ce PC.", "This film cannot be played on this PC.");
                this.silo_failed(text, &error, cx);
            }
        });
        true
    }

    /// The button of a title.
    fn watch_together(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.state.current;
        let Some(what) = self.what(title) else { return };
        match &self.together.party {
            None => self.open_room(&what, window, cx),
            Some(party) => {
                let other = party.sync.room.selected_content_id.as_ref() != Some(&what.id);
                if self.together.hosts() && !party.sync.plays() && other {
                    self.choose_for_all(&what, None, false, window, cx);
                }
                self.unfold_company(cx);
            }
        }
    }

    pub(super) fn wish(&mut self, wish: Wish, window: &mut Window, cx: &mut Context<Self>) {
        match wish {
            Wish::Open => {
                let Some(what) = self.playing.as_ref().map(|p| p.what.clone()) else { return };
                self.set_playing(false, window, cx);
                self.open_room(&what, window, cx);
            }
            Wish::Start(at) => self.start_for_all(at, window, cx),
            Wish::Copy | Wish::Invite => self.copy_invite(wish, cx),
            Wish::Let(guests) => {
                let ask = async move |room: Arc<Room>| room.let_guests(guests).await;
                self.ask_room(window, cx, ask, Self::or_complain);
            }
            Wish::Film if self.playing.as_ref().is_some_and(|p| p.shared) => self.grow_film(window, cx),
            Wish::Film => self.open_shared(window, cx),
            Wish::Stop => {
                self.stop_company(window, cx);
            }
            Wish::Leave => self.leave_room(cx),
        }
    }

    fn copy_invite(&mut self, wish: Wish, cx: &mut Context<Self>) {
        let server = self.client().map(|client| client.base().clone());
        let Some(party) = &mut self.together.party else { return };
        let text = match &party.sync.room.invite_path {
            Some(path) if wish == Wish::Invite => {
                let Some(link) = server.and_then(|server| server.join(&path.0).ok()) else { return };
                link.to_string()
            }
            _ => party.sync.room.code.clone(),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        party.copied = Some((wish, Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    // ---- what is shown -------------------------------------------------------------------

    /// Over a film: why nothing moves.
    pub(super) fn company_text(&self, p: &Playing) -> Option<String> {
        let party = self.together.party.as_ref().filter(|_| p.shared)?;
        if party.lost.is_some_and(|since| since.elapsed() > LOST) {
            return Some(tr("Séance perdue, reconnexion", "Session lost, reconnecting").to_owned());
        }
        if !party.sync.waits() {
            return None;
        }
        let late = party.late();
        Some(match late.is_empty() {
            true => tr("Chargement", "Loading").to_owned(),
            false => format!("{} {}", tr("On attend", "Waiting for"), listed(&late)),
        })
    }

    /// What the settings of the player offer.
    pub(super) fn company_line(&self, p: &Playing) -> Option<Line> {
        if let Some(party) = &self.together.party {
            return Some(Line::Go(Panel::Company, listed(&party.others())));
        }
        let titles = &self.library.titles;
        let known = titles.iter().any(|t| t.id == p.key && t.silo.is_some());
        let may = self.together.can.open && !self.offline && known;
        may.then(|| Line::Do(tr("Regarder ensemble", "Watch together"), Pick::Company(Wish::Open)))
    }

    /// The key of the player.
    pub(super) fn show_company(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.together.party.is_some() {
            return self.toggle_menu(Panel::Company, cx);
        }
        if self.playing.as_ref().and_then(|p| self.company_line(p)).is_some() {
            self.wish(Wish::Open, window, cx);
        }
    }

    pub(super) fn company_button(&self, film: &Title, cx: &mut Context<Self>) -> Option<Button> {
        let guest = self.together.party.is_some() && !self.together.hosts();
        if !self.together.can.open || guest || film.silo.is_none() {
            return None;
        }
        let here = self.together.party.as_ref().and_then(|p| p.key.as_ref()) == Some(&film.id);
        let button = Button::new("together", Look::Dark).icon("people");
        let button = button.name(tr("Regarder ensemble", "Watch together")).on(here).disabled(self.offline);
        Some(button.on_click(cx.listener(|this, _, window, cx| this.watch_together(window, cx))))
    }

    /// Shows the panel, over the film or over the page.
    pub(super) fn unfold_company(&mut self, cx: &mut Context<Self>) {
        self.state.room = state::Room::Open;
        if let Some(party) = &mut self.together.party {
            party.row = None;
        }
        if self.state.view == View::Play && self.playing.as_ref().is_some_and(|p| p.menu != Some(Panel::Company)) {
            self.toggle_menu(Panel::Company, cx);
        }
        self.changed(cx);
    }

    pub(super) fn fold_company(&mut self, cx: &mut Context<Self>) {
        if self.state.room == state::Room::Open {
            self.state.room = state::Room::Folded;
            self.changed(cx);
        }
    }

    pub(super) fn company_lines(&self) -> Vec<Line> {
        let Some(party) = &self.together.party else { return Vec::new() };
        let room = &party.sync.room;
        let (host, plays) = (room.self_can_manage_room, party.sync.plays());
        let act = |name, wish| Line::Do(name, Pick::Company(wish));
        let mut lines = Vec::new();
        if !plays {
            lines.extend(party.what.as_ref().map(|what| Line::Name(heading(what))));
            if host && let Some(what) = &party.what {
                let place = room.resume_position_seconds.or_else(|| self.place_of(what));
                let main = |name: String, at| Line::Main(name, Pick::Company(Wish::Start(at)));
                match place {
                    Some(at) => {
                        let name = format!("{} {}", tr("Reprendre à", "Resume at"), clock(at as f32));
                        lines.push(main(name, place));
                        lines.push(act(tr("Depuis le début", "From the start"), Wish::Start(None)));
                    }
                    None => lines.push(main(tr("Lancer", "Start").to_owned(), None)),
                }
            }
        } else if self.state.view != View::Play {
            lines.push(act(tr("Revenir au film", "Back to the film"), Wish::Film));
        }
        let (name, pick) = (tr("Code", "Code"), Pick::Company(Wish::Copy));
        lines.push(match party.just_copied(&Wish::Copy) {
            true => Line::Give(name, tr("Copié", "Copied").to_owned(), pick),
            false => Line::Code(name, party.code(), pick),
        });
        if room.invite_path.is_some() {
            let copied = if party.just_copied(&Wish::Invite) { tr("Copié", "Copied") } else { "" };
            let name = tr("Copier le lien", "Copy the link");
            lines.push(Line::Give(name, copied.to_owned(), Pick::Company(Wish::Invite)));
        }
        lines.push(Line::Head(tr("Dans la séance", "In the session")));
        let mut members: Vec<_> = room.members.iter().collect();
        members.sort_by_key(|m| !m.is_self);
        lines.extend(members.into_iter().map(|m| Line::Who(m.display_name.clone(), party.does(m))));
        if host {
            let (pause, seek) = (room.guest_control_policy == "guest_play_pause", room.guests_can_seek);
            let to_pause = if pause { Guests::Watch } else { Guests::Pause };
            let to_seek = if seek { Guests::Pause } else { Guests::PauseAndSeek };
            let line = |name: &str, on, guests| Line::Pick {
                name: name.to_owned(),
                note: String::new(),
                on,
                pick: Pick::Company(Wish::Let(guests)),
            };
            lines.push(Line::Head(tr("Les autres peuvent", "The others can")));
            lines.push(line(tr("Mettre en pause", "Pause"), pause, to_pause));
            lines.push(line(tr("Avancer et reculer", "Move the film"), seek, to_seek));
        }
        lines.push(Line::Gap);
        if host && plays {
            lines.push(act(tr("Arrêter le film", "Stop the film"), Wish::Stop));
        }
        lines.push(match host {
            true => act(tr("Terminer la séance", "End the session"), Wish::Leave),
            false => act(tr("Quitter la séance", "Leave the session"), Wish::Leave),
        });
        lines
    }

    /// The keys of the panel over a page. Returns whether the key was for it.
    pub(super) fn company_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (key, held) = (event.keystroke.key.as_str(), event.keystroke.modifiers.modified());
        let here = matches!(self.state.view, View::Home | View::Title) && self.state.room == state::Room::Open;
        if !here || held || !self.focus.is_focused(window) {
            return false;
        }
        let lines = self.company_lines();
        let Some(party) = &mut self.together.party else { return false };
        let stops: Vec<usize> = (0..lines.len()).filter(|k| lines[*k].answers()).collect();
        let at = party.row.and_then(|row| stops.iter().position(|k| *k == row));
        let count = stops.len().max(1);
        match (key, at) {
            ("escape", _) => self.fold_company(cx),
            ("down", _) => party.row = stops.get(at.map_or(0, |k| (k + 1) % count)).copied(),
            ("up", _) => party.row = stops.get(at.map_or(count - 1, |k| (k + count - 1) % count)).copied(),
            ("enter", Some(k)) => {
                if let Some(pick) = lines.into_iter().nth(stops[k]).and_then(Line::deed) {
                    self.pick(pick, window, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Room to leave for the panel, from the right edge of the window.
    pub(super) fn company_width(&self) -> f32 {
        let m = &self.motion;
        let width = ROOM_FOLDED + (ROOM_W - ROOM_FOLDED) * m.room_open.get();
        m.room.alpha() * (width + 12.)
    }

    /// Whether the panel is over the page, or still leaving it.
    pub(super) fn company_shows(&self) -> bool {
        self.together.party.is_some() && self.motion.room.alpha() > 0.02
    }

    pub(super) fn company_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (shown, open) = (self.motion.room.alpha(), self.motion.room_open.get());
        let lines = self.company_lines();
        let tall = lines.iter().map(Line::height).sum::<f32>() + PAD;
        let tall = use_spring("company-size", tall, Tune::PANEL, window, cx);
        let party = self.together.party.as_ref().filter(|_| self.company_shows())?;
        let t = theme(cx);
        let ink = Ink { text: t.fg, muted: t.muted, hover: t.tile, main: Look::Primary };
        let tall = tall.min(self.motion.frame.h - ROOM_HEAD - 2. * ROOM_EDGE);
        let mut rows = Vec::new();
        if open > 0.02 {
            for (k, line) in lines.into_iter().enumerate() {
                rows.push(self.menu_line(k, line, party.row == Some(k), ink, cx));
            }
        }
        let others = party.others();
        // Alone, the code is what one looks for.
        let note = if others.is_empty() { party.code() } else { listed(&others) };
        let head = div()
            .id("company-head")
            .debug_selector(|| "company-head".into())
            .role(gpui::accesskit::Role::Button)
            .aria_label(tr("Regarder ensemble", "Watch together"))
            .h(px(ROOM_HEAD))
            .px(px(PAD + 12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .child(icon("people", 18., t.muted))
            .child(div().flex_none().medium(14.5).child(tr("Ensemble", "Together")))
            .child(div().flex_1().min_w_0().flex().justify_end().child(
                div().min_w_0().truncate().body(14.).text_color(t.muted).opacity((1. - open).clamp(0., 1.)).child(note),
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                match this.state.room {
                    state::Room::Open => this.fold_company(cx),
                    _ => this.unfold_company(cx),
                }
            }));
        let body = div()
            .id("company-lines")
            .h(px((tall * open).max(0.)))
            .opacity(open.clamp(0., 1.))
            .overflow_y_scroll()
            .px(px(PAD))
            .children(rows);
        let panel = div()
            .id("company")
            .debug_selector(|| "company".into())
            .absolute()
            .right(px(ROOM_EDGE))
            .top(px(ROOM_EDGE))
            .w(px(ROOM_FOLDED + (ROOM_W - ROOM_FOLDED) * open))
            .rounded(px(15.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .text_color(t.fg)
            .overflow_hidden()
            .opacity(shown)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(head)
            .child(body);
        Some(panel.into_any_element())
    }
}
