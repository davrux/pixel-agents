//! The typed shapes of the admin REST answers (`client/src/admin/api.ts:10-130`), decoded with the
//! same names. Every field is optional on the wire as far as this client is concerned: the server
//! is trusted for shape but a missing key must never take the overlay down, so each defaults.

use serde::Deserialize;
use serde_json::Value;

/// `AdminUser`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdminUser {
    /// The login id.
    pub user_id: String,
    /// The display name.
    pub username: String,
    /// `admin` or `user`.
    pub role: String,
    /// Has a password.
    pub has_password: bool,
    /// Disabled.
    pub disabled: bool,
    /// Two-factor sign-in is on.
    pub totp: bool,
}

impl AdminUser {
    /// Whether the account is an admin.
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
    /// `label = username || userId` of the autocomplete.
    pub fn label(&self) -> &str {
        if self.username.is_empty() {
            &self.user_id
        } else {
            &self.username
        }
    }
}

/// `AdminZone`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdminZone {
    /// Zone id.
    pub id: String,
    /// Label.
    pub label: String,
    /// Has an entry password.
    pub locked: bool,
    /// Owner's login id.
    pub owner_id: Option<String>,
    /// Owner's name.
    pub owner_name: Option<String>,
    /// Private (access list).
    pub private: bool,
}

/// `Member` / `AdminZoneAclMember`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Member {
    /// Login id.
    pub user_id: String,
    /// Name.
    pub name: String,
    /// Global admin.
    pub is_admin: bool,
}

/// `AdminZoneMembers`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ZoneMembers {
    /// The owner.
    pub owner: Option<Member>,
    /// The access list (zone-admins are in the answer too and ignored here).
    pub acl: Vec<Member>,
}

/// `AdminArcadeCabinet`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Cabinet {
    /// `col,row`.
    pub key: String,
    /// Name (may be absent or empty).
    pub name: Option<String>,
    /// Per-cabinet list, `None` = follows the default.
    #[serde(rename = "override")]
    pub override_games: Option<Vec<String>>,
    /// What it offers now.
    pub effective: Vec<String>,
}

impl Cabinet {
    /// `cab.name || "Cabinet <key>"`.
    pub fn label(&self) -> String {
        match &self.name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => format!("Cabinet {}", self.key),
        }
    }
}

/// `AdminMeetingRoom`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MeetingRoom {
    /// Slug of `/meet/<slug>`.
    pub slug: String,
    /// Owner login id.
    pub owner_id: String,
    /// Owner name.
    pub owner_name: String,
    /// Label.
    pub label: Option<String>,
    /// Creation, ms.
    pub created_at: f64,
    /// Expiry, ms.
    pub expires_at: f64,
    /// Entry password set.
    pub has_password: bool,
    /// Expired.
    pub expired: bool,
    /// Owner disabled.
    pub owner_disabled: bool,
}

impl MeetingRoom {
    /// `owner disabled` > `expired` > `active`.
    pub fn status(&self) -> &'static str {
        if self.owner_disabled {
            "owner disabled"
        } else if self.expired {
            "expired"
        } else {
            "active"
        }
    }
}

/// One game of `/arcade/catalog`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ArcadeGame {
    /// Id.
    pub id: String,
    /// Title.
    pub title: String,
}

/// `AdminTalkingQuotes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TalkingQuotes {
    /// The pool text.
    pub text: String,
    /// Accepted count.
    pub count: usize,
    /// Longest quote, UTF-16 units.
    pub max_quote_length: usize,
    /// Longest text, UTF-16 units.
    pub max_text_length: usize,
}

/// One `connection.*` field of `GET /admin/oidc`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OidcField {
    /// Effective value.
    pub value: String,
    /// The override stored here.
    #[serde(rename = "override")]
    pub override_value: String,
    /// The deployment's value.
    pub env: String,
    /// `admin`, `env` or `unset`.
    pub source: String,
}

/// `connection`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OidcConnection {
    /// Issuer.
    pub issuer: OidcField,
    /// Client id.
    pub client_id: OidcField,
    /// Redirect URI.
    pub redirect_uri: OidcField,
    /// Scopes.
    pub scopes: OidcField,
    /// Admin role.
    pub admin_role: OidcField,
}

/// `presentation`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OidcPresentation {
    /// Button label override.
    pub label: Option<String>,
    /// Offer the button.
    pub show_button: bool,
    /// Auto-redirect.
    pub auto_redirect: bool,
}

/// `secret`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OidcSecret {
    /// A client secret is configured.
    pub configured: bool,
    /// It is in use.
    pub active: bool,
}

/// `environment` (null when the environment names no provider).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OidcEnvironment {
    /// The deployment's button label.
    pub env_label: String,
    /// The roles claim.
    pub roles_claim: String,
    /// Adopt matching accounts.
    pub claim_existing: bool,
    /// Sign out at the provider.
    pub end_session: bool,
}

/// `AdminOidcSettings`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OidcSettings {
    /// Fully configured.
    pub configured: bool,
    /// Button presentation.
    pub presentation: OidcPresentation,
    /// Longest label.
    pub max_label_length: usize,
    /// The callback path.
    pub callback_path: String,
    /// The five connection values.
    pub connection: OidcConnection,
    /// The secret's state.
    pub secret: OidcSecret,
    /// The deployment's own settings.
    pub environment: Option<OidcEnvironment>,
}

/// Decodes `v[key]` as a list of `T`; a missing or malformed key is an empty list (the TS reads
/// `r.data?.users ?? []`).
pub fn list_of<T: for<'de> Deserialize<'de>>(v: &Value, key: &str) -> Vec<T> {
    v.get(key)
        .and_then(|a| serde_json::from_value(a.clone()).ok())
        .unwrap_or_default()
}

/// Decodes a whole value, falling back to the default.
pub fn decode<T: for<'de> Deserialize<'de> + Default>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_default()
}
