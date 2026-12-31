#!/usr/bin/env -S uv run --script
# /// script
# dependencies = ["fonttools"]
# ///
"""GPUI has no letter spacing, and the headings of the design are tight. This writes copies of Geist SemiBold whose
advances are narrower, one family per tracking: `Geist T35` is -0.035 em. Run again when Geist changes."""
from pathlib import Path

from fontTools.ttLib import TTFont

FONTS = Path(__file__).resolve().parent.parent / "crates/ui/fonts"
for thousandths in (18, 25, 30, 35, 40):
    font = TTFont(FONTS / "Geist-SemiBold.ttf")
    by = round(thousandths / 1000 * font["head"].unitsPerEm)
    metrics = font["hmtx"].metrics
    for glyph, (advance, bearing) in metrics.items():
        # Combining marks have no advance and must keep it.
        if advance > by:
            metrics[glyph] = (advance - by, bearing)
    family = f"Geist T{thousandths}"
    for record in font["name"].names:
        if record.nameID in (1, 16):
            record.string = family
        elif record.nameID == 4:
            record.string = f"{family} SemiBold"
        elif record.nameID == 6:
            record.string = f"Geist-T{thousandths}-SemiBold"
        elif record.nameID == 3:
            record.string = f"Geist-T{thousandths}-SemiBold;Rushes"
    font.save(FONTS / f"Geist-T{thousandths}-SemiBold.ttf")
