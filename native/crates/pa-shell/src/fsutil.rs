//! Small file helpers shared by the config, prefs and TimeTracking stores.

use std::io::Write;
use std::path::Path;

/// Writes `bytes` to `path` whole: a temporary file in the same directory, then a rename, so a
/// reader (or a crash) never sees half a file. The Electron client overwrote in place; the file
/// format is identical. The directory is created when missing.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = dir {
        std::fs::create_dir_all(dir)?;
    }
    let name = path
        .file_name()
        .map_or_else(|| "state".to_owned(), |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!(".{name}.tmp{}", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Reads at most `max` bytes of a small state file as text; `None` for a missing, unreadable or
/// oversized file (every reader treats that as "absent").
pub(crate) fn read_small(path: &Path, max: u64) -> Option<String> {
    use std::io::Read;
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(max + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max {
        return None;
    }
    // `readFile(path, 'utf8')` replaces invalid sequences and keeps a BOM in the string, which
    // then makes JSON.parse throw. `from_utf8_lossy` keeps the BOM too.
    Some(String::from_utf8_lossy(&buf).into_owned())
}
