//! Forward compatibility: an unknown `type`, subtype, field, block, event, delta or enum value
//! arrives intact and never as a parse error; a payload that does not fit its type falls back
//! rather than failing; and every message ever captured from the CLI round-trips.

mod eo_messages_support;

use claude_agent_sdk_rs::*;
use eo_messages_support::{assert_round_trip, eo_fixture, eo_fixtures, json_difference};
use serde_json::{Value, json};

fn parse(value: Value) -> Message {
    // Both entry points must agree: the infallible constructor and plain serde.
    let via_serde: Message = serde_json::from_value(value.clone()).expect("never an error");
    let via_from = Message::from_value(value);
    assert_eq!(via_serde, via_from);
    via_from
}

#[test]
fn unknown_type_is_raw_json_not_an_error() {
    for value in [
        json!({"type": "some_future_message", "x": 1}),
        json!({"type": "active_goal", "value": null, "uuid": "u", "session_id": "s"}),
        json!({"no_type_at_all": true}),
        json!({"type": 7}),
    ] {
        assert_eq!(parse(value.clone()), Message::Unknown(value));
    }
}

#[test]
fn non_object_lines_are_raw_json_not_an_error() {
    for value in [
        json!("text"),
        json!(42),
        json!(null),
        json!([1, 2]),
        json!(true),
    ] {
        assert_eq!(
            Message::from_value(value.clone()),
            Message::Unknown(value.clone())
        );
        let via_serde: Message = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(via_serde, Message::Unknown(value));
    }
}

#[test]
fn known_type_whose_payload_does_not_fit_falls_back_to_unknown() {
    for value in [
        json!({"type": "assistant"}),
        json!({"type": "assistant", "message": "not an object"}),
        json!({"type": "assistant", "message": {"content": "a string"}}),
        json!({"type": "result", "duration_ms": 10}),
        json!({"type": "result", "subtype": "success", "duration_ms": "slow"}),
        json!({"type": "user", "message": 5}),
        json!({"type": "rate_limit_event", "rate_limit_info": "full"}),
        json!({"type": "tool_progress", "tool_use_id": ["a"]}),
    ] {
        let message = parse(value.clone());
        assert_eq!(message, Message::Unknown(value.clone()), "{value}");
        assert_eq!(serde_json::to_value(&message).unwrap(), value);
    }
}

#[test]
fn system_subtype_whose_payload_does_not_fit_falls_back_to_other() {
    let value =
        json!({"type": "system", "subtype": "init", "tools": "not a list", "session_id": "s"});
    let Message::System(SystemMessage::Other(other)) = parse(value.clone()) else {
        panic!()
    };
    assert_eq!(other.subtype, "init");
    assert_eq!(other.session_id, "s");
    assert_eq!(other.extra["tools"], "not a list");
    assert_round_trip("bad init", &value);

    // The Python SDK's case: a task_updated patch that is not an object.
    let value = json!({"type": "system", "subtype": "task_updated", "task_id": "t", "patch": "x"});
    let Message::System(system) = parse(value.clone()) else {
        panic!()
    };
    assert!(system.is_other());
    assert_eq!(system.subtype(), "task_updated");
    assert_round_trip("bad patch", &value);

    // No subtype at all.
    let value = json!({"type": "system", "uuid": "u"});
    let Message::System(system) = parse(value.clone()) else {
        panic!()
    };
    assert_eq!(system.subtype(), "");
    assert_eq!(system.uuid(), Some("u"));
    assert_round_trip("no subtype", &value);

    // A subtype that is not a string selects no variant, and is kept.
    let value = json!({"type": "system", "subtype": 0, "uuid": 5, "session_id": "s", "x": 1});
    let Message::System(SystemMessage::Other(other)) = parse(value.clone()) else {
        panic!()
    };
    assert_eq!(other.subtype, "");
    assert_eq!(other.session_id, "s");
    assert_eq!(
        (other.extra["subtype"].clone(), other.extra["uuid"].clone()),
        (json!(0), json!(5))
    );
    assert_round_trip("int subtype", &value);
}

#[test]
fn unknown_field_on_every_kind_survives_the_round_trip() {
    let future = json!({"nested": [1, {"deep": true}], "s": "x"});
    for (name, mut value) in eo_fixtures() {
        if !value.is_object() {
            continue;
        }
        value["eo_future_field"] = future.clone();
        let message = assert_round_trip(&name, &value);
        let back = serde_json::to_value(&message).unwrap();
        assert_eq!(back["eo_future_field"], future, "{name}");
    }
}

#[test]
fn unknown_fields_nested_in_typed_structs_survive() {
    let mut value = eo_fixture("rate_limit_event");
    value["rate_limit_info"]["weeklyOpusPool"] = json!({"utilization": 0.3});
    value["rate_limit_info"]["unifiedWindows"]["one_day"] =
        json!({"utilization": 0.1, "resetsAt": 1});
    value["rate_limit_info"]["unifiedWindows"]["five_hour"]["newField"] = json!(1);
    let Message::RateLimitEvent(e) = assert_round_trip("rate_limit_event+", &value) else {
        panic!()
    };
    assert_eq!(
        e.rate_limit_info.extra["weeklyOpusPool"]["utilization"],
        0.3
    );
    let windows = e.rate_limit_info.unified_windows.unwrap();
    assert_eq!(windows.extra["one_day"]["resetsAt"], 1);
    assert_eq!(windows.five_hour.unwrap().extra["newField"], 1);

    let mut value = eo_fixture("result_success");
    value["usage"]["new_usage_field"] = json!(9);
    value["modelUsage"]["claude-opus-4-7"]["newModelField"] = json!("y");
    let Message::Result(r) = assert_round_trip("result_success+", &value) else {
        panic!()
    };
    assert_eq!(r.usage.unwrap().extra["new_usage_field"], 9);
    assert_eq!(
        r.model_usage.unwrap()["claude-opus-4-7"].extra["newModelField"],
        "y"
    );

    let mut value = eo_fixture("assistant_blocks");
    value["message"]["content"][2]["caller"] = json!({"type": "direct"});
    value["message"]["new_api_field"] = json!([]);
    let Message::Assistant(a) = assert_round_trip("assistant_blocks+", &value) else {
        panic!()
    };
    let ContentBlock::ToolUse(tool) = &a.message.content[2] else {
        panic!()
    };
    assert_eq!(tool.extra["caller"]["type"], "direct");
    assert_eq!(a.message.extra["new_api_field"], json!([]));

    let mut value = eo_fixture("stream_event_text_delta");
    value["event"]["delta"]["new_delta_field"] = json!(true);
    value["event"]["new_event_field"] = json!(true);
    let Message::StreamEvent(e) = assert_round_trip("text_delta+", &value) else {
        panic!()
    };
    let RawStreamEvent::ContentBlockDelta(d) = e.event else {
        panic!()
    };
    assert_eq!(d.extra["new_event_field"], true);
    let ContentBlockDelta::TextDelta(t) = d.delta else {
        panic!()
    };
    assert_eq!(t.extra["new_delta_field"], true);
}

#[test]
fn unknown_blocks_events_and_deltas_arrive_whole() {
    let value = json!({"type": "assistant", "message": {"content": [
        {"type": "advisor_tool_result", "tool_use_id": "srvtoolu_01", "content": {"type": "advisor_result", "text": "ok"}},
        {"type": "document", "source": {"type": "text", "data": "x"}},
        {"type": "text", "text": 5}
    ], "model": "m"}});
    let Message::Assistant(a) = assert_round_trip("blocks", &value) else {
        panic!()
    };
    for (i, block) in a.message.content.iter().enumerate() {
        let ContentBlock::Other(raw) = block else {
            panic!("block {i}: {block:?}")
        };
        assert_eq!(raw, &value["message"]["content"][i]);
    }

    let value = json!({"type": "stream_event", "uuid": "u", "session_id": "s", "parent_tool_use_id": null,
        "event": {"type": "content_block_delta", "index": 0, "delta": "not an object"}});
    let Message::StreamEvent(e) = assert_round_trip("bad delta", &value) else {
        panic!()
    };
    let RawStreamEvent::ContentBlockDelta(d) = &e.event else {
        panic!()
    };
    assert_eq!(d.delta, ContentBlockDelta::Other(json!("not an object")));

    // An event that is not an object at all is kept as it came.
    let value = json!({"type": "stream_event", "uuid": "u", "session_id": "s", "parent_tool_use_id": null, "event": 3});
    let Message::StreamEvent(e) = assert_round_trip("bad event", &value) else {
        panic!()
    };
    assert_eq!(e.event, RawStreamEvent::Other(json!(3)));

    // A tag that is not a string selects no variant (serde would read it as a variant index).
    let value = json!({"type": "stream_event", "uuid": "u", "session_id": "s", "parent_tool_use_id": null,
        "event": {"type": 0, "index": 0, "delta": {"type": 1, "text": "x"}}});
    let Message::StreamEvent(e) = assert_round_trip("int tag", &value) else {
        panic!()
    };
    assert!(matches!(e.event, RawStreamEvent::Other(_)));
    let block: ContentBlock = serde_json::from_value(json!({"type": 0, "text": "x"})).unwrap();
    assert_eq!(block, ContentBlock::Other(json!({"type": 0, "text": "x"})));
}

#[test]
fn unknown_enum_values_are_kept_verbatim() {
    let mut value = eo_fixture("rate_limit_event");
    value["rate_limit_info"]["status"] = json!("allowed_soon");
    value["rate_limit_info"]["rateLimitType"] = json!("one_day");
    value["rate_limit_info"]["overageDisabledReason"] = json!("brand_new_reason");
    let Message::RateLimitEvent(e) = assert_round_trip("enums", &value) else {
        panic!()
    };
    let info = e.rate_limit_info;
    assert_eq!(
        info.status,
        Some(RateLimitStatus::Other("allowed_soon".into()))
    );
    assert!(info.status.as_ref().unwrap().is_other());
    assert_eq!(info.rate_limit_type.unwrap().as_str(), "one_day");
    assert_eq!(info.overage_disabled_reason.unwrap(), "brand_new_reason");

    let mut value = eo_fixture("result_error_max_turns");
    value["subtype"] = json!("error_some_new_way");
    let Message::Result(r) = assert_round_trip("subtype", &value) else {
        panic!()
    };
    assert_eq!(r.subtype, ResultSubtype::Other("error_some_new_way".into()));
    assert!(!r.is_success());

    let mut value = eo_fixture("assistant_error");
    value["error"] = json!("brand_new_error");
    let Message::Assistant(a) = assert_round_trip("error", &value) else {
        panic!()
    };
    assert_eq!(
        a.error,
        Some(AssistantMessageError::Other("brand_new_error".into()))
    );

    let mut value = eo_fixture("user_replay");
    value["priority"] = json!("whenever");
    let Message::User(u) = assert_round_trip("priority", &value) else {
        panic!()
    };
    assert_eq!(u.priority.unwrap(), "whenever");
}

#[test]
fn string_enums_convert_both_ways() {
    assert_eq!(RateLimitStatus::from("rejected"), RateLimitStatus::Rejected);
    assert_eq!(RateLimitStatus::Rejected.as_str(), "rejected");
    assert_eq!(
        RateLimitStatus::from("x".to_string()),
        RateLimitStatus::Other("x".into())
    );
    assert_eq!(ResultSubtype::ErrorMaxBudgetUsd, "error_max_budget_usd");
    assert_eq!(ResultSubtype::default(), ResultSubtype::Success);
    assert_eq!(AssistantMessageError::RateLimit.to_string(), "rate_limit");
    assert_eq!(
        serde_json::to_value(RateLimitType::SevenDayOpus).unwrap(),
        "seven_day_opus"
    );
}

#[test]
fn numbers_in_another_json_form_do_not_fail_a_result() {
    // A turn whose result does not parse would never end, so its numbers are read leniently.
    let value = json!({"type": "result", "subtype": "success", "is_error": false,
        "duration_ms": 1200.0, "duration_api_ms": 900.4, "num_turns": 2.0, "session_id": "s",
        "total_cost_usd": 1, "result": "ok", "stop_reason": null,
        "usage": {"input_tokens": 3.0, "output_tokens": null, "cache_read_input_tokens": 1e3},
        "modelUsage": {"m": {"inputTokens": 1.0, "outputTokens": 2, "cacheReadInputTokens": 0,
            "cacheCreationInputTokens": 0, "webSearchRequests": 0, "costUSD": 0, "contextWindow": 2e5}}});
    let Message::Result(r) = parse(value) else {
        panic!()
    };
    assert_eq!(
        (r.duration_ms, r.duration_api_ms, r.num_turns),
        (1200, 900, 2)
    );
    assert_eq!(r.total_cost_usd, Some(1.0));
    let usage = r.usage.unwrap();
    assert_eq!((usage.input_tokens, usage.output_tokens), (3, 0));
    assert_eq!(usage.cache_read_input_tokens, Some(1000));
    assert_eq!(r.model_usage.unwrap()["m"].context_window, Some(200000));
}

#[test]
fn required_but_absent_fields_default_rather_than_fail() {
    // Older CLIs omit fields the TypeScript SDK now marks required.
    let Message::Result(r) = parse(json!({"type": "result", "subtype": "success"})) else {
        panic!()
    };
    assert!(r.is_success());
    assert_eq!(r.session_id, "");
    let Message::RateLimitEvent(e) = parse(json!({"type": "rate_limit_event"})) else {
        panic!()
    };
    assert_eq!(e.rate_limit_info.status, None);
    let Message::ConversationReset(c) = parse(json!({"type": "conversation_reset"})) else {
        panic!()
    };
    assert_eq!(c.new_conversation_id, "");
    let Message::Assistant(a) = parse(json!({"type": "assistant", "message": {}})) else {
        panic!()
    };
    assert!(a.message.content.is_empty());
}

#[test]
fn every_captured_cli_message_round_trips() {
    // `fixtures/raw_messages` holds real CLI output captured by the upstream crate.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/raw_messages");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let message = assert_round_trip(&path.display().to_string(), &value);
        assert!(
            !message.is_unknown(),
            "{} fell back to Unknown",
            path.display()
        );
        if let Message::System(system) = &message {
            assert!(
                !system.is_other(),
                "{}: {}",
                path.display(),
                system.subtype()
            );
        }
        count += 1;
    }
    assert!(
        count >= 130,
        "expected the captured fixtures, found {count}"
    );
}

#[test]
fn messages_built_in_rust_serialize_to_the_wire_shape() {
    let message = Message::Result(ResultMessage {
        subtype: ResultSubtype::ErrorMaxBudgetUsd,
        is_error: true,
        session_id: "s".into(),
        ..Default::default()
    });
    let value = serde_json::to_value(&message).unwrap();
    assert_eq!(value["type"], "result");
    assert_eq!(value["subtype"], "error_max_budget_usd");
    assert!(value["stop_reason"].is_null());

    let message = Message::System(SystemMessage::ApiRetry(ApiRetryMessage {
        attempt: 1,
        error: Some(AssistantMessageError::RateLimit),
        ..Default::default()
    }));
    let value = serde_json::to_value(&message).unwrap();
    assert_eq!(value["type"], "system");
    assert_eq!(value["subtype"], "api_retry");
    assert_eq!(value["error"], "rate_limit");
    assert_eq!(
        json_difference(
            &value,
            &serde_json::to_value(Message::from_value(value.clone())).unwrap()
        ),
        None
    );
}

#[test]
fn session_id_is_read_from_every_kind() {
    for (name, value) in eo_fixtures() {
        let message = Message::from_value(value.clone());
        assert_eq!(
            message.session_id(),
            value
                .get("session_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty()),
            "{name}"
        );
    }
}
