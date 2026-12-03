//! feedTokenCounts.int.test.ts (engine + protocol half): a token count from a transcript is
//! coerced where it enters, the engine setter clamps anyway, and nothing a user wrote can put a
//! wrong TYPE into a synced `uint32`. (The transcript parser is the server's ingest.)

mod support;

use pa_sim::protocol::{AgentEvent, agent_count, agent_count_value};
use serde_json::json;
use support::world;

/// A quoted token count is a number by the time it leaves the feed's decoding.
#[test]
fn a_quoted_token_count_is_a_number_by_the_time_it_leaves_the_parser() {
    let ev: AgentEvent =
        serde_json::from_value(json!({ "t": "tokens", "id": 7, "inputTokens": "99999", "outputTokens": 5 })).unwrap();
    match ev {
        AgentEvent::Tokens {
            id,
            input_tokens,
            output_tokens,
        } => {
            assert_eq!(id, 7);
            assert_eq!(
                input_tokens, 99999.0,
                "a numeric string is a formatting choice, not a lie"
            );
            assert_eq!(output_tokens, 5.0);
        }
        other => panic!("{other:?}"),
    }
    // Junk decodes to NaN, which the setter then refuses — never a zero, never a failed event.
    let ev: AgentEvent =
        serde_json::from_value(json!({ "t": "tokens", "id": 7, "inputTokens": {}, "outputTokens": "abc" })).unwrap();
    let AgentEvent::Tokens {
        input_tokens,
        output_tokens,
        ..
    } = ev
    else {
        panic!()
    };
    assert!(input_tokens.is_nan() && output_tokens.is_nan());
}

/// agentCount answers with something a uint32 can hold, or with nothing.
#[test]
fn agent_count_answers_with_something_a_uint32_can_hold_or_with_nothing() {
    assert_eq!(agent_count(1234.0), Some(1234));
    assert_eq!(agent_count_value(&json!("1234")), Some(1234));
    assert_eq!(agent_count(12.7), Some(12));
    assert_eq!(agent_count(-5.0), Some(0));
    assert_eq!(agent_count(1e12), Some(u32::MAX));
    assert_eq!(agent_count(f64::NAN), None);
    assert_eq!(agent_count(f64::INFINITY), None);
    assert_eq!(agent_count_value(&json!("abc")), None);
    assert_eq!(agent_count_value(&json!("")), None, "an empty string is not a zero");
    assert_eq!(agent_count_value(&json!(null)), None);
    assert_eq!(agent_count_value(&json!({})), None);
}

/// The engine setter cannot be poisoned by any caller.
#[test]
fn the_engine_setter_cannot_be_poisoned_by_any_caller() {
    let mut os = world(vec![], 10, 10);
    os.add_agent(7, None, None, false, Some("owner"));
    os.set_agent_tokens(7, 10.0, 20.0);
    let ch = os.get_character(7).unwrap();
    assert_eq!((ch.input_tokens, ch.output_tokens), (10, 20));
    os.set_agent_tokens(7, 99999.0, 5.0);
    os.set_agent_tokens(7, f64::NAN, f64::NAN);
    let ch = os.get_character(7).unwrap();
    assert_eq!(
        (ch.input_tokens, ch.output_tokens),
        (99999, 5),
        "NaN keeps the previous value"
    );
    for bad in [-5.0, 1e12, f64::INFINITY, f64::NEG_INFINITY] {
        os.set_agent_tokens(7, bad, bad);
        let ch = os.get_character(7).unwrap();
        // The field is a u32 by type; what is checked is that the value stayed sane.
        assert!(ch.input_tokens == 0 || ch.input_tokens == u32::MAX || ch.input_tokens == 99999);
    }
}
