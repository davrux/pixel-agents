"""Rebuilds tests/fonts/NotoColorEmoji.ttf: the full Noto Color Emoji (10.7 MB, CBDT) cut down to
the code points this crate's sources, oracle and tests mention, plus the keycap base characters,
ZWJ and VS16. GSUB closure keeps the ligatures (ZWJ sequences, flags, keycaps) whose parts are all
kept, so every sequence in the corpus still shapes to one glyph.

    native/crates/pa-text/oracle/subset-emoji.sh /usr/share/fonts/noto/NotoColorEmoji.ttf

A code point added to a test or to cases.json must be re-subset; the failing test names it.
"""
import glob
import sys

from fontTools import subset
from fontTools.ttLib import TTFont

crate, source, out = sys.argv[1], sys.argv[2], sys.argv[3]
font = TTFont(source)
cmap = set(font.getBestCmap().keys())
used = set()
for pat in ["src/*.rs", "tests/*.rs", "tests/common/*.rs", "oracle/*.json", "oracle/*.mjs", "tests/fixtures/*.json"]:
    for f in glob.glob(crate + "/" + pat):
        for ch in open(f, encoding="utf8").read():
            if ord(ch) > 0x7F and ord(ch) in cmap:
                used.add(ord(ch))
used |= {0x23, 0x2A} | set(range(0x30, 0x3A)) | {0x200D, 0xFE0F}
used &= cmap
opts = subset.Options()
opts.layout_features = ["*"]
opts.notdef_outline = True
opts.name_IDs = ["*"]
opts.hinting = False
s = subset.Subsetter(opts)
s.populate(unicodes=sorted(used))
s.subset(font)
font.save(out)
print(f"{len(used)} code points kept")
