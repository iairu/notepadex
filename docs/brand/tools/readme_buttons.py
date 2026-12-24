"""The buttons of the main README, as SVG files with the text as outlines.

    pip install fonttools brotli
    python3 docs/brand/tools/readme_buttons.py

GitHub shows pictures without the page's fonts, so the letters of JetBrains
Mono are drawn as paths. Colours: docs/brand/tokens.json. The dark buttons have
an edge that shows on GitHub's light and dark pages.
"""
from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[3]
FONT = ROOT / "website/static/fonts/jetbrains-mono-latin-800-normal.woff2"
OUT = ROOT / "docs/images/buttons"

SIGNAL, ON_SIGNAL = "#fcee0a", "#0d0d12"
PANEL, INK, EDGE = "#15151e", "#f2f2f2", "#6e6e85"

# file name: (text, main button)
LARGE = {
    "download": ("DOWNLOAD", True),
    "web-app": ("OPEN THE WEB APP", False),
    "documentation": ("DOCUMENTATION", False),
    "website": ("WEBSITE", False),
}
SMALL = {
    "nav-features": "FEATURES",
    "nav-download": "DOWNLOAD",
    "nav-docs": "DOCS CONTENTS",
    "nav-compare": "COMPARE",
    "nav-help": "HELP",
    "nav-contribute": "CONTRIBUTE",
    "nav-top": "BACK TO TOP",
}


def button(font, text, height, size, pad, fill, ink, edge):
    glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
    scale = size / font["head"].unitsPerEm
    gap = size * 0.06
    pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
    base = height / 2 + font["OS/2"].sCapHeight * scale / 2
    x = pad
    for ch in text:
        glyph = glyphs[cmap[ord(ch)]]
        glyph.draw(TransformPen(pen, (scale, 0, 0, -scale, x, base)))
        x += glyph.width * scale + gap
    width = round(x - gap + pad)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" aria-label="{text.capitalize()}">'
        f'<rect x=".5" y=".5" width="{width - 1}" height="{height - 1}" fill="{fill}" stroke="{edge}"/>'
        f'<path fill="{ink}" d="{pen.getCommands()}"/></svg>\n'
    )


def main():
    font = TTFont(FONT)
    OUT.mkdir(parents=True, exist_ok=True)
    for name, (text, first) in LARGE.items():
        look = (SIGNAL, ON_SIGNAL, SIGNAL) if first else (PANEL, INK, EDGE)
        (OUT / f"{name}.svg").write_text(button(font, text, 44, 15, 22, *look))
    for name, text in SMALL.items():
        (OUT / f"{name}.svg").write_text(button(font, text, 28, 11, 12, PANEL, INK, EDGE))


if __name__ == "__main__":
    main()
