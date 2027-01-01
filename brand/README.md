# Style guide

Dark, flat and quiet. White does the talking, and colour only means something.

## Logo

<picture><source media="(prefers-color-scheme: dark)" srcset="logo/bunker-mark-white.svg"><img src="logo/bunker-mark-dark.svg" width="96" alt="The Bunker logo: a solid B with stairs going down inside it"></picture>

A solid B with stairs going down inside it. The name beside it is "Bunker" in Hanken Grotesk Bold, slightly tight (-0.03 em).

| File in [`logo/`](logo) | Use it for |
|:--|:--|
| `bunker-mark-white.svg` | Dark backgrounds |
| `bunker-mark-dark.svg` | Light backgrounds |
| `bunker-app-icon.svg` and the PNGs | App launchers and anywhere that needs a filled square |

Keep it one flat colour. Don't add a gradient, an outline or a shadow, and don't fill the stairs. Silo's logo is a trademark, so never combine the two or copy its shape.

## Colours

| Colour | Dark | Light | Use it for |
|:--|:--|:--|:--|
| Page | `#111214` | `#F4F5F6` | The ground |
| Card | `#191A1D` | `#FFFFFF` | Anything grouped on the page |
| Text | `#F4F5F6` | `#111214` | Names and headings |
| Quiet text | `#B0B1B7` | `#55575F` | Details |
| Blue | `#3560FF` | `#3560FF` | Films and series. In the app, what is selected |
| Red | `#F50B4F` | `#D90845` | Live TV. In the app, only what is live now |
| Orange | `#FF9A45` | `#E8721A` | Sport. In the app, favourites and warnings |

## Banners

The header is the staircase from the logo, one step for each part of the app. A ball comes down again and again, and each step lights as it lands and fades behind it. Every section's banner has its step's colour on the left and one small movement on the right.

People who turn motion off see a finished, still picture. The files are SVG, so there are no video or GIF files to load.

To change them, edit [`src/build.py`](src/build.py) and run:

```bash
pip install fonttools brotli uharfbuzz
python3 brand/src/build.py
```

[`social-preview.png`](social-preview.png) is a 1280 x 640 picture of `social-preview.svg`. It shows when the repository's link is shared, once it is uploaded in the repository's settings on GitHub.

## Pictures of the app

The [pictures](screens) are screenshots of the app, connected to a demo server and an invented playlist. Films are shown with stills from Blender open movies, and the matches are drawn. They are 1600 px wide in a table and 2000 px on their own. Never show:

- real channel, league or team logos, which are other people's trademarks
- a real playlist, guide or server address
- films other than openly licensed ones, such as Blender's
