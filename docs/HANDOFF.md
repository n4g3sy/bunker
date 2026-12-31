# Handoff

Where Bunker stood on 2026-12-31, for whoever picks it up next. Everything here is a proposal unless it says otherwise.

## What Bunker is

A native Linux app, mostly Rust, that plays films and series from a [Silo](https://github.com/Silo-Server/silo-server) server and live TV from the user's own playlists, with a programme guide and a sports section that finds which channel shows a match. Arch Linux first.

## Done

| Part | State |
|:--|:--|
| The app of [Rushes](https://github.com/Xeriioo/rushes) | Imported with its history at `929e0d0` and renamed. Its icon stays until Bunker's is chosen. Its tests that need a graphics card or a Silo server have not been run |
| `crates/tv` | Reads M3U playlists and XMLTV guides, and pairs channels with guides. Tells stations from headings and from event channels without an event |
| `crates/feeds` | Playlists from a link or a file, Xtream logins, guides from a link or a file. Keeps the last good copy in SQLite. A large real playlist and guide load in 3.5 s with 29 MB of memory at most, and 98 % of the channels find their guide. Links and Xtream were tried against an invented server only. `feeds::espn` fetches matches, and does not keep them yet |
| `crates/sport` | Given a match and the channels, says which show it, how sure it is and why, with channels that show the same thing put together. How well it does is in `docs/match-data.md` |
| `crates/app/src/live` | Live TV in the new look: add a playlist or an Xtream login, groups, search by channel or programme, and one channel at a time in the player, which comes back by itself when a stream drops. No favourites, no full guide and no multiview yet |
| `docs/design` | First design: seven screens, a brand board and three logo options. **Not approved. The owner wants the UI redone** |
| `brand/src/build.py` | Draft that draws logo option A, a README header and buttons. The logo is not chosen and its pictures were never reviewed |

Not started: the README, the final logo files, Bunker's own interface.

Check the code with `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`.

## Proposed structure

Rushes (MIT, keep its licence and credits) is imported with its history, so its fixes can still be merged: `git fetch https://github.com/Xeriioo/rushes main && git merge FETCH_HEAD`. Merge pull requests that carry its commits with a merge commit, never a squash. Keep its lower crates close to upstream and put Bunker's interface in crates of its own.

| Crate | From | Job |
|:--|:--|:--|
| `silo`, `library`, `artwork`, `pc` | Rushes | Server client, local copy of the catalogue, pictures, local files |
| `player`, `stage` | Rushes | mpv, and its frames inside the window without leaving the graphics card |
| `tv`, `sport` | Here | Playlists, guides, matching. No network, no window |
| `feeds` | Here | Downloads playlists and guides and keeps them in SQLite. Fetches fixtures |
| `ui`, `app` | New look on Rushes' parts | GPUI interface |

Live channels come from two places behind one interface: the user's own M3U and XMLTV, played directly, and Silo's own TV API (`docs/tv-api.md` in its repository), if the server has it switched on.

## Order of work

1. Design approved by the owner, before any interface code.
2. Import Rushes, rename it, run it on the owner's machine.
3. `feeds`, then a playable channel list.
4. The guide.
5. Fixtures, then the sports section.
6. Title pages with trailers inside the app.
7. Arch package and README.

## Found on the way

- **mpv 0.38 or later** is needed to play anything: the player asks for what older ones refuse. Ubuntu 24.04 has 0.37, where the playback tests fail.
- **Try your own files** with `cargo run --release -p feeds --example import -- list.m3u guide.xml.gz 2026-12-21T09:00:00Z`. It prints numbers only, and the last argument is the time to pretend it is.
- **The database of `feeds` holds logins**, because addresses of streams do. Only its owner can read the file. Playlists can also carry the login in a line of their own.
- **Accounts limit how many streams play at once.** `xtream::Account::streams` says how many, when the provider does.

- **Trailers.** Silo gives a site and a key (`videos[].site`, `site_key`), usually YouTube. Rushes opens them in a browser. To play them inside the app, resolve the address with `yt-dlp` in a separate process. Keep it switched off inside mpv, as Rushes does.
- **Rushes refuses** stream addresses other than `http`, `https` and files. Playlists with `rtp`, `udp` or `rtsp` need that list widened on purpose.
- **Rushes needs** Wayland and Vulkan. Its author has not tried NVIDIA. HDR is shown as SDR.
- **Addresses in playlists hold passwords.** `tv::playlist::Address` never prints itself. Keep it that way in logs, mpv's included.
- **Fixtures come from ESPN's unofficial scoreboard.** What it covers and the risk are in `docs/match-data.md`.
- **TVLok's guide was not seen** either: the network blocked it. The sports design comes from the owner's description and its store listing.
- **Silo's name and logo are trademarks.** Its colours and three-bar motif may be used. The logo must be a different shape, and "Silo" may only describe what Bunker works with. See its `TRADEMARK.md`.

## The first design, in short

A silo goes up, a bunker goes down: three floors, one Silo colour each. Library is blue `#0034FB`, Live TV red `#F50B4F`, Sport orange `#FA7604`, on dark navy `#080D2B`, set in Archivo. `docs/design/*.dc.html` are the sources of a design canvas. Their pictures live in that canvas, so they are missing when a file is opened by itself. Fixtures, scores and channels in them are invented. The film art is from the [Blender open films](https://studio.blender.org/films/), CC BY.
