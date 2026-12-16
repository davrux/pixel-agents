//! `server/src/sim/applyEvent.ts`: one ingest `AgentEvent` → world mutations. An AGENT reports,
//! it does not decide: there is no behaviour tree behind this and there should not be.

use std::collections::HashMap;

use crate::engine::office_state::OfficeState;
use crate::protocol::{AgentEvent, AgentStatus};
use crate::tool_utils::extract_tool_name;

/// `applyEvent`. `activity` is the latest human-readable status per agent / sub-agent id.
pub fn apply_event(os: &mut OfficeState, ev: &AgentEvent, activity: &mut HashMap<i32, String>) {
    let prune_subagent_activity = |os: &OfficeState, activity: &mut HashMap<i32, String>, parent: i32| {
        for (sub, meta) in &os.subagent_meta {
            if meta.parent_agent_id == parent {
                activity.remove(sub);
            }
        }
    };
    match ev {
        AgentEvent::Created { id, label, .. } => os.add_agent(*id, None, None, false, label.as_deref()),
        AgentEvent::Removed { id } => {
            activity.remove(id);
            prune_subagent_activity(os, activity, *id);
            os.remove_all_subagents(*id);
            os.remove_agent(*id);
        }
        AgentEvent::Status { id, status } => {
            os.set_agent_active(*id, *status == AgentStatus::Active);
            match status {
                AgentStatus::Waiting => {
                    activity.remove(id);
                    os.show_waiting_bubble(*id);
                }
                AgentStatus::Idle => {
                    activity.remove(id);
                }
                AgentStatus::Active => {}
            }
        }
        AgentEvent::ToolStart {
            id,
            tool_id,
            status,
            tool_name,
        } => {
            let name = tool_name
                .clone()
                .or_else(|| extract_tool_name(status))
                .unwrap_or_default();
            if !status.is_empty() {
                activity.insert(*id, status.clone());
            }
            os.set_agent_tool(*id, Some(&name));
            os.set_agent_active(*id, true);
            os.clear_permission_bubble(*id);
            if os.provider_caps.is_subagent_tool_name(Some(&name)) {
                os.add_subagent(*id, tool_id);
            }
        }
        AgentEvent::ToolDone { .. } | AgentEvent::SubagentDone { .. } => {}
        AgentEvent::ToolsClear { id } => {
            activity.remove(id);
            // An inline team lead's teammates outlive its tool calls.
            let inline_team = os.characters.get(id).is_some_and(|c| {
                c.team_name.as_deref().is_some_and(|t| !t.is_empty())
                    && c.is_team_lead == Some(true)
                    && c.team_uses_tmux != Some(true)
            });
            if !inline_team {
                prune_subagent_activity(os, activity, *id);
                os.remove_all_subagents(*id);
            }
            os.set_agent_tool(*id, None);
            os.clear_permission_bubble(*id);
        }
        // The bubble alone says it: written into the activity too, it would outlive the answer.
        AgentEvent::Permission { id } => os.show_permission_bubble(*id),
        AgentEvent::PermissionClear { id } => {
            os.clear_permission_bubble(*id);
            let subs: Vec<i32> = os
                .subagent_meta
                .iter()
                .filter(|(_, m)| m.parent_agent_id == *id)
                .map(|(s, _)| *s)
                .collect();
            for s in subs {
                os.clear_permission_bubble(s);
            }
        }
        AgentEvent::SubagentStart {
            id,
            parent_tool_id,
            status,
            ..
        } => {
            if let Some(sub) = os.get_subagent_id(*id, parent_tool_id) {
                if !status.is_empty() {
                    activity.insert(sub, status.clone());
                }
                let name = extract_tool_name(status).unwrap_or_default();
                os.set_agent_tool(sub, Some(&name));
                os.set_agent_active(sub, true);
            }
        }
        AgentEvent::SubagentClear { id, parent_tool_id } => {
            if let Some(sub) = os.get_subagent_id(*id, parent_tool_id) {
                activity.remove(&sub);
            }
            os.remove_subagent(*id, parent_tool_id);
        }
        AgentEvent::Team {
            id,
            team_name,
            agent_name,
            is_team_lead,
            lead_agent_id,
        } => {
            os.set_team_info(
                *id,
                team_name.as_deref(),
                agent_name.as_deref(),
                *is_team_lead,
                *lead_agent_id,
                None,
            );
        }
        AgentEvent::Tokens {
            id,
            input_tokens,
            output_tokens,
        } => os.set_agent_tokens(*id, *input_tokens, *output_tokens),
    }
}
