//! `server/src/sim/director.ts`: the building-agnostic registry of top-level agents, kept so a
//! late-joining viewer can be brought up to date, and which zone hosts each owner's agents. The
//! TypeScript was an EventEmitter; here `apply` and `set_owner_zone` RETURN what they would have
//! emitted, and the caller forwards it.

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::protocol::{AgentEvent, AgentStatus};

pub const DEFAULT_ZONE: &str = "uponu";

/// `AgentInfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentInfo {
    pub id: i32,
    pub label: String,
    /// 'active' or 'waiting'.
    pub active: bool,
    pub team_name: String,
    pub agent_name: String,
    pub is_team_lead: bool,
    pub lead_id: Option<i32>,
    pub input_tokens: f64,
    pub output_tokens: f64,
    /// Active tool id → (status, tool name), for replay on join.
    pub active_tools: IndexMap<String, (String, Option<String>)>,
    pub permission: bool,
}

/// `AgentDirector`.
#[derive(Clone, Debug, Default)]
pub struct AgentDirector {
    agents: IndexMap<i32, AgentInfo>,
    owner_zone: HashMap<String, String>,
}

impl AgentDirector {
    pub fn new() -> AgentDirector {
        AgentDirector::default()
    }

    pub fn get(&self, id: i32) -> Option<&AgentInfo> {
        self.agents.get(&id)
    }

    pub fn snapshot(&self) -> Vec<AgentInfo> {
        self.agents.values().cloned().collect()
    }

    /// `zoneForOwner`.
    pub fn zone_for_owner(&self, owner: &str) -> &str {
        self.owner_zone.get(owner).map_or(DEFAULT_ZONE, String::as_str)
    }

    /// `setOwnerZone`: Some((owner, zone)) when it changed — the 'reroute' event.
    pub fn set_owner_zone(&mut self, owner: &str, zone: &str) -> Option<(String, String)> {
        if owner.is_empty() || self.owner_zone.get(owner).map(String::as_str) == Some(zone) {
            return None;
        }
        self.owner_zone.insert(owner.to_owned(), zone.to_owned());
        Some((owner.to_owned(), zone.to_owned()))
    }

    /// `apply`: update the registry; the event is then forwarded verbatim by the caller.
    pub fn apply(&mut self, ev: &AgentEvent) {
        match ev {
            AgentEvent::Created { id, label, .. } => {
                self.agents.entry(*id).or_insert_with(|| AgentInfo {
                    id: *id,
                    label: label.clone().unwrap_or_else(|| format!("agent {id}")),
                    active: false,
                    team_name: String::new(),
                    agent_name: String::new(),
                    is_team_lead: false,
                    lead_id: None,
                    input_tokens: 0.0,
                    output_tokens: 0.0,
                    active_tools: IndexMap::new(),
                    permission: false,
                });
            }
            AgentEvent::Removed { id } => {
                self.agents.shift_remove(id);
            }
            AgentEvent::Status { id, status } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.active = *status == AgentStatus::Active;
                }
            }
            AgentEvent::ToolStart {
                id,
                tool_id,
                status,
                tool_name,
            } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.active_tools
                        .insert(tool_id.clone(), (status.clone(), tool_name.clone()));
                    a.active = true;
                    a.permission = false; // as in apply_event: work going on means it was answered
                }
            }
            AgentEvent::ToolDone { id, tool_id } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.active_tools.shift_remove(tool_id);
                }
            }
            AgentEvent::ToolsClear { id } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.active_tools.clear();
                    a.permission = false;
                }
            }
            AgentEvent::Permission { id } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.permission = true;
                }
            }
            AgentEvent::PermissionClear { id } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.permission = false;
                }
            }
            AgentEvent::Team {
                id,
                team_name,
                agent_name,
                is_team_lead,
                lead_agent_id,
            } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.team_name = team_name.clone().unwrap_or_default();
                    a.agent_name = agent_name.clone().unwrap_or_default();
                    a.is_team_lead = is_team_lead.unwrap_or(false);
                    a.lead_id = *lead_agent_id;
                }
            }
            AgentEvent::Tokens {
                id,
                input_tokens,
                output_tokens,
            } => {
                if let Some(a) = self.agents.get_mut(id) {
                    a.input_tokens = *input_tokens;
                    a.output_tokens = *output_tokens;
                }
            }
            AgentEvent::SubagentStart { .. } | AgentEvent::SubagentDone { .. } | AgentEvent::SubagentClear { .. } => {}
        }
    }
}
