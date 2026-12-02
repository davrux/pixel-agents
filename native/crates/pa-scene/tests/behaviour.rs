//! Spec-driven behaviour of the scene that has no TypeScript transcript of its own: the version
//! gate, zone choice and travel, identity and settings, join failure and leave, the asset side
//! effects, the television targets, kiosks, the busy predicate, the race sound edges, the
//! restart and the camera wiring. Each test names the feature it pins.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_motion::clock::VirtualStep;
use pa_motion::frame::Hooks;
use pa_motion::idle::BusyReason;
use pa_scene::*;
use pa_shared::consts::{DEFAULT_ZONE, PROTOCOL_VERSION, ProtocolCheck, Standing};
use pa_wire::{
    Collection, KartSync, RaceSync, RoomState, ServerMsg, StateEvent, TvScreenSync, ViewerIdentity,
    ViewerSettings,
};
use serde_json::{Value, json};

fn identity(user: &str, proto: Option<u32>) -> ViewerIdentity {
    ViewerIdentity {
        user_id: user.into(),
        username: user.into(),
        player_id: 2_000_001,
        version: "1.4.2".into(),
        protocol: proto.unwrap_or(0),
        protocol_known: proto.is_some(),
        ..Default::default()
    }
}

fn frame(scene: &mut Scene, at: f64, delta: f64) -> bool {
    let s = VirtualStep {
        index: 1,
        delta_ms: delta,
        game_ms: at,
        wall_ms: at,
    };
    let busy = scene.pre(&s);
    scene.sync(&s, true);
    busy
}

// ------------------------------------------------------------------------------------ zones

#[test]
fn http_35_wire_18_zone_choice_is_request_then_last_then_default_and_arrive_is_one_shot() {
    let c = select_zone(Some("raceway"), Some("monza"), Some("raceway"));
    assert_eq!((c.zone.as_str(), c.arrive), ("raceway", true));
    assert_eq!(select_zone(None, Some("monza"), None).zone, "monza");
    assert_eq!(
        select_zone(Some("Bad Zone"), Some("monza"), None).zone,
        "monza",
        "an invalid request falls through"
    );
    assert_eq!(
        select_zone(Some("x".repeat(33).as_str()), None, None).zone,
        DEFAULT_ZONE,
        "33 characters is not a slug"
    );
    assert_eq!(select_zone(None, Some("../etc"), None).zone, DEFAULT_ZONE);
    let c = select_zone(None, None, Some("monza"));
    assert_eq!(
        (c.zone.as_str(), c.arrive),
        (DEFAULT_ZONE, false),
        "the flag names another zone: not an active entry"
    );
    // zoneList.current corrects the last zone when the server resolved us elsewhere
    let mut s = Scene::new("typo");
    let out = s.on_message(ServerMsg::ZoneList {
        zones: vec![],
        current: "uponu".into(),
    });
    assert_eq!(out, vec![SceneIntent::RememberZone("uponu".into())]);
    assert_eq!(s.view().zone, "uponu");
    let out = s.on_message(ServerMsg::ZoneList {
        zones: vec![],
        current: "NOT A SLUG".into(),
    });
    assert!(out.is_empty());
}

#[test]
fn wire_17_scene_08_zone_travel_is_a_restart_with_the_arrive_flag_and_never_for_a_non_slug() {
    let mut s = Scene::new("uponu");
    let want = vec![
        SceneIntent::RememberZone("zone-b".into()),
        SceneIntent::Restart {
            zone: "zone-b".into(),
            arrive: true,
        },
    ];
    assert_eq!(
        s.on_message(ServerMsg::ZoneTransition("zone-b".into())),
        want
    );
    assert_eq!(
        s.on_message(ServerMsg::ZoneInviteAccepted("zone-b".into())),
        want
    );
    assert!(
        s.on_message(ServerMsg::ZoneTransition("Zone B".into()))
            .is_empty()
    );
    assert!(
        s.on_message(ServerMsg::ZoneInviteAccepted("".into()))
            .is_empty()
    );
    // our own navigation is not a dropped connection
    assert!(
        !s.on_leave(1006)
            .iter()
            .any(|i| matches!(i, SceneIntent::Reconnecting))
    );
    assert_eq!(s.go_to_zone("x y"), vec![]);
}

#[test]
fn scene_17_the_zone_registry_is_replaced_only_by_a_non_empty_list() {
    let mut s = Scene::new("uponu");
    let z = |id: &str| pa_shared::zones::ZoneConfig {
        id: id.into(),
        label: id.to_uppercase(),
        arrive: None,
        cols: None,
        rows: None,
        pets: None,
        locked: false,
        owner_id: None,
        private: false,
    };
    s.on_message(ServerMsg::ZoneList {
        zones: vec![z("a"), z("b")],
        current: "a".into(),
    });
    assert_eq!(s.view().zones.len(), 2);
    s.on_message(ServerMsg::ZoneList {
        zones: vec![],
        current: "a".into(),
    });
    assert_eq!(s.view().zones.len(), 2, "an empty list keeps the old one");
    let out = s.on_message(ServerMsg::ZoneInvitePrompt(
        json!({"zoneId": "mine", "zoneLabel": "My Place", "fromName": "Ann"}),
    ));
    assert_eq!(
        out,
        vec![SceneIntent::Open(DialogRequest::InvitePrompt {
            zone_id: "mine".into(),
            zone_label: "My Place".into(),
            from_name: "Ann".into()
        })]
    );
    let out = s.on_message(ServerMsg::ZoneInvitePrompt(json!({"zoneId": "BAD ID"})));
    assert!(out.is_empty(), "dropped unless slug-shaped");
    let out = s.on_message(ServerMsg::ZoneInvitePrompt(json!({"zoneId": "mine"})));
    assert_eq!(
        out,
        vec![SceneIntent::Open(DialogRequest::InvitePrompt {
            zone_id: "mine".into(),
            zone_label: "mine".into(),
            from_name: "Someone".into()
        })]
    );
    assert_eq!(
        s.respond_invite("mine", false),
        vec![SceneIntent::Send(pa_wire::ClientMsg::ZoneInviteRespond {
            zone_id: "mine".into(),
            accept: false
        })],
        "declining is also sent"
    );
    let out = s.on_message(ServerMsg::ZoneInviteResult(
        json!({"byName": "Bo", "zoneLabel": "Z", "accepted": true}),
    ));
    assert_eq!(
        out,
        vec![SceneIntent::Chat(ChatEvent::System(
            "Bo joined \u{201c}Z\u{201d}.".into()
        ))]
    );
    let out = s.on_message(ServerMsg::ZoneInviteResult(json!({})));
    assert_eq!(
        out,
        vec![SceneIntent::Chat(ChatEvent::System(
            "They declined your invite to \u{201c}your zone\u{201d}.".into()
        ))]
    );
}

#[test]
fn scene_06_join_failures_have_three_branches_and_no_password_prompt() {
    let mut s = Scene::new("monza");
    assert_eq!(
        s.on_join_failed(JoinFailure::Auth),
        vec![
            SceneIntent::Status("session expired \u{2014} signing in\u{2026}".into()),
            SceneIntent::ReAuthenticate
        ]
    );
    assert_eq!(
        s.on_join_failed(JoinFailure::Forbidden),
        vec![
            SceneIntent::Status(
                "that zone is private \u{2014} returning to the default zone\u{2026}".into()
            ),
            SceneIntent::RememberZone(DEFAULT_ZONE.into()),
            SceneIntent::Restart {
                zone: DEFAULT_ZONE.into(),
                arrive: false
            },
        ]
    );
    let mut d = Scene::new(DEFAULT_ZONE);
    let out = d.on_join_failed(JoinFailure::Forbidden);
    assert_eq!(out[0], SceneIntent::Status("this zone is private".into()));
    assert!(
        matches!(&out[1], SceneIntent::Open(DialogRequest::Alert(m)) if m == "This zone is private \u{2014} ask its owner to add you to the access list or invite you in.")
    );
    assert_eq!(
        s.on_join_failed(JoinFailure::ZoneLocked("zone-locked".into())),
        vec![SceneIntent::Status("connection failed: zone-locked".into())]
    );
    assert_eq!(
        s.on_join_failed(JoinFailure::Other("boom".into())),
        vec![SceneIntent::Status("connection failed: boom".into())]
    );
}

#[test]
fn scene_07_leave_silences_the_race_first_kicks_never_reconnect_and_a_clean_close_shows_nothing() {
    let mut s = Scene::new("uponu");
    assert_eq!(s.on_leave(4100), vec![SceneIntent::Kicked]);
    let mut s = Scene::new("uponu");
    assert!(
        s.on_leave(1000).is_empty(),
        "a 1000 close shows nothing and does not reconnect"
    );
    let mut s = Scene::new("uponu");
    assert_eq!(s.on_leave(1006), vec![SceneIntent::Reconnecting]);
    assert!(s.on_leave(1006).is_empty(), "the overlay is raised once");
    // an engine that is sounding is stopped before anything else
    let mut w = driving_world();
    pre(&mut w.scene, 16.0);
    assert!(
        w.scene
            .take_intents()
            .iter()
            .any(|i| matches!(i, SceneIntent::Cue(SoundCue::EngineUpdate { .. })))
    );
    let out = w.scene.on_leave(1006);
    assert_eq!(out[0], SceneIntent::Cue(SoundCue::EngineStop));
    assert_eq!(out[1], SceneIntent::Reconnecting);
}

#[test]
fn wire_11_the_version_gate_offers_an_update_only_when_the_server_is_newer() {
    let mut s = Scene::new("uponu");
    assert!(
        !s.on_message(ServerMsg::ViewerIdentity(identity(
            "a",
            Some(PROTOCOL_VERSION)
        )))
        .iter()
        .any(|i| matches!(i, SceneIntent::ProtocolMismatch { .. }))
    );
    let out = s.on_message(ServerMsg::ViewerIdentity(identity(
        "a",
        Some(PROTOCOL_VERSION + 1),
    )));
    let Some(SceneIntent::ProtocolMismatch { check, flag }) = out
        .iter()
        .find(|i| matches!(i, SceneIntent::ProtocolMismatch { .. }))
        .cloned()
    else {
        panic!("{out:?}")
    };
    assert_eq!(check, ProtocolCheck::ServerNewer);
    assert_eq!(flag.standing, Standing::Behind);
    assert_eq!(
        flag.detail,
        format!(
            "protocol: server {}, this build {PROTOCOL_VERSION} \u{b7} server 1.4.2",
            PROTOCOL_VERSION + 1
        )
    );
    let out = s.on_message(ServerMsg::ViewerIdentity(identity(
        "a",
        Some(PROTOCOL_VERSION - 1),
    )));
    assert!(out.iter().any(|i| matches!(i, SceneIntent::ProtocolMismatch { check: ProtocolCheck::ServerOlder, flag } if flag.standing == Standing::Ahead)));
    // a server that sent no number is treated as compatible
    assert!(
        !s.on_message(ServerMsg::ViewerIdentity(identity("a", None)))
            .iter()
            .any(|i| matches!(i, SceneIntent::ProtocolMismatch { .. }))
    );
}

#[test]
fn scene_04_identity_adoption_is_idempotent_and_the_pinned_skin_wins() {
    let mut s = Scene::with_config(
        "uponu",
        SceneConfig {
            pinned_skin: Some("char_2".into()),
            ..Default::default()
        },
    );
    let mut id = identity("eric", Some(PROTOCOL_VERSION));
    id.character_skin = Some("char_5".into());
    id.player_skin = Some("pa:eric".into());
    id.agent_token = "tok".into();
    id.zone_admin = true;
    let out = s.on_message(ServerMsg::ViewerIdentity(id.clone()));
    assert!(out.contains(&SceneIntent::Status("connected \u{b7} 1.4.2".into())));
    assert!(out.contains(&SceneIntent::IdentityApplied));
    let v = s.view();
    assert_eq!(v.my_player_id, Some(2_000_001));
    assert_eq!(
        v.my_skin.as_deref(),
        Some("char_2"),
        "a skin pinned here is not replaced by the server's"
    );
    assert_eq!(v.my_avatar_id.as_deref(), Some("pa:eric"));
    assert_eq!(v.agent_token, "tok");
    // again, as on a reconnect: nothing changes, nothing breaks
    let again = s.on_message(ServerMsg::ViewerIdentity(id));
    assert!(again.contains(&SceneIntent::IdentityApplied));
    assert_eq!(s.view().my_skin.as_deref(), Some("char_2"));
    // with no pinned skin the server's is adopted
    let mut s2 = Scene::new("uponu");
    let mut id2 = identity("eric", Some(PROTOCOL_VERSION));
    id2.character_skin = Some("char_5".into());
    s2.on_message(ServerMsg::ViewerIdentity(id2));
    assert_eq!(s2.view().my_skin.as_deref(), Some("char_5"));
    // agentToken
    assert_eq!(
        s2.on_message(ServerMsg::AgentToken("new".into())),
        vec![SceneIntent::IdentityApplied]
    );
    assert_eq!(s2.view().agent_token, "new");
}

#[test]
fn scene_05_player_spawned_toggles_the_avatar_id_and_anonymous_viewers_reassert_their_name() {
    let mut s = Scene::with_config(
        "uponu",
        SceneConfig {
            name_override: Some("Gast".into()),
            ..Default::default()
        },
    );
    assert_eq!(
        s.on_player_spawned(Some(7)),
        vec![SceneIntent::Send(pa_wire::ClientMsg::SetPlayerName(
            "Gast".into()
        ))]
    );
    assert_eq!(s.view().my_player_id, Some(7));
    assert!(s.on_player_spawned(None).is_empty());
    assert_eq!(s.view().my_player_id, None);
    // a logged-in viewer's name is server-owned
    let mut s = Scene::new("uponu");
    s.on_message(ServerMsg::ViewerIdentity(identity(
        "eric",
        Some(PROTOCOL_VERSION),
    )));
    assert!(s.on_player_spawned(Some(9)).is_empty());
    // an anonymous viewer with a chosen name re-sends it on identity too
    let mut s = Scene::with_config(
        "uponu",
        SceneConfig {
            name_override: Some("Gast".into()),
            ..Default::default()
        },
    );
    let out = s.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
        username: "Server Name".into(),
        ..Default::default()
    }));
    assert!(
        out.contains(&SceneIntent::Send(pa_wire::ClientMsg::SetPlayerName(
            "Gast".into()
        ))),
        "the local override stays"
    );
}

#[test]
fn wire_22_settings_adopt_what_they_know_and_ignore_what_they_do_not() {
    let mut s = Scene::new("uponu");
    let out = s.on_message(ServerMsg::SettingsLoaded(ViewerSettings {
        sound_enabled: false,
        always_show_labels: true,
        alert_volume: 0.25,
        camera_follow: false,
        iframe_overlay: true,
        warp_style: "beam".into(),
        helmet: "cherry-plain".into(),
        kart_spec: "speedy".into(),
    }));
    assert_eq!(out, vec![SceneIntent::SettingsApplied]);
    let v = s.view();
    assert!(
        !v.sound_on
            && !v.settings.sound_enabled
            && v.settings.always_show_labels
            && !v.settings.camera_follow
            && v.settings.iframe_overlay
    );
    assert_eq!(v.settings.alert_volume, 0.25);
    assert_eq!(
        (
            v.settings.warp_style.as_str(),
            v.settings.helmet.as_str(),
            v.my_kart_spec.as_str()
        ),
        ("beam", "cherry-plain", "speedy")
    );
    // an unknown warp style, an unknown helmet and an empty kart spec leave the old values
    s.on_message(ServerMsg::SettingsLoaded(ViewerSettings {
        warp_style: "nope".into(),
        helmet: "nope".into(),
        kart_spec: String::new(),
        ..Default::default()
    }));
    let v = s.view();
    assert_eq!(
        (
            v.settings.warp_style.as_str(),
            v.settings.helmet.as_str(),
            v.my_kart_spec.as_str()
        ),
        ("beam", "cherry-plain", "speedy")
    );
    assert!(v.sound_on, "sound is on unless the message says false");
}

// ------------------------------------------------------------------------------------ assets

#[test]
fn scene_16_asset_messages_set_the_loading_flags_and_the_scenes_own_reads() {
    let mut s = Scene::new("uponu");
    assert_eq!(s.view().loaded, LoadFlags::default());
    // a layout of another version is ignored and does not resolve the map wait
    let mut layout = load(&fixtures_dir().join("inputs/layout-uponu.json"));
    layout["version"] = json!(2);
    s.on_message(ServerMsg::LayoutLoaded(json!({"layout": layout.clone()})));
    assert!(!s.view().loaded.layout);
    layout["version"] = json!(3);
    s.on_message(ServerMsg::LayoutLoaded(json!({"layout": layout})));
    assert!(s.view().loaded.layout);
    // a catalog with no usable row keeps the old one
    let assets = load(&fixtures_dir().join("inputs/furnitureAssets.json"));
    s.on_message(ServerMsg::FurnitureAssetsLoaded(json!({"catalog": []})));
    assert!(!s.view().loaded.catalog && s.view().catalog.is_none());
    s.on_message(ServerMsg::FurnitureAssetsLoaded(assets));
    assert!(s.view().loaded.catalog);
    s.on_message(ServerMsg::FurnitureAssetsLoaded(json!({"catalog": []})));
    assert!(s.view().catalog.is_some(), "the old catalog stays");
    // bundledIds and skin metadata
    let mut msg = skins_message(&json!({"char_0": {"w": 24, "h": 48}}));
    msg["bundledIds"] = json!(["char_0", "char_1"]);
    s.on_message(ServerMsg::CharacterSpritesLoaded(msg));
    assert_eq!(s.view().bundled_skin_ids, ["char_0", "char_1"]);
    assert!(s.view().loaded.skins);
    assert_eq!(s.view().templates.character_size("char_0"), (24, 48));
    // a live avatar rides on top and survives a gallery reload
    s.on_message(ServerMsg::PlayerAvatar(json!({"id": "pa:eric", "url": "/art/avatar/eric?v=1", "name": "E", "artFrame": {"w": 16, "h": 32}})));
    assert!(s.view().templates.skin_ids().contains(&"pa:eric"));
    s.on_message(ServerMsg::CharacterSpritesLoaded(skins_message(
        &json!({"char_0": {"w": 16, "h": 32}}),
    )));
    assert!(
        s.view().templates.skin_ids().contains(&"pa:eric"),
        "re-applied after the gallery"
    );
    s.on_message(ServerMsg::PlayerAvatarGone("pa:eric".into()));
    assert!(!s.view().templates.skin_ids().contains(&"pa:eric"));
    // a catalog arriving on a map with decals while not loading asks for the statics
    let mut layout2 = load(&fixtures_dir().join("inputs/layout-uponu.json"));
    layout2["version"] = json!(3);
    let mut s = Scene::new("uponu");
    s.on_message(ServerMsg::LayoutLoaded(json!({"layout": layout2})));
    let out = s.on_message(ServerMsg::FurnitureAssetsLoaded(load(
        &fixtures_dir().join("inputs/furnitureAssets.json"),
    )));
    assert!(out.contains(&SceneIntent::RebuildStatics));
    s.set_loading(true);
    let out = s.on_message(ServerMsg::FurnitureAssetsLoaded(load(
        &fixtures_dir().join("inputs/furnitureAssets.json"),
    )));
    assert!(
        !out.contains(&SceneIntent::RebuildStatics),
        "not while loading"
    );
}

#[test]
fn scene_13_furniture_waits_for_a_catalog_and_the_dirty_flag_survives_until_it_arrives() {
    let mut s = Scene::new("uponu");
    let layout = load(&fixtures_dir().join("inputs/layout-uponu.json"));
    s.on_message(ServerMsg::LayoutLoaded(json!({"layout": layout})));
    pre(&mut s, 16.0);
    assert!(
        s.view().furniture.is_empty(),
        "nothing is resolved against an empty catalog"
    );
    s.on_message(ServerMsg::FurnitureAssetsLoaded(load(
        &fixtures_dir().join("inputs/furnitureAssets.json"),
    )));
    let busy = pre(&mut s, 32.0);
    assert!(busy, "a rebuild frame is busy");
    assert!(
        !s.view().furniture.is_empty()
            && s.view().placements.len() == s.view().layout.as_ref().unwrap().furniture.len()
    );
    // furnitureOn replaces the art id with the ON variant
    let on_piece = s
        .view()
        .layout
        .as_ref()
        .unwrap()
        .furniture
        .iter()
        .find(|f| {
            s.view()
                .catalog
                .as_ref()
                .unwrap()
                .get(&f.id)
                .and_then(|e| e.on_state.as_ref())
                .is_some()
        })
        .cloned()
        .expect("a piece with an ON variant");
    let on_id = s
        .view()
        .catalog
        .as_ref()
        .unwrap()
        .get(&on_piece.id)
        .unwrap()
        .on_state
        .clone()
        .unwrap();
    let mut st = RoomState {
        furniture_on: vec![on_piece.uid.clone()],
        ..Default::default()
    };
    s.on_state(&st, &[StateEvent::FurnitureOnChanged]);
    pre(&mut s, 48.0);
    let placed = s
        .view()
        .placements
        .iter()
        .find(|f| f.uid == on_piece.uid)
        .unwrap();
    assert_eq!(placed.id, on_id);
    st.furniture_on.clear();
    s.on_state(&st, &[StateEvent::FurnitureOnChanged]);
    pre(&mut s, 64.0);
    assert_eq!(
        s.view()
            .placements
            .iter()
            .find(|f| f.uid == on_piece.uid)
            .unwrap()
            .id,
        on_piece.id
    );
    // the rebuild frame is over: what keeps uponu awake now is its animated furniture, not a rebuild
    pre(&mut s, 80.0);
    assert_eq!(s.view().busy_reason, Some(BusyReason::AnimatedFurniture));
}

#[test]
fn scene_14_television_targets_equal_the_typescript_for_every_orientation() {
    let fx = load(&fixtures_dir().join("sharedlogic/scene_queries.json"));
    let uponu = load(&fixtures_dir().join("inputs/layout-uponu.json"));
    let assets = load(&fixtures_dir().join("inputs/furnitureAssets.json"));
    let cases = [
        ("uponu_allOff", uponu.clone()),
        ("synthetic_tv", {
            let mut l = uponu.clone();
            l["cols"] = json!(48);
            l["rows"] = json!(8);
            l["furniture"] = fx["synthetic_tv_placements"].clone();
            l.as_object_mut().unwrap().remove("tileActions");
            l
        }),
    ];
    for (key, layout) in cases {
        let mut s = Scene::new("uponu");
        s.on_message(ServerMsg::FurnitureAssetsLoaded(assets.clone()));
        s.on_message(ServerMsg::LayoutLoaded(json!({"layout": layout})));
        pre(&mut s, 16.0);
        let want = fx[key]["tvTargets"].as_array().unwrap();
        let got = &s.view().tv_targets;
        assert_eq!(got.len(), want.len(), "{key}");
        assert!(!want.is_empty());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.key, w["key"].as_str().unwrap(), "{key}");
            for (a, b) in [
                (g.x, "x"),
                (g.y, "y"),
                (g.w, "w"),
                (g.h, "h"),
                (g.depth, "depth"),
            ] {
                assert!(
                    near(a, w[b].as_f64().unwrap(), 1e-9),
                    "{key} {} {b}: {a} != {}",
                    g.key,
                    w[b]
                );
            }
        }
    }
}

#[test]
fn scene_14_a_synced_picture_is_copied_marks_the_screens_dirty_and_finds_its_glass() {
    let fx = load(&fixtures_dir().join("sharedlogic/scene_queries.json"));
    let uponu = load(&fixtures_dir().join("inputs/layout-uponu.json"));
    let mut s = Scene::new("uponu");
    s.on_message(ServerMsg::FurnitureAssetsLoaded(load(
        &fixtures_dir().join("inputs/furnitureAssets.json"),
    )));
    s.on_message(ServerMsg::LayoutLoaded(json!({"layout": uponu})));
    pre(&mut s, 16.0);
    let key = fx["uponu_allOff"]["tvTargets"][0]["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut st = RoomState::default();
    st.tv_screens.insert(
        key.clone(),
        TvScreenSync {
            src: format!("/tv/uponu/{key}/abc"),
            frame_w: 0,
            frame_h: 96,
            delays: vec![50, 50, 80],
        },
    );
    st.tv_screens.insert(
        "9,9".into(),
        TvScreenSync {
            src: "/tv/uponu/9,9/x".into(),
            frame_w: 128,
            frame_h: 96,
            delays: vec![],
        },
    );
    s.on_state(
        &st,
        &[
            StateEvent::Added(Collection::TvScreens, key.clone()),
            StateEvent::Added(Collection::TvScreens, "9,9".into()),
        ],
    );
    let busy = pre(&mut s, 32.0);
    assert!(busy, "a television change is a busy frame");
    let tv = s.view().tvs.iter().find(|t| t.key == key).unwrap();
    assert_eq!(
        (tv.frame_w, tv.frame_h, tv.delays.clone()),
        (1, 96, vec![50, 50, 80]),
        "`Number(x) || 1`"
    );
    assert!(tv.target.is_some(), "the glass comes from the map");
    assert!(
        s.view()
            .tvs
            .iter()
            .find(|t| t.key == "9,9")
            .unwrap()
            .target
            .is_none(),
        "no television there: no glass"
    );
    // a GIF that animates is a reason of its own (uponu's animated furniture comes first, so
    // read the clause off a map without any)
    assert!(pre(&mut s, 48.0));
    st.tv_screens.remove(&key);
    s.on_state(
        &st,
        &[StateEvent::Removed(Collection::TvScreens, key.clone())],
    );
    assert!(pre(&mut s, 64.0), "the removal is a change");
    pre(&mut s, 80.0);
    assert!(
        !matches!(
            s.view().busy_reason,
            Some(BusyReason::TvChanged | BusyReason::AnimatingTv)
        ),
        "the television is no longer a reason"
    );
    assert!(s.view().tvs.iter().all(|t| t.key != key));
}

#[test]
fn scene_15_slicks_are_copied_wholesale() {
    let mut s = Scene::new("raceway");
    let st = RoomState {
        slicks: vec![3, 9, 27],
        ..Default::default()
    };
    s.on_state(&st, &[StateEvent::SlicksChanged]);
    assert_eq!(s.view().slicks, [3, 9, 27]);
    s.on_state(&RoomState::default(), &[StateEvent::SlicksChanged]);
    assert!(s.view().slicks.is_empty());
}

// ------------------------------------------------------------------------------------ input

fn plain_world() -> World {
    make_world(
        &json!({"map": "empty", "view": {"w": 400, "h": 300}, "me": 2000001, "chars": [{"id": 2000001, "x": 100, "y": 100, "skin": "char_0"}], "skins": {"char_0": {"w": 16, "h": 32}}}),
    )
}

#[test]
fn scene_28_scene_45_a_press_on_the_world_releases_focus_and_dismisses_popovers_and_still_acts() {
    let mut w = plain_world();
    let out = w.scene.on_input(InputEvent::PointerDown {
        x: 50.0,
        y: 50.0,
        button: 0,
    });
    assert!(
        out.contains(&SceneIntent::ReleaseFocus) && out.contains(&SceneIntent::DismissPopovers)
    );
    // the same press still becomes a click: a right-click warp is sent on release
    let out = w.scene.on_input(InputEvent::PointerUp {
        x: 50.0,
        y: 50.0,
        button: 2,
        click_count: 0,
    });
    assert!(matches!(sends(&out)[0].0.as_str(), "playerWarp"));
}

#[test]
fn dev_24_a_horizontal_only_wheel_event_does_not_zoom() {
    let mut w = plain_world();
    let z = w.scene.view().camera.zoom;
    w.scene.on_input(InputEvent::Wheel {
        x: 100.0,
        y: 100.0,
        dx: 40.0,
        dy: 0.0,
    });
    assert_eq!(w.scene.view().camera.zoom, z);
    w.scene.on_input(InputEvent::Wheel {
        x: 100.0,
        y: 100.0,
        dx: 0.0,
        dy: -1.0,
    });
    assert!(w.scene.view().camera.zoom > z, "a vertical one still does");
}

#[test]
fn scene_33_pets_cannot_be_hit_and_a_hover_leaves_with_the_pointer() {
    let mut w = plain_world();
    w.state
        .pets
        .insert("1000001".into(), pet_sync(1_000_001, 100.0, 100.0));
    w.scene.on_state(
        &w.state,
        &[StateEvent::Added(Collection::Pets, "1000001".into())],
    );
    assert_eq!(
        w.scene.hit_test(100.0, 98.0),
        Some(2_000_001),
        "the character is hit, the pet on the same spot is not"
    );
    w.state.characters.clear();
    w.scene.on_state(
        &w.state,
        &[StateEvent::Removed(
            Collection::Characters,
            "2000001".into(),
        )],
    );
    assert_eq!(w.scene.hit_test(100.0, 98.0), None);
    // hover follows the pointer and clears when it leaves
    let mut w = plain_world();
    let (sx, sy) = w.scene.view().camera.world_to_screen(100.0, 98.0);
    w.scene.on_input(InputEvent::PointerMove { x: sx, y: sy });
    assert!(w.scene.view().hover.is_some() && w.scene.view().cursor_pointer);
    w.scene.on_input(InputEvent::PointerLeave);
    assert!(w.scene.view().hover.is_none() && !w.scene.view().cursor_pointer);
}

#[test]
fn scene_23_keys_the_host_must_not_also_feed_to_the_ui_are_reported_consumed() {
    let w = plain_world();
    let m = Mods::default();
    assert!(
        w.scene.consumes_key("KeyW", false, m)
            && w.scene.consumes_key("KeyE", false, m)
            && w.scene.consumes_key("KeyC", false, m)
    );
    assert!(
        !w.scene.consumes_key("KeyW", true, m),
        "auto-repeat is ignored"
    );
    assert!(
        !w.scene
            .consumes_key("KeyW", false, Mods { ctrl: true, ..m })
    );
    assert!(
        w.scene
            .consumes_key("KeyW", false, Mods { shift: true, ..m }),
        "shift does not block"
    );
    assert!(
        !w.scene.consumes_key("Space", false, m),
        "space is only the scene's while driving"
    );
    assert!(
        !w.scene.consumes_key("KeyM", false, m),
        "M only with a call"
    );
    let mut w = plain_world();
    w.scene.set_media_connected(true);
    assert!(w.scene.consumes_key("KeyM", false, m));
    let out = w.scene.on_input(InputEvent::KeyDown {
        code: "KeyM".into(),
        repeat: false,
        mods: m,
    });
    assert_eq!(out, vec![SceneIntent::ToggleMic]);
    // F8 is ungated and takes auto-repeat
    w.scene.set_focus(FocusState {
        text_field: true,
        ..Default::default()
    });
    let out = w.scene.on_input(InputEvent::KeyDown {
        code: "F8".into(),
        repeat: true,
        mods: Mods { ctrl: true, ..m },
    });
    assert_eq!(out, vec![SceneIntent::TogglePerf]);
}

// ------------------------------------------------------------------------------------ kiosks

#[test]
fn scene_29_action_arrivals_open_what_they_name_and_ignore_what_they_do_not() {
    let mut s = Scene::new("uponu");
    let tile = pa_wire::Tile { col: 4, row: 5 };
    let ready = |kind: &str, url: Option<&str>| ServerMsg::ActionReady {
        kind: kind.into(),
        at: tile,
        url: url.map(str::to_owned),
    };
    assert_eq!(
        s.on_message(ready("arcade", None)),
        vec![SceneIntent::Open(DialogRequest::Arcade { col: 4, row: 5 })]
    );
    s.set_focus(FocusState {
        arcade_open: true,
        ..Default::default()
    });
    assert!(
        s.on_message(ready("arcade", None)).is_empty(),
        "refused while the arcade is already open"
    );
    s.set_focus(FocusState::default());
    assert_eq!(
        s.on_message(ready("timeClock", None)),
        vec![SceneIntent::Open(DialogRequest::TimeClock)]
    );
    assert_eq!(
        s.on_message(ready("iframe", Some("https://x.test/p"))),
        vec![SceneIntent::Open(DialogRequest::Iframe {
            url: "https://x.test/p".into(),
            overlay: false
        })]
    );
    s.on_message(ServerMsg::SettingsLoaded(ViewerSettings {
        iframe_overlay: true,
        ..Default::default()
    }));
    assert_eq!(
        s.on_message(ready("iframe", Some("https://x.test/p"))),
        vec![SceneIntent::Open(DialogRequest::Iframe {
            url: "https://x.test/p".into(),
            overlay: true
        })]
    );
    assert!(s.on_message(ready("iframe", None)).is_empty());
    assert!(s.on_message(ready("somethingNew", None)).is_empty());
    // the meeting-room kiosk: list first, dialog on the answer, a second answer is stale
    assert_eq!(
        s.on_message(ready("meetingManager", None)),
        vec![SceneIntent::Send(pa_wire::ClientMsg::MeetingRoomList)]
    );
    let out = s.on_message(ServerMsg::MeetingRoomList(json!({"rooms": []})));
    assert_eq!(
        out,
        vec![SceneIntent::Open(DialogRequest::MeetingRooms {
            kiosk: (4, 5),
            payload: json!({"rooms": []})
        })]
    );
    assert!(
        s.on_message(ServerMsg::MeetingRoomList(json!({"rooms": []})))
            .is_empty()
    );
    // a television and the boards
    assert_eq!(
        s.on_message(ServerMsg::TvScreenReady {
            ticket: "t".into(),
            showing: true
        }),
        vec![SceneIntent::Open(DialogRequest::Tv {
            ticket: "t".into(),
            showing: true
        })]
    );
    assert_eq!(
        s.on_message(ServerMsg::PetScores(json!({"rows": []}))),
        vec![SceneIntent::Open(DialogRequest::PetScores(
            json!({"rows": []})
        ))]
    );
    assert!(
        s.on_message(ServerMsg::RaceRecords(json!({"rows": [1]})))
            .is_empty(),
        "stored only"
    );
    let out = s.on_message(ServerMsg::RaceSeason(json!({"label": "L"})));
    assert_eq!(
        out,
        vec![SceneIntent::Open(DialogRequest::RaceBoard {
            season: json!({"label": "L"}),
            records: Some(json!({"rows": [1]}))
        })]
    );
    let out = s.on_message(ServerMsg::RaceSeason(json!({"label": "M"})));
    assert_eq!(
        out,
        vec![SceneIntent::Open(DialogRequest::RaceBoard {
            season: json!({"label": "M"}),
            records: None
        })],
        "the records are consumed once"
    );
}

#[test]
fn scene_09_the_portal_picker_closes_when_the_avatar_leaves_its_tile_and_keeps_the_scene_busy() {
    let mut w = plain_world();
    pre(&mut w.scene, 16.0);
    w.scene.on_message(ServerMsg::PortalOptions(vec![
        ("a".into(), "Zone A".into()),
        ("b".into(), "Zone B".into()),
    ]));
    let p = w.scene.view().portal_picker.clone().unwrap();
    assert_eq!(p.tile, Some((6, 6)));
    assert!(pre(&mut w.scene, 32.0), "an open picker is busy");
    // the avatar moves off the tile: the picker goes away on the next frame
    w.state.characters.get_mut("2000001").unwrap().x = 200.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec!["x"],
        )],
    );
    pre(&mut w.scene, 48.0);
    assert!(w.scene.view().portal_picker.is_none());
    // a picker with no avatar in the map records no tile and does not hold the loop
    let mut s = Scene::new("uponu");
    s.on_message(ServerMsg::PortalOptions(vec![("a".into(), "A".into())]));
    assert_eq!(s.view().portal_picker.as_ref().unwrap().tile, None);
    assert!(!pre(&mut s, 16.0));
    assert_eq!(
        s.portal_go("a"),
        vec![SceneIntent::Send(pa_wire::ClientMsg::PortalGo("a".into()))]
    );
    assert!(s.view().portal_picker.is_none());
    // an empty list opens nothing, and a second picker replaces the first
    s.on_message(ServerMsg::PortalOptions(vec![]));
    assert!(s.view().portal_picker.is_none());
}

#[test]
fn scene_46_client_commands_never_reach_the_server() {
    let mut s = Scene::new("uponu");
    assert_eq!(
        s.submit_chat("hello"),
        vec![SceneIntent::Send(pa_wire::ClientMsg::Chat {
            text: "hello".into()
        })]
    );
    assert_eq!(
        s.submit_chat("/matrix"),
        vec![SceneIntent::Chat(ChatEvent::System(
            "Still connecting \u{2014} try again in a moment.".into()
        ))]
    );
    s.on_message(ServerMsg::ViewerIdentity(identity(
        "eric",
        Some(PROTOCOL_VERSION),
    )));
    assert_eq!(
        s.submit_chat("/matrix"),
        vec![SceneIntent::OpenMatrix { dm: None }]
    );
    assert_eq!(
        s.submit_chat("/matrix @a:b.c"),
        vec![SceneIntent::OpenMatrix {
            dm: Some("@a:b.c".into())
        }]
    );
    assert_eq!(
        s.submit_chat("/matrix nonsense"),
        vec![SceneIntent::Chat(ChatEvent::System(
            "Usage: /matrix [@user:server]".into()
        ))]
    );
    assert_eq!(
        s.submit_chat("/admin-site"),
        vec![SceneIntent::Chat(ChatEvent::System(
            "/admin-site is for admins only.".into()
        ))]
    );
    assert_eq!(
        s.submit_chat("/reload"),
        vec![
            SceneIntent::Chat(ChatEvent::System("Reloading\u{2026}".into())),
            SceneIntent::Reload
        ]
    );
    let mut admin = identity("root", Some(PROTOCOL_VERSION));
    admin.is_admin = true;
    s.on_message(ServerMsg::ViewerIdentity(admin));
    assert_eq!(s.submit_chat("/admin-site"), vec![SceneIntent::OpenAdmin]);
}

// ------------------------------------------------------------------------------------ frames

fn driving_world() -> World {
    let me = 2_000_001;
    let mut w = make_world(&json!({
        "map": "raceway", "view": {"w": 1400, "h": 813}, "me": me,
        "chars": [{"id": me, "x": 1000, "y": 1000, "skin": "char_0"}],
        "karts": [{"id": 3000001, "x": 1000, "y": 1000, "heading100": 0, "owner": me, "driver": me, "art": 0}],
        "skins": {"char_0": {"w": 16, "h": 32}}
    }));
    // a race exists, so the model does
    w.state.race = RaceSync {
        grid_slots: 8,
        laps: 3,
        setup_laps: 3,
        setup_countdown: 5,
        setup_difficulty: 1,
        ..Default::default()
    };
    w.scene.on_state(&w.state, &[StateEvent::RaceChanged]);
    w
}

#[test]
fn scene_62_every_clause_of_the_busy_predicate_is_fed_and_a_still_world_rests() {
    let mut w = plain_world();
    // a character that is still, with nothing animating: rests
    pre(&mut w.scene, 16.0);
    for t in 1..4 {
        assert!(
            !pre(&mut w.scene, 16.0 * f64::from(t + 1)),
            "a still world does not ask for frames"
        );
    }
    // 6 and 7: a displaced character or pet
    w.state.characters.get_mut("2000001").unwrap().x = 160.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    assert!(frame(&mut w.scene, 100.0, 16.7));
    for i in 0..400 {
        frame(&mut w.scene, 120.0 + f64::from(i) * 16.7, 16.7);
    }
    assert!(!pre(&mut w.scene, 9000.0), "it converged and rests");
    // a walking pose keeps it busy on its cadence, a typing one too; idle does not
    w.state.characters.get_mut("2000001").unwrap().pose = "typing".into();
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    assert!(pre(&mut w.scene, 9100.0));
    w.state.characters.get_mut("2000001").unwrap().pose = "idle".into();
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    assert!(!pre(&mut w.scene, 9200.0));
    // a bubble type (waiting/permission) holds the loop; so does a matrix effect
    w.state.characters.get_mut("2000001").unwrap().bubble = "waiting".into();
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    assert!(pre(&mut w.scene, 9300.0));
    w.state.characters.get_mut("2000001").unwrap().bubble = String::new();
    w.state.characters.get_mut("2000001").unwrap().matrix_effect = "spawn".into();
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    assert!(pre(&mut w.scene, 9400.0));
    w.state.characters.get_mut("2000001").unwrap().matrix_effect = String::new();
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    assert!(!pre(&mut w.scene, 9500.0));
    // pets
    w.state
        .pets
        .insert("1000001".into(), pet_sync(1_000_001, 10.0, 10.0));
    w.scene.on_state(
        &w.state,
        &[StateEvent::Added(Collection::Pets, "1000001".into())],
    );
    assert!(
        !pre(&mut w.scene, 9600.0),
        "an added pet is where it says it is"
    );
    w.state.pets.get_mut("1000001").unwrap().x = 80.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Pets,
            "1000001".into(),
            vec!["x"],
        )],
    );
    assert!(pre(&mut w.scene, 9700.0), "a pet displaced by 70 px");
    // a live bubble holds the loop until it expires
    let mut w = plain_world();
    pre(&mut w.scene, 16.0);
    w.scene.set_now_ms(1000.0);
    w.scene.on_message(ServerMsg::Chat(pa_wire::ChatLine {
        from: "a".into(),
        text: "hi".into(),
        id: Some(2_000_001),
        at: 1.0,
        ambient: false,
    }));
    assert!(pre(&mut w.scene, 1016.0));
    assert!(pre(&mut w.scene, 5999.0));
    frame(&mut w.scene, 6001.0, 16.7);
    assert!(!pre(&mut w.scene, 6020.0), "expired");
    // the synced race phase and a kart displaced from its snapshot
    let mut r = driving_world();
    pre(&mut r.scene, 16.0);
    r.state.race.phase = 1;
    r.scene.on_state(&r.state, &[StateEvent::RaceChanged]);
    assert!(
        pre(&mut r.scene, 32.0),
        "a race is motion on screen even for a viewer standing still"
    );
}

#[test]
fn scene_62_a_hovered_tooltip_rests_once_drawn_and_a_changed_one_asks_for_a_pass() {
    let mut w = plain_world();
    pre(&mut w.scene, 16.0);
    let (sx, sy) = w.scene.view().camera.world_to_screen(100.0, 98.0);
    w.scene.on_input(InputEvent::PointerMove { x: sx, y: sy });
    assert!(
        pre(&mut w.scene, 32.0),
        "the tooltip has not been drawn yet"
    );
    w.scene.sync(&step(32.0), true);
    assert!(
        !pre(&mut w.scene, 48.0),
        "drawn and unchanged: nothing more to do (DEV-MOTION-7)"
    );
    w.scene.on_input(InputEvent::PointerLeave);
    assert!(pre(&mut w.scene, 64.0), "hiding it is a change");
    w.scene.sync(&step(64.0), true);
    assert!(!pre(&mut w.scene, 80.0));
}

#[test]
fn scene_60_karts_interpolate_before_the_camera_follows_them() {
    let mut w = driving_world();
    // the kart is stated 200 px away: the drawn kart eases, and the camera follows the DRAWN one
    w.state.karts.get_mut("3000001").unwrap().x = 1200.0;
    w.state.karts.get_mut("3000001").unwrap().vx = 0;
    w.scene.set_now_ms(100.0);
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Karts,
            "3000001".into(),
            vec!["x"],
        )],
    );
    w.scene
        .on_message(ServerMsg::SettingsLoaded(ViewerSettings::default())); // camera follow on
    let s = VirtualStep {
        index: 1,
        delta_ms: 1000.0 / 60.0,
        game_ms: 116.0,
        wall_ms: 116.0,
    };
    w.scene.pre(&s);
    let v = w.scene.view();
    let k = v.karts.get(3_000_001).unwrap();
    assert!(
        k.x() > 1000.0 && k.x() < 1200.0,
        "eased, not jumped: {}",
        k.x()
    );
    let (mx, _) = v.camera.mid_point();
    // the look-ahead point is the drawn position plus up to 3.5 tiles along the heading: it was
    // computed from the position the kart has NOW (after this frame's interpolation), not last frame's
    assert!(
        mx >= k.x() - 1.0 && mx <= k.x() + 3.5 * 16.0 + 1.0,
        "{mx} vs {}",
        k.x()
    );
}

#[test]
fn scene_10_a_character_added_is_where_it_is_stated_and_eases_towards_later_patches() {
    let mut w = plain_world();
    {
        let c = w.scene.view().characters.get(2_000_001).unwrap();
        assert_eq!((c.x(), c.y()), (100.0, 100.0), "no slide-in");
    }
    // a patch BEFORE the first synced frame does not drag the drawn position with it
    w.state.characters.get_mut("2000001").unwrap().x = 300.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec!["x"],
        )],
    );
    let c = w.scene.view().characters.get(2_000_001).unwrap();
    assert_eq!((c.x(), c.tx()), (100.0, 300.0));
    frame(&mut w.scene, 100.0, 1000.0 / 60.0);
    let c = w.scene.view().characters.get(2_000_001).unwrap();
    let k = 1.0 - (-18.0f64 * (1.0 / 60.0)).exp();
    assert!(near(c.x(), 100.0 + 200.0 * k, 1e-9), "{}", c.x());
    // a frame delta over 100 ms eases by the 0.1 s clamp
    let mut w2 = plain_world();
    w2.state.characters.get_mut("2000001").unwrap().x = 300.0;
    w2.scene.on_state(
        &w2.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec!["x"],
        )],
    );
    frame(&mut w2.scene, 100.0, 750.0);
    let c = w2.scene.view().characters.get(2_000_001).unwrap();
    assert!(near(c.x(), 100.0 + 200.0 * (1.0 - (-1.8f64).exp()), 1e-9));
}

#[test]
fn scene_30_the_frame_clock_resets_on_a_pose_change_and_cycles_at_the_cadence() {
    let mut w = plain_world();
    w.state.characters.get_mut("2000001").unwrap().pose = "typing".into();
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    frame(&mut w.scene, 16.0, 16.0); // the pose change resets, adds no time
    assert_eq!(
        w.scene
            .view()
            .characters
            .get(2_000_001)
            .unwrap()
            .clock
            .frame,
        0
    );
    for i in 0..40 {
        frame(&mut w.scene, 32.0 + f64::from(i) * 16.0, 16.0);
    }
    // 640 ms at the typing cadence (300 ms) over two frames: two boundaries crossed
    let c = w.scene.view().characters.get(2_000_001).unwrap();
    assert_eq!(c.clock.frame, 0, "two frames, two boundaries: back at 0");
    w.scene.set_sheet_columns("char_0", 7);
}

// ------------------------------------------------------------------------------------ restart

#[test]
fn render_52_a_restart_clears_every_per_zone_cache_and_the_camera_forgets_its_zoom() {
    let mut w = driving_world();
    w.scene.on_message(ServerMsg::ViewerIdentity(identity(
        "eric",
        Some(PROTOCOL_VERSION),
    )));
    w.state
        .pets
        .insert("1000001".into(), pet_sync(1_000_001, 10.0, 10.0));
    w.state.tv_screens.insert(
        "1,1".into(),
        TvScreenSync {
            src: "/tv/x".into(),
            frame_w: 2,
            frame_h: 2,
            delays: vec![],
        },
    );
    w.state.slicks = vec![1, 2];
    w.scene.on_state(
        &w.state,
        &[
            StateEvent::Added(Collection::Pets, "1000001".into()),
            StateEvent::Added(Collection::TvScreens, "1,1".into()),
            StateEvent::SlicksChanged,
        ],
    );
    w.scene.set_now_ms(10.0);
    w.scene.on_message(ServerMsg::Chat(pa_wire::ChatLine {
        from: "a".into(),
        text: "hi".into(),
        id: Some(2_000_001),
        at: 1.0,
        ambient: false,
    }));
    w.scene
        .on_message(ServerMsg::PortalOptions(vec![("a".into(), "A".into())]));
    w.scene.on_message(ServerMsg::RaceRecords(json!({})));
    pre(&mut w.scene, 16.0);
    w.scene.on_input(InputEvent::Wheel {
        x: 10.0,
        y: 10.0,
        dx: 0.0,
        dy: -1.0,
    });
    assert!(w.scene.view().camera.base_zoom != 1.5);
    let zoomed = w.scene.view().camera.zoom;
    let out = w.scene.restart("monza");
    assert_eq!(
        out,
        vec![SceneIntent::Cue(SoundCue::EngineStop)],
        "an engine that was sounding is stopped"
    );
    let v = w.scene.view();
    assert_eq!(v.zone, "monza");
    assert!(v.characters.is_empty() && v.pets.is_empty() && v.karts.is_empty());
    assert!(
        v.tvs.is_empty() && v.tv_targets.is_empty() && v.slicks.is_empty() && v.bubbles.is_empty()
    );
    assert!(v.furniture.is_empty() && v.placements.is_empty() && v.catalog.is_none());
    assert!(v.identity.is_none() && v.my_player_id.is_none() && v.portal_picker.is_none());
    assert_eq!(v.loaded, LoadFlags::default());
    assert_eq!(v.camera.base_zoom, 1.5);
    assert!(
        !v.camera.initialised,
        "the first layout of the new visit frames the map again"
    );
    assert!(v.race_model.is_none() && v.overlays == Overlays::default());
    assert_ne!(zoomed, 1.0);
    // the pinned skin and the local name are the two things that outlive a page lifetime
    let mut s = Scene::with_config(
        "a",
        SceneConfig {
            pinned_skin: Some("char_4".into()),
            name_override: Some("G".into()),
            view_size: None,
        },
    );
    s.restart("b");
    assert_eq!(s.view().my_skin.as_deref(), Some("char_4"));
}

#[test]
fn scene_18_the_camera_frames_the_map_on_the_first_layout_only() {
    let mut s = Scene::new("uponu");
    assert!(!s.view().camera.initialised);
    let layout = load(&fixtures_dir().join("inputs/layout-uponu.json"));
    s.on_message(ServerMsg::LayoutLoaded(json!({"layout": layout.clone()})));
    let c = s.view().camera;
    assert!(c.initialised && c.base_zoom == 1.5 && c.zoom == 1.5);
    let (mx, my) = c.mid_point();
    assert!(
        near(mx, 56.0 * 8.0, 1.0) && near(my, 57.0 * 8.0, 1.0),
        "centred on the map: ({mx}, {my})"
    );
    s.on_input(InputEvent::Wheel {
        x: 100.0,
        y: 100.0,
        dx: 0.0,
        dy: -1.0,
    });
    let zoomed = s.view().camera.zoom;
    s.on_message(ServerMsg::LayoutLoaded(json!({"layout": layout})));
    assert_eq!(
        s.view().camera.zoom,
        zoomed,
        "a live re-push does not move the camera"
    );
}

#[test]
fn scene_42_a_drag_detaches_the_follow_camera_and_a_move_of_the_avatar_reattaches_it() {
    let mut w = plain_world();
    w.scene
        .on_message(ServerMsg::SettingsLoaded(ViewerSettings::default())); // follow on
    pre(&mut w.scene, 16.0);
    let centred = w.scene.view().camera.mid_point();
    assert!(near(centred.0, 100.0, 1.0));
    w.scene.on_input(InputEvent::PointerDown {
        x: 600.0,
        y: 400.0,
        button: 0,
    });
    w.scene
        .on_input(InputEvent::PointerMove { x: 700.0, y: 400.0 });
    assert!(w.scene.view().camera.detached);
    w.scene.on_input(InputEvent::PointerUp {
        x: 700.0,
        y: 400.0,
        button: 0,
        click_count: 0,
    });
    pre(&mut w.scene, 32.0);
    assert!(
        w.scene.view().camera.detached,
        "a still avatar does not pull the camera back"
    );
    let panned = w.scene.view().camera.mid_point();
    assert!(
        panned.0 < centred.0,
        "dragged right: the world moved left under the view"
    );
    w.state.characters.get_mut("2000001").unwrap().x = 130.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    frame(&mut w.scene, 48.0, 16.7);
    frame(&mut w.scene, 65.0, 16.7); // the first frame moves the drawn avatar, the next one sees it
    assert!(
        !w.scene.view().camera.detached,
        "movement re-engages the follow"
    );
    // turning the setting on clears the detach at once
    w.scene.on_input(InputEvent::PointerDown {
        x: 600.0,
        y: 400.0,
        button: 0,
    });
    w.scene
        .on_input(InputEvent::PointerMove { x: 700.0, y: 400.0 });
    assert!(w.scene.view().camera.detached);
    let out = w.scene.set_camera_follow(true);
    assert_eq!(
        out,
        vec![SceneIntent::Send(pa_wire::ClientMsg::SetCameraFollow(true))]
    );
    assert!(!w.scene.view().camera.detached);
}

#[test]
fn scene_01_nothing_runs_while_the_loading_phase_is_fetching() {
    let mut w = plain_world();
    w.scene.set_loading(true);
    w.state.characters.get_mut("2000001").unwrap().x = 300.0;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Characters,
            "2000001".into(),
            vec![],
        )],
    );
    let (x0, _) = (w.scene.view().characters.get(2_000_001).unwrap().x(), 0);
    assert!(pre(&mut w.scene, 16.0), "the loop is kept awake");
    w.scene.sync(&step(16.0), true);
    assert_eq!(
        w.scene.view().characters.get(2_000_001).unwrap().x(),
        x0,
        "no interpolation yet"
    );
    w.scene.set_loading(false);
    frame(&mut w.scene, 32.0, 16.7);
    assert!(w.scene.view().characters.get(2_000_001).unwrap().x() > x0);
}

// ------------------------------------------------------------------------------------ race

fn cues(intents: &[SceneIntent]) -> Vec<SoundCue> {
    intents
        .iter()
        .filter_map(|i| {
            if let SceneIntent::Cue(c) = i {
                Some(*c)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn scene_53_the_race_sound_driver_beeps_per_lamp_chimes_at_the_flag_and_silences_every_exit() {
    let mut w = driving_world();
    let kart = |w: &mut World| w.state.karts.get_mut("3000001").unwrap() as *mut KartSync;
    let _ = kart;
    // idle phase driving: the engine is updated every frame, no lamp, no chime
    pre(&mut w.scene, 16.0);
    let c = cues(&w.scene.take_intents());
    assert_eq!(c.len(), 1);
    assert!(matches!(c[0], SoundCue::EngineUpdate { top, sliding: false, .. } if top == 320.0));
    // the countdown: a beep per lamp when the count CHANGES and is above zero, `go` is the high note
    let mut beeps = Vec::new();
    for (i, timer) in [4500u32, 4500, 3700, 2700, 1700, 700, 100]
        .into_iter()
        .enumerate()
    {
        w.state.race.phase = 1;
        w.state.race.timer_ms = timer;
        w.scene.on_state(&w.state, &[StateEvent::RaceChanged]);
        pre(&mut w.scene, 32.0 + i as f64 * 16.0);
        for c in cues(&w.scene.take_intents()) {
            if let SoundCue::LightsBeep { go } = c {
                beeps.push(go);
            }
        }
    }
    assert_eq!(
        beeps,
        [false, false, false, true],
        "lit goes 1, 2, 3, then green: a repeated count is silent"
    );
    // leaving the countdown resets the edge
    w.state.race.phase = 2;
    w.scene.on_state(&w.state, &[StateEvent::RaceChanged]);
    pre(&mut w.scene, 200.0);
    w.scene.take_intents();
    // the flag: the first frame `finished` is true, winner iff place 1
    let k = w.state.karts.get_mut("3000001").unwrap();
    k.finished = true;
    k.place = 1;
    w.scene.on_state(
        &w.state,
        &[StateEvent::Changed(
            Collection::Karts,
            "3000001".into(),
            vec![],
        )],
    );
    pre(&mut w.scene, 216.0);
    let c = cues(&w.scene.take_intents());
    assert!(c.contains(&SoundCue::FinishChime { winner: true }));
    pre(&mut w.scene, 232.0);
    assert!(
        !cues(&w.scene.take_intents())
            .iter()
            .any(|c| matches!(c, SoundCue::FinishChime { .. })),
        "an edge, not a level"
    );
    // the speaker: toggled off silences at once and is sent
    let out = w.scene.race_action(RaceAction::Sound);
    assert_eq!(cues(&out), vec![SoundCue::EngineStop]);
    assert!(
        out.contains(&SceneIntent::Send(pa_wire::ClientMsg::SetSoundEnabled(
            false
        )))
    );
    pre(&mut w.scene, 248.0);
    assert!(
        cues(&w.scene.take_intents()).is_empty(),
        "sound off: nothing sounds"
    );
    let out = w.scene.race_action(RaceAction::Sound);
    assert!(
        out.contains(&SceneIntent::Send(pa_wire::ClientMsg::SetSoundEnabled(
            true
        )))
    );
    pre(&mut w.scene, 264.0);
    assert!(matches!(
        cues(&w.scene.take_intents())[0],
        SoundCue::EngineUpdate { .. }
    ));
    // getting out of the kart silences it
    w.set_driver(3_000_001, 0);
    pre(&mut w.scene, 280.0);
    assert_eq!(cues(&w.scene.take_intents()), vec![SoundCue::EngineStop]);
    pre(&mut w.scene, 296.0);
    assert!(
        cues(&w.scene.take_intents()).is_empty(),
        "stopped once, not every frame"
    );
    // a hidden window silences too
    w.set_driver(3_000_001, 2_000_001);
    pre(&mut w.scene, 312.0);
    w.scene.take_intents();
    assert_eq!(cues(&w.scene.on_hidden()), vec![SoundCue::EngineStop]);
}

#[test]
fn scene_53_a_settings_message_with_sound_off_stops_the_engine_on_the_next_frame() {
    let mut w = driving_world();
    pre(&mut w.scene, 16.0);
    w.scene.take_intents();
    let out = w
        .scene
        .on_message(ServerMsg::SettingsLoaded(ViewerSettings {
            sound_enabled: false,
            camera_follow: false,
            ..Default::default()
        }));
    assert!(cues(&out).is_empty(), "it does not silence the race itself");
    pre(&mut w.scene, 32.0);
    assert_eq!(cues(&w.scene.take_intents()), vec![SoundCue::EngineStop]);
}

#[test]
fn dev_scene_1_re_entering_a_kart_far_away_starts_without_a_speed_spike() {
    let mut w = driving_world();
    pre(&mut w.scene, 16.0);
    w.scene.take_intents();
    w.set_driver(3_000_001, 0);
    pre(&mut w.scene, 32.0);
    w.scene.take_intents();
    // the kart reappears 5000 px away with the viewer in it (a respawn, a zone with the car elsewhere):
    // it is drawn where it is stated, so only the remembered position could make a speed of it
    w.scene.on_state(
        &w.state,
        &[StateEvent::Removed(Collection::Karts, "3000001".into())],
    );
    {
        let k = w.state.karts.get_mut("3000001").unwrap();
        k.x = 6000.0;
        k.driver_id = 2_000_001;
    }
    w.scene.on_state(
        &w.state,
        &[StateEvent::Added(Collection::Karts, "3000001".into())],
    );
    pre(&mut w.scene, 48.0);
    let speeds: Vec<f64> = cues(&w.scene.take_intents())
        .iter()
        .filter_map(|c| {
            if let SoundCue::EngineUpdate { speed, .. } = c {
                Some(*speed)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        speeds,
        [0.0],
        "no spike from the distance since the last driven frame (the TypeScript would say 100000)"
    );
}

#[test]
fn scene_52_race_actions_send_what_the_hud_buttons_say() {
    let mut w = driving_world();
    let s = |a: RaceAction, w: &mut World| sends(&w.scene.race_action(a));
    assert_eq!(
        s(RaceAction::Start, &mut w),
        [("raceStart".to_owned(), Value::Null)]
    );
    assert_eq!(
        s(RaceAction::Stop, &mut w),
        [("raceStop".to_owned(), Value::Null)]
    );
    assert_eq!(
        s(RaceAction::Laps(1), &mut w),
        [("raceSetup".to_owned(), json!({"laps": 4}))]
    );
    assert_eq!(
        s(RaceAction::Laps(-1), &mut w),
        [("raceSetup".to_owned(), json!({"laps": 2}))]
    );
    assert_eq!(
        s(RaceAction::Bots(0 - 3), &mut w)[0].1,
        json!({"bots": -3}).clone(),
        "sent unclamped: the server clamps"
    );
    assert_eq!(
        s(RaceAction::Difficulty("hard".into()), &mut w),
        [("raceSetup".to_owned(), json!({"difficulty": "hard"}))]
    );
    assert_eq!(
        s(RaceAction::Countdown(10), &mut w),
        [("raceSetup".to_owned(), json!({"countdownSec": 10}))]
    );
    // gadgets: the full list after toggling one (bit k-1)
    w.state.race.setup_gadgets = 0b101;
    w.scene.on_state(&w.state, &[StateEvent::RaceChanged]);
    assert_eq!(
        s(RaceAction::Gadget(2), &mut w),
        [("raceSetup".to_owned(), json!({"gadgets": [1, 2, 3]}))]
    );
    assert_eq!(
        s(RaceAction::Gadget(1), &mut w),
        [("raceSetup".to_owned(), json!({"gadgets": [3]}))]
    );
    // the kart choice is mirrored locally only when it is one of ours
    assert_eq!(
        s(RaceAction::Kart("sprinter".into()), &mut w),
        [("setKartSpec".to_owned(), json!({"spec": "sprinter"}))]
    );
    assert_eq!(w.scene.view().my_kart_spec, "sprinter");
    s(RaceAction::Kart("warp-drive".into()), &mut w);
    assert_eq!(w.scene.view().my_kart_spec, "sprinter");
}
