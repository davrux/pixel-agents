//! Give every account-owned table its `ON DELETE CASCADE`, once, on an existing database — a port
//! of `server/src/schema/userForeignKeys.ts`.
//!
//! SQLite has no `ALTER TABLE ADD CONSTRAINT`, so the table is rebuilt (foreign keys off, rebuild
//! in a transaction, keys back on, `foreign_key_check`). It is destructive in one way — a row whose
//! account is already gone cannot live under the constraint — so the startup-cleanup rules apply:
//! a `VACUUM INTO` backup first (no backup, no migration), and a refusal when the evidence looks
//! broken (no accounts at all while child tables hold rows is a half-restored database, not a
//! world where everybody left). No `_migrations` marker: the schema answers "done?" directly, and
//! a marker would make a table added to the list later skip the migration forever.

use std::path::Path;

use rusqlite::Connection;

use super::{ChildTable, USER_CHILD_TABLES};
use crate::db::{columns_of, table_exists, vacuum_backup};

fn has_cascade(conn: &Connection, spec: &ChildTable) -> bool {
    let Ok(mut st) = conn.prepare(&format!("PRAGMA foreign_key_list({})", spec.table)) else {
        return false;
    };
    // columns: id, seq, table, from, to, on_update, on_delete, match
    st.query_map([], |r| {
        Ok((r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(6)?))
    })
    .map(|rows| {
        rows.flatten()
            .any(|(t, from, del)| t == "users" && from == spec.column && del.eq_ignore_ascii_case("CASCADE"))
    })
    .unwrap_or(false)
}

/// Constraint AND any load-bearing column type.
pub(crate) fn up_to_date(conn: &Connection, spec: &ChildTable) -> bool {
    if !has_cascade(conn, spec) {
        return false;
    }
    let Some((col, ty)) = spec.require_type else {
        return true;
    };
    let Ok(mut st) = conn.prepare(&format!("PRAGMA table_info({})", spec.table)) else {
        return false;
    };
    st.query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        .map(|rows| rows.flatten().any(|(n, t)| n == col && t.eq_ignore_ascii_case(ty)))
        .unwrap_or(false)
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap_or(0)
}

fn orphan_count(conn: &Connection, spec: &ChildTable) -> i64 {
    count(
        conn,
        &format!(
            "SELECT COUNT(*) FROM {t} WHERE {c} IS NOT NULL AND {c} NOT IN (SELECT user_id FROM users)",
            t = spec.table,
            c = spec.column
        ),
    )
}

/// Rebuild one table with its constraint, copying the columns both versions share.
fn rebuild(conn: &Connection, spec: &ChildTable) -> rusqlite::Result<()> {
    let tmp = format!("{}__fkmig", spec.table);
    conn.execute_batch(&format!("DROP TABLE IF EXISTS {tmp}"))?;
    conn.execute_batch(&spec.ddl.replace(&format!("IF NOT EXISTS {}", spec.table), &tmp))?;
    let old = columns_of(conn, spec.table);
    let shared: Vec<String> = columns_of(conn, &tmp).into_iter().filter(|c| old.contains(c)).collect();
    let list = shared.join(", ");
    conn.execute_batch(&format!(
        "INSERT INTO {tmp} ({list}) SELECT {list} FROM {t}; DROP TABLE {t}; ALTER TABLE {tmp} RENAME TO {t};",
        t = spec.table
    ))?;
    if let Some(ix) = spec.indexes {
        conn.execute_batch(ix)?;
    }
    Ok(())
}

pub fn ensure_user_foreign_keys(conn: &Connection, db_path: &Path) {
    if !table_exists(conn, "users") {
        return;
    }
    let todo: Vec<&ChildTable> = USER_CHILD_TABLES
        .iter()
        .filter(|s| table_exists(conn, s.table) && !up_to_date(conn, s))
        .collect();
    if todo.is_empty() {
        return;
    }
    let orphans: Vec<(&ChildTable, i64)> = todo.iter().map(|s| (*s, orphan_count(conn, s))).collect();
    let accounts = count(conn, "SELECT COUNT(*) FROM users");
    let rows: i64 = todo
        .iter()
        .map(|s| count(conn, &format!("SELECT COUNT(*) FROM {}", s.table)))
        .sum();
    if accounts == 0 && rows > 0 {
        tracing::error!(
            "[schema] user foreign keys NOT added: the users table is empty while {rows} account-owned rows exist. \
             That looks like a half-restored database. Fix the deployment; this retries next boot."
        );
        return;
    }
    let backup = match vacuum_backup(conn, db_path, "before-fk") {
        Ok(b) => b,
        Err(e) => {
            tracing::error!("[schema] user foreign keys NOT added — could not write a backup: {e}");
            return;
        }
    };
    let _ = conn.execute_batch("PRAGMA foreign_keys = OFF");
    let res = (|| -> rusqlite::Result<()> {
        conn.execute_batch("BEGIN")?;
        for (spec, n) in &orphans {
            if *n > 0 {
                conn.execute_batch(&format!(
                    "DELETE FROM {t} WHERE {c} IS NOT NULL AND {c} NOT IN (SELECT user_id FROM users)",
                    t = spec.table,
                    c = spec.column
                ))?;
            }
            rebuild(conn, spec)?;
        }
        conn.execute_batch("COMMIT")
    })();
    if let Err(e) = res {
        let _ = conn.execute_batch("ROLLBACK");
        let _ = conn.execute_batch("PRAGMA foreign_keys = ON");
        tracing::error!(
            "[schema] user foreign keys NOT added: {e} (backup kept at {})",
            backup.display()
        );
        return;
    }
    let _ = conn.execute_batch("PRAGMA foreign_keys = ON");
    let violations = count(conn, "SELECT COUNT(*) FROM pragma_foreign_key_check");
    if violations > 0 {
        tracing::error!(
            "[schema] user foreign keys added but {violations} rows violate them — backup at {}",
            backup.display()
        );
        return;
    }
    let names: Vec<&str> = todo.iter().map(|s| s.table).collect();
    let deleted: i64 = orphans.iter().map(|(_, n)| n).sum();
    tracing::info!(
        "[schema] rebuilt with ON DELETE CASCADE: {}; deleted {deleted} orphaned row(s); backup at {}",
        names.join(", "),
        backup.display()
    );
}
