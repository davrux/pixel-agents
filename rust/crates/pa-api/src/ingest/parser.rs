//! Claude-transcript lines into [`AgentEvent`]s — a port of `server/src/ingest/transcriptParser.ts`.
//! Every string that reaches the wire is capped and every count coerced ([`agent_count`]).

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{Map, Value};

/// `AgentEvent` (`shared/protocol.ts`), serialized with the same `t` tags and field names.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum AgentEvent {
    #[serde(rename_all = "camelCase")]
    Created {
        id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Removed {
        id: u64,
    },
    /// `active`, `waiting` (the turn finished) or `idle` (went quiet).
    Status {
        id: u64,
        status: &'static str,
    },
    #[serde(rename_all = "camelCase")]
    ToolStart {
        id: u64,
        tool_id: String,
        status: String,
        tool_name: String,
    },
    #[serde(rename_all = "camelCase")]
    ToolDone {
        id: u64,
        tool_id: String,
    },
    ToolsClear {
        id: u64,
    },
    /// The session waits on its person: an approval, a question.
    Permission {
        id: u64,
    },
    PermissionClear {
        id: u64,
    },
    #[serde(rename_all = "camelCase")]
    SubagentStart {
        id: u64,
        parent_tool_id: String,
        tool_id: String,
        status: String,
    },
    #[serde(rename_all = "camelCase")]
    SubagentClear {
        id: u64,
        parent_tool_id: String,
    },
    #[serde(rename_all = "camelCase")]
    Team {
        id: u64,
        team_name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_name: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Tokens {
        id: u64,
        input_tokens: u32,
        output_tokens: u32,
    },
}

/// `agentCount`: a finite number (or numeric string), floored, clamped to `[0, 2^32-1]`; `None`
/// when there is no number at all. A transcript that QUOTES its token count once killed the Node
/// process through a typed schema field — coerced at the boundary, never trusted.
pub fn agent_count(v: Option<&Value>) -> Option<u32> {
    let n = match v? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) if !s.trim().is_empty() => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    n.is_finite().then(|| n.floor().clamp(0.0, u32::MAX as f64) as u32)
}

#[derive(Default, Debug)]
pub struct ParseState {
    pub active_tool_names: HashMap<String, String>,
    pub subagent_tools: HashSet<String>,
    pub had_tools_in_turn: bool,
    pub team_name: Option<String>,
}

pub const SUBAGENT_TOOLS: [&str; 2] = ["Task", "Agent"];
const MAX_TEAM_NAME: usize = 32;
/// Bounds on ids that become map keys, so a transcript cannot grow a parse state without bound.
pub(super) const MAX_TOOL_ID: usize = 128;
pub(super) const MAX_ACTIVE_TOOLS: usize = 256;

pub(super) fn trunc(s: &str, n: usize) -> String {
    if s.encode_utf16().count() > n {
        let mut out: String = s.chars().take(n - 1).collect();
        out.push('…');
        out
    } else {
        s.to_owned()
    }
}

fn base(p: Option<&str>) -> String {
    match p {
        None | Some("") => "file".into(),
        Some(p) => p.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(p).to_owned(),
    }
}

/// A human-readable status line for a tool call.
pub fn format_tool_status(name: &str, input: &Map<String, Value>) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    match name {
        "Bash" => s("description")
            .map(str::to_owned)
            .unwrap_or_else(|| trunc(s("command").unwrap_or("Running command"), 40)),
        "Read" => format!("Reading {}", base(s("file_path"))),
        "Edit" | "Write" => format!("Editing {}", base(s("file_path"))),
        "Grep" => format!("Searching \"{}\"", trunc(s("pattern").unwrap_or(""), 40)),
        "Glob" => format!("Finding {}", trunc(s("pattern").unwrap_or("files"), 40)),
        "WebFetch" => format!("Fetching {}", trunc(s("url").unwrap_or(""), 40)),
        "WebSearch" => "Searching the web".into(),
        "Task" | "Agent" => s("description").unwrap_or("Delegating to sub-agent").to_owned(),
        _ => format!("Using {name}"),
    }
}

/// One JSONL line; malformed lines are ignored.
pub fn parse_line(id: u64, line: &str, st: &mut ParseState, emit: &mut impl FnMut(AgentEvent)) {
    let Ok(Value::Object(rec)) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if let Some(team) = rec
        .get("teamName")
        .and_then(Value::as_str)
        .map(|t| trunc(t, MAX_TEAM_NAME))
        && !team.is_empty()
        && st.team_name.as_deref() != Some(team.as_str())
    {
        st.team_name = Some(team.clone());
        emit(AgentEvent::Team {
            id,
            team_name: team,
            agent_name: rec
                .get("agentName")
                .and_then(Value::as_str)
                .map(|a| trunc(a, MAX_TEAM_NAME)),
        });
    }
    let message = rec.get("message");
    if let Some(usage) = message.and_then(|m| m.get("usage")) {
        let input = agent_count(usage.get("input_tokens"));
        let output = agent_count(usage.get("output_tokens"));
        if input.unwrap_or(0) > 0 || output.unwrap_or(0) > 0 {
            emit(AgentEvent::Tokens {
                id,
                input_tokens: input.unwrap_or(0),
                output_tokens: output.unwrap_or(0),
            });
        }
    }
    let content = message.and_then(|m| m.get("content")).or_else(|| rec.get("content"));
    let ty = rec.get("type").and_then(Value::as_str);
    if let (Some("assistant"), Some(Value::Array(blocks))) = (ty, content) {
        let mut used = false;
        for b in blocks {
            if b.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let Some(tool_id) = b
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.len() <= MAX_TOOL_ID)
            else {
                continue;
            };
            used = true;
            let name = trunc(b.get("name").and_then(Value::as_str).unwrap_or(""), 64);
            let empty = Map::new();
            let input = b.get("input").and_then(Value::as_object).unwrap_or(&empty);
            let status = format_tool_status(&name, input);
            if st.active_tool_names.len() < MAX_ACTIVE_TOOLS {
                st.active_tool_names.insert(tool_id.to_owned(), name.clone());
            }
            emit(AgentEvent::ToolStart {
                id,
                tool_id: tool_id.to_owned(),
                status: status.clone(),
                tool_name: name.clone(),
            });
            if SUBAGENT_TOOLS.contains(&name.as_str()) {
                if st.subagent_tools.len() < MAX_ACTIVE_TOOLS {
                    st.subagent_tools.insert(tool_id.to_owned());
                }
                emit(AgentEvent::SubagentStart {
                    id,
                    parent_tool_id: tool_id.to_owned(),
                    tool_id: tool_id.to_owned(),
                    status,
                });
            }
        }
        if used {
            st.had_tools_in_turn = true;
            emit(AgentEvent::Status { id, status: "active" });
        }
        return;
    }
    if let (Some("user"), Some(Value::Array(blocks))) = (ty, content) {
        let mut saw = false;
        for b in blocks {
            if b.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let Some(tool_id) = b.get("tool_use_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            let tool_id: String = tool_id.chars().take(MAX_TOOL_ID).collect();
            saw = true;
            if st.subagent_tools.remove(&tool_id) {
                emit(AgentEvent::SubagentClear {
                    id,
                    parent_tool_id: tool_id.clone(),
                });
            }
            st.active_tool_names.remove(&tool_id);
            emit(AgentEvent::ToolDone { id, tool_id });
        }
        if !saw {
            st.had_tools_in_turn = false;
            emit(AgentEvent::ToolsClear { id });
        }
        return;
    }
    if ty == Some("system") && rec.get("subtype").and_then(Value::as_str) == Some("turn_duration") {
        st.had_tools_in_turn = false;
        st.active_tool_names.clear();
        emit(AgentEvent::ToolsClear { id });
        emit(AgentEvent::Status { id, status: "waiting" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(lines: &[Value]) -> Vec<AgentEvent> {
        let mut st = ParseState::default();
        let mut out = vec![];
        for l in lines {
            parse_line(7, &l.to_string(), &mut st, &mut |e| out.push(e));
        }
        out
    }

    #[test]
    fn quoted_token_counts_are_coerced_not_trusted() {
        // feedTokenCounts.int.test.ts: a stringified count, nonsense, and out-of-range values.
        assert_eq!(agent_count(Some(&json!("99999"))), Some(99999));
        assert_eq!(agent_count(Some(&json!(1.9))), Some(1));
        assert_eq!(agent_count(Some(&json!(-5))), Some(0));
        assert_eq!(agent_count(Some(&json!(1e12))), Some(u32::MAX));
        assert_eq!(agent_count(Some(&json!("lots"))), None);
        assert_eq!(agent_count(Some(&json!(""))), None);
        let ev = run(&[json!({"message": {"usage": {"input_tokens": "120", "output_tokens": "x"}}})]);
        assert_eq!(
            ev,
            vec![AgentEvent::Tokens {
                id: 7,
                input_tokens: 120,
                output_tokens: 0
            }]
        );
        assert!(run(&[json!({"message": {"usage": {"input_tokens": "x"}}})]).is_empty());
    }

    #[test]
    fn a_turn_with_a_subagent() {
        let ev = run(&[
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "t1", "name": "Task", "input": {"description": "Look around"}}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1"}]}}),
            json!({"type": "system", "subtype": "turn_duration"}),
        ]);
        assert!(matches!(&ev[0], AgentEvent::ToolStart { status, .. } if status == "Look around"));
        assert!(matches!(&ev[1], AgentEvent::SubagentStart { .. }));
        assert_eq!(
            ev[2],
            AgentEvent::Status {
                id: 7,
                status: "active"
            }
        );
        assert!(matches!(&ev[3], AgentEvent::SubagentClear { .. }));
        assert!(matches!(&ev[4], AgentEvent::ToolDone { .. }));
        assert_eq!(
            ev[6],
            AgentEvent::Status {
                id: 7,
                status: "waiting"
            }
        );
        let wire = serde_json::to_value(&ev[0]).unwrap();
        assert_eq!(wire["t"], "toolStart");
        assert_eq!(wire["toolId"], "t1");
    }

    #[test]
    fn team_names_are_capped() {
        let ev = run(&[json!({"teamName": "x".repeat(100), "agentName": "lead"})]);
        let AgentEvent::Team { team_name, .. } = &ev[0] else {
            panic!()
        };
        assert_eq!(team_name.chars().count(), 32);
    }
}
