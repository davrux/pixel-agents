//! The authorization policy, in one place — a port of `server/src/permissions.ts`.
//!
//! Pure: the caller injects the zone lookups, so the rule set stays testable. Three tiers today —
//! user, zone admin (scoped), global admin. **Default to deny**: an unknown capability is refused.

use serde::Serialize;

/// Who is asking, resolved server-side from the session — never from a payload.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Principal {
    pub user_id: String,
    pub is_admin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    /// Shared avatar/pet galleries.
    GalleryEdit,
    ZoneDelete,
    /// Assign per-zone admins — the OWNER's call.
    ZoneGrantAdmin,
    /// Layout, arrival, rename, pet spawn set of one zone.
    ZoneEdit,
    /// Private flag + ACL + invites — OWNER only, not zone-admins.
    ZoneManagePrivacy,
    /// The entry password — OWNER only.
    ZoneManagePassword,
    /// Take/transfer/clear ownership — GLOBAL ADMIN only.
    ZoneSetOwner,
}

/// The environment the policy needs.
pub trait PolicyEnv {
    fn is_zone_admin(&self, zone_id: &str, user_id: &str) -> bool;
    fn zone_owner(&self, zone_id: &str) -> Option<String>;
}

/// `can` — there is no open-dev mode in this server: every caller has an account.
pub fn can(p: &Principal, cap: Capability, env: &impl PolicyEnv, zone_id: Option<&str>) -> bool {
    if p.is_admin {
        return true;
    }
    let (Some(zone), false) = (zone_id.filter(|z| !z.is_empty()), p.user_id.is_empty()) else {
        return false;
    };
    match cap {
        Capability::ZoneEdit | Capability::ZoneDelete => env.is_zone_admin(zone, &p.user_id),
        Capability::ZoneManagePrivacy | Capability::ZoneManagePassword | Capability::ZoneGrantAdmin => {
            env.zone_owner(zone).as_deref() == Some(p.user_id.as_str())
        }
        Capability::GalleryEdit | Capability::ZoneSetOwner => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env;
    impl PolicyEnv for Env {
        fn is_zone_admin(&self, z: &str, u: &str) -> bool {
            z == "z" && u == "editor"
        }
        fn zone_owner(&self, z: &str) -> Option<String> {
            (z == "z").then(|| "owner".to_string())
        }
    }

    fn p(u: &str, admin: bool) -> Principal {
        Principal {
            user_id: u.into(),
            is_admin: admin,
        }
    }

    #[test]
    fn tiers() {
        assert!(can(&p("root", true), Capability::GalleryEdit, &Env, None));
        assert!(can(&p("editor", false), Capability::ZoneEdit, &Env, Some("z")));
        assert!(!can(
            &p("editor", false),
            Capability::ZoneManagePrivacy,
            &Env,
            Some("z")
        ));
        assert!(!can(&p("editor", false), Capability::ZoneGrantAdmin, &Env, Some("z")));
        assert!(can(&p("owner", false), Capability::ZoneManagePassword, &Env, Some("z")));
        assert!(
            !can(&p("owner", false), Capability::ZoneEdit, &Env, Some("z")),
            "owner is not implicitly an editor"
        );
        assert!(!can(&p("owner", false), Capability::ZoneSetOwner, &Env, Some("z")));
        assert!(!can(&p("", false), Capability::ZoneEdit, &Env, Some("z")));
        assert!(!can(&p("editor", false), Capability::ZoneEdit, &Env, None));
    }
}
