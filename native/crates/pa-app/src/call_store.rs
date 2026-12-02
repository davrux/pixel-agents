//! What a call remembers between calls (CONFERENCE-91, 93): the camera filter (`pa-conf-filter`)
//! and the custom background (`pa-conf-filter-image`).
//!
//! The filter id lives in the preferences file like every other small choice. The custom image
//! does not: the preferences bound a value at 64 KB and a cover-fitted 1280x720 JPEG is far
//! larger, so it is a file of its own in the data directory, written atomically, with the
//! TypeScript's cap (`CUSTOM_MAX_CHARS` of its data URL; the base64 length is what is compared,
//! so the same pictures are storable). A picture over the cap is used for the call only.

use std::path::{Path, PathBuf};

use image::ImageEncoder;
use pa_conference::{BgFilter, cover_fit, saved_filter};
use pa_media::RgbaImage;
use pa_shell::Prefs;

/// The preference key of the remembered filter id (`STORE_KEY`).
pub const FILTER_KEY: &str = "pa-conf-filter";
/// The file of the stored custom background (`CUSTOM_KEY`), a JPEG at quality 0.82.
pub const CUSTOM_FILE: &str = "pa-conf-filter-image.jpg";
/// `canvas.toDataURL('image/jpeg', 0.82)`.
const JPEG_QUALITY: u8 = 82;

fn custom_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CUSTOM_FILE)
}

/// The length of `data:image/jpeg;base64,` plus the base64 of `bytes` bytes.
fn data_url_chars(bytes: usize) -> usize {
    "data:image/jpeg;base64,".len() + bytes.div_ceil(3) * 4
}

/// The stored custom background, if there is one and it still decodes.
pub fn load_custom(data_dir: &Path) -> Option<RgbaImage> {
    let bytes = std::fs::read(custom_path(data_dir)).ok()?;
    if !pa_conference::filter::custom_background_storable(data_url_chars(bytes.len())) {
        return None;
    }
    pa_media::decode_picture(&bytes).ok()
}

/// Cover-fits `img` to the background size, encodes it and stores it. Returns whether it was
/// stored (too big, or the disk refused: the picture still serves this call).
pub fn store_custom(data_dir: &Path, img: &RgbaImage) -> bool {
    let (w, h) = pa_conference::filter::BG_SIZE;
    let fit = cover_fit(img, w, h);
    let rgb: Vec<u8> = fit
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
    if enc
        .write_image(&rgb, w, h, image::ExtendedColorType::Rgb8)
        .is_err()
    {
        return false;
    }
    if !pa_conference::filter::custom_background_storable(data_url_chars(out.len())) {
        let _ = std::fs::remove_file(custom_path(data_dir));
        return false;
    }
    let tmp = data_dir.join(format!("{CUSTOM_FILE}.tmp"));
    if std::fs::write(&tmp, &out).is_err() {
        return false;
    }
    std::fs::rename(&tmp, custom_path(data_dir)).is_ok()
}

/// The preference key of the per-member volumes (`pa-conf-peervol`): a JSON object, display name
/// (else identity) to 0..1.
pub const PEERVOL_KEY: &str = "pa-conf-peervol";

/// Entries kept: the preferences bound one value at 64 KB, and a world full of strangers must not
/// be able to fill it.
const PEERVOL_MAX: usize = 300;
/// The longest key kept (a display name is far shorter).
const PEERVOL_KEY_MAX: usize = 128;

/// The stored volumes a call starts from (`loadSavedVolumes`): a corrupt value is ignored, a value
/// that is not a finite number is dropped, the engine clamps the rest. Either spelling of the
/// stored value is read: the object this client writes, or the JSON text a browser kept.
pub fn load_peer_volumes(prefs: &Prefs) -> Vec<(String, f32)> {
    let value = match prefs.get(PEERVOL_KEY) {
        Some(serde_json::Value::String(t)) => serde_json::from_str(t).ok(),
        Some(v) => Some(v.clone()),
        None => None,
    };
    let Some(serde_json::Value::Object(map)) = value else {
        return Vec::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let n = v.as_f64()?;
            (n.is_finite() && k.len() <= PEERVOL_KEY_MAX).then_some((k, n as f32))
        })
        .take(PEERVOL_MAX)
        .collect()
}

/// Stores the volumes the engine holds (`persistVolumes`, after each `setParticipantVolume`).
/// Returns whether anything changed.
pub fn remember_peer_volumes(
    prefs: &mut Prefs,
    volumes: &std::collections::HashMap<String, f32>,
) -> bool {
    let mut sorted: Vec<(&String, &f32)> = volumes
        .iter()
        .filter(|(k, v)| v.is_finite() && k.len() <= PEERVOL_KEY_MAX)
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let map: serde_json::Map<String, serde_json::Value> = sorted
        .into_iter()
        .take(PEERVOL_MAX)
        .filter_map(|(k, v)| {
            serde_json::Number::from_f64(f64::from(*v)).map(|n| (k.clone(), n.into()))
        })
        .collect();
    let value = serde_json::Value::Object(map);
    if prefs.get(PEERVOL_KEY) == Some(&value) {
        return false;
    }
    prefs.set(PEERVOL_KEY, value)
}

/// What a new call starts with: the remembered filter (`savedFilter`: `bg-custom` is `none` while
/// no image is stored) and the stored image.
pub fn start_state(prefs: &Prefs, data_dir: &Path) -> (BgFilter, Option<RgbaImage>) {
    let custom = load_custom(data_dir);
    let f = saved_filter(prefs.get_str(FILTER_KEY), custom.is_some());
    (f, custom)
}

/// Remembers the filter in force (`rememberFilter`; a fallback remembers `none`, as `fail()` does).
pub fn remember_filter(prefs: &mut Prefs, f: BgFilter) {
    prefs.set(FILTER_KEY, serde_json::Value::String(f.id().to_owned()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pa-call-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn picture(w: u32, h: u32) -> RgbaImage {
        let mut i = RgbaImage::new(w, h);
        for (n, p) in i.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *p = [(n % 200) as u8, 90, 160, 255];
        }
        i
    }

    #[test]
    fn conference_91_the_filter_survives_a_call() {
        let mut p = Prefs::default();
        assert_eq!(start_state(&p, &dir("a")).0, BgFilter::None);
        remember_filter(&mut p, BgFilter::BlurStrong);
        assert_eq!(start_state(&p, &dir("a")).0, BgFilter::BlurStrong);
    }

    #[test]
    fn conference_91_a_remembered_custom_filter_needs_its_image() {
        let d = dir("b");
        let mut p = Prefs::default();
        remember_filter(&mut p, BgFilter::Custom);
        assert_eq!(start_state(&p, &d).0, BgFilter::None, "no image stored");
        assert!(store_custom(&d, &picture(64, 48)));
        let (f, img) = start_state(&p, &d);
        assert_eq!(f, BgFilter::Custom);
        let img = img.unwrap();
        assert_eq!((img.width, img.height), pa_conference::filter::BG_SIZE);
    }

    #[test]
    fn conference_71_volumes_are_read_back_by_name_and_a_corrupt_value_is_ignored() {
        let mut p = Prefs::default();
        assert!(load_peer_volumes(&p).is_empty());
        let mut v = std::collections::HashMap::new();
        v.insert("Ada".to_owned(), 0.25_f32);
        v.insert("bob-identity".to_owned(), 0.75_f32);
        assert!(remember_peer_volumes(&mut p, &v));
        assert!(
            !remember_peer_volumes(&mut p, &v),
            "unchanged writes nothing"
        );
        let mut got = load_peer_volumes(&p);
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            vec![("Ada".to_owned(), 0.25), ("bob-identity".to_owned(), 0.75)]
        );
        // What a browser kept: the JSON as text. Corrupt text and a non-number are ignored.
        p.set(
            PEERVOL_KEY,
            serde_json::Value::String(r#"{"Cy":0.5,"Di":"loud"}"#.to_owned()),
        );
        assert_eq!(load_peer_volumes(&p), vec![("Cy".to_owned(), 0.5)]);
        p.set(PEERVOL_KEY, serde_json::Value::String("{nope".to_owned()));
        assert!(load_peer_volumes(&p).is_empty());
    }

    #[test]
    fn conference_93_the_custom_image_survives_a_restart() {
        let d = dir("c");
        assert!(load_custom(&d).is_none());
        assert!(store_custom(&d, &picture(300, 100)));
        assert!(load_custom(&d).is_some());
    }

    #[test]
    fn conference_93_a_picture_over_the_cap_is_not_stored() {
        let d = dir("d");
        // Noise does not compress: a 1280x720 JPEG of it is well over 1.05 MB.
        let mut i = RgbaImage::new(1280, 720);
        let mut s = 12345u32;
        for b in i.pixels.iter_mut() {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (s >> 24) as u8;
        }
        assert!(!store_custom(&d, &i));
        assert!(load_custom(&d).is_none());
    }
}
