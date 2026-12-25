#!/usr/bin/env -S uv run --script
# /// script
# dependencies = ["fonttools"]
# ///
"""Makes crates/ottertty-app/fonts/icons.ttf from SymbolsNerdFontMono-Regular.ttf.

GPUI refuses fonts without the letter "m", so this gives it an empty one. The font gets a
name of its own, so that it isn't confused with the original if that is installed too.

Usage: scripts/make-icon-font.py SymbolsNerdFontMono-Regular.ttf
The original is in NerdFontsSymbolsOnly.zip of https://github.com/ryanoasis/nerd-fonts (3.5.1).
"""
import sys
from pathlib import Path

from fontTools.ttLib import TTFont

font = TTFont(sys.argv[1])
assert ord("m") not in font.getBestCmap()
space = font.getBestCmap().get(ord(" "), ".notdef")
if space == ".notdef":
    from fontTools.ttLib.tables._g_l_y_f import Glyph

    space = "empty"
    font.setGlyphOrder([*font.getGlyphOrder(), space])
    font["glyf"].glyphs[space] = Glyph()
    font["hmtx"][space] = (font["hmtx"][".notdef"][0], 0)
for table in font["cmap"].tables:
    if table.isUnicode():
        table.cmap[ord("m")] = space
names = {1: "ottertty Icons", 3: "ottertty Icons", 4: "ottertty Icons", 6: "ottertty-Icons", 16: "ottertty Icons"}
for record in font["name"].names:
    if record.nameID in names:
        record.string = names[record.nameID]
out = Path(__file__).parent.parent / "crates/ottertty-app/fonts/icons.ttf"
font.save(out)
print(out, out.stat().st_size)
