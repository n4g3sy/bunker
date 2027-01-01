# Code from others

| Where | From | Licence | What we changed |
|---|---|---|---|
| Everything but `crates/tv`, `crates/sport`, `crates/feeds`, `brand` and the app icon | [Rushes](https://github.com/Xeriioo/rushes) by Xeriioo, from commit `929e0d0`, with its history | MIT (`LICENSE`) | Its name, so that both can be installed side by side. The rest of this table is what Rushes itself took from others |
| `brand/src/fonts` | [Hanken Grotesk](https://github.com/marcologous/hanken-grotesk) | OFL-1.1 (`brand/src/fonts/HankenGrotesk-OFL.txt`) | Compressed as WOFF2 |
| `brand/screens` | Posters and stills of the open movies of [Blender Studio](https://studio.blender.org/films/) | CC-BY | Resized, inside screenshots of the interface |
| `vendor/gpui`, `vendor/gpui_renderer_wgpu` | [zed-industries/gpui](https://github.com/zed-industries/gpui) 0.3.0, as published on crates.io | Apache-2.0 (`vendor/LICENSE-APACHE`) | dma-buf surfaces on Linux: see `docs/video.md` and the commit that follows the import; `Window::set_zoom`; `Window::with_exact_paint`, and smooth edges for rounded images between two pixels; a motion that goes nowhere no longer hides the keyboard focus; `Window::image_uploader` sends the pixels of an image to the graphics card from another thread, and `Window::set_inactive_image_bytes` leaves the app in charge of what is kept |
| `vendor/gpui_platform_linux` | [zed-industries/gpui](https://github.com/zed-industries/gpui) 0.3.0, as published on crates.io | Apache-2.0 (`vendor/LICENSE-APACHE`) | For Picture in Picture: `Window::set_layer_place` moves and resizes a layer-shell window, `Window::pointer_travel` says how far the pointer went while it does, and the place and size of a display come from `xdg_output` |
| `crates/player`, `crates/stage` | Osmose, an earlier app by the same author. The GBM producer follows [vegidio/player-rs](https://github.com/vegidio/player-rs) | Apache-2.0 for player-rs | Rewritten for this app's API |
| `crates/app/src/desktop.rs` | Osmose, by the same author | | One state sent instead of events |
| `crates/ui/src/input.rs` | The `input` example of [zed-industries/gpui](https://github.com/zed-industries/gpui) | Apache-2.0 | The start of our text field |
| `crates/ui/fonts` | [Geist](https://github.com/vercel/geist-font) by Vercel and basement.studio | OFL-1.1 (`crates/ui/fonts/OFL.txt`) | `Geist-T*`: tighter advance widths, made by `scripts/tight-fonts.py`, because GPUI has no letter spacing |
| `crates/ui/fonts` | [Atkinson Hyperlegible Next](https://github.com/googlefonts/atkinson-hyperlegible-next) by the Braille Institute, [Noto Serif](https://github.com/notofonts/latin-greek-cyrillic) | OFL-1.1 (`crates/ui/fonts/OFL.txt`) | For subtitles |
| `crates/ui/icons` | [Lucide](https://lucide.dev), adapted | ISC | Sizes and strokes |
| `crates/ui/icons/tmdb.svg` | The logo of [TMDB](https://www.themoviedb.org/about/logos-attribution), a trademark of TMDB | Used under their attribution rules | Drawn in one of its approved colours |
| `crates/app/assets/welcome.jpg` | A frame of [Tears of Steel](https://mango.blender.org), (CC) Blender Foundation | CC-BY-3.0 | One frame, compressed again |
| `docs/img` | Captures of the app with the open movies of the [Blender Foundation](https://www.blender.org/about/) and [Blender Studio](https://studio.blender.org/remixing/): Sintel, Tears of Steel, Sprite Fright, Cosmos Laundromat, Charge, Spring, Wing It!, Big Buck Bunny, Elephants Dream | CC-BY | Posters, logos and stills, inside the interface |

Compiled in: the crates of `Cargo.lock`, each under its own licence. [libmpv2](https://crates.io/crates/libmpv2) and libmpv2-sys are under LGPL-2.1.

Linked at run time: libmpv, under GPL-2.0-or-later unless it was built without its GPL parts. A package that carries such a copy, like the Flatpak, is under the GPL as a whole.
