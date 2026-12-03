//! Turning a provider identity into an account — a port of `server/src/oidc/provision.ts` and
//! `identityStore.ts`.
//!
//! The account is keyed to the provider's immutable `sub`; the login id is derived (from
//! `preferred_username`, then the email's local part) for readability only, and a collision gets a
//! suffix. A first login may adopt the local account whose login id matches when
//! `PIXEL_OIDC_CLAIM_EXISTING` is on — and never one already linked to another subject. Roles are
//! read from userinfo AND the ID token, from the configured claim and anything matching Zitadel's
//! project-roles URN; `groups` and a bare `roles` are deliberately not consulted.

use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use sha2::Digest;

use super::OidcConfig;
use crate::auth::normalize_login_id;
use crate::db::{Db, now_ms};
use crate::user_store::{Role, UserStore};

/// The provider key stored beside the subject.
pub const PROVIDER: &str = "oidc";
const MAX_CLAIM_LEN: usize = 256;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Claims {
    pub sub: String,
    pub preferred_username: String,
    pub email: String,
    pub name: String,
    pub roles: Vec<String>,
}

// ── identity store ──────────────────────────────────────────────

pub fn user_id_for(db: &Db, subject: &str) -> Option<String> {
    db.lock()
        .query_row(
            "SELECT user_id FROM oauth_identities WHERE provider = ?1 AND subject = ?2",
            params![PROVIDER, subject],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
}

/// The subject this account is connected to, with when.
pub fn link_for(db: &Db, user_id: &str) -> Option<(String, i64)> {
    db.lock()
        .query_row(
            "SELECT subject, created_at FROM oauth_identities WHERE provider = ?1 AND user_id = ?2",
            params![PROVIDER, user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten()
}

pub fn link(db: &Db, subject: &str, user_id: &str) {
    let _ = db.lock().execute(
        "INSERT OR REPLACE INTO oauth_identities(provider, subject, user_id, created_at) VALUES(?1,?2,?3,?4)",
        params![PROVIDER, subject, user_id, now_ms()],
    );
}

pub fn unlink(db: &Db, user_id: &str) -> bool {
    db.lock()
        .execute(
            "DELETE FROM oauth_identities WHERE provider = ?1 AND user_id = ?2",
            params![PROVIDER, user_id],
        )
        .is_ok_and(|n| n > 0)
}

// ── claims ──────────────────────────────────────────────────────

fn as_string(v: Option<&Value>) -> String {
    v.and_then(Value::as_str)
        .map(|s| s.trim().chars().take(MAX_CLAIM_LEN).collect())
        .unwrap_or_default()
}

/// `^urn:zitadel:iam:org:project:(?:[^:]+:)?roles$`
fn is_zitadel_roles_urn(k: &str) -> bool {
    let Some(rest) = k.strip_prefix("urn:zitadel:iam:org:project:") else {
        return false;
    };
    if rest == "roles" {
        return true;
    }
    rest.strip_suffix(":roles")
        .is_some_and(|mid| !mid.is_empty() && !mid.contains(':'))
}

fn roles_in(p: &Value, cfg: &OidcConfig) -> Vec<String> {
    let mut out = Vec::new();
    let Some(obj) = p.as_object() else { return out };
    for (k, raw) in obj {
        if k != &cfg.roles_claim && !is_zitadel_roles_urn(k) {
            continue;
        }
        match raw {
            Value::Array(a) => out.extend(a.iter().filter_map(|r| r.as_str().map(str::to_owned))),
            Value::Object(o) => out.extend(o.keys().cloned()),
            _ => {}
        }
    }
    out
}

/// `readClaims`.
pub fn read_claims(payload: &Value, cfg: &OidcConfig, id_token: Option<&Value>) -> Result<Claims, String> {
    if !payload.is_object() {
        return Err("The identity provider returned no profile.".into());
    }
    let sub = as_string(payload.get("sub"));
    if sub.is_empty() {
        return Err("The identity provider returned no subject for this user.".into());
    }
    let mut roles: Vec<String> = Vec::new();
    for r in roles_in(payload, cfg)
        .into_iter()
        .chain(id_token.map(|t| roles_in(t, cfg)).unwrap_or_default())
    {
        let r: String = r.trim().chars().take(MAX_CLAIM_LEN).collect();
        if !r.is_empty() && !roles.contains(&r) && roles.len() < 100 {
            roles.push(r);
        }
    }
    let given = as_string(payload.get("given_name"));
    let family = as_string(payload.get("family_name"));
    let name = as_string(payload.get("name"));
    let name = if name.is_empty() {
        [given, family]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        name
    };
    Ok(Claims {
        sub,
        preferred_username: as_string(payload.get("preferred_username")),
        email: as_string(payload.get("email")),
        name,
        roles,
    })
}

/// `deriveLoginId`: readable, not identity.
pub fn derive_login_id(c: &Claims) -> String {
    let local = |s: &str| s.split('@').next().unwrap_or("").to_owned();
    for cand in [local(&c.preferred_username), local(&c.email)] {
        let id = normalize_login_id(&cand);
        if !id.is_empty() {
            return id;
        }
    }
    format!(
        "oidc-{}",
        &crate::text::hex(&sha2::Sha256::digest(c.sub.as_bytes()))[..12]
    )
}

fn free_login_id(users: &UserStore, base: &str) -> Result<String, String> {
    if !users.exists(base) {
        return Ok(base.to_owned());
    }
    let head = |n: usize| base.chars().take(n).collect::<String>();
    for n in 2..=9 {
        let id = normalize_login_id(&format!("{}-{n}", head(30)));
        if !id.is_empty() && !users.exists(&id) {
            return Ok(id);
        }
    }
    for _ in 0..5 {
        let mut b = [0u8; 3];
        rand::RngCore::fill_bytes(&mut rand::rng(), &mut b);
        let id = normalize_login_id(&format!("{}-{}", head(25), crate::text::hex(&b)));
        if !id.is_empty() && !users.exists(&id) {
            return Ok(id);
        }
    }
    Err(format!("no free login id near \"{base}\""))
}

/// `resolveOidcUser`: `Ok((user_id, created))` or `Err((status, message))`. Blocking.
pub fn resolve_user(db: &Db, claims: &Claims, cfg: &OidcConfig) -> Result<(String, bool), (u16, String)> {
    let users = UserStore::new(db.clone());
    let linked = user_id_for(db, &claims.sub).filter(|u| users.exists(u));
    let mut created = false;
    let user_id = match linked {
        Some(u) => u,
        None => {
            let base = derive_login_id(claims);
            let existing = users.get(&base);
            let adoptable = existing
                .as_ref()
                .is_some_and(|e| cfg.claim_existing && link_for(db, &e.user_id).is_none());
            let id = if adoptable {
                let id = existing.map(|e| e.user_id).unwrap_or_default();
                tracing::info!("[oidc] linked provider subject to existing account \"{id}\" (login id matched)");
                id
            } else {
                let id = free_login_id(&users, &base).map_err(|e| (500, e))?;
                let u = users
                    .create_provisioned_user(&id, Role::User, Some(&claims.name))
                    .map_err(|e| (500, e))?;
                created = true;
                tracing::info!("[oidc] provisioned account \"{}\"", u.user_id);
                u.user_id
            };
            link(db, &claims.sub, &id);
            id
        }
    };
    let Some(user) = users.get(&user_id) else {
        return Err((500, "Could not create an account for this login.".into()));
    };
    // A suspension holds against every way in.
    if user.disabled {
        return Err((403, "This account has been disabled.".into()));
    }
    if !claims.name.is_empty() && claims.name != user.username {
        users.set_username(&user.user_id, &claims.name);
    }
    sync_admin_role(&users, &user.user_id, claims, cfg);
    Ok((user.user_id, created))
}

/// Grant or revoke admin from the provider's roles — never the last usable admin.
fn sync_admin_role(users: &UserStore, user_id: &str, claims: &Claims, cfg: &OidcConfig) {
    let Some(role) = cfg.admin_role.as_deref() else { return };
    let should = claims.roles.iter().any(|r| r == role);
    tracing::info!(
        "[oidc] \"{user_id}\" roles from the provider: {} — \"{role}\" {}",
        if claims.roles.is_empty() {
            "(none)".to_owned()
        } else {
            claims.roles.iter().take(20).cloned().collect::<Vec<_>>().join(", ")
        },
        if should { "present" } else { "absent" }
    );
    let Some(u) = users.get(user_id) else { return };
    if u.is_admin == should {
        return;
    }
    if !should && users.enabled_admin_count() <= 1 {
        tracing::warn!("[oidc] NOT revoking admin from \"{user_id}\": it is the last usable admin account.");
        return;
    }
    users.set_admin(user_id, should);
    tracing::info!(
        "[oidc] {} admin for \"{user_id}\" from the provider's roles",
        if should { "granted" } else { "revoked" }
    );
}

/// `linkOidcAccount`: `Ok(already)`.
pub fn link_account(db: &Db, user_id: &str, subject: &str, label: &str) -> Result<bool, String> {
    let users = UserStore::new(db.clone());
    let Some(u) = users.get(user_id) else {
        return Err("That account no longer exists.".into());
    };
    if u.disabled {
        return Err("This account has been disabled.".into());
    }
    match user_id_for(db, subject) {
        Some(owner) if owner == u.user_id => return Ok(true),
        Some(_) => {
            return Err(format!(
                "That {label} account is already connected to another user here."
            ));
        }
        None => {}
    }
    if link_for(db, &u.user_id).is_some() {
        return Err(format!(
            "This account is already connected to a different {label} account. Disconnect that one first."
        ));
    }
    link(db, subject, &u.user_id);
    tracing::info!("[oidc] \"{}\" connected a {label} identity to their account", u.user_id);
    Ok(false)
}

/// `unlinkOidcAccount`: refused when the provider is the account's only way in.
pub fn unlink_account(db: &Db, user_id: &str, label: &str) -> Result<(), String> {
    let users = UserStore::new(db.clone());
    let Some(u) = users.get(user_id) else {
        return Err("That account no longer exists.".into());
    };
    if link_for(db, &u.user_id).is_none() {
        return Err(format!("This account is not connected to {label}."));
    }
    if !u.has_password {
        return Err(format!(
            "Set a password first: {label} is currently the only way into this account, so disconnecting it would lock you out."
        ));
    }
    unlink(db, &u.user_id);
    Ok(())
}
