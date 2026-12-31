# Talking to Silo

Source of truth: the [server](https://github.com/Silo-Server/silo-server), read at the end of December 2026. Paths below are those of its repository.

| | |
|---|---|
| Contract | `contracts/api/v2/openapi.json`: OpenAPI 3.1, 1,038 paths, 1,835 schemas |
| Playback | `docs/architecture/playback-protocol-v3.md` (normative, written for third-party clients), JSON schemas in `docs/design/schemas/playback-v3/`, golden fixtures in `internal/playback/testdata/protocol_v3/` |
| Guides | `docs/{auth,catalog,playback,progress,realtime,downloads,settings}-api.md`, `docs/architecture/{device-login,media-requests,trickplay}.md` |

These files are long. Search them, read the section you need.

## Client

Write the types by hand, only for the operations in use, with unknown fields ignored and optional fields optional. Generating 1,835 schemas would cost minutes of compilation for nothing. `cargo xtask contract` checks every operation and field we use against the specification, so that a change on Silo's side is caught by a test.

Base path `/api/v2`. Bearer token, plus `X-Profile-Id` (and `X-Profile-Token` for a profile with a PIN). Errors are problem documents: branch on status and type, never on the text. Honour `Retry-After`.

| Screen | Operations |
|---|---|
| First launch | `GET /system/info`, `GET /auth/device/capability`, `POST /auth/device/start`, `poll`, `cancel`; `POST /auth/login`; `POST /auth/refresh` |
| Profiles | `GET /profiles`, `POST /profiles/{id}/verify-pin` |
| Home | `GET /home/sections`, `GET /progress`, `GET /requests/mine`, `GET /calendar` |
| Calendar, history | `GET /calendar`, `GET /history`, `GET /progress` |
| Walls, search | `GET /catalog`, `POST /catalog/query`, `GET /user/libraries` |
| Title | `GET /catalog/items/{id}`, `/episodes`, `/versions`, `/request-state`, `GET /catalog/series/{id}/seasons`, `GET /catalog/people/{id}` |
| Marks | `/watchlist/{id}`, `/favorites/{id}`, `/watched/{id}` |
| Player | `GET /watch/{id}`, `/watch/{id}/trickplay`, `/markers/files/{id}`; `GET /playback/capabilities`, `POST /playback/start`, `/{session}/progress`, `/{session}/replan`, `DELETE /playback/{session}`, `POST /playback/route-events`; `/subtitles/*` |
| Collections | `/collections`, `/catalog/box-sets`, `/library/{id}/collections` |
| Requests | `GET /requests/search`, `/requests/discover`, `/requests/detail/{type}/{tmdb}`, `POST /requests` |
| Offline | `/downloads`, `/downloads/{id}/file`, `/manifest`, `/subtitles`, `POST /sync/progress` |
| Live updates | `POST /events/ws-ticket`, `GET /events/ws` |
| Together | `GET /watch-together/capabilities`, `POST /watch-together/rooms`, `/watch-together/join`; `GET`, `DELETE /watch-together/rooms/{id}` and its `/staged-selection`, `/playback/start`, `/playback/stop`, `/policy`, `/source-fallback`, `/ws-ticket`, `/ws` |

## Things to know

- **Device sign-in.** Show the 8 digits as `4821 7730`, open `verification_uri_complete` in the browser, poll at the given interval, follow `expires_at` from the poll answers. Cancel the request when the user leaves. A server may also have SSO: the browser handles it.
- **Playback.** The client states what it can do, the server decides. `POST /playback/start` answers 201 even when it refuses to play: read `outcome`. Store and echo `plan_attempt_key`, never parse it. Every body carries `protocol_version: 3` and the `installation_id` from the capabilities. Capabilities must be measured (VA-API profiles, mpv's decoders), not copied from an example.
- **Progress** has an increasing `sequence`. Save the position locally first, then send.
- **Media URLs** may carry a signed reference, and tokens go in headers: neither may reach the logs, mpv's included.
- **Events socket.** A ticket is valid 30 seconds for one connection, passed as a WebSocket subprotocol, never in the URL. The connection ends after 5 minutes at most: get a new ticket and reconnect. The close code says what to do.
- **Trickplay** is off by default per library, one image every 10 seconds by default, 300 px wide. Good for the scrub fan and for the scene cards; fade to the real frame when a card grows to full size. It is asked per file (`file_id`, required), for a version whose `trickplay_available` is true; `404` or empty means no scenes tab. A server without public storage makes none.
- **Conversions.** A video codec the machine lacks gives HLS that can be seeked anywhere (2 s segments). An audio codec it lacks gives a progressive remux that starts where asked and cannot seek: a jump is a new plan. Read the timeline, never assume.
- **mpv in that HLS** sometimes opens 2 s late (30 shows 32), though the server's segments are right. `--hr-seek-demuxer-offset=2` makes it exact, but below 2 s the same option shows second 4: set it only for a position of 2 s or more. `Player::load` does. Tried at load only, not on a seek during playback.
- **Sessions.** The same attempt id gives the same session. After `DELETE`, a report is `404` and the stream `410`; ended by an admin, a report is `410 playback_session_ended` and the stop says the position was dropped.
- **Watched again.** A watched film stopped in the middle is `completed: true` with a position.
- **Episodes** are listed per season only: the identifier of a series gives `404`.
- **Requests can be switched off** by the admin: `/requests/mine` then answers `409 capability_disabled`.
- **Requests.** `RequestMediaDetail.seasons[]` gives `availability` and `requested` per season; `POST /requests` takes `seasons: [n]`. `RequestDownload` has `percent`, `phase` and `estimated_completion_at`: this is the progress shown on the home screen. Bunker offers the missing seasons of a series already in the library.
- **Badges.** Bunker draws none: `badges`, `custom_overlays` and `overlay_summary` are ignored.
- **Limits.** `/requests/mine` gives 50 lines per page at most, the other lists 200. `/calendar` refuses more than 30 days, both ends included.
- **Calendar.** Days are cut in `timezone` (IANA name, UTC without it). `local_air_date` is the day to show. `air_at` is there only when the zone of the channel is known, and gives the local time; otherwise there is only `air_time`, as announced. Kinds are `movie`, `episode` and `season_premiere`; for a film `badges` says `digital` or `physical`.
- **History.** `/history` gives one card per title, at its last play: an episode comes as the card of its series, with the episode in `watch.media_item_id`. 50 per page, 200 at most. The server cuts pages before it removes the repeats, so a page can be short or empty while a cursor remains. The number, name and time of each episode come from `/progress`.
- **Numbers.** File identifiers are strings. `/progress` counts in `position_seconds`, `/sync/progress` in `position_ms`. A version in the catalog has `duration` and markers as `{start, end}`, `/watch` has `duration_seconds` and `{start_seconds, end_seconds}`.
- **PIN.** A wrong one answers 200 with `valid: false`.
- **Collections.** `/collections/{id}/items` gives identifiers and titles, no card. `/catalog/box-sets` is only a search: `q` is required.
- **A request whose title was deleted stays `processing` for good**: its `status` is `completed`, and the title is not in the library. Nothing in the API removes it, and it does not block a new one. Bunker stops showing it after 12 hours (`asked.rs`).
- **Requests move without an event**: read `/requests/mine` again. The socket only announces approval and arrival. A series with missing seasons says `available`: read `seasons[]`.
- **Without the socket** (a proxy that refuses it), the app reads everything again every five minutes.

## Watching together

Read in the server source at `5508fa163` (`internal/watchtogether`, `internal/apiv2/watch_together_*.go`). The client is `crates/silo/src/together.rs`, the logic that follows a room `crates/app/src/together.rs`.

- **Offered or not.** `state: available`, `allowed` and `socket_protocol: silo.room.v2`, or nothing is shown. Without `staged_selection` this profile can join, not host.
- **Opening** takes a `room_id` made by the client: asking twice gives the same room. The film is staged in the lobby, then started. `PUT …/selection` starts at once, from 0: not used.
- **Proof.** Room answers carry `room_access_token`, sent back in `X-Room-Token` and renewed at each read. It opens the room like a password: never in a log. What the host does only needs their identity.
- **Invitation.** 8 characters without `0 1 I O`, or `invite_path`, given to the host only: the link is the origin of the server followed by it. The contract lists `429` for joining; no limit of its own was found in the source.
- **`resume_position_seconds` is the place of this party**, not the one of its host. A new party starts at 0: Bunker starts, then asks a seek to where its host was.
- **Socket.** Ticket and version go in the subprotocols, `silo.room.v2, silo.ticket.<ticket>`. Closed with 4001 or 4003: new ticket at once. 4002: renew the session first. Otherwise wait 0.5, 1, 2, then 5 s. A ticket refused with 403, 404 or 409, `connection_replaced` and `room_closed` are final. Identifiers are strings over HTTP and numbers on the socket.
- **Closing the socket leaves the room.** A host away for more than 2 minutes ends it. Nothing says that a member closed the film but stayed: the others still see them watching.
- **The anchor of a snapshot is already where the film is** at the time of the answer. `anchor_updated_at` next to it is when the anchor was set: adding the time since then counts it twice.
- **Orders have a date**, `execute_at` on the server clock, 0.5 to 2 s ahead, and the position is the one of that moment. The offset of the clock comes from the ping with the shortest trip. It is counted on a clock that stops while the PC sleeps: when it parts from the time of day by more than a second, Bunker forgets the offset and asks again before it says where it is.
- **Starting.** Each member attaches its playback session and gets a `pause` in the state `waiting`; `ready` must name that command. The server waits 10 s for the late ones, then goes on.
- **Play and pause carry a place**, which becomes the one of the room. While a seek is under way it has to be where the seek goes, or everyone goes back.
- **Stalls.** `buffering` stops everyone, once per member in 5 minutes and once a minute for the room. After that the late one is left behind and gets a `seek` to catch up.
- **The host's reports move the room** when they are more than 10 s off or say another pause: never report a film that is still being moved. A host who comes back is treated as a guest until they are in step.
- **`selection_revision`** changes when a film starts or stops, not when it is staged.
- **The end** is the report of a player that stopped less than 2 s before the end, or the clock of the room more than a second past it. A pause that somebody asked for never ends the film. The room goes back to its lobby. The next episode is staged there and waits for the host. Without `preparation` in `party_features` there is no countdown.
- **Drift** (Bunker): nothing under 0.4 s; from there to 5 s the speed changes by 1 to 4 % until 0.1 s; beyond, a jump. A stream that is a conversion is made again at each jump, so those are spaced, from 10 to 60 s, also when the server orders the jump because we are late.
- **What is kept** (Bunker). The server marks a film as watched past 90 %, for good, whoever took it there. So a place of a shared film is kept, here and there, only after 10 s played without a jump. Until then the reports and the stop say 0: a position of 0 writes nothing, neither place nor history. The end of the film counts.
- **What stops everyone** (Bunker) is what the host does: the panel, or the cross of the film. A stream that fails, a file of this PC or the stop key of a headset only close the film here.
- **Not used**: votes, suggestions, history of the party.

## The silent preview

Behind the home screen, the focused film runs without sound. With a Silo title this opens a playback session, which can start a transcode, count as a stream and touch the history. So:

- Local copy available: always use it.
- Silo: only after 900 ms on the title, only if the plan is `original_http`. `Attempt::preview` to open, never `report` or `stop`, `discard` when leaving. If the plan needs a transcode or a remux, `discard` at once (the conversion may already have started) and stay on the still image.
- A preview cannot become the film: its session saves nothing. The film starts where it was left, not where the preview is: the user asked for it.
- Off on battery, on a metered connection, when the window is not visible, and with reduced motion.

Proved on the real server (`crates/silo/tests/real_server.rs`): a preview leaves no progress, history, continue watching, watched mark, recap time or open session. What makes it so is `progress_persistence: "client"` at start. `DELETE` alone is not enough: with the default persistence the server saves the start position (from 5% of the film) and a history entry, without any report.

What remains: the server's **admin** playback log gets one line per preview (profile, title, address, zero seconds played), and the session counts as a running stream while it is open. Not tried: an app that dies before the `DELETE`.

## Testing

1. **`mock-silo`**, everyday work: `mock-silo --port 4300`, then the app with `BUNKER_MOCK=1`. Account `demo`, `demo-password`, PIN 1234 for the profile that has one. `POST /mock/{offline,slow,fail,approve,expire-tokens,playback,events/close}` change how it behaves, `GET /mock/{log,state}` say what it received. `POST /mock/room?do=…` plays a second member, Noé, in the only room: `join`, `leave`, `play`, `pause`, `seek&at=<s>`, `stall`, `recover`; or acts on the room: `start`, `stop`, `guests` (everything allowed), `cut` and `renew` (the socket), `close`. `do=foreign&id=<title>` opens a room of Noé's and gives its code. `POST /mock/request?title=…&outcome=failed` (or `declined`) ends a request badly. Fixtures written from the contract and from the golden files. No real library in git: use invented titles and the Blender films.
2. **The real server in GitHub Actions** (`.github/workflows/silo.yml`): `ghcr.io/silo-server/silo-server:latest`, an all-in-one image, with `crates/silo/tests/real_server.rs`. It runs on pull requests that touch `crates/silo`, `crates/mock-silo` or the workflow, every week and on demand. The tests are ignored elsewhere: they need `SILO_TEST_URL` (loopback only), `SILO_TEST_MEDIA` and `SILO_TEST_PASSWORD`, and make their own films, whose picture says which second it shows.
