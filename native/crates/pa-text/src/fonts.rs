//! Font registration: bundled fonts first and always winning, system fonts only as script
//! fallback, and a collection that works with no fontconfig at all.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fontique::{Blob, Collection, CollectionOptions, FamilyId, GenericFamily};
use parley::{FontContext, FontFamily, FontFamilyName};

/// Font sources.
#[derive(Clone, Default)]
pub struct FontSet {
    /// Bundled font files that already live for the whole process (`include_bytes!`), registered
    /// first and WITHOUT a copy: the 13.5 MB of the application's fonts stay in the executable's
    /// read-only pages instead of a second, anonymous copy on the heap.
    pub bundled_static: Vec<&'static [u8]>,
    /// Bundled font files that are owned at run time (tests, fonts read from disk), registered
    /// after [`FontSet::bundled_static`].
    pub bundled: Vec<Arc<[u8]>>,
    /// Allow system fonts as fallback for scripts the bundled ones lack (tests pass `false`).
    pub system_fallback: bool,
}

impl FontSet {
    /// Only the given fonts; no system font is ever consulted.
    pub fn bundled_only(fonts: impl IntoIterator<Item = Arc<[u8]>>) -> FontSet {
        FontSet {
            bundled: fonts.into_iter().collect(),
            system_fallback: false,
            ..Default::default()
        }
    }
}

/// The font family of a world label: the closed set `TEXT_LABEL_FONT_CHOICES`
/// (`shared/src/protocol.ts`) a mapper picks from, and a layout's `fontFamily` holds as CSS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LabelFamily {
    /// `'FS Pixel Sans', monospace` — the game's own font; the default and what an unset or
    /// unknown `fontFamily` means.
    #[default]
    Pixel,
    /// `monospace`: a bundled monospace family, else the system's.
    Monospace,
    /// `sans-serif`: the system's, else the bundled text fonts.
    SansSerif,
    /// `serif`: a bundled serif family, else the system's, else the bundled text fonts.
    Serif,
}

impl LabelFamily {
    /// Every choice, in picker order.
    pub const ALL: [LabelFamily; 4] = [
        LabelFamily::Pixel,
        LabelFamily::Monospace,
        LabelFamily::SansSerif,
        LabelFamily::Serif,
    ];

    /// Resolves a CSS `font-family` value from a layout against the closed set. Anything outside
    /// it is the default, which is also what the server's sanitiser makes of it.
    pub fn from_css(css: &str) -> LabelFamily {
        let norm = css.trim().to_ascii_lowercase().replace('"', "'");
        match norm.as_str() {
            "monospace" => LabelFamily::Monospace,
            "sans-serif" => LabelFamily::SansSerif,
            "serif" => LabelFamily::Serif,
            _ => LabelFamily::Pixel,
        }
    }

    /// The CSS value, as `TEXT_LABEL_FONT_CHOICES` spells it.
    pub fn css(self) -> &'static str {
        match self {
            LabelFamily::Pixel => "'FS Pixel Sans', monospace",
            LabelFamily::Monospace => "monospace",
            LabelFamily::SansSerif => "sans-serif",
            LabelFamily::Serif => "serif",
        }
    }
}

/// What a bundled font file is for, decided from its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Ordinary text.
    Text,
    /// A monospace family (its name says so).
    Mono,
    /// A serif family (its name says "serif" and not "sans").
    Serif,
    /// Has colour glyph tables (CBDT, sbix, COLR, SVG): the emoji fallback.
    Emoji,
}

/// The four-byte table tags of an sfnt (or the first font of a collection), if it parses.
fn table_tags(data: &[u8]) -> Vec<[u8; 4]> {
    let u32_at = |o: usize| -> Option<u32> {
        data.get(o..o + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let mut base = 0usize;
    if data.get(0..4) == Some(b"ttcf") {
        base = u32_at(12).unwrap_or(0) as usize;
    }
    let n = data
        .get(base + 4..base + 6)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .unwrap_or(0) as usize;
    (0..n)
        .filter_map(|i| {
            let o = base + 12 + 16 * i;
            data.get(o..o + 4).map(|t| [t[0], t[1], t[2], t[3]])
        })
        .collect()
}

/// A font file that is borrowed for the life of the process, shared with fontique as a blob
/// without copying it.
struct StaticFont(&'static [u8]);

impl AsRef<[u8]> for StaticFont {
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}

fn is_color_font(data: &[u8]) -> bool {
    table_tags(data)
        .iter()
        .any(|t| matches!(t, b"CBDT" | b"sbix" | b"COLR" | b"SVG "))
}

/// The families the layout code uses, resolved once.
pub(crate) struct Families {
    /// Ordinary text families, in registration order.
    pub text: Vec<String>,
    /// Monospace families, then (if system fonts are allowed) the generic monospace.
    pub mono: Vec<String>,
    /// Bundled serif families.
    pub serif: Vec<String>,
    /// Bundled colour-emoji families: the LAST entry of every stack. Parley only consults the
    /// `emoji` generic for emoji-presentation clusters, so a text-default emoji typed bare (a
    /// microphone, a joystick) with no text font drawing it fell through to `.notdef`; listing the
    /// family makes it the font of last resort for those, as Chromium's does.
    pub emoji: Vec<String>,
    /// System fonts were allowed and the host has some.
    pub system_found: bool,
    /// Whether the generic monospace of the system may be used for `code` spans.
    pub system_mono: bool,
}

impl Families {
    /// The `font-family` of a span.
    pub(crate) fn stack(&self, code: bool) -> FontFamily<'static> {
        let mut list: Vec<FontFamilyName<'static>> = Vec::new();
        if code {
            list.extend(
                self.mono
                    .iter()
                    .map(|n| FontFamilyName::Named(n.clone().into())),
            );
            if self.system_mono {
                list.push(FontFamilyName::Generic(GenericFamily::Monospace));
            }
        }
        list.extend(
            self.text
                .iter()
                .chain(&self.emoji)
                .map(|n| FontFamilyName::Named(n.clone().into())),
        );
        FontFamily::List(list.into())
    }

    /// The `font-family` of a world label. `Pixel` is the ordinary stack and `Monospace` the one
    /// of a `code` span; the generic families lead with their own generic and fall back to the
    /// bundled text fonts, so a machine with no system fonts still draws every label.
    pub(crate) fn label_stack(&self, family: LabelFamily) -> FontFamily<'static> {
        let named = |names: &[String]| {
            names
                .iter()
                .map(|n| FontFamilyName::Named(n.clone().into()))
                .collect::<Vec<_>>()
        };
        match family {
            LabelFamily::Pixel => self.stack(false),
            LabelFamily::Monospace => self.stack(true),
            LabelFamily::SansSerif | LabelFamily::Serif => {
                let (own, generic) = if family == LabelFamily::Serif {
                    (self.serif.as_slice(), GenericFamily::Serif)
                } else {
                    (&[][..], GenericFamily::SansSerif)
                };
                let mut list = named(own);
                list.push(FontFamilyName::Generic(generic));
                list.extend(named(&self.text));
                list.extend(named(&self.emoji));
                FontFamily::List(list.into())
            }
        }
    }
}

/// Builds the font context. Never fails: with no fontconfig the system part is simply empty (it is
/// loaded lazily and failure leaves an empty collection), and with no fonts at all parley has its
/// own last resort.
pub(crate) fn build_context(set: &FontSet) -> (FontContext, Families) {
    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: set.system_fallback,
    });
    let mut text = Vec::new();
    let mut mono = Vec::new();
    let mut serif = Vec::new();
    let mut emoji = Vec::new();
    let mut bundled_ids: Vec<FamilyId> = Vec::new();
    let mut serif_ids: Vec<FamilyId> = Vec::new();
    let mut emoji_ids: Vec<FamilyId> = Vec::new();
    let sources = set
        .bundled_static
        .iter()
        .map(|d| (*d, Blob::new(Arc::new(StaticFont(d)))))
        .chain(
            set.bundled
                .iter()
                .map(|d| (&d[..], Blob::new(Arc::new(d.clone())))),
        );
    for (data, blob) in sources {
        let role_hint = if is_color_font(data) {
            Role::Emoji
        } else {
            Role::Text
        };
        let registered = collection.register_fonts(blob, None);
        if registered.is_empty() {
            tracing::warn!("pa-text: a bundled font could not be parsed and is ignored");
        }
        for (id, _) in &registered {
            if !bundled_ids.contains(id) {
                bundled_ids.push(*id);
            }
        }
        for (id, _) in registered {
            let Some(name) = collection.family_name(id).map(str::to_owned) else {
                continue;
            };
            let role = if role_hint == Role::Emoji {
                Role::Emoji
            } else if name.to_ascii_lowercase().contains("mono") {
                Role::Mono
            } else if name.to_ascii_lowercase().contains("serif")
                && !name.to_ascii_lowercase().contains("sans")
            {
                Role::Serif
            } else {
                Role::Text
            };
            match role {
                Role::Emoji => {
                    emoji_ids.push(id);
                    if !emoji.contains(&name) {
                        emoji.push(name);
                    }
                }
                Role::Mono => {
                    if !mono.contains(&name) {
                        mono.push(name);
                    }
                }
                Role::Serif => {
                    serif_ids.push(id);
                    if !serif.contains(&name) {
                        serif.push(name);
                    }
                }
                Role::Text => {
                    if !text.contains(&name) {
                        text.push(name);
                    }
                }
            }
        }
    }
    // The emoji generic family: ours first, then whatever the system offers.
    if !emoji_ids.is_empty() {
        collection.set_generic_families(GenericFamily::Emoji, emoji_ids.into_iter());
    }
    // A bundled monospace family, when there is one, is also what the generic resolves to.
    if let Some(m) = mono.first().and_then(|n| collection.family_id(n)) {
        collection.set_generic_families(GenericFamily::Monospace, std::iter::once(m));
    }
    if !serif_ids.is_empty() {
        collection.set_generic_families(GenericFamily::Serif, serif_ids.into_iter());
    }
    let system_found = set.system_fallback && collection.family_names().count() > bundled_ids.len();
    if set.system_fallback && !system_found {
        // No fontconfig (or an empty font directory): say so once and run on what is bundled.
        static LOGGED: AtomicBool = AtomicBool::new(false);
        if !LOGGED.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "pa-text: no system fonts found (is fontconfig installed?); using the bundled fonts only"
            );
        }
    }
    let families = Families {
        text,
        mono,
        serif,
        emoji,
        system_found,
        system_mono: set.system_fallback,
    };
    (
        FontContext {
            collection,
            source_cache: Default::default(),
        },
        families,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sfnt_tables_are_read() {
        // 12-byte header with two tables.
        let mut d = vec![0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0];
        d.extend_from_slice(b"cmap");
        d.extend_from_slice(&[0; 12]);
        d.extend_from_slice(b"CBDT");
        d.extend_from_slice(&[0; 12]);
        assert!(is_color_font(&d));
        assert!(!is_color_font(&d[..28]));
        assert!(!is_color_font(b"junk"));
    }

    #[test]
    fn no_fonts_at_all_is_not_a_failure() {
        let (_cx, fam) = build_context(&FontSet::default());
        assert!(fam.text.is_empty());
    }
}
