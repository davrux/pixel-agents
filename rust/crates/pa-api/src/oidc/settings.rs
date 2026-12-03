//! The OIDC settings an admin may write from the panel — a port of `server/src/oidc/adminSettings.ts`.
//!
//! Where a field lives is a security decision. **Writable**: the presentation (label, button,
//! auto-redirect) and the request this server makes (issuer, client id, redirect URI, scopes, the
//! admin role). **Environment-only**: the client secret, the roles claim, `CLAIM_EXISTING`,
//! `END_SESSION`. Every value is validated on write AND on read (the row is a JSON blob a restore
//! or a hand edit can reach, and it ends up in a URL credentials travel to); a refusal refuses the
//! whole patch; each setter reads its fields by name, so an unknown key has nowhere to go.

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::app_store::AppStore;

const PRESENTATION_KEY: &str = "oidcPresentation";
const CONNECTION_KEY: &str = "oidcConnection";
pub const MAX_LABEL_LEN: usize = 32;
const MAX_URL_LEN: usize = 512;
const MAX_CLIENT_ID_LEN: usize = 200;
const MAX_SCOPES_LEN: usize = 512;
const MAX_SCOPE_TOKENS: usize = 20;
const MAX_ROLE_LEN: usize = 64;
/// The path this server serves the callback on.
pub const CALLBACK_PATH: &str = "/auth/oauth/callback";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OidcPresentation {
    pub label: Option<String>,
    pub show_button: bool,
    pub auto_redirect: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionOverride {
    pub issuer: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub scopes: String,
    pub admin_role: String,
}

/// `cleanLabel`: control characters to spaces, whitespace collapsed, capped.
pub fn clean_label(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            let u = c as u32;
            if u <= 0x1f || (0x7f..=0x9f).contains(&u) {
                ' '
            } else {
                c
            }
        })
        .collect();
    crate::text::clean_name(&s, MAX_LABEL_LEN)
}

pub fn presentation(app: &AppStore) -> OidcPresentation {
    let d = OidcPresentation {
        label: None,
        show_button: true,
        auto_redirect: false,
    };
    let Some(Value::Object(s)) = app.setting(PRESENTATION_KEY) else {
        return d;
    };
    let label = s
        .get("label")
        .and_then(Value::as_str)
        .map(clean_label)
        .unwrap_or_default();
    OidcPresentation {
        label: (!label.is_empty()).then_some(label),
        show_button: s.get("showButton").and_then(Value::as_bool).unwrap_or(d.show_button),
        auto_redirect: s
            .get("autoRedirect")
            .and_then(Value::as_bool)
            .unwrap_or(d.auto_redirect),
    }
}

pub fn set_presentation(app: &AppStore, patch: &Map<String, Value>) -> OidcPresentation {
    let cur = presentation(app);
    let next = OidcPresentation {
        label: if patch.contains_key("label") {
            let l = clean_label(patch.get("label").and_then(Value::as_str).unwrap_or(""));
            (!l.is_empty()).then_some(l)
        } else {
            cur.label
        },
        show_button: patch
            .get("showButton")
            .and_then(Value::as_bool)
            .unwrap_or(cur.show_button),
        auto_redirect: patch
            .get("autoRedirect")
            .and_then(Value::as_bool)
            .unwrap_or(cur.auto_redirect),
    };
    app.set_setting(PRESENTATION_KEY, &json!(next));
    next
}

fn is_loopback(u: &url::Url) -> bool {
    let h = u.host_str().unwrap_or("").to_lowercase();
    h == "localhost" || h == "127.0.0.1" || h == "[::1]" || h == "::1" || h.ends_with(".localhost")
}

fn secure_or_loopback(u: &url::Url) -> bool {
    u.scheme() == "https" || (u.scheme() == "http" && is_loopback(u))
}

pub fn issuer_error(raw: &str) -> Option<String> {
    if raw.len() > MAX_URL_LEN {
        return Some(format!("The issuer URL must be at most {MAX_URL_LEN} characters."));
    }
    let Ok(u) = url::Url::parse(raw) else {
        return Some("The issuer must be an absolute URL, e.g. https://auth.example.com.".into());
    };
    if !secure_or_loopback(&u) {
        return Some("The issuer must use https (plain http is only allowed for localhost).".into());
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Some("The issuer must not contain a query string or a fragment.".into());
    }
    None
}

fn printable_no_space(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

pub fn client_id_error(raw: &str) -> Option<String> {
    if raw.len() > MAX_CLIENT_ID_LEN {
        return Some(format!("The client id must be at most {MAX_CLIENT_ID_LEN} characters."));
    }
    (!printable_no_space(raw)).then(|| "The client id must be printable ASCII with no spaces.".into())
}

pub fn redirect_uri_error(raw: &str) -> Option<String> {
    if raw.len() > MAX_URL_LEN {
        return Some(format!("The redirect URI must be at most {MAX_URL_LEN} characters."));
    }
    let Ok(u) = url::Url::parse(raw) else {
        return Some(format!(
            "The redirect URI must be an absolute URL ending in {CALLBACK_PATH}."
        ));
    };
    if !secure_or_loopback(&u) {
        return Some("The redirect URI must use https (plain http is only allowed for localhost).".into());
    }
    // The path is the route this server serves; the HOST is deliberately not checked (behind a
    // proxy this process cannot know it, and the provider only redirects to registered URIs).
    if u.path() != CALLBACK_PATH {
        return Some(format!("The redirect URI's path must be exactly {CALLBACK_PATH}."));
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Some("The redirect URI must not contain a query string or a fragment.".into());
    }
    None
}

/// RFC 6749 scope-token grammar: printable ASCII except space, `"` and `\`.
pub fn scopes_error(raw: &str) -> Option<String> {
    if raw.len() > MAX_SCOPES_LEN {
        return Some(format!("The scopes must be at most {MAX_SCOPES_LEN} characters."));
    }
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.is_empty() {
        return Some("Enter at least one scope, or leave the field empty to use the deployment's.".into());
    }
    if tokens.len() > MAX_SCOPE_TOKENS {
        return Some(format!("At most {MAX_SCOPE_TOKENS} scopes."));
    }
    let bad = tokens.iter().find(|t| {
        !t.bytes()
            .all(|b| b == 0x21 || (0x23..=0x5b).contains(&b) || (0x5d..=0x7e).contains(&b))
    });
    bad.map(|b| {
        format!(
            "\"{}\" is not a valid scope (printable ASCII, no spaces, quotes or backslashes).",
            b.chars().take(40).collect::<String>()
        )
    })
}

pub fn admin_role_error(raw: &str) -> Option<String> {
    if raw.len() > MAX_ROLE_LEN {
        return Some(format!("The role name must be at most {MAX_ROLE_LEN} characters."));
    }
    (!printable_no_space(raw)).then(|| "The role name must be printable ASCII with no spaces.".into())
}

type Check = fn(&str) -> Option<String>;
const FIELDS: [(&str, Check); 5] = [
    ("issuer", issuer_error),
    ("clientId", client_id_error),
    ("redirectUri", redirect_uri_error),
    ("scopes", scopes_error),
    ("adminRole", admin_role_error),
];

fn field_mut<'a>(c: &'a mut ConnectionOverride, name: &str) -> &'a mut String {
    match name {
        "issuer" => &mut c.issuer,
        "clientId" => &mut c.client_id,
        "redirectUri" => &mut c.redirect_uri,
        "scopes" => &mut c.scopes,
        _ => &mut c.admin_role,
    }
}

/// The stored override, re-validated on read.
pub fn connection_override(app: &AppStore) -> ConnectionOverride {
    let mut out = ConnectionOverride::default();
    let Some(Value::Object(s)) = app.setting(CONNECTION_KEY) else {
        return out;
    };
    for (name, check) in FIELDS {
        let v = s.get(name).and_then(Value::as_str).unwrap_or("").trim();
        if !v.is_empty() && check(v).is_none() {
            *field_mut(&mut out, name) = v.to_owned();
        }
    }
    out
}

/// `setOidcConnectionOverride`: all or nothing. `Err((field, message))` on the first refusal.
pub fn set_connection_override(
    app: &AppStore,
    patch: &Map<String, Value>,
) -> Result<ConnectionOverride, (String, String)> {
    let mut next = connection_override(app);
    for (name, check) in FIELDS {
        if !patch.contains_key(name) {
            continue;
        }
        let raw = patch.get(name).and_then(Value::as_str).unwrap_or("").trim();
        if raw.is_empty() {
            field_mut(&mut next, name).clear();
            continue;
        }
        if let Some(e) = check(raw) {
            return Err((name.to_owned(), e));
        }
        *field_mut(&mut next, name) = match name {
            "issuer" => raw.trim_end_matches('/').to_owned(),
            "scopes" => {
                let mut seen = Vec::new();
                for t in raw.split_whitespace() {
                    if !seen.contains(&t) {
                        seen.push(t);
                    }
                }
                seen.join(" ")
            }
            _ => raw.to_owned(),
        };
    }
    app.set_setting(CONNECTION_KEY, &json!(next));
    Ok(next)
}
