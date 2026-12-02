# Bundled chrome fonts (OFL 1.1)

Sources are copied unmodified from the Arch `noto-fonts-emoji` 20260924 and `noto-fonts`
2026.11.01 packages (`../src-fonts/`, plus the emoji font here). Licences: `LICENSE-*.txt`.

| file | what | sha256 of the source |
|---|---|---|
| NotoColorEmoji.ttf | full colour emoji (CBDT), unmodified | 15671215ab76...cc44 |
| NotoSansSymbols-Text.ttf | Noto Sans Symbols minus what the emoji font draws (except a KEEP list) (modified subset) | d0e98e9a2c04...2595 |
| NotoSansSymbols2-Text.ttf | Noto Sans Symbols 2 minus what the emoji font draws (except a KEEP list) (modified subset) | c4a0a80f0041...cd44 |
| NotoSansMath-Regular.ttf | math operators, U+22EE, U+2248, U+29C9 ..., unmodified | - |

The two `-Text` fonts are made by `../make-symbol-fonts.sh`. Why they are cut: the symbol fonts also
draw U+1F512 (lock), U+2615 (coffee) and so on in monochrome, and a text font earlier in the
family list than the emoji font would win those over the colour picture Chromium draws.
Order: FS Pixel Sans, Symbols, Symbols 2, Math, Emoji (`../../src/bundled_fonts.rs`).
