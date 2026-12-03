//! Single sign-on with an OpenID Connect provider (Zitadel) — a port of `server/src/oidc/*`.
//!
//! Additive, never a replacement: the admin token stays the break-glass path. The rules that carry
//! over, each tested:
//! - **the subject is the identity** (`oauth_identities`, keyed by the provider's immutable `sub`);
//! - **every claim acted on came from this server's own exchange** (code redeemed and userinfo read
//!   over TLS against endpoints the issuer's discovery named on its own origin), so no JWT
//!   verification is needed (OIDC §3.1.3.7);
//! - **the callback needs the state cookie** set when the browser flow started (login CSRF);
//! - **the provider may own roles, but not the last admin**;
//! - **a provisioned account has no password**;
//! - **a link ends in a confirmation page** naming both identities.
//!
//! Configuration is split in two halves ([`settings`]): what an admin may write from the panel,
//! and what stays in the environment (the client secret, the roles claim, `CLAIM_EXISTING`,
//! `END_SESSION`). An overridden issuer or client id withholds the secret.

pub mod pending;
pub mod provision;
pub mod routes;
pub mod settings;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::ApiState;

/// The provider-side settings that come from the environment (`readConfig`). Read once at boot
/// into [`crate::ApiConfig::oidc_env`]; tests construct it directly.
#[derive(Clone, Debug, Default)]
pub struct OidcEnv {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_uri: String,
    pub scopes: String,
    pub label: String,
    pub admin_role: Option<String>,
    pub roles_claim: String,
    pub claim_existing: bool,
    pub end_session: bool,
}

impl OidcEnv {
    /// From `PIXEL_OIDC_*`. `None` when the environment names no complete provider.
    pub fn from_env() -> Option<OidcEnv> {
        let env = |n: &str| std::env::var(n).unwrap_or_default().trim().to_owned();
        let flag = |n: &str, d: bool| match env(n).to_lowercase().as_str() {
            "" => d,
            v => matches!(v, "1" | "true" | "yes" | "on"),
        };
        let issuer = env("PIXEL_OIDC_ISSUER").trim_end_matches('/').to_owned();
        let client_id = env("PIXEL_OIDC_CLIENT_ID");
        let redirect_uri = env("PIXEL_OIDC_REDIRECT_URI");
        if issuer.is_empty() && client_id.is_empty() && redirect_uri.is_empty() {
            return None;
        }
        if issuer.is_empty() || client_id.is_empty() || redirect_uri.is_empty() {
            tracing::warn!(
                "[oidc] the environment names no complete provider — the admin panel can supply the issuer, client id and redirect URI"
            );
            return None;
        }
        let abs = |u: &str| u.starts_with("http://") || u.starts_with("https://");
        if !abs(&issuer) || !abs(&redirect_uri) {
            tracing::error!(
                "[oidc] login disabled — PIXEL_OIDC_ISSUER and PIXEL_OIDC_REDIRECT_URI must be absolute URLs"
            );
            return None;
        }
        let nonempty = |n: &str, d: &str| Some(env(n)).filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_owned());
        Some(OidcEnv {
            issuer,
            client_id,
            client_secret: Some(env("PIXEL_OIDC_CLIENT_SECRET")).filter(|s| !s.is_empty()),
            redirect_uri,
            scopes: nonempty("PIXEL_OIDC_SCOPES", "openid profile email"),
            label: nonempty("PIXEL_OIDC_LABEL", "Zitadel"),
            admin_role: Some(env("PIXEL_OIDC_ADMIN_ROLE")).filter(|s| !s.is_empty()),
            roles_claim: nonempty("PIXEL_OIDC_ROLES_CLAIM", "urn:zitadel:iam:org:project:roles"),
            claim_existing: flag("PIXEL_OIDC_CLAIM_EXISTING", true),
            end_session: flag("PIXEL_OIDC_END_SESSION", false),
        })
    }
}

/// The provider in force right now (`oidcConfig`), merged per call from the environment and the
/// panel's override.
#[derive(Clone, Debug, PartialEq)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    /// `None` for a public client — and whenever the issuer or client id is overridden.
    pub client_secret: Option<String>,
    pub redirect_uri: String,
    pub scopes: String,
    pub label: String,
    pub admin_role: Option<String>,
    pub roles_claim: String,
    pub claim_existing: bool,
    pub end_session: bool,
}

fn has_openid(scopes: &str) -> bool {
    scopes.split_whitespace().any(|t| t == "openid")
}

/// `oidcConfig`: `None` when neither side names a complete connection.
pub fn oidc_config(state: &ApiState) -> Option<OidcConfig> {
    let env = state.config.oidc_env.as_ref();
    let o = settings::connection_override(&state.app);
    let pick = |a: &str, b: Option<&str>| {
        if a.is_empty() {
            b.unwrap_or("").to_owned()
        } else {
            a.to_owned()
        }
    };
    let issuer = pick(&o.issuer, env.map(|e| e.issuer.as_str()));
    let client_id = pick(&o.client_id, env.map(|e| e.client_id.as_str()));
    let redirect_uri = pick(&o.redirect_uri, env.map(|e| e.redirect_uri.as_str()));
    if issuer.is_empty() || client_id.is_empty() || redirect_uri.is_empty() {
        return None;
    }
    // The secret belongs to the client the ENVIRONMENT named; point either half of that identity
    // elsewhere and it is withheld, so a hostile issuer cannot collect it on the next login.
    let connection_is_envs = o.issuer.is_empty() && o.client_id.is_empty();
    let scopes = pick(&o.scopes, env.map(|e| e.scopes.as_str()));
    let scopes = if scopes.is_empty() {
        "openid profile email".to_owned()
    } else {
        scopes
    };
    Some(OidcConfig {
        issuer,
        client_id,
        client_secret: if connection_is_envs {
            env.and_then(|e| e.client_secret.clone())
        } else {
            None
        },
        redirect_uri,
        scopes: if has_openid(&scopes) {
            scopes
        } else {
            format!("openid {scopes}")
        },
        label: env.map(|e| e.label.clone()).unwrap_or_else(|| "Zitadel".into()),
        admin_role: Some(o.admin_role.clone())
            .filter(|r| !r.is_empty())
            .or_else(|| env.and_then(|e| e.admin_role.clone())),
        roles_claim: env
            .map(|e| e.roles_claim.clone())
            .unwrap_or_else(|| "urn:zitadel:iam:org:project:roles".into()),
        claim_existing: env.is_none_or(|e| e.claim_existing),
        end_session: env.is_some_and(|e| e.end_session),
    })
}

/// What the sign-in surfaces show (`presentation.ts`).
pub struct Presentation {
    pub label: String,
    pub button_visible: bool,
    pub auto_redirect: bool,
}

/// Synchronous (reads `settings`).
pub fn presentation(state: &ApiState) -> Presentation {
    let p = settings::presentation(&state.app);
    let label = p
        .label
        .clone()
        .or_else(|| state.config.oidc_env.as_ref().map(|e| e.label.clone()))
        .unwrap_or_else(|| "Zitadel".into());
    let visible = oidc_config(state).is_some() && p.show_button;
    Presentation {
        label,
        button_visible: visible,
        auto_redirect: visible && p.auto_redirect,
    }
}

/// The endpoints a flow uses, from the provider's discovery document.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub authorization: String,
    pub token: String,
    pub userinfo: String,
    pub end_session: Option<String>,
}

const DISCOVERY_TTL: Duration = Duration::from_secs(60 * 60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
/// Enough for any real discovery document or userinfo response; refuses a hose.
const MAX_JSON_BYTES: u64 = 256 * 1024;

/// The discovery cache, keyed by issuer (an admin can change it at runtime).
#[derive(Default)]
pub struct DiscoveryCache(Mutex<Option<(String, Instant, Endpoints)>>);

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(FETCH_TIMEOUT))
        .max_redirects(0)
        .build()
        .into()
}

/// `fetchJsonBounded`: a JSON fetch that cannot hang and cannot be made to allocate without bound.
/// Blocking.
pub fn fetch_json_bounded(req: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> Result<Value, String> {
    finish(req.call())
}

fn finish(res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, String> {
    let mut res = res.map_err(|e| e.to_string())?;
    let status = res.status();
    let text = res
        .body_mut()
        .with_config()
        .limit(MAX_JSON_BYTES)
        .read_to_string()
        .map_err(|e| format!("response unreadable or over {MAX_JSON_BYTES} bytes: {e}"))?;
    if !status.is_success() {
        let head: String = text.chars().take(400).collect();
        return Err(format!("answered {}: {head}", status.as_u16()));
    }
    serde_json::from_str(&text).map_err(|_| "did not answer JSON".into())
}

fn origin(u: &str) -> Option<String> {
    let u = url::Url::parse(u).ok()?;
    Some(u.origin().ascii_serialization())
}

/// `discover`: the endpoints, each required to be on the issuer's own origin. Blocking.
pub fn discover(state: &ApiState, cfg: &OidcConfig) -> Result<Endpoints, String> {
    {
        let c = state.discovery.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((iss, at, e)) = c.as_ref()
            && *iss == cfg.issuer
            && at.elapsed() < DISCOVERY_TTL
        {
            return Ok(e.clone());
        }
    }
    let url = format!("{}/.well-known/openid-configuration", cfg.issuer);
    let doc = fetch_json_bounded(agent().get(&url)).map_err(|e| format!("{url}: {e}"))?;
    let s = |k: &str| doc.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let e = Endpoints {
        authorization: s("authorization_endpoint"),
        token: s("token_endpoint"),
        userinfo: s("userinfo_endpoint"),
        end_session: Some(s("end_session_endpoint")).filter(|v| !v.is_empty()),
    };
    let issuer_origin = origin(&cfg.issuer);
    for (name, v) in [
        ("authorization_endpoint", &e.authorization),
        ("token_endpoint", &e.token),
        ("userinfo_endpoint", &e.userinfo),
    ] {
        if v.is_empty() {
            return Err(format!("{url} names no {name}"));
        }
        if origin(v).is_none() || origin(v) != issuer_origin {
            return Err(format!("{url} points {name} away from the issuer's own origin"));
        }
    }
    *state.discovery.0.lock().unwrap_or_else(|p| p.into_inner()) =
        Some((cfg.issuer.clone(), Instant::now(), e.clone()));
    Ok(e)
}

/// `providerLogoutUrl` (RP-initiated logout), only with `PIXEL_OIDC_END_SESSION` and only for an
/// account that has a provider identity. Blocking.
pub fn provider_logout_url(state: &ApiState, user_id: &str) -> Option<String> {
    let cfg = oidc_config(state)?;
    if !cfg.end_session || provision::link_for(&state.db, user_id).is_none() {
        return None;
    }
    let e = match discover(state, &cfg) {
        Ok(e) => e,
        Err(err) => {
            tracing::warn!("[oidc] provider logout skipped: {err}");
            return None;
        }
    };
    let mut url = url::Url::parse(e.end_session.as_deref()?).ok()?;
    let back = url::Url::parse(&cfg.redirect_uri).ok()?.join("/login").ok()?;
    url.query_pairs_mut()
        .append_pair("client_id", &cfg.client_id)
        .append_pair("post_logout_redirect_uri", back.as_str());
    Some(url.to_string())
}

pub(crate) fn http_agent() -> ureq::Agent {
    agent()
}

pub(crate) fn finish_json(res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, String> {
    finish(res)
}

#[cfg(test)]
mod tests;
