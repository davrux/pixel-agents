//! The pure formatting helpers of the encryption view (EncryptionUI.ts:1010-1045), ported and
//! pinned against the original by `tests/fixtures/helpers.json`.
//!
//! Ported from `native/crates/pa-matrix-session/src/format.rs`.

/// `fmtFingerprint`: groups of four separated by spaces.
pub fn fmt_fingerprint(fp: &str) -> String {
    let chars: Vec<char> = fp.chars().collect();
    chars
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `formatKb`: `bytes / 1024` with one decimal and ` kB` (`toFixed(1)`, exactly as V8 prints it).
pub fn format_kb(bytes: f64) -> String {
    format!("{} kB", crate::js::to_fixed(bytes / 1024.0, 1))
}

/// `localpartOf`: the localpart of an MXID, without the sigil.
fn localpart_of(mxid: &str) -> &str {
    let without = mxid.strip_prefix('@').unwrap_or(mxid);
    match without.find(':') {
        Some(i) => &without[..i],
        None => without,
    }
}

/// `buildExportFilename` with the date given (`YYYY-MM-DD`, UTC): the localpart lower-cased and
/// stripped to `[a-z0-9._-]`, `user` when nothing is left.
pub fn build_export_filename(mxid: &str, utc_date: &str) -> String {
    let local: String = localpart_of(mxid)
        .to_lowercase()
        .chars()
        .filter(|c| matches!(c, 'a'..='z' | '0'..='9' | '.' | '_' | '-'))
        .collect();
    let local = if local.is_empty() { "user" } else { &local };
    format!("pixel-agents-matrix-keys-{local}-{utc_date}.txt")
}

/// What an import reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyImportResult {
    /// Keys imported.
    pub imported: u32,
    /// Keys in the file.
    pub total: u32,
    /// Keys that could not be read.
    pub failures: u32,
    /// Whether the counts are meaningful (`false` when the crypto layer reported no counts).
    pub counted: bool,
}

/// `describeImportResult`, without the ` Older messages should now be readable.` tail.
pub fn describe_import_result(r: &KeyImportResult) -> String {
    if !r.counted {
        return "Imported keys.".to_owned();
    }
    if r.failures == 0 {
        return format!("Imported {} keys.", r.imported);
    }
    format!(
        "Imported {} of {} keys — {} could not be read.",
        r.imported, r.total, r.failures
    )
}

/// The percentage a progress report prints. The TypeScript prints it unrounded
/// (`33.33333333333333`); native rounds to a whole percent, because the unrounded form is a
/// float-printing artefact and not information (DEV-MXS-03).
pub fn progress_percent(done: u32, total: u32) -> Option<u32> {
    if total == 0 {
        return None;
    }
    Some((f64::from(done) / f64::from(total) * 100.0).round() as u32)
}
