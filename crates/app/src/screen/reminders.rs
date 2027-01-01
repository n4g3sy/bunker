//! Tells the desktop when a team that is followed is about to play, while the app is open.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use feeds::matches::{Match, Matches, State, Which, refresh_matches};
use gpui::{Context, Window};
use jiff::{SignedDuration, Timestamp};
use tv::guide::Window as Hours;

use super::Screen;
use crate::desktop;
use crate::i18n::{french, tr};
use crate::live::fixtures::clock;
use crate::menu::To;

/// The clock is looked at again this often.
const LOOK: Duration = Duration::from_secs(15);
/// The source is asked again this often: a match can be moved. It decides by itself what can have changed.
const ASK: Duration = Duration::from_secs(10 * 60);
/// Later than this, a reminder is not worth anything: the PC was asleep.
const LATE: SignedDuration = SignedDuration::from_mins(2);
/// Further than the first reminder.
const SOON: SignedDuration = SignedDuration::from_hours(1);

/// What was said already: a match, its start and the minutes before. A match that is moved is announced again.
#[derive(Default)]
struct Said(HashSet<(String, Timestamp, u32)>);

impl Said {
    /// The matches to announce now, when the user wants it `ahead` minutes before.
    fn due(&mut self, games: Vec<Match>, ahead: &[u32], now: Timestamp) -> Vec<Match> {
        self.0.retain(|(_, start, _)| *start > now - SOON);
        let mut due = games;
        due.retain(|game| {
            let start = game.fixture.start;
            ahead.iter().any(|&minutes| {
                let late = now.duration_since(start - SignedDuration::from_mins(minutes.into()));
                let waits = match game.state {
                    State::Planned => true,
                    State::Live => minutes == 0,
                    State::Over | State::Off => false,
                };
                let fits = game.timed && waits && !late.is_negative() && late < LATE;
                fits && self.0.insert((game.fixture.id.clone(), start, minutes))
            })
        });
        due
    }
}

/// The title and the text of a notification.
fn words(game: &Match, now: Timestamp) -> (String, String) {
    let start = game.fixture.start;
    // Said a few seconds late, 30 minutes are still 30 minutes.
    let left = start.duration_since(now).as_secs().max(0).cast_unsigned().div_ceil(60);
    let when = match left {
        0 => tr("Ça commence", "Starting now").to_owned(),
        1 => tr("Dans 1 minute", "Starts in 1 minute").to_owned(),
        _ if french() => format!("Dans {left} minutes, à {}", clock(start)),
        _ => format!("Starts in {left} minutes, at {}", clock(start)),
    };
    (format!("{} v {}", game.home.name, game.away.name), format!("{when} · {}", game.league.name))
}

/// The matches of the teams that are followed, around now. Nobody is followed before the file exists.
fn soon(file: &Path, now: Timestamp) -> feeds::Result<Vec<Match>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    Matches::open(file)?.between(Hours { from: now - LATE, to: now + SOON }, Which::Teams)
}

/// Brings what can have changed in the sports of the teams that are followed. Without any, nothing is asked.
async fn renew(file: PathBuf) -> feeds::Result<()> {
    if !file.exists() {
        return Ok(());
    }
    let sports = Matches::open(&file)?.sports()?;
    if sports.is_empty() {
        return Ok(());
    }
    let sports: Vec<_> = sports.iter().map(String::as_str).collect();
    let now = Timestamp::now();
    refresh_matches(&feeds::fetch::client()?, &file, &sports, Hours { from: now, to: now + SOON }, now).await?;
    Ok(())
}

impl Screen {
    pub(super) fn watch_matches(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.backend.as_ref().map(|b| b.channels_file().with_file_name("matches.db")) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let mut said = Said::default();
            let mut asked: Option<Instant> = None;
            loop {
                cx.background_executor().timer(LOOK).await;
                let asks = asked.is_none_or(|at| at.elapsed() >= ASK);
                let work = this.update(cx, |this, _| {
                    let backend = this.backend.as_ref().filter(|_| this.settings.matches && !this.setup.on)?;
                    if asks {
                        let file = file.clone();
                        // Not waited for: a slow answer must not hold a reminder back.
                        drop(backend.run(async move {
                            if let Err(error) = renew(file).await {
                                log::info!("the next matches are not known: {error}");
                            }
                        }));
                    }
                    Some(this.settings.ahead.clone())
                });
                let Ok(work) = work else { break };
                let Some(ahead) = work else { continue };
                if asks {
                    asked = Some(Instant::now());
                }
                let (file, now) = (file.clone(), Timestamp::now());
                let games = match cx.background_executor().spawn(async move { soon(&file, now) }).await {
                    Ok(games) => games,
                    Err(error) => {
                        log::error!("matches to announce: {error}");
                        continue;
                    }
                };
                for game in said.due(games, &ahead, now) {
                    if this.update_in(cx, |this, window, cx| this.remind(&game, now, window, cx)).is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
    }

    /// The desktop says that a match is about to start. A click leads to it, and to its channels.
    fn remind(&self, game: &Match, now: Timestamp, window: &mut Window, cx: &mut Context<Self>) {
        let (title, body) = words(game, now);
        let id = game.fixture.id.clone();
        cx.spawn_in(window, async move |this, cx| {
            if !cx.background_executor().spawn(async move { desktop::announce(&title, &body).await }).await {
                return;
            }
            _ = this.update_in(cx, |this, window, cx| {
                window.activate_window();
                if this.setup.on {
                    return;
                }
                this.go_to(To::Live, window, cx);
                if let Some(live) = this.live.clone().filter(|_| this.live_on) {
                    live.update(cx, |live, cx| live.open_match(id, window, cx));
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feeds::matches::{League, Team};

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn game(id: &str, start: &str, state: State) -> Match {
        let team = |name: &str| Team { id: name.into(), name: name.into(), ..Team::default() };
        let names =
            |name: &str| sport::Team { name: name.into(), aliases: Vec::new(), nicknames: Vec::new(), code: None };
        let mut league = League::default();
        league.name = "Premier League".into();
        Match {
            fixture: sport::Fixture {
                id: id.into(),
                espn: None,
                league: Vec::new(),
                home: names("Reds"),
                away: names("Blues"),
                start: at(start),
                length: SignedDuration::from_hours(2),
            },
            league,
            home: team("Reds"),
            away: team("Blues"),
            timed: true,
            stage: None,
            state,
            detail: None,
            home_score: None,
            away_score: None,
        }
    }

    /// The minutes of an hour, each 15 seconds, at which something is said about a match at 10:00.
    fn heard(ahead: &[u32]) -> Vec<String> {
        let (mut said, mut heard) = (Said::default(), Vec::new());
        for step in 0..4 * 60 {
            let now = at("2026-12-21T09:20:07Z") + SignedDuration::from_secs(15 * step);
            for game in said.due(vec![game("1", "2026-12-21T10:00:00Z", State::Planned)], ahead, now) {
                heard.push(words(&game, now).1.split([',', '·']).next().unwrap().trim().to_owned());
            }
        }
        heard
    }

    #[test]
    fn each_reminder_comes_once_and_only_those_that_are_wanted() {
        let all = ["Dans 30 minutes", "Dans 10 minutes", "Dans 5 minutes", "Ça commence"];
        assert_eq!(heard(&[0, 30, 5, 10]), all);
        assert_eq!(heard(&[10]), all[1..2]);
        assert!(heard(&[]).is_empty());
    }

    #[test]
    fn what_is_late_off_or_without_an_hour_says_nothing() {
        let due = |game: Match, now: &str| Said::default().due(vec![game], &[30, 10, 5, 0], at(now)).len();
        let planned = || game("1", "2026-12-21T10:00:00Z", State::Planned);
        assert_eq!(due(planned(), "2026-12-21T09:30:10Z"), 1);
        assert_eq!(due(planned(), "2026-12-21T09:33:00Z"), 0, "the PC was asleep");
        assert_eq!(due(Match { timed: false, ..planned() }, "2026-12-21T09:30:10Z"), 0);
        assert_eq!(due(Match { state: State::Off, ..planned() }, "2026-12-21T09:30:10Z"), 0);
        // It started early: only its start is still worth a word.
        assert_eq!(due(Match { state: State::Live, ..planned() }, "2026-12-21T09:55:10Z"), 0);
        assert_eq!(due(Match { state: State::Live, ..planned() }, "2026-12-21T10:00:10Z"), 1);
    }

    #[test]
    fn a_match_that_is_moved_is_announced_again() {
        let mut said = Said::default();
        let mut due = |start: &str, now: &str| said.due(vec![game("1", start, State::Planned)], &[30], at(now)).len();
        assert_eq!(due("2026-12-21T10:00:00Z", "2026-12-21T09:30:10Z"), 1);
        assert_eq!(due("2026-12-21T10:00:00Z", "2026-12-21T09:30:25Z"), 0);
        assert_eq!(due("2026-12-21T10:30:00Z", "2026-12-21T10:00:10Z"), 1);
    }
}
