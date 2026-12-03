//! The admin REST API — a port of `server/src/adminApi.ts`.
//!
//! Every route resolves the caller from its session. Most need a global admin ([`Admin`]); the
//! zone-admin grants and the zone password go through `permissions::can` instead, because those
//! are the zone OWNER's call too. The last usable admin is protected from demotion, suspension and
//! deletion; a password change or a suspension kills the account's sessions and kicks it.

use std::sync::{Arc, OnceLock};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::ApiState;
use crate::arcade::{api::catalog, default_games, resolve_allowed_games, set_default_games};
use crate::auth::normalize_login_id;
use crate::bus::ControlEvent;
use crate::gate::{Admin, Viewer, blocking, error};
use crate::meeting::store::MeetingRoomStore;
use crate::oidc::{self, settings};
use crate::permissions::{Capability, can};
use crate::quotes;
use crate::user_store::{Role, UserRecord, is_valid_password};

type St = State<Arc<ApiState>>;
const MAX_BODY: usize = 16 * 1024;
const MAX_QUOTES_BODY: usize = 256 * 1024;

/// Which placements in a stored layout are arcade cabinets: `(anchor key "col,row", name)`.
/// The effective action needs the furniture catalog, which the world owns — it installs the real
/// finder with [`set_cabinet_finder`]. Until then a placement's OWN `action` decides.
pub type CabinetFinder = Box<dyn Fn(&Value) -> Vec<(String, String)> + Send + Sync>;
static CABINET_FINDER: OnceLock<CabinetFinder> = OnceLock::new();

pub fn set_cabinet_finder(f: CabinetFinder) {
    let _ = CABINET_FINDER.set(f);
}

fn cabinets_in(layout: &Value) -> Vec<(String, String)> {
    if let Some(f) = CABINET_FINDER.get() {
        return f(layout);
    }
    layout
        .get("furniture")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|f| f.get("action").and_then(|x| x.get("kind")).and_then(Value::as_str) == Some("arcade"))
                .map(|f| {
                    let n = |k: &str| f.get(k).and_then(Value::as_i64).unwrap_or(0);
                    (
                        format!("{},{}", n("col"), n("row")),
                        f.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/admin/whoami", get(whoami))
        .route("/admin/users", get(list_users).post(create_user))
        .route(
            "/admin/users/{id}",
            axum::routing::patch(patch_user).delete(delete_user),
        )
        .route("/admin/zones", get(list_zones))
        .route("/admin/zone/{id}/private", put(zone_private))
        .route("/admin/zone/{id}/owner", put(zone_owner))
        .route("/admin/zone/{id}/members", get(zone_members))
        .route("/admin/zone/{id}/acl", post(acl_add))
        .route("/admin/zone/{id}/acl/{user}", delete(acl_remove))
        .route("/admin/zone/{id}/admins", get(zone_admins).post(zone_admin_add))
        .route("/admin/zone/{id}/admins/{user}", delete(zone_admin_remove))
        .route("/admin/zone/{id}/password", put(zone_password))
        .route("/admin/meeting-rooms", get(meeting_rooms))
        .route("/admin/meeting-rooms/{slug}", delete(meeting_room_delete))
        .route(
            "/admin/arcade/default-games",
            get(arcade_defaults).put(arcade_defaults_put),
        )
        .route("/admin/zone/{id}/arcade-cabinets", get(arcade_cabinets))
        .route("/admin/zone/{id}/arcade-cabinet", put(arcade_cabinet_put))
        .route("/admin/talking-quotes", get(quotes_get).put(quotes_put))
        .route("/admin/oidc", get(oidc_get).put(oidc_put))
}

fn user_view(st: &ApiState, u: &UserRecord) -> Value {
    json!({
        "userId": u.user_id, "username": u.username, "role": u.role, "hasPassword": u.has_password,
        "disabled": u.disabled, "totp": st.auth.totp_enabled(&u.user_id),
    })
}

fn member_view(st: &ApiState, id: &str) -> Value {
    let u = st.users.get(id);
    json!({
        "userId": id,
        "name": u.as_ref().map(|u| u.username.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_owned()),
        "isAdmin": u.is_some_and(|u| u.is_admin),
    })
}

fn body(raw: &[u8], max: usize) -> Result<Map<String, Value>, Response> {
    if raw.len() > max {
        return Err(StatusCode::PAYLOAD_TOO_LARGE.into_response());
    }
    match serde_json::from_slice::<Value>(raw) {
        Ok(Value::Object(m)) => Ok(m),
        _ if raw.is_empty() => Ok(Map::new()),
        _ => Err(error(StatusCode::BAD_REQUEST, "bad body")),
    }
}

fn ok(v: Value) -> Response {
    Json(v).into_response()
}

/// Run a handler body on the blocking pool.
async fn run(f: impl FnOnce() -> Response + Send + 'static) -> Response {
    blocking(f).await.unwrap_or_else(|r| r)
}

async fn whoami(Admin(me): Admin) -> Response {
    ok(json!({ "userId": me.user_id, "name": me.display_name }))
}

async fn list_users(State(st): St, Admin(_): Admin) -> Response {
    run(move || ok(json!({ "users": st.users.list().iter().map(|u| user_view(&st, u)).collect::<Vec<_>>() }))).await
}

async fn create_user(State(st): St, Admin(_): Admin, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        let login = normalize_login_id(b.get("loginId").and_then(Value::as_str).unwrap_or(""));
        if login.is_empty() {
            return error(StatusCode::BAD_REQUEST, "invalid login id");
        }
        if st.users.exists(&login) {
            return error(StatusCode::CONFLICT, "user exists");
        }
        let Some(pw) = b
            .get("password")
            .and_then(Value::as_str)
            .filter(|p| is_valid_password(p))
        else {
            return error(StatusCode::BAD_REQUEST, "weak password");
        };
        let role = b
            .get("role")
            .and_then(Value::as_str)
            .and_then(Role::parse)
            .unwrap_or(Role::User);
        match st.users.create_user(&login, pw, role) {
            Ok(u) => ok(json!({ "ok": true, "user": user_view(&st, &u) })),
            Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    })
    .await
}

async fn patch_user(State(st): St, Admin(me): Admin, Path(id): Path<String>, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        let id = normalize_login_id(&id);
        let Some(target) = st.users.get(&id) else {
            return error(StatusCode::NOT_FOUND, "not found");
        };
        if let Some(r) = b.get("role") {
            let Some(role) = r.as_str().and_then(Role::parse) else {
                return error(StatusCode::BAD_REQUEST, "invalid role");
            };
            if target.is_admin && role != Role::Admin && st.users.admin_count() <= 1 {
                return error(StatusCode::CONFLICT, "last admin");
            }
            st.users.set_role(&id, role);
        }
        if let Some(p) = b.get("password") {
            let Some(pw) = p.as_str().filter(|p| is_valid_password(p)) else {
                return error(StatusCode::BAD_REQUEST, "weak password");
            };
            st.users.set_password(&id, pw);
            st.app.delete_sessions_for_user(&id);
            st.bus.emit(ControlEvent::Kick { user_id: id.clone() });
        }
        // An admin can only REMOVE someone's second factor, never set it.
        if b.get("resetTotp") == Some(&Value::Bool(true)) {
            st.auth.totp_disable(&id);
        }
        if let Some(d) = b.get("disabled") {
            let disabled = match d {
                Value::Bool(v) => *v,
                Value::Null => false,
                Value::Number(n) => n.as_f64() != Some(0.0),
                Value::String(s) => !s.is_empty(),
                _ => true,
            };
            if disabled {
                if id == me.user_id {
                    return error(StatusCode::CONFLICT, "cannot disable yourself");
                }
                if target.is_admin && st.users.enabled_admin_count() <= 1 {
                    return error(StatusCode::CONFLICT, "last admin");
                }
            }
            st.users.set_disabled(&id, disabled);
            if disabled {
                st.bus.emit(ControlEvent::Kick { user_id: id.clone() });
            }
        }
        match st.users.get(&id) {
            Some(u) => ok(json!({ "ok": true, "user": user_view(&st, &u) })),
            None => error(StatusCode::NOT_FOUND, "not found"),
        }
    })
    .await
}

async fn delete_user(State(st): St, Admin(me): Admin, Path(id): Path<String>) -> Response {
    run(move || {
        let id = normalize_login_id(&id);
        let Some(target) = st.users.get(&id) else {
            return error(StatusCode::NOT_FOUND, "not found");
        };
        if id == me.user_id {
            return error(StatusCode::CONFLICT, "cannot delete yourself");
        }
        if target.is_admin && st.users.admin_count() <= 1 {
            return error(StatusCode::CONFLICT, "last admin");
        }
        // The cascade takes sessions, prefs, positions, grants, rooms, saves and the identity.
        st.users.delete_user(&id);
        st.bus.emit(ControlEvent::Kick { user_id: id.clone() });
        st.app.delete_player_avatar(&id);
        st.zones.disown_zones_of(&id);
        st.meetings.leave_all(&id);
        st.bus.emit(ControlEvent::UserDeleted { user_id: id });
        ok(json!({ "ok": true }))
    })
    .await
}

async fn list_zones(State(st): St, Admin(_): Admin) -> Response {
    run(move || {
        let list: Vec<Value> = st
            .zones
            .list()
            .into_iter()
            .map(|z| {
                let owner_name = z.owner_id.as_ref().map(|o| {
                    st.users
                        .get(o)
                        .map(|u| u.display_name().to_owned())
                        .unwrap_or_else(|| o.clone())
                });
                json!({ "id": z.id, "label": z.label, "locked": z.locked, "ownerId": z.owner_id,
                    "ownerName": owner_name, "private": z.private })
            })
            .collect();
        ok(json!({ "zones": list }))
    })
    .await
}

fn no_zone() -> Response {
    error(StatusCode::NOT_FOUND, "no such zone")
}

async fn zone_private(State(st): St, Admin(_): Admin, Path(id): Path<String>, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        if !st.zones.has(&id) {
            return no_zone();
        }
        let on = b.get("private").is_some_and(|v| v.as_bool().unwrap_or(!v.is_null()));
        st.zones.set_private(&id, on);
        ok(json!({ "ok": true, "private": st.zones.is_private(&id) }))
    })
    .await
}

async fn zone_owner(State(st): St, Admin(_): Admin, Path(id): Path<String>, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        if !st.zones.has(&id) {
            return no_zone();
        }
        let owner = match b.get("ownerId") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.is_empty() => None,
            Some(v) => Some(normalize_login_id(v.as_str().unwrap_or(""))),
        };
        if let Some(o) = &owner
            && (o.is_empty() || st.users.get(o).is_none())
        {
            return error(StatusCode::BAD_REQUEST, "no such user");
        }
        st.zones.set_owner(&id, owner.as_deref());
        let name = owner.as_ref().map(|o| {
            st.users
                .get(o)
                .map(|u| u.display_name().to_owned())
                .unwrap_or_else(|| o.clone())
        });
        ok(json!({ "ok": true, "ownerId": owner, "ownerName": name }))
    })
    .await
}

async fn zone_members(State(st): St, Admin(_): Admin, Path(id): Path<String>) -> Response {
    run(move || {
        if !st.zones.has(&id) {
            return no_zone();
        }
        let owner = st.zones.zone_owner(&id);
        ok(json!({
            "owner": owner.map(|o| member_view(&st, &o)),
            "admins": st.zones.list_zone_admins(&id).iter().map(|u| member_view(&st, u)).collect::<Vec<_>>(),
            "acl": st.zones.list_acl(&id).iter().map(|u| member_view(&st, u)).collect::<Vec<_>>(),
        }))
    })
    .await
}

fn target_user(st: &ApiState, b: &Map<String, Value>) -> Option<String> {
    let t = normalize_login_id(b.get("userId").and_then(Value::as_str).unwrap_or(""));
    (!t.is_empty() && st.users.get(&t).is_some()).then_some(t)
}

async fn acl_add(State(st): St, Admin(_): Admin, Path(id): Path<String>, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        if !st.zones.has(&id) {
            return no_zone();
        }
        let Some(t) = target_user(&st, &b) else {
            return error(StatusCode::BAD_REQUEST, "no such user");
        };
        st.zones.acl_add(&id, &t);
        ok(json!({ "ok": true }))
    })
    .await
}

async fn acl_remove(State(st): St, Admin(_): Admin, Path((id, user)): Path<(String, String)>) -> Response {
    run(move || {
        if !st.zones.has(&id) {
            return no_zone();
        }
        st.zones.acl_remove(&id, &normalize_login_id(&user));
        ok(json!({ "ok": true }))
    })
    .await
}

/// `zoneCapabilityAuth`: the session, then `can()` for this zone.
fn zone_cap(st: &ApiState, u: &crate::auth::User, zone: &str, cap: Capability) -> Result<(), Response> {
    if can(&st.principal(u), cap, &st.zones, Some(zone)) {
        Ok(())
    } else {
        Err(error(StatusCode::FORBIDDEN, "forbidden"))
    }
}

async fn zone_admins(State(st): St, Viewer(u): Viewer, Path(id): Path<String>) -> Response {
    run(move || {
        if let Err(r) = zone_cap(&st, &u, &id, Capability::ZoneGrantAdmin) {
            return r;
        }
        if !st.zones.has(&id) {
            return no_zone();
        }
        ok(json!({ "admins": st.zones.list_zone_admins(&id).iter().map(|x| member_view(&st, x)).collect::<Vec<_>>() }))
    })
    .await
}

async fn zone_admin_add(State(st): St, Viewer(u): Viewer, Path(id): Path<String>, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        if let Err(r) = zone_cap(&st, &u, &id, Capability::ZoneGrantAdmin) {
            return r;
        }
        if !st.zones.has(&id) {
            return no_zone();
        }
        let Some(t) = target_user(&st, &b) else {
            return error(StatusCode::BAD_REQUEST, "no such user");
        };
        st.zones.set_zone_admin(&id, &t, true);
        ok(json!({ "ok": true }))
    })
    .await
}

async fn zone_admin_remove(State(st): St, Viewer(u): Viewer, Path((id, user)): Path<(String, String)>) -> Response {
    run(move || {
        if let Err(r) = zone_cap(&st, &u, &id, Capability::ZoneGrantAdmin) {
            return r;
        }
        if !st.zones.has(&id) {
            return no_zone();
        }
        st.zones.set_zone_admin(&id, &normalize_login_id(&user), false);
        ok(json!({ "ok": true }))
    })
    .await
}

async fn zone_password(State(st): St, Viewer(u): Viewer, Path(id): Path<String>, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        if let Err(r) = zone_cap(&st, &u, &id, Capability::ZoneManagePassword) {
            return r;
        }
        if !st.zones.has(&id) {
            return no_zone();
        }
        let pw = b.get("password").and_then(Value::as_str).unwrap_or("");
        if !pw.is_empty() && !is_valid_password(pw) {
            return error(StatusCode::BAD_REQUEST, "weak password");
        }
        st.zones.set_password(&id, Some(pw).filter(|p| !p.is_empty()));
        ok(json!({ "ok": true, "locked": st.zones.has_password(&id) }))
    })
    .await
}

async fn meeting_rooms(State(st): St, Admin(_): Admin) -> Response {
    run(move || {
        let rooms: Vec<Value> = MeetingRoomStore::new(st.db.clone())
            .list_all()
            .into_iter()
            .map(|r| {
                let owner = st.users.get(&r.owner_id);
                json!({
                    "slug": r.slug, "ownerId": r.owner_id,
                    "ownerName": owner.as_ref().map(|o| o.display_name().to_owned()).unwrap_or_else(|| r.owner_id.clone()),
                    "ownerDisabled": owner.is_some_and(|o| o.disabled), "label": r.label,
                    "createdAt": r.created_at, "expiresAt": r.expires_at, "hasPassword": r.has_password,
                    "expired": MeetingRoomStore::is_expired(&r),
                })
            })
            .collect();
        ok(json!({ "rooms": rooms }))
    })
    .await
}

async fn meeting_room_delete(State(st): St, Admin(_): Admin, Path(slug): Path<String>) -> Response {
    run(move || {
        if MeetingRoomStore::new(st.db.clone()).delete(&slug) {
            ok(json!({ "ok": true }))
        } else {
            error(StatusCode::NOT_FOUND, "not found")
        }
    })
    .await
}

fn clean_game_ids(st: &ApiState, raw: Option<&Value>) -> Option<Vec<String>> {
    let games = catalog(st);
    Some(
        raw?.as_array()?
            .iter()
            .filter_map(Value::as_str)
            .filter(|id| games.iter().any(|g| g.id == *id))
            .map(str::to_owned)
            .collect(),
    )
}

async fn arcade_defaults(State(st): St, Admin(_): Admin) -> Response {
    run(move || {
        let games = catalog(&st);
        ok(json!({ "gameIds": resolve_allowed_games(&st.app, &games, default_games(&st.app)) }))
    })
    .await
}

async fn arcade_defaults_put(State(st): St, Admin(_): Admin, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        let Some(ids) = clean_game_ids(&st, b.get("gameIds")) else {
            return error(StatusCode::BAD_REQUEST, "bad gameIds");
        };
        set_default_games(&st.app, &ids);
        ok(json!({ "ok": true, "gameIds": ids }))
    })
    .await
}

async fn arcade_cabinets(State(st): St, Admin(_): Admin, Path(id): Path<String>) -> Response {
    run(move || {
        if !st.zones.has(&id) {
            return no_zone();
        }
        let games = catalog(&st);
        let layout = st.maps.get(&id).unwrap_or(Value::Null);
        let cabinets: Vec<Value> = cabinets_in(&layout)
            .into_iter()
            .map(|(key, name)| {
                let over = st.zones.cabinet_games_override(&id, &key);
                let eff = resolve_allowed_games(&st.app, &games, over.clone());
                json!({ "key": key, "name": name, "override": over, "effective": eff })
            })
            .collect();
        ok(json!({ "cabinets": cabinets }))
    })
    .await
}

async fn arcade_cabinet_put(
    State(st): St,
    Admin(_): Admin,
    Path(id): Path<String>,
    raw: axum::body::Bytes,
) -> Response {
    let b = match body(&raw, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(move || {
        if !st.zones.has(&id) {
            return no_zone();
        }
        let key = b.get("key").and_then(Value::as_str).unwrap_or("");
        let d = |p: &str| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit());
        if !key.split_once(',').is_some_and(|(a, c)| d(a) && d(c)) {
            return error(StatusCode::BAD_REQUEST, "bad cabinet key");
        }
        let ids = match b.get("gameIds") {
            Some(Value::Null) => None,
            other => match clean_game_ids(&st, other) {
                Some(ids) => Some(ids),
                None => return error(StatusCode::BAD_REQUEST, "bad gameIds"),
            },
        };
        st.zones.set_cabinet_games(&id, key, ids.as_deref());
        let games = catalog(&st);
        ok(json!({ "ok": true, "effective": resolve_allowed_games(&st.app, &games, ids) }))
    })
    .await
}

async fn quotes_get(State(st): St, Admin(_): Admin) -> Response {
    run(move || {
        ok(json!({
            "text": quotes::quotes_text(&st.app), "count": quotes::load_quotes(&st.app).len(),
            "maxQuoteLength": quotes::MAX_QUOTE_LEN, "maxTextLength": quotes::MAX_QUOTES_TEXT,
        }))
    })
    .await
}

async fn quotes_put(State(st): St, Admin(me): Admin, raw: axum::body::Bytes) -> Response {
    let b = match body(&raw, MAX_QUOTES_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    run(
        move || match quotes::set_quotes_text(&st.app, b.get("text").unwrap_or(&Value::Null)) {
            Err((e, rejected)) => (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e, "rejected": rejected })),
            )
                .into_response(),
            Ok((text, q)) => {
                st.bus.emit(ControlEvent::QuotesChanged);
                tracing::info!("[quotes] {} saved {} quote(s)", me.user_id, q.len());
                ok(json!({ "text": text, "count": q.len() }))
            }
        },
    )
    .await
}

async fn oidc_get(State(st): St, Admin(_): Admin) -> Response {
    run(move || {
        let cfg = oidc::oidc_config(&st);
        let env = st.config.oidc_env.clone();
        let o = settings::connection_override(&st.app);
        let source = |ov: &str, e: &str| if !ov.is_empty() { "admin" } else if !e.is_empty() { "env" } else { "unset" };
        let field = |value: String, ov: &str, e: String| json!({ "value": value, "override": ov, "env": e, "source": source(ov, &e) });
        let ev = |f: fn(&oidc::OidcEnv) -> String| env.as_ref().map(f).unwrap_or_default();
        let cv = |f: fn(&oidc::OidcConfig) -> String| cfg.as_ref().map(f).unwrap_or_default();
        ok(json!({
            "configured": cfg.is_some(),
            "presentation": settings::presentation(&st.app),
            "maxLabelLength": settings::MAX_LABEL_LEN,
            "callbackPath": settings::CALLBACK_PATH,
            "connection": {
                "issuer": field(cv(|c| c.issuer.clone()), &o.issuer, ev(|e| e.issuer.clone())),
                "clientId": field(cv(|c| c.client_id.clone()), &o.client_id, ev(|e| e.client_id.clone())),
                "redirectUri": field(cv(|c| c.redirect_uri.clone()), &o.redirect_uri, ev(|e| e.redirect_uri.clone())),
                "scopes": field(cv(|c| c.scopes.clone()), &o.scopes, ev(|e| e.scopes.clone())),
                "adminRole": field(cv(|c| c.admin_role.clone().unwrap_or_default()), &o.admin_role,
                    ev(|e| e.admin_role.clone().unwrap_or_default())),
            },
            // Whether a secret exists and is in force — never the secret.
            "secret": {
                "configured": env.as_ref().is_some_and(|e| e.client_secret.is_some()),
                "active": cfg.as_ref().is_some_and(|c| c.client_secret.is_some()),
            },
            "environment": env.as_ref().map(|e| json!({
                "envLabel": e.label, "rolesClaim": e.roles_claim,
                "claimExisting": e.claim_existing, "endSession": e.end_session,
            })),
        }))
    })
    .await
}

async fn oidc_put(State(st): St, Admin(me): Admin, raw: axum::body::Bytes) -> Response {
    if raw.len() > MAX_BODY {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(Value::Object(patch)) = serde_json::from_slice::<Value>(&raw) else {
        return error(StatusCode::BAD_REQUEST, "bad body");
    };
    run(move || {
        let touches = ["issuer", "clientId", "redirectUri", "scopes", "adminRole"]
            .iter()
            .any(|k| patch.contains_key(*k));
        if touches {
            let before = settings::connection_override(&st.app);
            match settings::set_connection_override(&st.app, &patch) {
                Err((field, e)) => {
                    return (StatusCode::BAD_REQUEST, Json(json!({ "error": e, "field": field }))).into_response();
                }
                Ok(c) if c != before => {
                    // Which directory the world trusts is auditable; never the secret.
                    tracing::info!(
                        "[oidc] connection changed by \"{}\": issuer={} client={} redirect={} scopes={} adminRole={}",
                        me.user_id,
                        Some(c.issuer.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("(environment)"),
                        Some(c.client_id.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("(environment)"),
                        Some(c.redirect_uri.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("(environment)"),
                        Some(c.scopes.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("(environment)"),
                        Some(c.admin_role.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("(environment)"),
                    );
                }
                Ok(_) => {}
            }
        }
        let presentation = settings::set_presentation(&st.app, &patch);
        let cfg = oidc::oidc_config(&st);
        ok(json!({
            "ok": true, "presentation": presentation, "configured": cfg.is_some(),
            "secretActive": cfg.is_some_and(|c| c.client_secret.is_some()),
        }))
    })
    .await
}
