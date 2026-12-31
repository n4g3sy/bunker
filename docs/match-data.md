# Where match data comes from

Checked on 2026-12-31 with live requests from a cloud session. Teams and leagues are chosen by the user, so breadth matters more than any one league.

**Recommendation:** ESPN's scoreboard as the main source, TheSportsDB as an optional one with the user's own key, both behind one interface so either can be replaced.

## Sources

| Source | Result |
|:--|:--|
| ESPN scoreboard (`site.api.espn.com`) | Answers without a key. Teams, codes, start times and logos. Unofficial: see the risk below |
| TheSportsDB | Free key returns 3 matches per day, 1 next match per league and 15 per season, so it cannot fill a guide. The full service is $9 a month. Has sports that ESPN lacks |
| football-data.org | Its competition list answers without a key. Matches not tried. Football only |
| OpenLigaDB, MLB, NRL.com, Jolpica (F1) | Answer without a key, one sport or league each. Not needed while ESPN works |
| Squiggle (AFL) | Refused the default client name. Not pursued |
| Sofascore, FotMob | Refuse automated requests. Not pursued |

TVLok's guide appears to use ESPN's data: all 40 team logo numbers on its guide page are ESPN's team numbers.

## ESPN's cover

Its catalogue lists 220 football (soccer) competitions, 25 rugby union, 15 basketball, 12 baseball, 7 ice hockey and 5 gridiron. Cricket is missing from the catalogue but answers through `scorepanel`.

Matches returned for the calendar year 2027. These are the fixtures published so far, not full seasons.

| League | Path | Matches |
|:--|:--|--:|
| NRL | `rugby-league/3` | 219 |
| AFL | `australian-football/afl` | 207 |
| Big Bash | `cricket/8044` | 26 |
| NBL (Australia) | `basketball/nbl` | 56 |
| A-League Men / Women | `soccer/aus.1`, `soccer/aus.w.1` | 102 / 65 |
| Super Rugby Pacific | `rugby/242041` | 80 |
| Premier League | `soccer/eng.1` | 200 |
| Championship | `soccer/eng.2` | 264 |
| LaLiga, Serie A, Bundesliga, Ligue 1 | `soccer/esp.1`, `ita.1`, `ger.1`, `fra.1` | 208, 220, 180, 180 |
| Champions League | `soccer/uefa.champions` | 36 |
| MLS | `soccer/usa.1` | 210 |
| NFL | `football/nfl` | 44 |
| NBA / WNBA | `basketball/nba`, `basketball/wnba` | 725 / 375 |
| NHL | `hockey/nhl` | 695 |
| MLB | `baseball/mlb` | 1000 (the request limit, so there may be more) |
| Formula 1 | `racing/f1` | 24 |

Returned nothing for 2027: Six Nations, Rugby Championship, IPL, LIV Golf and PLL. The cause was not checked. AFLW is refused.

TheSportsDB returned a coming event for Super League (rugby), MotoGP, Supercars, boxing and darts. It lists AFLW, Super Netball and snooker, whose fixtures were not checked.

## Asking ESPN

- `dates` takes a day, a month or a year (`20261220`, `202612`, `2027`). Most leagues answered 400 or 404 to a range (`20261219-20261223`), which older guides recommend.
- One request can cover a sport: `soccer/all/scoreboard`, `cricket/scorepanel`, `rugby/scorepanel`. The busiest day tried was 159 football matches, 127 KB compressed.
- Ask for gzip. Some answers came compressed without being asked.
- `limit=1000` cuts off a busy month without saying so. Ask by day for whole sports.
- College basketball needs `groups=50` and college football `groups=80`.
- Its broadcaster names looked American in the answers read, so the user's guide must say which channel has the match.

## Matching against a real playlist

`tv` and `sport` ran unchanged on one real playlist (about 20,000 channels) and its guide (about 637,000 programmes in the hours kept), with 475 ESPN matches from 20 to 22 December 2026. The guide loads in 2.1 seconds.

- The Big Bash, NBL and NBA matches looked at landed on plausible channels. No stream was opened.
- Some playlists carry ESPN's match number in `tvg-id` (`teamarr-event-<number>`). All 243 numbers in this one exist at ESPN. That join is exact and should come first.
- Those numbers also test the name matching. Of 452 tagged channels in the period, names alone found 214 and missed 238. They also put 15 on a wrong match.

To fix in `sport`:

1. 235 of the 238 misses are women's matches. The league says "women" and the channel name does not, so the match is refused.
2. Most of the wrong ones are college teams whose short names or nicknames overlap ("Eagles", "Broncos", "Texas" in "Texas A&M"). A nickname needs its league beside it.
3. A big match is on hundreds of channels (620 for one, mostly local NBC stations). Group channels that share a guide, and rank them by the user's country.
4. It takes about 0.1 seconds per match. Cut channel names and programmes into words once, not for every match.

## Risk

ESPN offers no public agreement for this data, and Disney's terms bar automated access and limit use to personal, noncommercial purposes. It can change or stop without notice. Keep the source replaceable, fetch from each user's own machine, cache, and ask rarely.

## Not tested

- NRL, AFL and Super Rugby matches against a guide: they are out of season and the guide has none.
- Live scores while a match is on.
- ESPN's limits on how often it may be asked.
