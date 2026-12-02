//! The admin requests (`client/src/admin/api.ts`), as pure builders: method, path and JSON body,
//! recorded exactly as the TypeScript sends them. Nothing here touches the network; pa-app runs a
//! call through [`run_call`] and feeds the answer back.

use std::sync::atomic::{AtomicU64, Ordering};

use pa_net::encode_uri_component as enc;
use pa_net::routes::admin::{ApiResult, call_raw};
use serde_json::{Value, json};

use crate::AdminCall;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A process-unique call id. Shared by the overlay and the embedded widgets so one reply router
/// can tell whose answer arrived.
pub fn next_call_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn call(method: &'static str, path: String, body: Option<Value>) -> AdminCall {
    AdminCall {
        id: next_call_id(),
        method,
        path,
        body,
    }
}

/// `GET /admin/whoami`.
pub fn whoami() -> AdminCall {
    call("GET", "/admin/whoami".into(), None)
}
/// `GET /admin/users`.
pub fn list_users() -> AdminCall {
    call("GET", "/admin/users".into(), None)
}
/// `POST /admin/users`.
pub fn create_user(login_id: &str, password: &str, role: &str) -> AdminCall {
    call(
        "POST",
        "/admin/users".into(),
        Some(json!({"loginId": login_id, "password": password, "role": role})),
    )
}
/// `PATCH /admin/users/:id` with one patch key.
pub fn update_user(id: &str, patch: Value) -> AdminCall {
    call("PATCH", format!("/admin/users/{}", enc(id)), Some(patch))
}
/// `DELETE /admin/users/:id`.
pub fn delete_user(id: &str) -> AdminCall {
    call("DELETE", format!("/admin/users/{}", enc(id)), None)
}
/// `GET /admin/zones`.
pub fn list_zones() -> AdminCall {
    call("GET", "/admin/zones".into(), None)
}
/// `PUT /admin/zone/:id/password`; `""` clears.
pub fn set_zone_password(zone: &str, password: &str) -> AdminCall {
    call(
        "PUT",
        format!("/admin/zone/{}/password", enc(zone)),
        Some(json!({"password": password})),
    )
}
/// `PUT /admin/zone/:id/private`.
pub fn set_zone_private(zone: &str, private: bool) -> AdminCall {
    call(
        "PUT",
        format!("/admin/zone/{}/private", enc(zone)),
        Some(json!({"private": private})),
    )
}
/// `PUT /admin/zone/:id/owner`; `None` clears.
pub fn set_zone_owner(zone: &str, owner: Option<&str>) -> AdminCall {
    call(
        "PUT",
        format!("/admin/zone/{}/owner", enc(zone)),
        Some(json!({"ownerId": owner})),
    )
}
/// `GET /admin/zone/:id/members`.
pub fn zone_members(zone: &str) -> AdminCall {
    call("GET", format!("/admin/zone/{}/members", enc(zone)), None)
}
/// `POST /admin/zone/:id/acl`.
pub fn add_zone_acl(zone: &str, user: &str) -> AdminCall {
    call(
        "POST",
        format!("/admin/zone/{}/acl", enc(zone)),
        Some(json!({"userId": user})),
    )
}
/// `DELETE /admin/zone/:id/acl/:userId`.
pub fn remove_zone_acl(zone: &str, user: &str) -> AdminCall {
    call(
        "DELETE",
        format!("/admin/zone/{}/acl/{}", enc(zone), enc(user)),
        None,
    )
}
/// `GET /admin/zone/:id/admins`.
pub fn list_zone_admins(zone: &str) -> AdminCall {
    call("GET", format!("/admin/zone/{}/admins", enc(zone)), None)
}
/// `POST /admin/zone/:id/admins`.
pub fn grant_zone_admin(zone: &str, user: &str) -> AdminCall {
    call(
        "POST",
        format!("/admin/zone/{}/admins", enc(zone)),
        Some(json!({"userId": user})),
    )
}
/// `DELETE /admin/zone/:id/admins/:userId`.
pub fn revoke_zone_admin(zone: &str, user: &str) -> AdminCall {
    call(
        "DELETE",
        format!("/admin/zone/{}/admins/{}", enc(zone), enc(user)),
        None,
    )
}
/// `GET /admin/oidc`.
pub fn get_oidc() -> AdminCall {
    call("GET", "/admin/oidc".into(), None)
}
/// `PUT /admin/oidc` with a patch object.
pub fn set_oidc(patch: Value) -> AdminCall {
    call("PUT", "/admin/oidc".into(), Some(patch))
}
/// `GET /admin/meeting-rooms`.
pub fn list_meeting_rooms() -> AdminCall {
    call("GET", "/admin/meeting-rooms".into(), None)
}
/// `DELETE /admin/meeting-rooms/:slug`.
pub fn delete_meeting_room(slug: &str) -> AdminCall {
    call(
        "DELETE",
        format!("/admin/meeting-rooms/{}", enc(slug)),
        None,
    )
}
/// `GET /arcade/catalog` (public; the TS still sends the bearer through the same wrapper).
pub fn arcade_catalog() -> AdminCall {
    call("GET", "/arcade/catalog".into(), None)
}
/// `GET /admin/arcade/default-games`.
pub fn get_arcade_default_games() -> AdminCall {
    call("GET", "/admin/arcade/default-games".into(), None)
}
/// `PUT /admin/arcade/default-games`.
pub fn set_arcade_default_games(ids: &[String]) -> AdminCall {
    call(
        "PUT",
        "/admin/arcade/default-games".into(),
        Some(json!({"gameIds": ids})),
    )
}
/// `GET /admin/zone/:id/arcade-cabinets`.
pub fn list_arcade_cabinets(zone: &str) -> AdminCall {
    call(
        "GET",
        format!("/admin/zone/{}/arcade-cabinets", enc(zone)),
        None,
    )
}
/// `PUT /admin/zone/:id/arcade-cabinet`; `None` = back to the default list.
pub fn set_arcade_cabinet_games(zone: &str, key: &str, ids: Option<&[String]>) -> AdminCall {
    call(
        "PUT",
        format!("/admin/zone/{}/arcade-cabinet", enc(zone)),
        Some(json!({"key": key, "gameIds": ids})),
    )
}
/// `GET /admin/talking-quotes`.
pub fn get_talking_quotes() -> AdminCall {
    call("GET", "/admin/talking-quotes".into(), None)
}
/// `PUT /admin/talking-quotes`.
pub fn set_talking_quotes(text: &str) -> AdminCall {
    call(
        "PUT",
        "/admin/talking-quotes".into(),
        Some(json!({"text": text})),
    )
}

/// Runs one call through pa-net's admin client (bearer, JSON in and out) and returns the
/// correlation id with the result. Never fails: a transport error is status 0.
pub async fn run_call(http: &pa_net::Http, call: &AdminCall) -> (u64, ApiResult) {
    (
        call.id,
        call_raw(http, call.method, &call.path, call.body.as_ref()).await,
    )
}

/// `fail(prefix, error)` of `main.ts:257-268`: the toast text for a failed mutation. `<text>` is the
/// mapped string, else the raw `error`, else `failed`.
pub fn fail_text(prefix: &str, error: Option<&str>) -> String {
    let text = match error {
        None | Some("") => "failed",
        Some("last admin") => "the last admin cannot be removed or demoted",
        Some("weak password") => "password too short (min 6 characters)",
        Some("user exists") => "a user with that login id already exists",
        Some("invalid login id") => "invalid login id",
        Some("cannot delete yourself") => "you cannot delete your own account",
        Some("cannot disable yourself") => "you cannot disable your own account",
        Some("forbidden") => "not allowed",
        Some(other) => other,
    };
    format!("{prefix}: {text}")
}

/// The in-game `<Action> failed: <error>.` line of the shared widgets (ui.md UI-86).
pub fn widget_failure_line(action: &str, error: Option<&str>) -> String {
    match error {
        Some(e) if !e.is_empty() => format!("{action} failed: {e}."),
        _ => format!("{action} failed."),
    }
}

/// `<origin>/meet/<encodeURIComponent(slug)>` against the configured SERVER origin (EDITORS-17: the
/// web client used `location.origin`, which is `app://` on the desktop; recorded as a fix).
pub fn meeting_link(origin: &str, slug: &str) -> String {
    format!("{}/meet/{}", origin.trim_end_matches('/'), enc(slug))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_the_recorded_ones() {
        let c = update_user("a b", json!({"password": "x y"}));
        assert_eq!(
            (c.method, c.path.as_str(), c.body.unwrap()),
            ("PATCH", "/admin/users/a%20b", json!({"password": "x y"}))
        );
        let c = set_zone_owner("z", None);
        assert_eq!(c.body.unwrap(), json!({"ownerId": null}));
        let c = set_arcade_cabinet_games("z", "3,4", None);
        assert_eq!(c.body.unwrap(), json!({"key": "3,4", "gameIds": null}));
        assert_eq!(remove_zone_acl("a/b", "c").path, "/admin/zone/a%2Fb/acl/c");
    }

    #[test]
    fn fail_texts_follow_the_map() {
        assert_eq!(
            fail_text("Delete", Some("last admin")),
            "Delete: the last admin cannot be removed or demoted"
        );
        assert_eq!(fail_text("Create", None), "Create: failed");
        assert_eq!(fail_text("Create", Some("")), "Create: failed");
        assert_eq!(fail_text("Add", Some("no such user")), "Add: no such user");
        assert_eq!(fail_text("X", Some("forbidden")), "X: not allowed");
    }

    #[test]
    fn widget_failure_shape() {
        assert_eq!(
            widget_failure_line("Grant", Some("boom")),
            "Grant failed: boom."
        );
        assert_eq!(widget_failure_line("Grant", None), "Grant failed.");
    }

    #[test]
    fn meeting_link_uses_the_server_origin() {
        assert_eq!(
            meeting_link("https://pixel.example.com/", "a b"),
            "https://pixel.example.com/meet/a%20b"
        );
    }
}
