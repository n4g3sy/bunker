"""Draws the logo, the README header and its buttons. Letters become shapes, because GitHub
does not load fonts inside pictures.

    pip install fonttools brotli uharfbuzz
    python3 brand/src/build.py
"""

import io
from pathlib import Path

import uharfbuzz as hb
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

BRAND = Path(__file__).resolve().parent.parent
BLUE, RED, ORANGE = "#0034FB", "#F50B4F", "#FA7604"
THEMES = {
    "night": dict(page="#080D2B", deck="#0F1640", line="#2C3777", text="#F1F3FA", quiet="#AEB7DA"),
    "day": dict(page="#F3F5FC", deck="#FFFFFF", line="#CBD2EA", text="#0A0F2E", quiet="#4C568A"),
}


class Face:
    def __init__(self, wght, wdth):
        font = TTFont(BRAND / "src/fonts/Archivo.woff2")
        font = instantiateVariableFont(font, {"wght": wght, "wdth": wdth})
        font.flavor = None
        data = io.BytesIO()
        font.save(data)
        self.glyphs, self.order = font.getGlyphSet(), font.getGlyphOrder()
        self.em = font["head"].unitsPerEm
        self.hb = hb.Font(hb.Face(data.getvalue()))

    def draw(self, text, size, x, y, fill, anchor="start", tracking=0.0):
        """The text as one path, with its baseline at y. Returns the path and its width."""
        buf = hb.Buffer()
        buf.add_str(text)
        buf.guess_segment_properties()
        hb.shape(self.hb, buf)
        k = size / self.em
        step = tracking * self.em
        width = (sum(p.x_advance + step for p in buf.glyph_positions) - step) * k
        at = x - {"start": 0, "middle": width / 2, "end": width}[anchor]
        pen = SVGPathPen(self.glyphs, ntos=lambda v: f"{v:.1f}".rstrip("0").rstrip("."))
        for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
            move = (k, 0, 0, -k, at + pos.x_offset * k, y - pos.y_offset * k)
            self.glyphs[self.order[info.codepoint]].draw(TransformPen(pen, move))
            at += (pos.x_advance + step) * k
        return f'<path fill="{fill}" d="{pen.getCommands()}"/>', width


def layers(slit):
    """The pillbox: a dome with a viewing slit, on two buried floors. 120 x 96."""
    edge = 'stroke-width="6" stroke-linejoin="round"'
    return (
        f'<g class="a"><path d="M25 41C25 19 41 7 60 7s35 12 35 34z" fill="{BLUE}" stroke="{BLUE}" {edge}/>'
        f'<path class="slit" d="M42 24h36l4 9H38z" fill="{slit}" stroke="{slit}" stroke-width="2" stroke-linejoin="round"/></g>'
        f'<g class="b"><path d="M20 53h80l4 12H16z" fill="{RED}" stroke="{RED}" {edge}/></g>'
        f'<g class="c"><path d="M12 77h96l4 12H8z" fill="{ORANGE}" stroke="{ORANGE}" {edge}/></g>'
    )


def svg(w, h, label, body, view=None):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{view or f"0 0 {w} {h}"}" '
        f'role="img" aria-label="{label}">{body}</svg>\n'
    )


# The floors settle from the bottom up, then a light comes on behind the slit. Once.
MOTION = (
    "<style>@media (prefers-reduced-motion:no-preference){"
    "@keyframes drop{from{transform:translateY(-150px)}70%{transform:translateY(3px)}}"
    "@keyframes light{from{fill:#0A0F2E;stroke:#0A0F2E}}"
    ".a,.b,.c{animation:drop .7s cubic-bezier(.3,0,.5,1) backwards}"
    ".c{animation-delay:.1s}.b{animation-delay:.35s}.a{animation-delay:.6s}"
    ".slit{animation:light .5s 1.5s backwards}}</style>"
)


def header(theme, wide, text):
    t = THEMES[theme]
    word, width = wide.draw("Bunker", 148, 0, 0, t["text"], tracking=-0.02)
    mark, gap = 200, 44
    left = (1280 - mark - gap - width) / 2
    line, _ = text.draw("Films, live TV and sport. One app, one floor down.", 30, 640, 262, t["quiet"], "middle")
    clip = '<clipPath id="r"><rect width="1280" height="320" rx="20"/></clipPath>'
    strata = f'<path d="M0 308h1280v4H0z" fill="{BLUE}"/><path d="M0 312h1280v4H0z" fill="{RED}"/><path d="M0 316h1280v4H0z" fill="{ORANGE}"/>'
    body = (
        f'{MOTION}<defs>{clip}</defs><g clip-path="url(#r)"><rect width="1280" height="320" fill="{t["page"]}"/>'
        f'<svg x="{left:.1f}" y="42" width="{mark}" height="160" viewBox="0 0 120 96">{layers("#FFE9C9")}</svg>'
        f'<g transform="translate({left + mark + gap:.1f} 176)">{word}</g>{line}{strata}</g>'
    )
    return svg(1280, 320, "Bunker. Films, live TV and sport. One app, one floor down.", body)


def button(theme, face, label, colour):
    t = THEMES[theme]
    _, width = face.draw(label, 16, 0, 0, t["text"])
    w = round(width + 58)
    word, _ = face.draw(label, 16, 38, 23.5, t["text"])
    body = (
        f'<path d="M.5 35.500V14A13.500 13.500 0 0 1 14 .5H{w - 14}A13.500 13.500 0 0 1 {w - .5} 14V35.500z" fill="{t["deck"]}" stroke="{t["line"]}"/>'
        f'<rect x="16" y="14" width="13" height="8" rx="2.500" fill="{colour}"/>{word}'
    )
    return svg(w, 36, label, body)


def main():
    wide, plain, bold = Face(800, 125), Face(500, 100), Face(600, 100)
    logo, front = BRAND / "logo", BRAND / "front"
    (logo / "mark.svg").write_text(svg(240, 192, "Bunker", layers("#0A0F2E"), "0 0 120 96"))
    tile = f'<path d="M0 192V72A72 72 0 0 1 72 0H120A72 72 0 0 1 192 72V192z" fill="#0F1640"/><svg x="26" y="42" width="140" height="112" viewBox="0 0 120 96">{layers("#FFE9C9")}</svg>'
    (logo / "icon.svg").write_text(svg(192, 192, "Bunker", tile))
    for theme in THEMES:
        (front / f"header-{theme}.svg").write_text(header(theme, wide, plain))
        for name, label, colour in [
            ("plan", "Plan", BLUE), ("design", "Design", RED), ("engine", "Engine", ORANGE), ("credits", "Credits", THEMES[theme]["quiet"]),
        ]:
            (front / f"button-{name}-{theme}.svg").write_text(button(theme, bold, label, colour))


main()
