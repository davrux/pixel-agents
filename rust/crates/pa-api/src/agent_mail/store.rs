//! Contacts, messaging tokens and held messages (`agent_contacts`, `agent_links`,
//! `agent_messages`). Every row belongs to an account and goes with it, sender's side included.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

const MAX_CONTACTS: i64 = 200;
/// Messages one person may have waiting at another.
const MAX_FROM_ONE: i64 = 5;
/// Messages waiting at one person in all.
const MAX_WAITING: i64 = 50;
/// A message nobody settled is dropped.
pub const KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1000;

pub struct NewMessage<'a> {
    pub from: &'a str,
    pub from_agent: &'a str,
    pub to: &'a str,
    pub to_agent: Option<&'a str>,
    pub text: &'a str,
}

/// A held message as its recipient's sessions get it.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    pub id: String,
    pub from: String,
    pub from_name: String,
    pub from_agent: String,
    #[serde(skip)]
    pub to_agent: Option<String>,
    pub text: String,
    pub at: i64,
    /// From another agent of the recipient's own.
    pub own: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    NotAllowed,
    Full,
    Db,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AllowError {
    Full,
    Db,
}

impl From<rusqlite::Error> for SendError {
    fn from(e: rusqlite::Error) -> Self {
        tracing::warn!("[agent-mail] {e}");
        SendError::Db
    }
}

/// Hold a message. The permission and the insert are one transaction, so a person who is taken off
/// the list cannot slip a last one in.
pub fn send(conn: &mut Connection, m: &NewMessage, now: i64) -> Result<String, SendError> {
    let tx = conn.transaction()?;
    let allowed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE user_id = ?1 AND disabled = 0)
            AND (?1 = ?2 OR EXISTS(SELECT 1 FROM agent_contacts WHERE user_id = ?1 AND allowed_id = ?2))",
        [m.to, m.from],
        |r| r.get(0),
    )?;
    if !allowed {
        return Err(SendError::NotAllowed);
    }
    tx.execute("DELETE FROM agent_messages WHERE created_at < ?1", [now - KEEP_MS])?;
    let (from_one, waiting): (i64, i64) = tx.query_row(
        "SELECT COUNT(*) FILTER (WHERE from_user = ?2), COUNT(*) FROM agent_messages WHERE user_id = ?1",
        [m.to, m.from],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if from_one >= MAX_FROM_ONE || waiting >= MAX_WAITING {
        return Err(SendError::Full);
    }
    let id = crate::text::random_b64url(12);
    tx.execute(
        "INSERT INTO agent_messages(id, user_id, from_user, from_agent, to_agent, text, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, m.to, m.from, m.from_agent, m.to_agent, m.text, now],
    )?;
    tx.commit()?;
    Ok(id)
}

/// Everything waiting for `user`, oldest first.
pub fn held(conn: &Connection, user: &str, now: i64) -> Vec<Held> {
    let run = || -> rusqlite::Result<Vec<Held>> {
        conn.prepare_cached(
            "SELECT m.id, m.from_user, COALESCE(u.username, ''), m.from_agent, m.to_agent, m.text, m.created_at
               FROM agent_messages m JOIN users u ON u.user_id = m.from_user
              WHERE m.user_id = ?1 AND m.created_at >= ?2 ORDER BY m.created_at, m.id",
        )?
        .query_map(params![user, now - KEEP_MS], |r| {
            let from: String = r.get(1)?;
            Ok(Held {
                id: r.get(0)?,
                own: from == user,
                from,
                from_name: super::one_line(&r.get::<_, String>(2)?),
                from_agent: r.get(3)?,
                to_agent: r.get(4)?,
                text: r.get(5)?,
                at: r.get(6)?,
            })
        })?
        .collect()
    };
    run().unwrap_or_else(|e| {
        tracing::warn!("[agent-mail] {e}");
        Vec::new()
    })
}

/// True for the one call that settled it.
pub fn settle(conn: &Connection, user: &str, id: &str) -> bool {
    conn.execute("DELETE FROM agent_messages WHERE id = ?1 AND user_id = ?2", [id, user])
        .is_ok_and(|n| n > 0)
}

pub fn allow(conn: &Connection, user: &str, other: &str, now: i64) -> Result<(), AllowError> {
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM agent_contacts WHERE user_id = ?1", [user], |r| {
            r.get(0)
        })
        .map_err(|_| AllowError::Db)?;
    if n >= MAX_CONTACTS {
        return Err(AllowError::Full);
    }
    conn.execute(
        "INSERT OR IGNORE INTO agent_contacts(user_id, allowed_id, created_at) VALUES(?1, ?2, ?3)",
        params![user, other, now],
    )
    .map(|_| ())
    .map_err(|_| AllowError::Db)
}

pub fn revoke(conn: &mut Connection, user: &str, other: &str) -> bool {
    let run = |conn: &mut Connection| -> rusqlite::Result<()> {
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM agent_contacts WHERE user_id = ?1 AND allowed_id = ?2",
            [user, other],
        )?;
        tx.execute(
            "DELETE FROM agent_messages WHERE user_id = ?1 AND from_user = ?2 AND ?1 <> ?2",
            [user, other],
        )?;
        tx.commit()
    };
    run(conn).is_ok()
}

fn ids(conn: &Connection, sql: &str, user: &str) -> Vec<String> {
    conn.prepare_cached(sql)
        .and_then(|mut st| st.query_map([user], |r| r.get(0)).map(|it| it.flatten().collect()))
        .unwrap_or_default()
}

/// Whom `user` allows.
pub fn contacts(conn: &Connection, user: &str) -> Vec<String> {
    ids(
        conn,
        "SELECT allowed_id FROM agent_contacts WHERE user_id = ?1 ORDER BY allowed_id",
        user,
    )
}

/// Who allows `user`.
pub fn allowed_by(conn: &Connection, user: &str) -> Vec<String> {
    ids(
        conn,
        "SELECT user_id FROM agent_contacts WHERE allowed_id = ?1 ORDER BY user_id",
        user,
    )
}

pub fn set_link(conn: &Connection, user: &str, hash: &str, now: i64) -> bool {
    conn.execute(
        "INSERT INTO agent_links(user_id, token_hash, created_at) VALUES(?1, ?2, ?3)
         ON CONFLICT(user_id) DO UPDATE SET token_hash = excluded.token_hash, created_at = excluded.created_at",
        params![user, hash, now],
    )
    .is_ok()
}

pub fn drop_link(conn: &Connection, user: &str) {
    let _ = conn.execute("DELETE FROM agent_links WHERE user_id = ?1", [user]);
}

pub fn link_owner(conn: &Connection, hash: &str) -> Option<String> {
    conn.query_row("SELECT user_id FROM agent_links WHERE token_hash = ?1", [hash], |r| {
        r.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

pub fn linked_at(conn: &Connection, user: &str) -> Option<i64> {
    conn.query_row("SELECT created_at FROM agent_links WHERE user_id = ?1", [user], |r| {
        r.get(0)
    })
    .optional()
    .ok()
    .flatten()
}
