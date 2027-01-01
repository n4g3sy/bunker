# Bunker design

One picture, one drawer. The film fills the window; everything else lives in a drawer that rises, sinks or leaves.

Home, movies, shows and live TV have the new design instead: a menu on the left, pages that scroll, and the colours of `crates/ui/src/night.rs`. The other pages will follow.

## Rules

- The film is always the bottom layer. Never design video on top of UI.
- One state object; every position, size and opacity is a spring whose goal is derived from it. Any motion can be interrupted and turned back.
- An object that continues to exist travels: poster to title page, still to full picture. It is never faded out and redrawn elsewhere.
- Controls over the picture sit on solid surfaces. No blur, no glass.
- The only gradient is the shade that keeps the title readable on the picture.
- Selection is brightness. There is no accent colour.
- Leaving a page always goes back to the picture.
- A profile is a frame of the last film watched.

**Banned:** spec badges on artwork (resolution and HDR are text, in Details and in the player's image panel), explanatory sentences, decorative status words, letter avatars, pills, emoji, sparkles, glows, card grids for their own sake, small-caps labels, placeholder marketing text. Sober does not mean empty: the life comes from the film, the motion and the artwork.

## Measures (1440 × 900 reference)

| | |
|---|---|
| Content column | x 100 to 1400 |
| Drawer top | 668 at rest, 148 open, 300 in settings, off-screen while playing |
| Rail | 60 wide, 200 on hover |
| Poster in the row | 132 × 198 at 0.95, focused 1.27, neighbours 1.05, bottom edge at 882, gap 14 |
| Wall | 9 columns, 146 pitch, 250 rows, focused 1.06 |
| Scene card | 212 × 119, pitch 226; cast card pitch 222 |
| Radii | drawer 24, panels 18 to 22, cards 12 to 14, posters 10, buttons 12 |
| Type | Geist. Title 54/600, page 24/600, section 18/600, text 15, caption 13.5. Geist Mono for times and file names |

Wider windows: the content column grows, the wall gains columns, sizes stay. Taller windows: the drawer keeps its height at rest, the picture takes the rest.

Fonts: Geist and Geist Mono (OFL). The files are in `crates/ui/fonts`.

## Springs

Stiffness and damping **ratio** (mass 1). GPUI's `SpringConfig` takes the damping coefficient: `damping = 2 × ratio × sqrt(stiffness)`.

| | |
|---|---|
| Picture | 120, 0.95; on launch 38, 1.0 |
| Still that becomes the picture | 85, 0.92 |
| Title block | 170, 0.88 |
| Drawer | 190, 0.82 |
| Posters | 210 minus 3 per index, at least 120, 0.8 |
| Scenes | 200 minus 9 per index, 0.8 |
| Rail | 300, 0.76 |
| Menus and panels that open, switches, segmented control | 320, 0.8, from 8 to 12 px away; opacity 1500, 1.0 |
| Opacities | 320, 1.0 |
| Player controls that leave | 90, 1.0 |
| Picture held down | 900, 1.0, to 0.97 |
| Settings highlight | 300, 0.72 |

Reduced motion: what moves is at its goal at once, what fades keeps a short fade. The setting of the app or the one of the desktop is enough, through the XDG portal (`org.freedesktop.appearance`, `reduced-motion`).

What the keyboard asks for many times a minute does not move: the search is there with its key, and its mark jumps from line to line.

Things that came in once do not come in again: the parts of a title page settle one after the other, 40 ms apart and 280 ms each, but not when one comes back to it.

Dragging: the object follows the pointer exactly, the release gives its velocity to the spring. Past a limit, 35 % resistance. The drawer opens beyond 110 px or 0.5 px/ms.

Delays that matter: 110 ms before hover moves the focus, 900 ms before the film starts behind the page, 20 s before idle.

## Colours

| | Dark | Light |
|---|---|---|
| Background, drawer | `#111111` | `#f3f3f3` |
| Panel | `#191919` | `#fafafa` |
| Raised | `#212121` | `#ffffff` |
| Tile | `#2c2c2c` | `#ececec` |
| Line | `#2c2c2c` | `#e2e2e2` |
| Text | `#ececec` | `#191919` |
| Muted text | `#9b9b9b` | `#6b6b6b` |
| Primary button | `#ececec` on `#141414` text | `#1c1c1c` on `#fafafa` text |

Over the picture and in the player, text and controls are always the dark theme's.

## Screens

| Screen | What to notice |
|---|---|
| Title bar | Only where the desktop draws none, as on GNOME. 36 high, with the buttons the desktop asks for, on its side. A step lighter than the page, on which it drops a soft shadow. It moves the window, a double click maximises it, and the edges size it. Gone in full screen |
| Home | The film that came last, large, with Play, Details and the watchlist. Next to it, what is on now: the channels watched last, then the first of the playlist. Under them, what is under way and what came last |
| Live TV | Channels as cards or as a guide, by group, with the ones that have a star first. An eye hides a channel or a whole group. The one above the groups opens the window where all of a playlist is chosen: groups, single channels, and rules for copies, for channels without a guide and for new groups. What is behind it follows at once. Groups, channels and favourites are dragged into another order, in any of these places, and the others make room; a refresh keeps it, Ctrl+Z takes it back and Reset order returns to the one of the playlist. In the guide a click tells what a programme is, two play it, and the red line is now |
| Multiview | Two to four channels, in seven layouts that keep the shape of a picture. A blue edge marks the one that is heard: a click gives the sound to another, a double click fills the screen. Channels are picked or dragged from the left, and windows change places when one is dragged onto another, by springs. On the Sport page the matches of today are on the left instead, each with its best channel and the others one press away. It asks how many streams the provider allows before it opens any, and a layout with more windows raises that number |
| Sport | A score that changes during a match rolls to the new one, and its team is lit for a second. Never when scores are hidden |
| Movies, shows | All the posters, narrowed by genre, by decade and to what was not watched, in four orders |
| Films, series | Rows and genres first. The wall of all the titles is one click away. Filtering rearranges the posters by springs, they do not blink |
| Collections | Large names. Pointing at one gathers its posters |
| Title | The poster travelled here from the page, and goes back to it. Scenes, cast, details in the drawer. A scene grows into the picture. A season that is not on Silo can be requested there |
| Requests | Choosing a title dims the others and shows its seasons. A request that is sent says so in green for a second, then its card closes. Seasons already there are listed but disabled |
| This PC | Files, unknown titles to match by hand, offline copies |
| Settings | Subtitle settings change a live line on the film |
| Search | `Ctrl+K` or just type. The picture follows the selection |
| First launch, profiles | One panel that resizes from step to step |
| Silo down | One line top right, posters that are not on the PC are dimmed, everything else works |
| Player | Dragging the line opens a fan of images around the position. The scenes shrink the film, which keeps playing |
| Film in a corner | 320 wide, bottom right, 20 from the edges, with a bar of 48 under it. The same spring takes it there and back |
| End of film | Credits shrink to the left, the next film appears on the right |
| Calendar, history | One line of posters or images, cut by day: a rule and the date above the first of each day. Today is the only bright rule |
| Idle | Everything leaves, only the film stays |

The keyboard shows where it is by a ring of 2 in the secondary text colour, taken from the margins so that nothing moves. It only shows after a key, never after a click. What only appears under the pointer appears under the keyboard too.

Artwork that is loading shows its thumbhash. An empty section is not shown. An error is one line where the content would be, with the action that fixes it.
