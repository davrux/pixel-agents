//! The one shared SQLite connection — a port of `server/src/db.ts`.
//!
//! `pixel.db` is opened by more than one process: the Node server, every maintenance script, and
//! this server, side by side. So the connection waits for the write lock instead of failing
//! (`busy_timeout`, five seconds) and runs in WAL so a reader never blocks the writer. A backup is
//! therefore always `VACUUM INTO`, never a file copy — the log holds writes the main file does not.
//!
//! Foreign keys are switched ON explicitly: `node:sqlite` enables them by default, rusqlite does
//! not, and the account cascades (`schema::tables`) are what deletes a user's data with the user.
//!
//! The connection lives behind one mutex, like Node's single connection. Every caller that may
//! run on an async worker goes through [`Db::run`], which moves the work to the blocking pool.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

/// A cheap handle on the shared connection.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    path: Arc<PathBuf>,
}

impl Db {
    /// Open (creating if needed) and set the pragmas, before anything writes.
    pub fn open(path: &Path) -> Result<Db, String> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| e.to_string())?;
        Ok(Db {
            conn: Arc::new(Mutex::new(conn)),
            path: Arc::new(path.to_path_buf()),
        })
    }

    /// The file this connection is on (for `VACUUM INTO` backups beside it).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The connection, synchronously. Never call this from an async worker for real work — use
    /// [`Db::run`]; a short single-row lookup is the most a handler may do inline.
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Run `f` on the blocking pool with the connection.
    pub async fn run<T: Send + 'static>(&self, f: impl FnOnce(&Connection) -> T + Send + 'static) -> T {
        let db = self.clone();
        tokio::task::spawn_blocking(move || f(&db.lock()))
            .await
            .expect("db task panicked")
    }
}

/// Milliseconds since the epoch, the unit every timestamp column in `pixel.db` uses.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Does a table exist?
pub fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table],
        |_| Ok(()),
    )
    .is_ok()
}

/// The column names of a table (empty when it does not exist).
pub fn columns_of(conn: &Connection, table: &str) -> Vec<String> {
    let Ok(mut st) = conn.prepare(&format!("PRAGMA table_info(\"{table}\")")) else {
        return Vec::new();
    };
    st.query_map([], |r| r.get::<_, String>(1))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// A `VACUUM INTO` snapshot beside the database, named `<stem>-<tag>-<stamp>.db`.
pub fn vacuum_backup(conn: &Connection, db_path: &Path, tag: &str) -> Result<PathBuf, String> {
    let stamp = now_ms();
    let dir = db_path.parent().unwrap_or(Path::new("."));
    let backup = dir.join(format!("pixel-{tag}-{stamp}.db"));
    let quoted = backup.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{quoted}'"))
        .map_err(|e| e.to_string())?;
    Ok(backup)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A fresh database in its own temp directory, with the full schema. Tests never open the
    /// developer's world (`dbIsolation.int.test.ts`).
    pub fn temp_db() -> (Db, PathBuf) {
        let dir = std::env::temp_dir().join(format!("pa-api-test-{}-{}", std::process::id(), rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("pixel.db")).unwrap();
        crate::schema::ensure_schema(&db.lock(), db.path());
        (db, dir)
    }
}
