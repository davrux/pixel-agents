//! Accounts, sessions and the second factor — the same rows the Node server uses.
//!
//! A port of `server/src/auth.ts` (the credential checks), `totpStore.ts` and `mfaTickets.ts`,
//! deliberately over the SAME tables and the same cookie (`pixel_stream_sid`): a session created
//! by either server is valid on both, which is what lets the two run side by side over one world.
//! The routes live in [`crate::auth_routes`]; this module is the logic they share with the OIDC
//! callback and the account settings.
//!
//! The rules that carry over unchanged, each for the reason given where it lives in TypeScript:
//! - every first factor ends in [`Auth::after_first_factor`], so no path can forget the code;
//! - the second step carries a ticket, never the password (5 min, 5 tries, spent on use);
//! - a TOTP step is accepted once (`last_step`, updated conditionally);
//! - wrong passwords and wrong codes count on one per-account throttle, and wrong ADMIN TOKENS on
//!   one global counter too (the attacker picks the login id, so per-account would not bind);
//! - a disabled or deleted account has no valid session, checked on every lookup;
//! - verification is bounded (scrypt cost from the stored hash is capped), so a stored row cannot
//!   be turned into a CPU or memory DoS.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rand::RngCore;
use rusqlite::{OptionalExtension, params};
use subtle::ConstantTimeEq;

use crate::db::{Db, now_ms};
pub use crate::totp::verify_totp;
use crate::totp::{
    generate_recovery_codes, generate_secret, hash_recovery_code, normalize_code, normalize_recovery_code,
};
use crate::user_store::{MIN_PASSWORD_LEN, Role, UserStore, is_valid_password};

pub const SESSION_COOKIE: &str = "pixel_stream_sid";
/// How long a session lives WITHOUT USE — sliding, as in `appStore.ts`: a session used once less
/// than [`SESSION_RENEW_BELOW_MS`] remains is pushed out to a full TTL again, so a weekly user is
/// never signed out and an abandoned session still dies a week after its last use.
pub const SESSION_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Renew only past half-life: one write per session every 3.5 days, not one per request.
const SESSION_RENEW_BELOW_MS: i64 = SESSION_TTL_MS / 2;
/// How long the BROWSER keeps the cookie, deliberately not the session's lifetime: the row decides,
/// and a cookie that outlives it is inert. Equal lifetimes cannot work with a sliding session — a
/// room join renews the row but cannot set a cookie — so the browser would drop a live session.
/// 400 days is Chrome's cap; the gate re-sends the cookie on every page load (`auth.ts`).
pub const COOKIE_MAX_AGE_SECS: i64 = 400 * 24 * 60 * 60;

/// `getSession`: the account id of a live session, or `None` when it is missing or expired (an
/// expired row is deleted here). Using a session past its half-life renews it. The one lookup both
/// stores use, so the renewal rule cannot exist in one and not the other.
pub(crate) fn live_session(db: &rusqlite::Connection, sid: &str) -> Option<String> {
    if sid.is_empty() || sid.len() > 128 {
        return None;
    }
    let (user_id, expires): (String, i64) = db
        .query_row("SELECT user_id, expires FROM sessions WHERE sid = ?1", [sid], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .ok()??;
    let now = now_ms();
    if now > expires {
        let _ = db.execute("DELETE FROM sessions WHERE sid = ?1", [sid]);
        return None;
    }
    if expires - now < SESSION_RENEW_BELOW_MS {
        let _ = db.execute(
            "UPDATE sessions SET expires = ?1 WHERE sid = ?2",
            params![now + SESSION_TTL_MS, sid],
        );
    }
    Some(user_id)
}

const MAX_LOGIN_FAILS: u32 = 10;
const LOGIN_FAIL_WINDOW: Duration = Duration::from_secs(60);
const MAX_THROTTLE_ENTRIES: usize = 10_000;
const MAX_TOKEN_FAILS: u32 = 20;
const MFA_TICKET_TTL: Duration = Duration::from_secs(5 * 60);
const MFA_TICKET_MAX_TRIES: u32 = 5;
const MAX_TICKETS: usize = 10_000;
const MAX_VERIFY_MEM: u64 = 96 * 1024 * 1024;
const MAX_VERIFY_P: u32 = 4;

const TOO_MANY: &str = "Too many attempts — wait a minute and try again.";

/// Who a request is, once its session checked out.
#[derive(Clone, Debug)]
pub struct User {
    pub user_id: String,
    pub display_name: String,
    pub is_admin: bool,
}

/// The outcome of a first factor: in, or a second factor is owed.
pub enum FirstFactor {
    In(String),
    Ticket(String),
}

/// `TotpStatus`, as `/account/totp` answers it.
#[derive(Clone, Debug, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TotpStatus {
    pub enabled: bool,
    pub pending: bool,
    pub recovery_codes_left: usize,
}

pub struct Auth {
    db: Db,
    throttle: Mutex<HashMap<String, (u32, Instant)>>,
    token_fails: Mutex<(u32, Instant)>,
    tickets: Mutex<HashMap<String, Ticket>>,
}

struct Ticket {
    user_id: String,
    expires: Instant,
    tries: u32,
}

/// `normalizeLoginId`: trimmed, lower case, printable ASCII, at most 32 characters.
pub fn normalize_login_id(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .chars()
        .filter(|c| ('\x21'..='\x7e').contains(c))
        .take(32)
        .collect()
}

fn cap(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Auth {
    /// Open `pixel.db` on its own connection, bringing the schema up to date.
    pub fn open(db_path: &Path) -> Result<Auth, String> {
        let db = Db::open(db_path)?;
        crate::schema::ensure_schema(&db.lock(), db_path);
        Ok(Auth::new(db))
    }

    /// Over an already-open shared connection.
    pub fn new(db: Db) -> Auth {
        Auth {
            db,
            throttle: Mutex::default(),
            token_fails: Mutex::new((0, Instant::now())),
            tickets: Mutex::default(),
        }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    fn users(&self) -> UserStore {
        UserStore::new(self.db.clone())
    }

    /// The account behind a session id, if the session is live and the account exists and is
    /// enabled (`getSession` + the disabled check of `userIdFromCookie`).
    pub fn session_user(&self, sid: &str) -> Option<User> {
        let user_id = live_session(&self.db.lock(), sid)?;
        self.user(&user_id)
    }

    /// An enabled account by id.
    pub fn user(&self, user_id: &str) -> Option<User> {
        let u = self.users().get(user_id)?;
        if u.disabled || u.user_id != user_id {
            return None;
        }
        Some(User {
            display_name: u.display_name().to_owned(),
            is_admin: u.is_admin,
            user_id: u.user_id,
        })
    }

    /// `createSession`: a 256-bit opaque id, the cookie value AND the desktop bearer.
    pub fn create_session(&self, user_id: &str) -> Result<String, String> {
        let mut b = [0u8; 32];
        rand::rng().fill_bytes(&mut b);
        let sid = URL_SAFE_NO_PAD.encode(b);
        self.db
            .lock()
            .execute(
                "INSERT INTO sessions(sid, user_id, expires) VALUES(?1, ?2, ?3)",
                params![sid, user_id, now_ms() + SESSION_TTL_MS],
            )
            .map_err(|e| e.to_string())?;
        Ok(sid)
    }

    pub fn delete_session(&self, sid: &str) {
        let _ = self.db.lock().execute("DELETE FROM sessions WHERE sid = ?1", [sid]);
    }

    /// `verifyLogin`: password check under the per-account throttle. Slow (scrypt).
    pub fn verify_login(&self, raw_login: &str, password: &str) -> Result<String, (u16, &'static str)> {
        let login = normalize_login_id(raw_login);
        if login.is_empty() {
            return Err((401, "Enter a login id."));
        }
        if self.throttled(&login) {
            return Err((429, TOO_MANY));
        }
        let password = cap(password, 256);
        let row: Option<(Option<String>, i64)> = self
            .db
            .lock()
            .query_row(
                "SELECT pw_hash, disabled FROM users WHERE user_id = ?1",
                [&login],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        let ok = row.as_ref().is_some_and(|(h, _)| verify_hash(h.as_deref(), &password));
        if !ok {
            self.note_fail(&login);
            return Err((401, "Invalid login id or password."));
        }
        // After the password, so a wrong guess cannot reveal that the account is disabled.
        if row.is_some_and(|(_, d)| d != 0) {
            return Err((403, "This account has been disabled."));
        }
        self.clear_fails(&login);
        Ok(login)
    }

    /// `verifyRegistration`: create an account (or make an existing one an admin) with the admin
    /// token. `None` token configured: refused before looking at anything. Slow (scrypt).
    pub fn verify_registration(
        &self,
        raw_login: &str,
        password: &str,
        token: &str,
        admin_token: Option<&str>,
    ) -> Result<String, (u16, String)> {
        let login = normalize_login_id(raw_login);
        let password = cap(password, 256);
        let token = cap(token, 512);
        let Some(admin_token) = admin_token.filter(|t| !t.is_empty()) else {
            return Err((403, "Account creation is disabled on this server.".into()));
        };
        if login.is_empty() {
            return Err((401, "Enter a login id.".into()));
        }
        if self.throttled(&login) || self.token_guess_throttled() {
            return Err((429, TOO_MANY.into()));
        }
        if token.is_empty() {
            return Err((401, "An admin token is required to create an account.".into()));
        }
        if !crate::secret::secret_equals(&token, admin_token) {
            self.note_fail(&login);
            self.note_token_fail();
            return Err((401, "Invalid admin token.".into()));
        }
        let users = self.users();
        if let Some(existing) = users.get(&login) {
            // The master token does not override a suspension.
            if existing.disabled {
                return Err((403, "This account has been disabled.".into()));
            }
            users.set_admin(&existing.user_id, true);
            self.clear_fails(&login);
            return Ok(existing.user_id);
        }
        if !is_valid_password(&password) {
            return Err((
                401,
                format!("A password (min {MIN_PASSWORD_LEN} chars) is required to create a user."),
            ));
        }
        let u = users
            .create_user(&login, &password, Role::Admin)
            .map_err(|e| (500, e))?;
        self.clear_fails(&login);
        Ok(u.user_id)
    }

    /// `verifyCredentials` (`/desktop/token`): a request carrying a token is a registration.
    pub fn verify_credentials(
        &self,
        login: &str,
        password: &str,
        token: &str,
        admin_token: Option<&str>,
    ) -> Result<String, (u16, String)> {
        if token.is_empty() {
            self.verify_login(login, password).map_err(|(c, m)| (c, m.to_owned()))
        } else {
            self.verify_registration(login, password, token, admin_token)
        }
    }

    /// `afterFirstFactor`: the one door every first factor goes through.
    pub fn after_first_factor(&self, user_id: String) -> FirstFactor {
        if self.totp_enabled(&user_id) {
            FirstFactor::Ticket(self.issue_ticket(&user_id))
        } else {
            FirstFactor::In(user_id)
        }
    }

    /// `verifySecondFactor`. The error carries whether the ticket is still usable.
    pub fn verify_second_factor(&self, ticket: &str, code: &str) -> Result<String, (u16, &'static str, bool)> {
        let ticket = cap(ticket, 64);
        let Some(user_id) = self.ticket_user(&ticket) else {
            return Err((401, "That sign-in expired — enter your password again.", false));
        };
        if self.throttled(&user_id) {
            return Err((429, TOO_MANY, true));
        }
        if !self.totp_verify(&user_id, code) {
            self.note_fail(&user_id);
            self.note_ticket_fail(&ticket);
            let alive = self.ticket_user(&ticket).is_some();
            return Err((401, "That code is not right.", alive));
        }
        self.tickets.lock().unwrap_or_else(|p| p.into_inner()).remove(&ticket);
        if self.user(&user_id).is_none() {
            return Err((403, "This account has been disabled.", false));
        }
        self.clear_fails(&user_id);
        Ok(user_id)
    }

    /// `reauthenticate`: prove it is the owner at a signed-in session before a change to how the
    /// account signs in. Shares the login throttle, so a hijacked session is not a side door for
    /// password guessing. `code` is checked (and consumed) only when given. Slow (scrypt).
    pub fn reauthenticate(&self, user_id: &str, password: &str, code: Option<&str>) -> Result<(), (u16, &'static str)> {
        if self.throttled(user_id) {
            return Err((429, TOO_MANY));
        }
        if !self.users().verify_password(user_id, &cap(password, 256)) {
            self.note_fail(user_id);
            return Err((403, "Your password is not right."));
        }
        if let Some(code) = code
            && !self.totp_verify(user_id, code)
        {
            self.note_fail(user_id);
            return Err((403, "That code is not right."));
        }
        Ok(())
    }

    // --- throttle -------------------------------------------------------------------------------

    pub fn throttled(&self, key: &str) -> bool {
        let mut t = self.throttle.lock().unwrap_or_else(|p| p.into_inner());
        match t.get(key) {
            Some(&(_, until)) if Instant::now() > until => {
                t.remove(key);
                false
            }
            Some(&(n, _)) => n >= MAX_LOGIN_FAILS,
            None => false,
        }
    }

    pub fn note_fail(&self, key: &str) {
        let mut t = self.throttle.lock().unwrap_or_else(|p| p.into_inner());
        if t.len() > MAX_THROTTLE_ENTRIES {
            t.clear(); // bound memory, as the TypeScript version does
        }
        let now = Instant::now();
        let e = t.entry(key.to_owned()).or_insert((0, now));
        if now > e.1 {
            e.0 = 0;
        }
        e.0 += 1;
        e.1 = now + LOGIN_FAIL_WINDOW; // sliding: sustained attempts stay cooled down
    }

    pub fn clear_fails(&self, key: &str) {
        self.throttle.lock().unwrap_or_else(|p| p.into_inner()).remove(key);
    }

    fn token_guess_throttled(&self) -> bool {
        let mut t = self.token_fails.lock().unwrap_or_else(|p| p.into_inner());
        if Instant::now() > t.1 {
            t.0 = 0;
            return false;
        }
        t.0 >= MAX_TOKEN_FAILS
    }

    fn note_token_fail(&self) {
        let mut t = self.token_fails.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if now > t.1 {
            t.0 = 0;
        }
        t.0 += 1;
        t.1 = now + LOGIN_FAIL_WINDOW;
    }

    // --- MFA tickets ----------------------------------------------------------------------------

    fn issue_ticket(&self, user_id: &str) -> String {
        let mut t = self.tickets.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        t.retain(|_, v| v.expires > now);
        if t.len() >= MAX_TICKETS
            && let Some(k) = t.iter().min_by_key(|(_, v)| v.expires).map(|(k, _)| k.clone())
        {
            t.remove(&k);
        }
        let mut b = [0u8; 24];
        rand::rng().fill_bytes(&mut b);
        let id = URL_SAFE_NO_PAD.encode(b);
        t.insert(
            id.clone(),
            Ticket {
                user_id: user_id.to_owned(),
                expires: now + MFA_TICKET_TTL,
                tries: 0,
            },
        );
        id
    }

    fn ticket_user(&self, id: &str) -> Option<String> {
        let mut t = self.tickets.lock().unwrap_or_else(|p| p.into_inner());
        let v = t.get(id)?;
        if v.expires <= Instant::now() {
            t.remove(id);
            return None;
        }
        Some(v.user_id.clone())
    }

    fn note_ticket_fail(&self, id: &str) {
        let mut t = self.tickets.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(v) = t.get_mut(id) {
            v.tries += 1;
            if v.tries >= MFA_TICKET_MAX_TRIES {
                t.remove(id);
            }
        }
    }

    // --- TOTP store (`totpStore.ts`) --------------------------------------------------------------

    fn totp_row(&self, user_id: &str) -> Option<(String, i64, i64, String)> {
        self.db
            .lock()
            .query_row(
                "SELECT secret, enabled, last_step, recovery FROM user_totp WHERE user_id = ?1",
                [user_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn totp_enabled(&self, user_id: &str) -> bool {
        self.totp_row(user_id).is_some_and(|r| r.1 == 1)
    }

    pub fn totp_status(&self, user_id: &str) -> TotpStatus {
        let r = self.totp_row(user_id);
        let enabled = r.as_ref().is_some_and(|r| r.1 == 1);
        TotpStatus {
            enabled,
            pending: r.as_ref().is_some_and(|r| r.1 != 1),
            recovery_codes_left: if enabled {
                r.map(|r| parse_recovery(&r.3).len()).unwrap_or(0)
            } else {
                0
            },
        }
    }

    /// Begin (or restart) an enrolment. `None` if 2FA is already on.
    pub fn totp_begin_enrolment(&self, user_id: &str) -> Option<String> {
        if self.totp_enabled(user_id) {
            return None;
        }
        let secret = generate_secret();
        self.db
            .lock()
            .execute(
                "INSERT INTO user_totp(user_id, secret, enabled, last_step, recovery, created_at) VALUES(?1,?2,0,-1,'[]',?3)                  ON CONFLICT(user_id) DO UPDATE SET secret = excluded.secret, enabled = 0, last_step = -1, recovery = '[]',                  created_at = excluded.created_at",
                params![user_id, secret, now_ms()],
            )
            .ok()?;
        Some(secret)
    }

    /// Finish an enrolment with a code; the plaintext recovery codes, the only time they exist here.
    pub fn totp_confirm_enrolment(&self, user_id: &str, code: &str) -> Option<Vec<String>> {
        let (secret, enabled, last_step, _) = self.totp_row(user_id)?;
        if enabled == 1 {
            return None;
        }
        let step = verify_totp(&secret, &normalize_code(code), now_ms() as u64, last_step)?;
        let codes = generate_recovery_codes();
        let hashes: Vec<String> = codes.iter().map(|c| hash_recovery_code(c)).collect();
        let n = self
            .db
            .lock()
            .execute(
                "UPDATE user_totp SET enabled = 1, last_step = ?1, recovery = ?2 WHERE user_id = ?3 AND enabled = 0",
                params![step, serde_json::to_string(&hashes).unwrap_or_default(), user_id],
            )
            .ok()?;
        (n == 1).then_some(codes)
    }

    /// The secret of a PENDING enrolment. Never for an enabled row.
    pub fn totp_pending_secret(&self, user_id: &str) -> Option<String> {
        self.totp_row(user_id).filter(|r| r.1 != 1).map(|r| r.0)
    }

    pub fn totp_regenerate_recovery_codes(&self, user_id: &str) -> Option<Vec<String>> {
        if !self.totp_enabled(user_id) {
            return None;
        }
        let codes = generate_recovery_codes();
        let hashes: Vec<String> = codes.iter().map(|c| hash_recovery_code(c)).collect();
        self.db
            .lock()
            .execute(
                "UPDATE user_totp SET recovery = ?1 WHERE user_id = ?2",
                params![serde_json::to_string(&hashes).unwrap_or_default(), user_id],
            )
            .ok()?;
        Some(codes)
    }

    /// Remove 2FA (or a pending enrolment). Also what an admin's `resetTotp` does — an admin can
    /// only REMOVE someone's second factor, never set it.
    pub fn totp_disable(&self, user_id: &str) -> bool {
        self.db
            .lock()
            .execute("DELETE FROM user_totp WHERE user_id = ?1", [user_id])
            .is_ok_and(|n| n > 0)
    }

    /// `totpStore.verify`: a 6-digit code (once per step) or a recovery code (spent). False for an
    /// account without 2FA — "no factor configured" never reads as "factor accepted".
    pub fn totp_verify(&self, user_id: &str, raw: &str) -> bool {
        let Some((secret, enabled, last_step, recovery)) = self.totp_row(user_id) else {
            return false;
        };
        if enabled != 1 {
            return false;
        }
        let code = normalize_code(raw);
        if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
            let Some(step) = verify_totp(&secret, &code, now_ms() as u64, last_step) else {
                return false;
            };
            return self
                .db
                .lock()
                .execute(
                    "UPDATE user_totp SET last_step = ?1 WHERE user_id = ?2 AND last_step = ?3",
                    params![step, user_id, last_step],
                )
                .is_ok_and(|n| n == 1);
        }
        let norm = normalize_recovery_code(raw);
        if norm.len() != 10 {
            return false;
        }
        let mut hashes = parse_recovery(&recovery);
        let h = hash_recovery_code(&norm);
        let Some(idx) = hashes.iter().position(|x| *x == h) else {
            return false;
        };
        hashes.remove(idx);
        let next = serde_json::to_string(&hashes).unwrap_or_else(|_| "[]".into());
        self.db
            .lock()
            .execute(
                "UPDATE user_totp SET recovery = ?1 WHERE user_id = ?2 AND recovery = ?3",
                params![next, user_id, recovery],
            )
            .is_ok_and(|n| n == 1)
    }
}

fn parse_recovery(json: &str) -> Vec<String> {
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(serde_json::Value::Array(a)) => a.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    }
}

/// `verifyHash`: `scrypt$N$r$p$salt$hash`, with the cost bounded before any work is done.
pub fn verify_hash(stored: Option<&str>, password: &str) -> bool {
    let Some(stored) = stored else { return false };
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 6 || parts[0] != "scrypt" {
        return false;
    }
    let (Ok(n), Ok(r), Ok(p)) = (
        parts[1].parse::<u64>(),
        parts[2].parse::<u32>(),
        parts[3].parse::<u32>(),
    ) else {
        return false;
    };
    if n < 2 || !n.is_power_of_two() || r < 1 || !(1..=MAX_VERIFY_P).contains(&p) || 128 * n * r as u64 > MAX_VERIFY_MEM
    {
        return false;
    }
    let (Ok(salt), Ok(expected)) = (STANDARD.decode(parts[4]), STANDARD.decode(parts[5])) else {
        return false;
    };
    if expected.is_empty() || expected.len() > 64 {
        return false;
    }
    let Ok(params) = scrypt::Params::new(n.trailing_zeros() as u8, r, p, expected.len()) else {
        return false;
    };
    let mut actual = vec![0u8; expected.len()];
    if scrypt::scrypt(password.as_bytes(), &salt, &params, &mut actual).is_err() {
        return false;
    }
    actual.ct_eq(&expected).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_vector() {
        // RFC 6238 appendix B: secret "12345678901234567890", T = 59 s -> 94287082 (8 digits),
        // whose last six are 287082.
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        assert_eq!(verify_totp(secret, "287082", 59_000, -1), Some(1));
        assert_eq!(
            verify_totp(secret, "287082", 59_000, 1),
            None,
            "a step is accepted once"
        );
    }

    #[test]
    fn scrypt_format_round_trip() {
        // Produced by Node's crypto.scryptSync('correct horse', 16 × 0x07, 32, {N:16384, r:8, p:1}),
        // i.e. exactly what server/src/pwhash.ts stores, salt fixed for the test.
        let stored = "scrypt$16384$8$1$BwcHBwcHBwcHBwcHBwcHBw==$5TRHB2ApnfGdNDl3bNPaEguAozb+v0jyBBXcGVyselY=";
        assert!(verify_hash(Some(stored), "correct horse"));
        assert!(!verify_hash(Some(stored), "wrong"));
        // A stored cost above the bound is refused before any work.
        let greedy = stored.replace("$16384$", "$1048576$");
        assert!(!verify_hash(Some(&greedy), "correct horse"));
    }

    #[test]
    fn login_ids_normalize_like_typescript() {
        assert_eq!(normalize_login_id("  Meik\u{e4}X "), "meikx");
        assert_eq!(normalize_login_id(&"a".repeat(40)).len(), 32);
    }
}
