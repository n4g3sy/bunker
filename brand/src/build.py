"""Draws the README's banners and buttons, for dark and light pages. Letters become shapes,
because GitHub does not load fonts inside pictures.

    pip install fonttools brotli uharfbuzz
    python3 brand/src/build.py
"""

import io
import re
from pathlib import Path

import uharfbuzz as hb
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

BRAND = Path(__file__).resolve().parent.parent
MARK = re.search(r' d="([^"]+)"', (BRAND / "logo/bunker-mark-white.svg").read_text())[1]
THEMES = {
    "night": dict(page="#111214", card="#191A1D", raised="#26272B", line="#303136", text="#F4F5F6", quiet="#B0B1B7",
                  blue="#3560FF", red="#F50B4F", orange="#FF9A45",
                  blue_wash="#1A2349", red_wash="#3A1622", orange_wash="#3B2817"),
    "day": dict(page="#F4F5F6", card="#FFFFFF", raised="#E3E4E8", line="#D3D5DA", text="#111214", quiet="#55575F",
                blue="#3560FF", red="#D90845", orange="#E8721A",
                blue_wash="#DDE4FF", red_wash="#FFDCE5", orange_wash="#FFE6D1"),
}


def num(value):
    return f"{value:.2f}".rstrip("0").rstrip(".")


class Face:
    """Hanken Grotesk at one weight."""

    def __init__(self, wght):
        font = TTFont(BRAND / "src/fonts/HankenGrotesk.woff2")
        font = instantiateVariableFont(font, {"wght": wght})
        font.flavor = None
        data = io.BytesIO()
        font.save(data)
        self.glyphs, self.order = font.getGlyphSet(), font.getGlyphOrder()
        self.em = font["head"].unitsPerEm
        self.hb = hb.Font(hb.Face(data.getvalue()))

    def draw(self, text, size, x, y, fill, tracking=0.0):
        """The text as one path, with its baseline at y. Returns the path and its width."""
        buf = hb.Buffer()
        buf.add_str(text)
        buf.guess_segment_properties()
        hb.shape(self.hb, buf)
        k = size / self.em
        step = tracking * self.em
        width = (sum(p.x_advance + step for p in buf.glyph_positions) - step) * k
        at = x
        pen = SVGPathPen(self.glyphs, ntos=num)
        for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
            move = (k, 0, 0, -k, at + pos.x_offset * k, y - pos.y_offset * k)
            self.glyphs[self.order[info.codepoint]].draw(TransformPen(pen, move))
            at += (pos.x_advance + step) * k
        return f'<path fill="{fill}" d="{pen.getCommands()}"/>', width


BOLD, SEMI, BODY = Face(700), Face(600), Face(500)


def rect(x, y, w, h, r, fill, more=""):
    return f'<rect x="{num(x)}" y="{num(y)}" width="{num(w)}" height="{num(h)}" rx="{r}" fill="{fill}" {more}/>'


def frames(name, stops):
    """Keyframes from (percent, declarations) pairs."""
    return f"@keyframes {name}{{" + "".join(f"{num(p)}%{{{d}}}" for p, d in stops) + "}"


def panel(theme, w, h, label, body, motion=""):
    """A rounded panel. Without its motion the picture is complete, for people who turn motion off."""
    style = f"<style>@media (prefers-reduced-motion:no-preference){{{motion}}}</style>" if motion else ""
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" '
        f'role="img" aria-label="{label}">{style}<clipPath id="p"><rect width="{w}" height="{h}" rx="20"/></clipPath>'
        f'<g clip-path="url(#p)"><rect width="{w}" height="{h}" fill="{theme["page"]}"/>{body}</g>'
        f'<rect x=".5" y=".5" width="{w - 1}" height="{h - 1}" rx="19.500" fill="none" stroke="{theme["line"]}"/></svg>\n'
    )


# The stairs from the logo, one step for each part of the app. A ball comes down, and each step
# lights as it lands and fades behind it. The next ball drops in as the last one leaves.
LOOP = 4.0
STEPS = [(700, 112, "blue", "Films"), (890, 194, "red", "Live TV"), (1080, 276, "orange", "Sport")]
BALL = 15
LANDS = [0.7, 1.65, 2.6]


def ball_path():
    lands = [(0, 745, -30)]
    lands += [(t, x, y - BALL) for t, x, (_, y, _, _) in zip(LANDS, (795, 985, 1175), STEPS)]
    lands.append((3.55, 1365, 330))
    stops = []
    for i, ((t0, x0, y0), (t1, x1, y1)) in enumerate(zip(lands, lands[1:])):
        rise = 0 if i == 0 else 74
        # Height is a parabola through both landings with its top `rise` above the first.
        a = (y1 - y0) + 2 * rise + 2 * (rise * rise + rise * (y1 - y0)) ** 0.5
        b = (y1 - y0) - a
        for n in range(17):
            s = n / 16
            stops.append((round((t0 + (t1 - t0) * s) / LOOP * 100, 2),
                          f"transform:translate({num(x0 + (x1 - x0) * s)}px,{num(y0 + b * s + a * s * s)}px)"))
    stops.append((100, "transform:translate(1365px,330px)"))
    return frames("ball", sorted(dict(stops).items()))


def glow(name, land):
    """On at the landing, off again before the next one. Runs across the end of the loop."""
    def level(t):
        t = (t - land) % LOOP
        return min(t / 0.08, 1) if t < 1.9 else max(0, 1 - (t - 1.9) / 1.2)
    times = {0, LOOP} | {(land + d) % LOOP for d in (0, 0.08, 1.9, 3.1)}
    return frames(name, [(t / LOOP * 100, f"opacity:{num(level(t % LOOP))}") for t in sorted(times)])


def header(theme):
    body, motion = "", ball_path() + f".ball{{r:{BALL}px;animation:ball {LOOP}s linear infinite}}"
    for i, (x, y, color, label) in enumerate(STEPS):
        w = 1280 - x
        lit = rect(x, y, w, 360 - y, 0, theme[color + "_wash"]) + rect(x, y, w, 6, 0, theme[color])
        body += rect(x, y, w, 360 - y, 0, theme["card"]) + rect(x, y, w, 6, 0, theme["line"])
        body += f'<g class="s{i}">{lit}</g>' + SEMI.draw(label, 30, x + 24, y + 52, theme["text"], -0.01)[0]
        motion += glow(f"s{i}", LANDS[i]) + f".s{i}{{animation:s{i} {LOOP}s linear infinite}}"
    # It has no size unless it is moving.
    body += f'<circle class="ball" r="0" fill="{theme["text"]}"/>'
    body += f'<path transform="translate(44.500 71.500) scale(1.38)" fill="{theme["text"]}" fill-rule="evenodd" d="{MARK}"/>'
    body += BOLD.draw("Bunker", 128, 192, 187, theme["text"], -0.03)[0]
    body += BODY.draw("One Linux app for your Silo library,", 30, 64, 254, theme["quiet"])[0]
    body += BODY.draw("live TV and sport.", 30, 64, 294, theme["quiet"])[0]
    return panel(theme, 1280, 360, "Bunker. One Linux app for your Silo library, live TV and sport.", body, motion)


def strip(theme, color, title, line, art, motion):
    """A section's banner: its step's colour on the left, words, then a small moving picture."""
    body = rect(0, 0, 10, 220, 0, theme[color])
    body += BOLD.draw(title, 58, 60, 108, theme["text"], -0.03)[0]
    body += BODY.draw(line, 28, 62, 156, theme["quiet"])[0]
    return panel(theme, 1280, 220, f"{title}. {line}.", body + art, motion)


def films(theme):
    """A shelf. The selection moves along it, one poster at a time."""
    w, gap, x0, n = 104, 16, 652, 5
    art = "".join(rect(x0 + i * (w + gap), 36, w, 148, 14, theme["raised"]) for i in range(n))
    pick = rect(x0, 36, w, 148, 14, theme["blue"]) + rect(x0 - 5, 31, w + 10, 158, 18, "none", f'stroke="{theme["text"]}" stroke-width="4"')
    pick += f'<path d="M{x0 + 41} 93v34l28-17z" fill="#fff"/>'
    art += f'<g class="pick">{pick}</g>'
    order, stops = [0, 1, 2, 3, 4, 3, 2, 1], []
    for i, at in enumerate(order):
        stops += [(i * 12.5, f"transform:translateX({at * (w + gap)}px)"), (i * 12.5 + 9, f"transform:translateX({at * (w + gap)}px)")]
    stops.append((100, "transform:none"))
    motion = frames("pick", stops) + ".pick{animation:pick 14s cubic-bezier(.3,0,.1,1) infinite}"
    return strip(theme, "blue", "Films and series", "From your own Silo server", art, motion)


def live(theme):
    """A guide. The line is the time now, and programmes light up while it is on them."""
    x0, x1, loop, art, motion = 684, 1300, 16, "", ""
    rows = [[0, 190, 330, 616], [0, 110, 400, 616], [0, 270, 480, 616]]
    for r, cuts in enumerate(rows):
        y = 34 + r * 53
        for c, (a, b) in enumerate(zip(cuts, cuts[1:])):
            name = f"b{r}{c}"
            art += rect(x0 + a, y, b - a - 8, 45, 11, theme["raised"])
            still = 1 if a <= 230 < b else 0
            art += rect(x0 + a, y, b - a - 8, 45, 11, theme["red_wash"], f'class="{name}" opacity="{still}"')
            start, end = a / (x1 - x0) * 100, min(b / (x1 - x0) * 100, 100)
            stops = {0: f"opacity:{int(a == 0)}", 100: "opacity:0"}
            if a:
                stops[start - 0.5] = "opacity:0"
                stops[start + 0.5] = "opacity:1"
            stops[end - 1] = "opacity:1"
            stops[min(end, 99.9)] = "opacity:0"
            motion += frames(name, sorted(stops.items())) + f".{name}{{animation:{name} {loop}s linear infinite}}"
    art += f'<g class="now"><rect x="{x0 + 228}" y="18" width="4" height="190" rx="2" fill="{theme["red"]}"/><circle cx="{x0 + 230}" cy="20" r="8" fill="{theme["red"]}"/></g>'
    motion += frames("now", [(0, "transform:translateX(-230px)"), (100, f"transform:translateX({x1 - x0 - 230}px)")])
    motion += f".now{{animation:now {loop}s linear infinite}}"
    return strip(theme, "red", "Live TV", "Your playlists, your guide", art, motion)


def sport(theme):
    """A match looks down the channel list and stops on the one that shows it."""
    art, motion, loop = "", "", 9
    art += rect(684, 66, 226, 88, 16, theme["raised"])
    art += SEMI.draw("Northport", 25, 706, 102, theme["text"])[0] + SEMI.draw("v Eastvale", 25, 706, 134, theme["text"])[0]
    rows = ["News", "Films", "Sport 2", "Kids"]
    ys = [20 + i * 47 for i in range(4)]
    for name, y in zip(rows, ys):
        art += rect(1010, y, 230, 39, 10, theme["raised"])
    found = rect(1010, ys[2], 230, 39, 10, theme["orange_wash"]) + rect(1010, ys[2], 230, 39, 10, "none", f'stroke="{theme["orange"]}" stroke-width="3"')
    found += f'<circle cx="1216" cy="{ys[2] + 19.5}" r="6" fill="{theme["orange"]}"/>'
    found += f'<path d="M910 110C960 110 960 {ys[2] + 19.5} 1010 {ys[2] + 19.5}" fill="none" stroke="{theme["orange"]}" stroke-width="4"/>'
    art += f'<g class="found">{found}</g>'
    art += f'<rect class="look" x="1006" y="{ys[0] - 4}" width="238" height="47" rx="13" fill="none" stroke="{theme["text"]}" stroke-width="3" opacity="0"/>'
    for name, y in zip(rows, ys):
        art += SEMI.draw(name, 22, 1028, y + 27, theme["text"])[0]
    motion += frames("look", [(0, "opacity:0;transform:none"), (4, "opacity:1;transform:none"), (12, "opacity:1;transform:none"),
                              (15, "opacity:1;transform:translateY(47px)"), (23, "opacity:1;transform:translateY(47px)"),
                              (26, "opacity:1;transform:translateY(94px)"), (32, "opacity:1;transform:translateY(94px)"),
                              (34, "opacity:0;transform:translateY(94px)"), (100, "opacity:0;transform:translateY(94px)")])
    motion += frames("found", [(0, "opacity:0"), (32, "opacity:0"), (35, "opacity:1"), (94, "opacity:1"), (98, "opacity:0"), (100, "opacity:0")])
    motion += f".look{{animation:look {loop}s linear infinite}}.found{{animation:found {loop}s linear infinite}}"
    return strip(theme, "orange", "Sport", "Find the channel with your match", art, motion)


def social(theme):
    """The picture shown when the repository's link is shared. GitHub wants 1280 x 640."""
    art = rect(0, 0, 1280, 640, 0, theme["page"])
    for x, y, color, label in ((640, 250, "blue", "Films"), (853, 380, "red", "Live TV"), (1066, 510, "orange", "Sport")):
        art += rect(x, y, 1280 - x, 640 - y, 0, theme[color + "_wash"]) + rect(x, y, 1280 - x, 9, 0, theme[color])
        art += SEMI.draw(label, 36, x + 28, y + 66, theme["text"], -0.01)[0]
    art += f'<path transform="translate(54 62) scale(1.9)" fill="{theme["text"]}" fill-rule="evenodd" d="{MARK}"/>'
    art += BOLD.draw("Bunker", 176, 258, 221, theme["text"], -0.03)[0]
    art += BODY.draw("One Linux app for your", 40, 80, 330, theme["quiet"])[0]
    art += BODY.draw("Silo library, live TV", 40, 80, 382, theme["quiet"])[0] + BODY.draw("and sport.", 40, 80, 434, theme["quiet"])[0]
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="640" viewBox="0 0 1280 640">{art}</svg>\n'


def button(theme, label):
    text, width = SEMI.draw(label, 15, 18, 23.5, theme["text"])
    w = round(width + 36)
    body = rect(0.5, 0.5, w - 1, 35, 11, theme["card"], f'stroke="{theme["line"]}"') + text
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="36" viewBox="0 0 {w} 36" '
            f'role="img" aria-label="{label}">{body}</svg>\n')


if __name__ == "__main__":
    (BRAND / "buttons").mkdir(exist_ok=True)
    (BRAND / "banners").mkdir(exist_ok=True)
    for name, theme in THEMES.items():
        for draw in (header, films, live, sport):
            (BRAND / f"banners/{draw.__name__}-{name}.svg").write_text(draw(theme))
        for label in ("Features", "Install", "Setup", "Questions", "Credits"):
            (BRAND / f"buttons/{label.lower().replace(' ', '-')}-{name}.svg").write_text(button(theme, label))
    (BRAND / "social-preview.svg").write_text(social(THEMES["night"]))
