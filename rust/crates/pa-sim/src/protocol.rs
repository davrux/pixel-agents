//! The parts of `shared/src/protocol.ts` the engine uses: the agent feed's events, the count
//! coercion that keeps a quoted token count from killing the tick, and the meeting slug.

use serde::{Deserialize, Deserializer};

pub const PLAYER_AVATAR_SKIN_PREFIX: &str = "pa:";
pub const MAX_CONTEXT_TOKENS: u32 = 200_000;

/// `playerAvatarSkinId`.
pub fn player_avatar_skin_id(username: &str) -> String {
    format!("{PLAYER_AVATAR_SKIN_PREFIX}{username}")
}

/// `isPlayerAvatarSkin`.
pub fn is_player_avatar_skin(id: &str) -> bool {
    id.starts_with(PLAYER_AVATAR_SKIN_PREFIX)
}

/// `agentCount` for a number: finite, floored, clamped to `uint32` — or None. A transcript is
/// untrusted input, and a TYPE mismatch in a synced field threw inside the tick (2026-09-07).
pub fn agent_count(n: f64) -> Option<u32> {
    if !n.is_finite() {
        return None;
    }
    Some(n.floor().clamp(0.0, 4_294_967_295.0) as u32)
}

/// JavaScript's whitespace for `String.prototype.trim` and `Number()`: WhiteSpace plus
/// LineTerminator. Rust's `char::is_whitespace` differs in two code points: it counts U+0085
/// (NEL), which JavaScript does not, and it misses U+FEFF (the BOM), which JavaScript trims.
pub fn is_js_whitespace(c: char) -> bool {
    c == '\u{FEFF}' || (c.is_whitespace() && c != '\u{85}')
}

/// `s.trim()` with JavaScript's whitespace set.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// `Number(string)` for what `agentCount` accepts: decimal, exponent, or 0x/0o/0b; empty → NaN
/// (callers that need JavaScript's `Number("") === 0` use [`js_to_number`]).
pub fn js_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return f64::NAN;
    }
    let radix = |p: &str, r: u32| u64::from_str_radix(p, r).map(|v| v as f64).unwrap_or(f64::NAN);
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return radix(h, 16);
    }
    if let Some(o) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        return radix(o, 8);
    }
    if let Some(b) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        return radix(b, 2);
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if t.bytes().any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E') {
        return f64::NAN;
    }
    t.parse().unwrap_or(f64::NAN)
}

/// JavaScript's `Number(v)` for a JSON value (`ToNumber`): null and the empty or blank string are
/// 0, booleans 0/1, an array goes through its string form (`Number([12]) === 12`,
/// `Number([]) === 0`, `Number([1, 2])` is NaN), an object is NaN.
pub fn js_to_number(v: &serde_json::Value) -> f64 {
    use serde_json::Value;
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) if js_trim(s).is_empty() => 0.0,
        Value::String(s) => js_number(s),
        // `String([])` is "", `String([x])` is `String(x)` (null → ""), more than one joins with ",".
        Value::Array(a) => match a.as_slice() {
            [] => 0.0,
            [one] => match one {
                Value::Null => 0.0,
                // `String(true)` is "true", which is NaN.
                Value::Bool(_) | Value::Object(_) => f64::NAN,
                other => js_to_number(other),
            },
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

/// `agentCount` for an untrusted JSON value: a number, or a numeric string; anything else None.
pub fn agent_count_value(v: &serde_json::Value) -> Option<u32> {
    match v {
        serde_json::Value::Number(n) => agent_count(n.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(s) if !js_trim(s).is_empty() => agent_count(js_number(s)),
        _ => None,
    }
}

/// `meetingSlug`: lowercase, runs of anything else become one '-', trimmed, at most 32.
pub fn meeting_slug(name: Option<&str>) -> String {
    let lower = name.unwrap_or("").trim().to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    // A trailing run was never pushed, a leading one is dropped above: both ends are trimmed.
    out.chars().take(32).collect()
}

/// A token count field as it arrives: a number, a numeric string, or junk (NaN).
fn count_field<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        serde_json::Value::String(s) if !js_trim(&s).is_empty() => js_number(&s),
        _ => f64::NAN,
    })
}

/// `status` of a `status` event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    Active,
    Waiting,
    Idle,
}

/// `AgentEvent`: ingest → room. Tagged by `t`, field names as on the wire.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum AgentEvent {
    Created {
        id: i32,
        #[serde(default)]
        label: Option<String>,
        #[serde(default, rename = "isExternal")]
        is_external: Option<bool>,
    },
    Removed {
        id: i32,
    },
    Status {
        id: i32,
        status: AgentStatus,
    },
    ToolStart {
        id: i32,
        #[serde(rename = "toolId")]
        tool_id: String,
        status: String,
        #[serde(default, rename = "toolName")]
        tool_name: Option<String>,
    },
    ToolDone {
        id: i32,
        #[serde(rename = "toolId")]
        tool_id: String,
    },
    ToolsClear {
        id: i32,
    },
    Permission {
        id: i32,
    },
    PermissionClear {
        id: i32,
    },
    SubagentStart {
        id: i32,
        #[serde(rename = "parentToolId")]
        parent_tool_id: String,
        #[serde(rename = "toolId")]
        tool_id: String,
        status: String,
    },
    SubagentDone {
        id: i32,
        #[serde(rename = "parentToolId")]
        parent_tool_id: String,
        #[serde(rename = "toolId")]
        tool_id: String,
    },
    SubagentClear {
        id: i32,
        #[serde(rename = "parentToolId")]
        parent_tool_id: String,
    },
    Team {
        id: i32,
        #[serde(default, rename = "teamName")]
        team_name: Option<String>,
        #[serde(default, rename = "agentName")]
        agent_name: Option<String>,
        #[serde(default, rename = "isTeamLead")]
        is_team_lead: Option<bool>,
        #[serde(default, rename = "leadAgentId")]
        lead_agent_id: Option<i32>,
    },
    Tokens {
        id: i32,
        #[serde(rename = "inputTokens", deserialize_with = "count_field")]
        input_tokens: f64,
        #[serde(rename = "outputTokens", deserialize_with = "count_field")]
        output_tokens: f64,
    },
}

impl AgentEvent {
    pub fn id(&self) -> i32 {
        match self {
            AgentEvent::Created { id, .. }
            | AgentEvent::Removed { id }
            | AgentEvent::Status { id, .. }
            | AgentEvent::ToolStart { id, .. }
            | AgentEvent::ToolDone { id, .. }
            | AgentEvent::ToolsClear { id }
            | AgentEvent::Permission { id }
            | AgentEvent::PermissionClear { id }
            | AgentEvent::SubagentStart { id, .. }
            | AgentEvent::SubagentDone { id, .. }
            | AgentEvent::SubagentClear { id, .. }
            | AgentEvent::Team { id, .. }
            | AgentEvent::Tokens { id, .. } => *id,
        }
    }
}
