"""Cuts the text-presentation symbol fonts the chrome bundles (UI-63, DEV-APP-8).

The Noto symbol fonts also carry monochrome drawings of code points the emoji font draws in colour
(U+2615 coffee, U+1F512 lock, U+2764 heart ...). With those in a text font that comes first in the
family list, the lock is a flat outline where Chromium draws the colour picture. So every code point
the emoji font has is removed from the symbol fonts, except the KEEP list of plain symbols;
U+2630, U+2605 and the rest of what the emoji font lacks stay.

    make-symbol-fonts.sh <dir with the three source fonts> <emoji font>
"""
import sys

from fontTools import subset
from fontTools.ttLib import TTFont

src, emoji, out = sys.argv[1], sys.argv[2], sys.argv[3]
# Text-default symbols the chrome types as plain glyphs (HUD strip, arrows, media buttons): they
# stay in the text fonts and are drawn tinted like text. Everything else the emoji font has goes to
# the emoji font, so a VS16 sequence (U+2764 U+FE0F, 64 of them in the client) is the colour picture.
KEEP = {0x25B6, 0x25C0, 0x2699, 0x2709, 0x27A1, 0x25AA, 0x25AB, 0x25FB, 0x25FC,
        0x2B05, 0x2B06, 0x2B07, 0x2328, 0x23CF, 0x23F8, 0x23F9, 0x23FA, 0x2600, 0x2601, 0x2602, 0x2603, 0x2604}
BASE = {0x23, 0x2A, 0x200D, 0xFE0F} | set(range(0x30, 0x3A))
drop = {c for c in TTFont(emoji).getBestCmap() if c not in BASE and c not in KEEP}
for name, outname in [("NotoSansSymbols-Regular.ttf", "NotoSansSymbols-Text.ttf"),
                      ("NotoSansSymbols2-Regular.ttf", "NotoSansSymbols2-Text.ttf")]:
    font = TTFont(src + "/" + name)
    keep = set(font.getBestCmap()) - drop
    opts = subset.Options()
    opts.layout_features = ["*"]
    opts.notdef_outline = True
    opts.name_IDs = ["*"]
    opts.glyph_names = False
    sub = subset.Subsetter(opts)
    sub.populate(unicodes=keep)
    sub.subset(font)
    font.save(out + "/" + outname)
    print(outname, len(keep), "code points")
