//! Accounts — a port of `server/src/userStore.ts`, over the same `users` rows.
//!
//! A user has a stable lowercase login id (`user_id`, the owner key everything per-user is stored
//! under), an optional free display name, a scrypt password (or none, for an account provisioned
//! by an identity provider), a role, and a per-user `agent_token` their agents authenticate the
//! feed with. Every method locks the shared connection and is synchronous: call from blocking
//! context (a handler wraps its work in `spawn_blocking`).

use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use crate::auth::normalize_login_id;
use crate::db::{Db, now_ms};
use crate::pwhash::{hash_password, verify_hash};
use crate::text::{clean_name, random_b64url};

pub const MIN_PASSWORD_LEN: usize = 6;
/// Upper bound so a huge password cannot turn scrypt into a CPU DoS.
pub const MAX_PASSWORD_LEN: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::User => "user",
        }
    }
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "admin" => Some(Role::Admin),
            "user" => Some(Role::User),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserRecord {
    pub user_id: String,
    /// Free display name; empty means "display the login id".
    pub username: String,
    pub role: Role,
    pub is_admin: bool,
    #[serde(skip)]
    pub agent_token: String,
    pub has_password: bool,
    pub disabled: bool,
}

impl UserRecord {
    /// `UserStore.displayName`.
    pub fn display_name(&self) -> &str {
        if self.username.is_empty() {
            &self.user_id
        } else {
            &self.username
        }
    }
}

/// `isValidPassword` (length counted in UTF-16 units, as JavaScript does).
pub fn is_valid_password(pw: &str) -> bool {
    let n = pw.encode_utf16().count();
    (MIN_PASSWORD_LEN..=MAX_PASSWORD_LEN).contains(&n)
}

#[derive(Clone)]
pub struct UserStore {
    db: Db,
}

const COLS: &str = "user_id, username, pw_hash, is_admin, role, agent_token, disabled";

fn to_user(r: &Row) -> rusqlite::Result<UserRecord> {
    let is_admin_flag: i64 = r.get(3)?;
    let role: Option<String> = r.get(4)?;
    let role =
        role.as_deref()
            .and_then(Role::parse)
            .unwrap_or(if is_admin_flag != 0 { Role::Admin } else { Role::User });
    Ok(UserRecord {
        user_id: r.get(0)?,
        username: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        role,
        is_admin: role == Role::Admin,
        has_password: r.get::<_, Option<String>>(2)?.is_some_and(|h| !h.is_empty()),
        agent_token: r.get(5)?,
        disabled: r.get::<_, i64>(6)? != 0,
    })
}

impl UserStore {
    pub fn new(db: Db) -> UserStore {
        UserStore { db }
    }

    pub fn admin_count(&self) -> i64 {
        self.db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM users WHERE role = 'admin' OR is_admin != 0",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }

    /// Admins who are not disabled — the last USABLE admin is protected.
    pub fn enabled_admin_count(&self) -> i64 {
        self.db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM users WHERE (role = 'admin' OR is_admin != 0) AND disabled = 0",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }

    fn row(&self, user_id: &str) -> Option<UserRecord> {
        self.db
            .lock()
            .query_row(
                &format!("SELECT {COLS} FROM users WHERE user_id = ?1"),
                [user_id],
                to_user,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn get(&self, login_id: &str) -> Option<UserRecord> {
        self.row(&normalize_login_id(login_id))
    }

    pub fn exists(&self, login_id: &str) -> bool {
        self.get(login_id).is_some()
    }

    pub fn list(&self) -> Vec<UserRecord> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare(&format!("SELECT {COLS} FROM users ORDER BY user_id")) else {
            return Vec::new();
        };
        st.query_map([], to_user)
            .map(|it| it.flatten().collect())
            .unwrap_or_default()
    }

    pub fn get_by_agent_token(&self, token: &str) -> Option<UserRecord> {
        if token.is_empty() || token.len() > 256 {
            return None;
        }
        self.db
            .lock()
            .query_row(
                &format!("SELECT {COLS} FROM users WHERE agent_token = ?1"),
                [token],
                to_user,
            )
            .optional()
            .ok()
            .flatten()
    }

    /// `createUser`. The caller validated the password. Errors on a duplicate login id.
    pub fn create_user(&self, login_id: &str, password: &str, role: Role) -> Result<UserRecord, String> {
        let id = normalize_login_id(login_id);
        if id.is_empty() {
            return Err("invalid login id".into());
        }
        if self.row(&id).is_some() {
            return Err("user exists".into());
        }
        let hash = hash_password(password);
        self.db
            .lock()
            .execute(
                "INSERT INTO users(user_id, username, pw_hash, pw_algo, is_admin, role, agent_token, created_at) \
                 VALUES(?1,NULL,?2,'scrypt',?3,?4,?5,?6)",
                params![
                    id,
                    hash,
                    (role == Role::Admin) as i64,
                    role.as_str(),
                    random_b64url(24),
                    now_ms()
                ],
            )
            .map_err(|e| e.to_string())?;
        self.row(&id).ok_or_else(|| "user vanished".into())
    }

    /// `createProvisionedUser`: an account with NO password — a provider-provisioned account can
    /// then only be entered through the provider, where a random password would be a credential
    /// that exists and is never rotated.
    pub fn create_provisioned_user(
        &self,
        login_id: &str,
        role: Role,
        username: Option<&str>,
    ) -> Result<UserRecord, String> {
        let id = normalize_login_id(login_id);
        if id.is_empty() {
            return Err("invalid login id".into());
        }
        if self.row(&id).is_some() {
            return Err("user exists".into());
        }
        self.db
            .lock()
            .execute(
                "INSERT INTO users(user_id, username, pw_hash, pw_algo, is_admin, role, agent_token, created_at) \
                 VALUES(?1,NULL,NULL,NULL,?2,?3,?4,?5)",
                params![
                    id,
                    (role == Role::Admin) as i64,
                    role.as_str(),
                    random_b64url(24),
                    now_ms()
                ],
            )
            .map_err(|e| e.to_string())?;
        if let Some(u) = username.filter(|u| !u.is_empty()) {
            self.set_username(&id, u);
        }
        self.row(&id).ok_or_else(|| "user vanished".into())
    }

    /// Slow (scrypt).
    pub fn verify_password(&self, login_id: &str, password: &str) -> bool {
        let id = normalize_login_id(login_id);
        let hash: Option<String> = self
            .db
            .lock()
            .query_row("SELECT pw_hash FROM users WHERE user_id = ?1", [&id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .flatten();
        verify_hash(hash.as_deref(), password)
    }

    /// Slow (scrypt).
    pub fn set_password(&self, user_id: &str, password: &str) {
        let hash = hash_password(password);
        let _ = self.db.lock().execute(
            "UPDATE users SET pw_hash = ?1, pw_algo = 'scrypt' WHERE user_id = ?2",
            params![hash, user_id],
        );
    }

    /// Display name: control characters stripped, whitespace collapsed, ≤32; empty clears it.
    pub fn set_username(&self, user_id: &str, username: &str) {
        let stripped: String = username
            .chars()
            .filter(|&c| {
                let u = c as u32;
                !(u <= 0x08 || u == 0x0b || u == 0x0c || (0x0e..=0x1f).contains(&u) || (0x7f..=0x9f).contains(&u))
            })
            .collect();
        let name = clean_name(&stripped, 32);
        let v: Option<&str> = (!name.is_empty()).then_some(name.as_str());
        let _ = self
            .db
            .lock()
            .execute("UPDATE users SET username = ?1 WHERE user_id = ?2", params![v, user_id]);
    }

    /// Keeps the legacy `is_admin` flag in sync with the role.
    pub fn set_role(&self, user_id: &str, role: Role) {
        let _ = self.db.lock().execute(
            "UPDATE users SET role = ?1, is_admin = ?2 WHERE user_id = ?3",
            params![role.as_str(), (role == Role::Admin) as i64, user_id],
        );
    }

    pub fn set_admin(&self, user_id: &str, on: bool) {
        self.set_role(user_id, if on { Role::Admin } else { Role::User });
    }

    /// Takes effect immediately: every session lookup checks it.
    pub fn set_disabled(&self, user_id: &str, on: bool) {
        let _ = self.db.lock().execute(
            "UPDATE users SET disabled = ?1 WHERE user_id = ?2",
            params![on as i64, user_id],
        );
    }

    /// Delete the row; the foreign keys take sessions, prefs, positions, grants, rooms and saves
    /// with it. The caller still deletes the private avatar (a row of the shared `assets` table).
    pub fn delete_user(&self, user_id: &str) -> bool {
        self.db
            .lock()
            .execute("DELETE FROM users WHERE user_id = ?1", [user_id])
            .is_ok_and(|n| n > 0)
    }

    pub fn regenerate_agent_token(&self, user_id: &str) -> String {
        let token = random_b64url(24);
        let _ = self.db.lock().execute(
            "UPDATE users SET agent_token = ?1 WHERE user_id = ?2",
            params![token, user_id],
        );
        token
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::temp_db;

    #[test]
    fn create_get_and_roles() {
        let (db, _d) = temp_db();
        let users = UserStore::new(db);
        let u = users.create_user("Ann", "secret1", Role::Admin).unwrap();
        assert_eq!(u.user_id, "ann");
        assert!(u.is_admin && u.has_password);
        assert!(users.create_user("ANN", "secret1", Role::User).is_err());
        assert!(users.verify_password("ann", "secret1"));
        users.set_username("ann", "  Ann\u{7}  Smith ");
        assert_eq!(users.get("ann").unwrap().display_name(), "Ann Smith");
        let p = users.create_provisioned_user("bob", Role::User, Some("Bob")).unwrap();
        assert!(!p.has_password);
        assert!(!users.verify_password("bob", ""));
        assert_eq!(users.admin_count(), 1);
        users.set_disabled("ann", true);
        assert_eq!(users.enabled_admin_count(), 0);
        let tok = users.regenerate_agent_token("bob");
        assert_eq!(users.get_by_agent_token(&tok).unwrap().user_id, "bob");
        assert!(users.delete_user("bob"));
        assert!(users.get("bob").is_none());
    }
}
