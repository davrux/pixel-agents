# Test fonts

Copies, so a test never depends on what the machine has installed (`system_fallback: false`).

| file | origin | licence |
|---|---|---|
| `FSPixelSansUnicode-Regular.ttf` | `client/public/fonts/` (the house UI font) | as the client's |
| `NotoSansHebrew-Regular.ttf`, `NotoSansArabic-Regular.ttf`, `NotoSansMono-Regular.ttf` | Noto, `/usr/share/fonts/noto` | OFL 1.1 |
| `NotoColorEmoji.ttf` | Noto Color Emoji (CBDT), **subset** to the ~30 code points the tests and the oracle use (78 KB; the full font is 10.7 MB), `/usr/share/fonts/noto` | OFL 1.1 |

The emoji subset is built by `oracle/subset-emoji.sh <full font>` (GSUB closure keeps the ZWJ,
flag and keycap ligatures). A code point added to a test or to `oracle/cases.json` must be added by
re-running it; the test that uses it fails until then. pa-app bundles its own emoji font for the
shipped build; these files are for tests only.

The same files are loaded into Chromium by `oracle/capture.sh`, which records
`tests/fixtures/chromium.json` (layout at device scale 1 and 2, `dir=auto`) and
`tests/fixtures/chromium-world.json` plus `tests/refs/chromium/*.png` (head markers and map labels
drawn by the TypeScript client's canvas code, the independent reference for `tests/chromium_world.rs`).

`tests/refs/*.png` (not `chromium/`) are regression snapshots of this crate's own output, blessed
with `PA_TEXT_BLESS=1`; they catch a change, they do not prove fidelity.
