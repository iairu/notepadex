#!/usr/bin/env python3
"""Generates the fonts of the symbols in NotepadEX's buttons and labels,
crates/notepadex/fonts/symbols.ttf and icons.ttf.

Usage: tools/gen_symbol_fonts.py <DejaVuSans.ttf> <epaint_default_fonts/fonts>

The second is the folder of egui's own fonts, in cargo's registry. Needs
fontTools (pip install fonttools).

symbols.ttf has the arrows, technical signs, shapes and dingbats of DejaVu
Sans, and those only emoji-icon-font has. icons.ttf has the few pictures the
app uses as icons, from Noto Emoji: it is a file of its own because of its
licence. The other emoji are left out, so that the system draws them in
colour.
"""
import os, sys

from fontTools import subset
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

OUT = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "crates", "notepadex", "fonts"
)

RANGES = [
    (0x02C2, 0x02C5),  # arrowheads
    (0x2010, 0x205E),  # punctuation
    (0x2100, 0x23FF),  # letterlike, numbers, arrows, operators, technical
    (0x2423, 0x2423),  # open box
    (0x2460, 0x27FF),  # enclosed, boxes, shapes, symbols, dingbats
    (0x2900, 0x2BFF),  # more arrows and operators
    (0xFFFD, 0xFFFD),
    (0x1F5A0, 0x1F5FF),  # documents, folders, the bin
    (0x1F3F7, 0x1F3F7),  # label
]

# These have a picture in colour in the systems' emoji fonts.
EMOJI = set(
    "‼⁉™ℹ↔↕↖↗↘↙↩↪⌚⌛⌨⏏⏩⏪⏫⏬⏭⏮⏯⏰⏱⏲⏳⏸⏹⏺Ⓜ▪▫▶◀◻◼◽◾☀☁☂☃☄☎☑☔☕☘☝☠☢☣☦☪☮☯☸☹☺♀♂"
    "♈♉♊♋♌♍♎♏♐♑♒♓♟♠♣♥♦♨♻♾♿⚒⚓⚔⚕⚖⚗⚙⚛⚜⚠⚡⚧⚪⚫⚰⚱⚽⚾⛄⛅⛈⛎⛏⛑⛓⛔⛩⛪⛰⛱⛲⛳⛴⛵⛷⛸⛹⛺⛽"
    "✂✅✈✉✊✋✌✍✏✒✔✖✝✡✨✳✴❄❇❌❎❓❔❕❗❣❤➕➖➗➡➰➿⤴⤵⬅⬆⬇⬛⬜⭐⭕"
    "🏷🖇🖊🖋🖌🖍🖐🖕🖖🖤🖥🖨🖱🖲🖼🗂🗃🗄🗑🗒🗓🗜🗝🗞🗡🗣🗨🗯🗳🗺🗻🗼🗽🗾🗿"
)

# Of them, those that are signs in the app's buttons and labels.
SIGNS = set("☎ℹ↔↕↖↗↘↙↩↪⏸⏹⏺▪▫▶◀◻◼☑⚙⚠✂✉✏✔✖➡⬅⬆⬇🏷🖥🗑")

# The app's icons: the character and the one of Noto Emoji that draws it.
ICONS = {c: c for c in "⏳📁📂📄📅🔁🔍🔗🕓"} | {"🗂": "📁", "🗓": "📅", "🗨": "💬"}


def wanted(c):
    return any(a <= c <= b for a, b in RANGES) and (
        chr(c) not in EMOJI or chr(c) in SIGNS
    )


def cut(path, chars):
    """The font at `path` with only `chars`."""
    font = TTFont(path)
    options = subset.Options()
    options.hinting = False
    options.layout_features = []
    options.drop_tables += ["FFTM", "GSUB", "GPOS", "GDEF", "kern"]
    options.notdef_outline = True
    s = subset.Subsetter(options)
    s.populate(unicodes=chars)
    s.subset(font)
    return font


def add(font, c, source, name, scale):
    """Gives `font` the character `c`: the glyph `name` of `source`."""
    glyphs = source.getGlyphSet()
    scale *= font["head"].unitsPerEm / source["head"].unitsPerEm
    pen = TTGlyphPen(None)
    glyphs[name].draw(
        TransformPen(Cu2QuPen(pen, 1.0), (scale, 0, 0, scale, 0, 0))
    )
    new = f"u{c:04X}.added"
    font.setGlyphOrder(font.getGlyphOrder() + [new])
    font["glyf"][new] = glyph = pen.glyph()
    glyph.recalcBounds(font["glyf"])
    font["hmtx"][new] = (round(glyphs[name].width * scale), getattr(glyph, "xMin", 0))
    for table in font["cmap"].tables:
        if table.isUnicode() and (c < 0x10000 or table.format == 12):
            table.cmap[c] = new


def save(font, name, copyright, file):
    font["name"].names = []
    for id, text in [
        (0, copyright),
        (1, name),
        (2, "Regular"),
        (4, name),
        (6, name.replace(" ", "")),
    ]:
        font["name"].setName(text, id, 3, 1, 0x409)
    # the same bytes from every run
    font.recalcTimestamp = False
    font.save(os.path.join(OUT, file))


def main():
    dejavu, egui = sys.argv[1:]
    icon_font = TTFont(os.path.join(egui, "emoji-icon-font.ttf"))
    have = set(TTFont(dejavu).getBestCmap())
    chars = {c for c in have if wanted(c)}
    # U+1F5D1 and others need a table of the characters past U+FFFF
    font = cut(dejavu, chars | {ord("+"), 0x1D538})
    names = icon_font.getBestCmap()
    for c in sorted(names):
        if wanted(c) and c not in have:
            add(font, c, icon_font, names[c], 0.9)
    # the fullwidth plus
    add(font, 0xFF0B, font, font.getBestCmap()[ord("+")], 1.0)
    save(
        font,
        "NotepadEX Symbols",
        "Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved. DejaVu "
        "changes are in public domain. Some glyphs Copyright (c) 2014 John Slegers.",
        "symbols.ttf",
    )

    noto = os.path.join(egui, "NotoEmoji-Regular.ttf")
    copyright = TTFont(noto)["name"].getDebugName(0)
    font = cut(noto, {ord(c) for c in ICONS.values()})
    for table in font["cmap"].tables:
        for c, drawn in ICONS.items():
            if ord(drawn) in table.cmap and (ord(c) < 0x10000 or table.format == 12):
                table.cmap[ord(c)] = table.cmap[ord(drawn)]
    save(font, "NotepadEX Icons", copyright, "icons.ttf")


main()
