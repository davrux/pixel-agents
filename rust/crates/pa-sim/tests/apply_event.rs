//! applyEvent.ts + director.ts: an AGENT reports, it does not decide — each feed event is a world
//! mutation, and the director keeps the registry a late viewer is replayed from.

mod support;

use std::collections::HashMap;

use pa_sim::apply_event::apply_event;
use pa_sim::director::{AgentDirector, DEFAULT_ZONE};
use pa_sim::protocol::AgentEvent;
use pa_sim::tool_utils::ProviderCapabilities;
use pa_sim::types::*;
use serde_json::json;
use support::world;

fn ev(v: serde_json::Value) -> AgentEvent {
    serde_json::from_value(v).expect("an AgentEvent")
}

fn os() -> pa_sim::OfficeState {
    let mut os = world(vec![], 16, 16);
    os.provider_caps = ProviderCapabilities::new(&["Read", "Grep"], &["Task"]);
    os
}

/// created → status → toolStart → permission → toolsClear → removed, as the room applies them.
#[test]
fn an_agent_lifecycle_mutates_the_world() {
    let mut os = os();
    let mut activity = HashMap::new();
    apply_event(
        &mut os,
        &ev(json!({ "t": "created", "id": 7, "label": "ann" })),
        &mut activity,
    );
    let ch = os.get_character(7).expect("created");
    assert_eq!(ch.controller, ControllerKind::Agent);
    assert_eq!(ch.folder_name.as_deref(), Some("ann"));
    assert_eq!(ch.owner_id.as_deref(), Some("ann"), "an agent's label IS its owner");
    assert_eq!(ch.matrix_effect, Some(WarpPhase::Spawn));

    apply_event(
        &mut os,
        &ev(json!({ "t": "status", "id": 7, "status": "waiting" })),
        &mut activity,
    );
    let ch = os.get_character(7).unwrap();
    assert!(!ch.is_active);
    assert_eq!(ch.bubble_type, Some(Bubble::Waiting));

    apply_event(
        &mut os,
        &ev(json!({ "t": "toolStart", "id": 7, "toolId": "t1", "status": "Reading foo.ts" })),
        &mut activity,
    );
    let ch = os.get_character(7).unwrap();
    assert!(ch.is_active);
    assert_eq!(
        ch.current_tool.as_deref(),
        Some("Read"),
        "the tool name comes from the status prefix"
    );
    assert_eq!(activity.get(&7).map(String::as_str), Some("Reading foo.ts"));
    assert_eq!(os.character_pose(ch), CharacterPose::Reading, "Read is a reading tool");

    apply_event(&mut os, &ev(json!({ "t": "permission", "id": 7 })), &mut activity);
    assert_eq!(os.get_character(7).unwrap().bubble_type, Some(Bubble::Permission));
    apply_event(&mut os, &ev(json!({ "t": "permissionClear", "id": 7 })), &mut activity);
    assert_eq!(os.get_character(7).unwrap().bubble_type, None);
    assert_eq!(
        activity.get(&7).map(String::as_str),
        Some("Reading foo.ts"),
        "once answered, it shows its work again"
    );

    apply_event(&mut os, &ev(json!({ "t": "toolsClear", "id": 7 })), &mut activity);
    assert_eq!(os.get_character(7).unwrap().current_tool, None);
    assert!(!activity.contains_key(&7));

    apply_event(
        &mut os,
        &ev(json!({ "t": "tokens", "id": 7, "inputTokens": "1234", "outputTokens": 5 })),
        &mut activity,
    );
    assert_eq!(os.get_character(7).unwrap().input_tokens, 1234);

    apply_event(&mut os, &ev(json!({ "t": "removed", "id": 7 })), &mut activity);
    assert_eq!(
        os.get_character(7).unwrap().matrix_effect,
        Some(WarpPhase::Despawn),
        "it leaves through the effect"
    );
    for _ in 0..40 {
        os.update(0.05, support::NOW);
    }
    assert!(os.get_character(7).is_none(), "deleted once the despawn finished");
}

/// A sub-agent tool spawns a sub-agent beside its parent; its own events reach it; a clear removes it.
#[test]
fn subagents_follow_their_parents_tool_calls() {
    let mut os = os();
    let mut activity = HashMap::new();
    apply_event(
        &mut os,
        &ev(json!({ "t": "created", "id": 7, "label": "ann" })),
        &mut activity,
    );
    apply_event(
        &mut os,
        &ev(json!({ "t": "toolStart", "id": 7, "toolId": "task-1", "status": "Task: explore" })),
        &mut activity,
    );
    let sub = os.get_subagent_id(7, "task-1").expect("a Task tool spawns a sub-agent");
    assert!(sub < 0, "sub-agents live in the negative id band");
    let s = os.get_character(sub).unwrap();
    assert!(s.is_subagent);
    assert_eq!(s.parent_agent_id, Some(7));
    assert_eq!(s.owner_id.as_deref(), Some("ann"));

    apply_event(
        &mut os,
        &ev(
            json!({ "t": "subagentStart", "id": 7, "parentToolId": "task-1", "toolId": "x", "status": "Grep: needle" }),
        ),
        &mut activity,
    );
    assert_eq!(os.get_character(sub).unwrap().current_tool.as_deref(), Some("Grep"));
    assert_eq!(activity.get(&sub).map(String::as_str), Some("Grep: needle"));

    apply_event(
        &mut os,
        &ev(json!({ "t": "subagentClear", "id": 7, "parentToolId": "task-1" })),
        &mut activity,
    );
    assert_eq!(os.get_subagent_id(7, "task-1"), None);
    assert!(!activity.contains_key(&sub));
    assert_eq!(os.get_character(sub).unwrap().matrix_effect, Some(WarpPhase::Despawn));
}

/// An inline team lead's teammates outlive its tool calls; anyone else's sub-agents do not.
#[test]
fn tools_clear_keeps_an_inline_team_leads_subagents() {
    let mut os = os();
    let mut activity = HashMap::new();
    apply_event(&mut os, &ev(json!({ "t": "created", "id": 7 })), &mut activity);
    apply_event(
        &mut os,
        &ev(json!({ "t": "team", "id": 7, "teamName": "crew", "isTeamLead": true })),
        &mut activity,
    );
    apply_event(
        &mut os,
        &ev(json!({ "t": "toolStart", "id": 7, "toolId": "t", "status": "x", "toolName": "Task" })),
        &mut activity,
    );
    apply_event(&mut os, &ev(json!({ "t": "toolsClear", "id": 7 })), &mut activity);
    assert!(
        os.get_subagent_id(7, "t").is_some(),
        "the inline lead's teammate was removed"
    );
    os.set_team_info(7, Some("crew"), None, Some(true), None, Some(true));
    apply_event(&mut os, &ev(json!({ "t": "toolsClear", "id": 7 })), &mut activity);
    assert!(
        os.get_subagent_id(7, "t").is_none(),
        "a tmux lead's tool clear removes its sub-agents"
    );
}

/// The director keeps what a late viewer is replayed from, and reroutes owners between zones.
#[test]
fn the_director_keeps_the_registry_a_late_viewer_is_replayed_from() {
    let mut d = AgentDirector::new();
    d.apply(&ev(json!({ "t": "created", "id": 3 })));
    assert_eq!(d.get(3).unwrap().label, "agent 3");
    assert!(!d.get(3).unwrap().active);
    d.apply(&ev(
        json!({ "t": "toolStart", "id": 3, "toolId": "a", "status": "Running ls" }),
    ));
    assert!(d.get(3).unwrap().active);
    assert_eq!(d.get(3).unwrap().active_tools.len(), 1);
    d.apply(&ev(json!({ "t": "toolDone", "id": 3, "toolId": "a" })));
    assert!(d.get(3).unwrap().active_tools.is_empty());
    d.apply(&ev(json!({ "t": "permission", "id": 3 })));
    assert!(d.get(3).unwrap().permission);
    d.apply(&ev(
        json!({ "t": "team", "id": 3, "teamName": "crew", "leadAgentId": 1 }),
    ));
    assert_eq!(
        (d.get(3).unwrap().team_name.as_str(), d.get(3).unwrap().lead_id),
        ("crew", Some(1))
    );
    d.apply(&ev(json!({ "t": "status", "id": 3, "status": "idle" })));
    assert!(!d.get(3).unwrap().active, "idle reads as waiting");
    assert_eq!(d.snapshot().len(), 1);
    d.apply(&ev(json!({ "t": "removed", "id": 3 })));
    assert!(d.get(3).is_none());

    assert_eq!(d.zone_for_owner("ann"), DEFAULT_ZONE);
    assert_eq!(d.set_owner_zone("ann", "foyer"), Some(("ann".into(), "foyer".into())));
    assert_eq!(
        d.set_owner_zone("ann", "foyer"),
        None,
        "no reroute when nothing changed"
    );
    assert_eq!(d.set_owner_zone("", "foyer"), None);
    assert_eq!(d.zone_for_owner("ann"), "foyer");
}

#[test]
fn a_room_opened_later_does_not_replay_a_prompt_that_is_over() {
    let mut d = AgentDirector::new();
    d.apply(&ev(json!({ "t": "created", "id": 7, "label": "ann" })));
    for over in [
        json!({ "t": "permissionClear", "id": 7 }),
        json!({ "t": "toolsClear", "id": 7 }),
        json!({ "t": "toolStart", "id": 7, "toolId": "t2", "status": "Running command" }),
    ] {
        d.apply(&ev(json!({ "t": "permission", "id": 7 })));
        assert!(d.get(7).unwrap().permission);
        d.apply(&ev(over.clone()));
        assert!(!d.get(7).unwrap().permission, "{over}");
    }
}
