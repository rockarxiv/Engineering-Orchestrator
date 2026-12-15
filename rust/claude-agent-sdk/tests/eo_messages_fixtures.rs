//! Every message kind EO handles, from `fixtures/eo/` (one JSON line per kind, built from the
//! TypeScript SDK's `SDKMessage` declarations and the Python SDK's parser tests; no model
//! calls). Each fixture must parse into its typed variant with no field left unmodelled, must
//! round-trip, and must carry the fields EO reads.

mod eo_messages_support;

use claude_agent_sdk_rs::*;
use eo_messages_support::{assert_round_trip, eo_fixtures, eo_message};

/// The fields a parsed message did not model, at the top level and in the nested structs
/// that carry readings EO uses. Empty for a fixture whose every field is typed.
fn unmodelled(message: &Message) -> Vec<String> {
    fn keys(prefix: &str, extra: &ExtraFields) -> Vec<String> {
        extra.keys().map(|k| format!("{prefix}{k}")).collect()
    }
    fn usage(prefix: &str, usage: &Option<Usage>) -> Vec<String> {
        let Some(u) = usage else { return Vec::new() };
        let mut out = keys(prefix, &u.extra);
        if let Some(c) = &u.cache_creation {
            out.extend(keys(&format!("{prefix}cache_creation."), &c.extra));
        }
        if let Some(s) = &u.server_tool_use {
            out.extend(keys(&format!("{prefix}server_tool_use."), &s.extra));
        }
        out
    }
    fn blocks(prefix: &str, blocks: &[ContentBlock]) -> Vec<String> {
        let mut out = Vec::new();
        for block in blocks {
            let extra = match block {
                ContentBlock::Text(b) => &b.extra,
                ContentBlock::Thinking(b) => &b.extra,
                ContentBlock::RedactedThinking(b) => &b.extra,
                ContentBlock::ToolUse(b) => &b.extra,
                ContentBlock::ServerToolUse(b) => &b.extra,
                ContentBlock::ToolResult(b) => &b.extra,
                ContentBlock::Image(_) | ContentBlock::Other(_) => continue,
            };
            out.extend(keys(prefix, extra));
        }
        out
    }
    fn inner(prefix: &str, m: &AssistantMessageInner) -> Vec<String> {
        // `type: "message"` is the one field of the API message left in `extra` on purpose.
        let mut out: Vec<String> = keys(prefix, &m.extra)
            .into_iter()
            .filter(|k| *k != format!("{prefix}type"))
            .collect();
        out.extend(usage(&format!("{prefix}usage."), &m.usage));
        out.extend(blocks(&format!("{prefix}content[]."), &m.content));
        out
    }

    match message {
        Message::Assistant(m) => {
            let mut out = keys("", &m.extra);
            out.extend(inner("message.", &m.message));
            out
        }
        Message::User(m) => {
            let mut out = keys("", &m.extra);
            out.extend(keys("message.", &m.message.extra));
            if let Some(b) = m.content_blocks() {
                out.extend(blocks("message.content[].", b));
            }
            out
        }
        Message::Result(m) => {
            let mut out = keys("", &m.extra);
            out.extend(usage("usage.", &m.usage));
            for (model, mu) in m.model_usage.iter().flatten() {
                out.extend(keys(&format!("modelUsage.{model}."), &mu.extra));
            }
            for d in m.permission_denials.iter().flatten() {
                out.extend(keys("permission_denials[].", &d.extra));
            }
            out
        }
        Message::System(m) => {
            let mut out = keys("", m.extra());
            if let SystemMessage::Init(init) = m {
                for s in init.mcp_servers.iter().flatten() {
                    out.extend(keys("mcp_servers[].", &s.extra));
                }
                for p in init.plugins.iter().flatten() {
                    out.extend(keys("plugins[].", &p.extra));
                }
                for p in init.plugin_errors.iter().flatten() {
                    out.extend(keys("plugin_errors[].", &p.extra));
                }
            }
            if let SystemMessage::CompactBoundary(c) = m {
                out.extend(keys("compact_metadata.", &c.compact_metadata.extra));
            }
            out
        }
        Message::StreamEvent(m) => {
            let mut out = keys("", &m.extra);
            match &m.event {
                RawStreamEvent::MessageStart(e) => {
                    out.extend(keys("event.", &e.extra));
                    out.extend(inner("event.message.", &e.message));
                }
                RawStreamEvent::MessageDelta(e) => {
                    out.extend(keys("event.", &e.extra));
                    out.extend(keys("event.delta.", &e.delta.extra));
                    if let Some(u) = &e.usage {
                        out.extend(keys("event.usage.", &u.extra));
                    }
                }
                RawStreamEvent::ContentBlockStart(e) => {
                    out.extend(keys("event.", &e.extra));
                    out.extend(blocks(
                        "event.content_block.",
                        std::slice::from_ref(&e.content_block),
                    ));
                }
                RawStreamEvent::ContentBlockDelta(e) => {
                    out.extend(keys("event.", &e.extra));
                    let extra = match &e.delta {
                        ContentBlockDelta::TextDelta(d) => Some(&d.extra),
                        ContentBlockDelta::ThinkingDelta(d) => Some(&d.extra),
                        ContentBlockDelta::InputJsonDelta(d) => Some(&d.extra),
                        ContentBlockDelta::SignatureDelta(d) => Some(&d.extra),
                        ContentBlockDelta::CitationsDelta(d) => Some(&d.extra),
                        ContentBlockDelta::CompactionDelta(d) => Some(&d.extra),
                        ContentBlockDelta::Other(_) => None,
                    };
                    if let Some(extra) = extra {
                        out.extend(keys("event.delta.", extra));
                    }
                }
                RawStreamEvent::ContentBlockStop(e) => out.extend(keys("event.", &e.extra)),
                RawStreamEvent::MessageStop(e) => out.extend(keys("event.", &e.extra)),
                RawStreamEvent::Ping(e) => out.extend(keys("event.", &e.extra)),
                RawStreamEvent::Error(e) => out.extend(keys("event.", &e.extra)),
                RawStreamEvent::Other(_) => {}
            }
            out
        }
        Message::RateLimitEvent(m) => {
            let info = &m.rate_limit_info;
            let mut out = keys("", &m.extra);
            out.extend(keys("rate_limit_info.", &info.extra));
            if let Some(w) = &info.unified_windows {
                out.extend(keys("rate_limit_info.unifiedWindows.", &w.extra));
                for window in [&w.five_hour, &w.seven_day, &w.seven_day_overage_included]
                    .into_iter()
                    .flatten()
                {
                    out.extend(keys("rate_limit_info.unifiedWindows.*.", &window.extra));
                }
            }
            out
        }
        Message::ToolProgress(m) => {
            let mut out = keys("", &m.extra);
            if let Some(r) = &m.subagent_retry {
                out.extend(keys("subagent_retry.", &r.extra));
            }
            out
        }
        Message::ToolUseSummary(m) => keys("", &m.extra),
        Message::PromptSuggestion(m) => keys("", &m.extra),
        Message::AuthStatus(m) => keys("", &m.extra),
        Message::ConversationReset(m) => keys("", &m.extra),
        Message::KeepAlive(m) => keys("", &m.extra),
        Message::ControlCancelRequest(_) | Message::Unknown(_) => Vec::new(),
    }
}

#[test]
fn there_is_a_fixture_for_every_kind_eo_handles() {
    let names: Vec<String> = eo_fixtures().into_iter().map(|(n, _)| n).collect();
    for required in [
        "assistant_text",
        "user_tool_result",
        "result_success",
        "result_error_max_budget_usd",
        "result_error_during_execution",
        "result_error_max_turns",
        "result_error_max_structured_output_retries",
        "system_init",
        "system_compact_boundary",
        "system_api_retry",
        "stream_event_message_start",
        "stream_event_content_block_start_text",
        "stream_event_text_delta",
        "stream_event_thinking_delta",
        "stream_event_input_json_delta",
        "stream_event_content_block_stop",
        "rate_limit_event",
        "tool_progress",
        "tool_use_summary",
        "prompt_suggestion",
        "auth_status",
        "conversation_reset",
    ] {
        assert!(
            names.iter().any(|n| n == required),
            "missing fixture {required}"
        );
    }
}

#[test]
fn every_fixture_round_trips() {
    let fixtures = eo_fixtures();
    assert!(fixtures.len() >= 60, "expected the full fixture set");
    for (name, value) in &fixtures {
        assert_round_trip(name, value);
    }
}

#[test]
fn every_known_fixture_parses_typed_with_no_field_unmodelled() {
    for (name, value) in eo_fixtures() {
        let message = Message::from_value(value);
        if name == "unknown_type" {
            assert!(message.is_unknown(), "{name}");
            continue;
        }
        assert!(!message.is_unknown(), "{name} fell back to Unknown");
        assert_eq!(
            message.message_type(),
            name.split('_')
                .next()
                .map(|kind| match kind {
                    "stream" => "stream_event",
                    "rate" => "rate_limit_event",
                    "tool" if name.starts_with("tool_use_summary") => "tool_use_summary",
                    "tool" => "tool_progress",
                    "prompt" => "prompt_suggestion",
                    "auth" => "auth_status",
                    "conversation" => "conversation_reset",
                    "keep" => "keep_alive",
                    other => other,
                })
                .unwrap(),
            "{name}"
        );
        if let Message::System(system) = &message {
            assert_eq!(
                system.is_other(),
                name == "system_unknown_subtype",
                "{name}: subtype {}",
                system.subtype()
            );
            if !system.is_other() {
                assert!(
                    name.starts_with(&format!("system_{}", system.subtype())),
                    "{name}"
                );
            }
        }
        if let Message::StreamEvent(event) = &message {
            let unknown_event = name == "stream_event_unknown_event";
            assert_eq!(
                matches!(event.event, RawStreamEvent::Other(_)),
                unknown_event,
                "{name}"
            );
            if let RawStreamEvent::ContentBlockDelta(delta) = &event.event {
                let unknown_delta = name == "stream_event_unknown_delta";
                assert_eq!(
                    matches!(delta.delta, ContentBlockDelta::Other(_)),
                    unknown_delta,
                    "{name}"
                );
            }
        }
        let missing = unmodelled(&message);
        let allowed: &[&str] = match name.as_str() {
            // Unknown by design: the subtype's fields, and a patch field the type leaves open.
            "system_unknown_subtype" => &["payload", "flag"],
            _ => &[],
        };
        let missing: Vec<&String> = missing
            .iter()
            .filter(|k| !allowed.contains(&k.as_str()))
            .collect();
        assert!(
            missing.is_empty(),
            "{name}: fields not modelled: {missing:?}"
        );
    }
}

// ---- assistant --------------------------------------------------------------

#[test]
fn assistant_text() {
    let Message::Assistant(m) = eo_message("assistant_text") else {
        panic!()
    };
    assert_eq!(m.message.model.as_deref(), Some("claude-opus-4-7"));
    assert_eq!(m.message.id.as_deref(), Some("msg_01AbC"));
    assert_eq!(m.message.stop_reason, None);
    assert_eq!(m.parent_tool_use_id, None);
    assert_eq!(
        m.session_id.as_deref(),
        Some("8f2c7e0a-5b1d-4c3e-9a6f-0d4e2b7c1a90")
    );
    assert_eq!(m.request_id.as_deref(), Some("req_011CZ"));
    assert_eq!(m.user_message_uuids.as_ref().map(Vec::len), Some(1));
    let usage = m.message.usage.as_ref().unwrap();
    assert_eq!((usage.input_tokens, usage.output_tokens), (12, 57));
    assert_eq!(usage.cache_read_input_tokens, Some(14422));
    assert_eq!(
        usage
            .cache_creation
            .as_ref()
            .unwrap()
            .ephemeral_5m_input_tokens,
        340
    );
    let [ContentBlock::Text(text)] = m.message.content.as_slice() else {
        panic!()
    };
    assert_eq!(text.text, "The tests pass.");
}

#[test]
fn assistant_blocks_of_every_kind() {
    let Message::Assistant(m) = eo_message("assistant_blocks") else {
        panic!()
    };
    assert_eq!(m.parent_tool_use_id.as_deref(), Some("toolu_01Task"));
    assert_eq!(m.agent_id.as_deref(), Some("a1b2c3"));
    assert_eq!(m.subagent_type.as_deref(), Some("general-purpose"));
    let kinds: Vec<&str> = m
        .message
        .content
        .iter()
        .map(ContentBlock::block_type)
        .collect();
    assert_eq!(
        kinds,
        [
            "thinking",
            "redacted_thinking",
            "tool_use",
            "server_tool_use",
            "web_search_tool_result"
        ]
    );
    let ContentBlock::Thinking(t) = &m.message.content[0] else {
        panic!()
    };
    assert_eq!(t.thinking, "Read the file first.");
    let ContentBlock::ToolUse(tool) = &m.message.content[2] else {
        panic!()
    };
    assert_eq!(tool.input["file_path"], "/repo/src/lib.rs");
    let ContentBlock::ServerToolUse(server) = &m.message.content[3] else {
        panic!()
    };
    assert_eq!(server.name, "web_search");
    // A server-tool result block is not modelled: it arrives whole.
    let ContentBlock::Other(raw) = &m.message.content[4] else {
        panic!()
    };
    assert_eq!(raw["content"][0]["url"], "https://serde.rs");
}

#[test]
fn assistant_error_and_abort() {
    let Message::Assistant(m) = eo_message("assistant_error") else {
        panic!()
    };
    assert_eq!(m.error, Some(AssistantMessageError::AuthenticationFailed));
    let Message::Assistant(m) = eo_message("assistant_aborted") else {
        panic!()
    };
    assert_eq!(m.error, Some(AssistantMessageError::MaxOutputTokens));
    assert_eq!(m.aborted, Some(true));
    assert_eq!(m.resumed_from_incomplete_thinking, Some(true));
    assert_eq!(m.resume_reason.as_deref(), Some("interrupted_turn"));
    assert_eq!(m.supersedes.as_ref().map(Vec::len), Some(1));
}

// ---- user -------------------------------------------------------------------

#[test]
fn user_tool_results() {
    let Message::User(m) = eo_message("user_tool_result") else {
        panic!()
    };
    let blocks = m.content_blocks().unwrap();
    let ContentBlock::ToolResult(ok) = &blocks[0] else {
        panic!()
    };
    assert_eq!(ok.tool_use_id, "toolu_01Read");
    assert_eq!(ok.is_error, Some(false));
    assert_eq!(
        ok.content,
        Some(ToolResultContent::Text("fn main() {}".into()))
    );
    let ContentBlock::ToolResult(failed) = &blocks[1] else {
        panic!()
    };
    assert_eq!(failed.is_error, Some(true));
    assert!(matches!(failed.content, Some(ToolResultContent::Blocks(_))));
    assert_eq!(m.tool_use_result.as_ref().unwrap()["stderr"], "exit 1");
}

#[test]
fn user_replay_with_steering_fields() {
    let Message::User(m) = eo_message("user_replay") else {
        panic!()
    };
    assert_eq!(m.text(), Some("Also run clippy."));
    assert_eq!(m.priority, Some(MessagePriority::Next));
    assert_eq!(m.should_query, Some(false));
    assert_eq!(m.is_replay, Some(true));
    assert_eq!(m.is_synthetic, Some(false));
    assert_eq!(m.origin.as_ref().unwrap()["kind"], "human");
}

// ---- result -----------------------------------------------------------------

#[test]
fn result_success_with_usage_cost_and_structured_output() {
    let Message::Result(r) = eo_message("result_success") else {
        panic!()
    };
    assert_eq!(r.subtype, ResultSubtype::Success);
    assert!(r.is_success());
    assert_eq!(
        (r.duration_ms, r.duration_api_ms, r.num_turns),
        (8421, 7310, 3)
    );
    assert_eq!(r.total_cost_usd, Some(0.013732));
    assert_eq!(r.result.as_deref(), Some("{\"verdict\":\"pass\"}"));
    assert_eq!(r.structured_output.as_ref().unwrap()["verdict"], "pass");
    assert_eq!(r.stop_reason.as_deref(), Some("end_turn"));
    assert_eq!(r.terminal_reason.as_deref(), Some("completed"));
    assert_eq!(r.api_error_status, None);
    assert_eq!(r.usage.as_ref().unwrap().output_tokens, 57);
    let models = r.model_usage.as_ref().unwrap();
    let opus = &models["claude-opus-4-7"];
    assert_eq!(opus.input_tokens, 12);
    assert_eq!(opus.cache_read_input_tokens, 14422);
    assert_eq!(opus.cache_creation_ephemeral_5m_input_tokens, Some(340));
    assert_eq!(opus.cost_usd, 0.0123);
    assert_eq!(opus.context_window, Some(200000));
    assert_eq!(opus.max_output_tokens, Some(64000));
    assert_eq!(opus.cost_basis.as_deref(), Some("list"));
    assert_eq!(models["claude-haiku-4-5"].thinking_tokens, None);
    let denial = &r.permission_denials.as_ref().unwrap()[0];
    assert_eq!(denial.tool_name, "Bash");
    assert_eq!(r.deferred_tool_use.as_ref().unwrap().name, "Bash");
    assert_eq!(r.ttft_ms, Some(812.0));
}

#[test]
fn result_error_subtypes() {
    for (name, subtype) in [
        (
            "result_error_max_budget_usd",
            ResultSubtype::ErrorMaxBudgetUsd,
        ),
        (
            "result_error_during_execution",
            ResultSubtype::ErrorDuringExecution,
        ),
        ("result_error_max_turns", ResultSubtype::ErrorMaxTurns),
        (
            "result_error_max_structured_output_retries",
            ResultSubtype::ErrorMaxStructuredOutputRetries,
        ),
    ] {
        let Message::Result(r) = eo_message(name) else {
            panic!("{name}")
        };
        assert_eq!(r.subtype, subtype, "{name}");
        assert_eq!(r.subtype, name.trim_start_matches("result_"), "{name}");
        assert!(r.is_error, "{name}");
        assert!(!r.is_success(), "{name}");
        assert!(r.errors.is_some(), "{name}");
        assert!(r.result.is_none(), "{name}");
        assert!(r.model_usage.is_some(), "{name}");
    }
    let Message::Result(r) = eo_message("result_error_during_execution") else {
        panic!()
    };
    assert_eq!(r.startup_failure_reason.as_deref(), Some("cwd_unavailable"));
    assert!(r.invalid_config_file.as_ref().unwrap().is_global);
}

#[test]
fn result_success_that_is_an_api_error() {
    let Message::Result(r) = eo_message("result_success_api_error") else {
        panic!()
    };
    assert_eq!(r.subtype, "success");
    assert!(r.is_error);
    assert!(!r.is_success());
    assert_eq!(r.api_error_status, Some(400));
}

// ---- system -----------------------------------------------------------------

#[test]
fn system_init_with_every_field() {
    let Message::System(SystemMessage::Init(init)) = eo_message("system_init") else {
        panic!()
    };
    assert_eq!(init.session_id, "8f2c7e0a-5b1d-4c3e-9a6f-0d4e2b7c1a90");
    assert_eq!(init.model, "claude-opus-4-7");
    assert_eq!(init.cwd, "/repo");
    assert!(init.tools.contains(&"mcp__eo__ticket_get".to_string()));
    let servers = init.mcp_servers.as_ref().unwrap();
    assert_eq!(
        (servers[0].name.as_str(), servers[0].status.as_str()),
        ("eo", "connected")
    );
    assert_eq!(servers[0].source.as_deref(), Some("flag"));
    assert_eq!(servers[1].status, "failed");
    assert_eq!(init.permission_mode.as_deref(), Some("bypassPermissions"));
    assert_eq!(init.api_key_source.as_deref(), Some("none"));
    assert_eq!(init.claude_code_version.as_deref(), Some("2.3.329"));
    assert_eq!(init.effort.as_deref(), Some("high"));
    assert_eq!(
        init.skills.as_deref(),
        Some(&["eo-implementer".to_string()][..])
    );
    assert_eq!(init.plugins.as_ref().unwrap()[0].path, "/tmp/eo-plugin");
    assert_eq!(
        init.plugin_errors.as_ref().unwrap()[0].error_type,
        "manifest"
    );
    assert_eq!(init.betas.as_ref().unwrap()[0], "context-1m-2025-08-07");
}

#[test]
fn system_init_without_mcp_servers_is_distinguishable_from_none_came_up() {
    let mut value = eo_messages_support::eo_fixture("system_init");
    value["mcp_servers"] = serde_json::json!([]);
    let Message::System(SystemMessage::Init(empty)) = Message::from_value(value.clone()) else {
        panic!()
    };
    assert_eq!(empty.mcp_servers, Some(Vec::new()));
    value.as_object_mut().unwrap().remove("mcp_servers");
    let Message::System(SystemMessage::Init(absent)) = Message::from_value(value) else {
        panic!()
    };
    assert_eq!(absent.mcp_servers, None);
}

#[test]
fn system_compact_boundary() {
    let Message::System(SystemMessage::CompactBoundary(c)) = eo_message("system_compact_boundary")
    else {
        panic!()
    };
    let meta = &c.compact_metadata;
    assert_eq!(meta.trigger, Some(CompactTrigger::Auto));
    assert_eq!(meta.pre_tokens, Some(167000));
    assert_eq!(meta.post_tokens, Some(21000));
    assert_eq!(meta.preserved_messages.as_ref().unwrap().uuids.len(), 2);
    assert!(meta.preserved_segment.is_some());
}

#[test]
fn system_api_retry() {
    let Message::System(SystemMessage::ApiRetry(r)) = eo_message("system_api_retry") else {
        panic!()
    };
    assert_eq!((r.attempt, r.max_retries, r.retry_delay_ms), (2, 10, 4000));
    assert_eq!(r.error_status, Some(529));
    assert_eq!(r.error, Some(AssistantMessageError::Overloaded));
    assert_eq!(r.no_response.as_ref().unwrap().waited_ms, 30000);
    let Message::System(SystemMessage::ApiRetry(r)) = eo_message("system_api_retry_connection")
    else {
        panic!()
    };
    assert_eq!(r.error_status, None);
    // `error_status` is `number | null`: a connection error says `null`, it does not omit it.
    let back = serde_json::to_value(Message::System(SystemMessage::ApiRetry(r))).unwrap();
    assert!(back.as_object().unwrap().contains_key("error_status"));
}

#[test]
fn system_other_subtypes() {
    macro_rules! expect {
        ($name:literal, $variant:ident, |$m:ident| $check:expr) => {{
            let Message::System(SystemMessage::$variant($m)) = eo_message($name) else {
                panic!($name)
            };
            assert!($check, $name);
            assert!(!$m.uuid.is_empty() && !$m.session_id.is_empty(), $name);
        }};
    }
    expect!("system_status", Status, |m| m.status.as_deref()
        == Some("compacting"));
    expect!("system_informational", Informational, |m| m.level
        == "warning"
        && m.prevent_continuation == Some(true));
    expect!("system_local_command_output", LocalCommandOutput, |m| m
        .content
        .contains("cost"));
    expect!("system_hook_started", HookStarted, |m| m.hook_event
        == "PreToolUse");
    expect!("system_hook_progress", HookProgress, |m| m.stdout
        == "checking"
        && m.stderr.is_empty());
    expect!("system_hook_response", HookResponse, |m| m.outcome
        == "success"
        && m.exit_code == Some(0));
    expect!("system_task_started", TaskStarted, |m| m.task_id == "t1"
        && m.spawn_depth == Some(1)
        && m.task_type.as_deref() == Some("local_agent"));
    expect!("system_task_progress", TaskProgress, |m| m
        .usage
        .as_ref()
        .unwrap()
        .tool_uses
        == 7);
    expect!("system_task_updated", TaskUpdated, |m| m
        .patch
        .status
        .as_deref()
        == Some("completed")
        && m.patch.extra["result"] == "done");
    expect!("system_task_notification", TaskNotification, |m| m.status
        == "completed"
        && m.output_file == "/tmp/t1.out");
    expect!(
        "system_background_tasks_changed",
        BackgroundTasksChanged,
        |m| m.tasks.len() == 1
    );
    expect!("system_thinking_tokens", ThinkingTokens, |m| m
        .estimated_tokens
        == 1200
        && m.estimated_tokens_delta == 300);
    expect!("system_session_state_changed", SessionStateChanged, |m| m
        .state
        == "requires_action");
    expect!("system_worker_shutting_down", WorkerShuttingDown, |m| m
        .reason
        == "host_draining");
    expect!("system_commands_changed", CommandsChanged, |m| m.commands
        [0]["name"]
        == "review");
    expect!("system_notification", Notification, |m| m.timeout_ms
        == Some(5000));
    expect!("system_files_persisted", FilesPersisted, |m| m.files[0]
        .file_id
        == "file_01"
        && m.failed[0].error == "too large");
    expect!("system_memory_recall", MemoryRecall, |m| m.memories[1]
        .content
        .as_deref()
        == Some("Use pnpm."));
    expect!("system_elicitation_complete", ElicitationComplete, |m| m
        .elicitation_id
        == "el1");
    expect!("system_permission_denied", PermissionDenied, |m| m
        .tool_name
        == "Bash"
        && m.decision_reason_type.as_deref() == Some("rule"));
    expect!("system_mirror_error", MirrorError, |m| m
        .key
        .as_ref()
        .unwrap()
        .project_key
        == "p");
    expect!("system_model_refusal_fallback", ModelRefusalFallback, |m| m
        .fallback_model
        == "claude-sonnet-4-6"
        && m.request_id.as_deref() == Some("req_01"));
    expect!(
        "system_model_refusal_no_fallback",
        ModelRefusalNoFallback,
        |m| m.request_id.is_none()
    );
    expect!("system_plugin_install", PluginInstall, |m| m.status
        == "installed");
    expect!(
        "system_control_request_progress",
        ControlRequestProgress,
        |m| m.attempt == Some(1)
    );
    expect!("system_session_writes_lost", SessionWritesLost, |m| m
        .error_code
        == "ENOSPC");
}

#[test]
fn system_unknown_subtype_keeps_every_field() {
    let Message::System(system) = eo_message("system_unknown_subtype") else {
        panic!()
    };
    let SystemMessage::Other(other) = &system else {
        panic!()
    };
    assert_eq!(other.subtype, "some_future_subtype");
    assert_eq!(
        system.session_id(),
        Some("8f2c7e0a-5b1d-4c3e-9a6f-0d4e2b7c1a90")
    );
    assert!(system.uuid().is_some());
    assert_eq!(other.extra["payload"]["nested"][2], 3);
    assert_eq!(other.extra["flag"], true);
}

// ---- stream_event -----------------------------------------------------------

fn stream(name: &str) -> StreamEvent {
    let Message::StreamEvent(e) = eo_message(name) else {
        panic!("{name}")
    };
    e
}

#[test]
fn stream_event_message_lifecycle() {
    let start = stream("stream_event_message_start");
    assert_eq!(start.parent_tool_use_id, None);
    assert_eq!(start.ttft_ms, Some(640.0));
    let RawStreamEvent::MessageStart(e) = &start.event else {
        panic!()
    };
    assert_eq!(e.message.id.as_deref(), Some("msg_01S"));
    assert!(e.message.content.is_empty());

    let delta = stream("stream_event_message_delta");
    let RawStreamEvent::MessageDelta(e) = &delta.event else {
        panic!()
    };
    assert_eq!(e.delta.stop_reason.as_deref(), Some("end_turn"));
    assert_eq!(e.usage.as_ref().unwrap().output_tokens, 57);
    assert_eq!(e.usage.as_ref().unwrap().input_tokens, Some(12));

    assert!(matches!(
        stream("stream_event_message_stop").event,
        RawStreamEvent::MessageStop(_)
    ));
    assert!(matches!(
        stream("stream_event_ping").event,
        RawStreamEvent::Ping(_)
    ));
}

#[test]
fn stream_event_content_blocks() {
    for (name, kind, index) in [
        ("stream_event_content_block_start_text", "text", 0),
        ("stream_event_content_block_start_thinking", "thinking", 0),
        ("stream_event_content_block_start_tool_use", "tool_use", 1),
    ] {
        let e = stream(name);
        assert_eq!(e.event.index(), Some(index), "{name}");
        let RawStreamEvent::ContentBlockStart(start) = &e.event else {
            panic!("{name}")
        };
        assert_eq!(start.content_block.block_type(), kind, "{name}");
    }
    let RawStreamEvent::ContentBlockStart(start) =
        stream("stream_event_content_block_start_tool_use").event
    else {
        panic!()
    };
    let ContentBlock::ToolUse(tool) = start.content_block else {
        panic!()
    };
    assert_eq!(tool.name, "StructuredOutput");

    let stop = stream("stream_event_content_block_stop");
    assert_eq!(stop.event.event_type(), "content_block_stop");
    assert_eq!(stop.event.index(), Some(0));
}

#[test]
fn stream_event_every_delta_kind() {
    fn delta(name: &str) -> ContentBlockDelta {
        let RawStreamEvent::ContentBlockDelta(e) = stream(name).event else {
            panic!("{name}")
        };
        e.delta
    }
    let ContentBlockDelta::TextDelta(d) = delta("stream_event_text_delta") else {
        panic!()
    };
    assert_eq!(d.text, "Hello");
    let ContentBlockDelta::ThinkingDelta(d) = delta("stream_event_thinking_delta") else {
        panic!()
    };
    assert_eq!(d.thinking, "Let me");
    assert_eq!(d.estimated_tokens, None);
    let ContentBlockDelta::InputJsonDelta(d) = delta("stream_event_input_json_delta") else {
        panic!()
    };
    assert_eq!(d.partial_json, "{\"verdict\": \"pa");
    let ContentBlockDelta::SignatureDelta(d) = delta("stream_event_signature_delta") else {
        panic!()
    };
    assert_eq!(d.signature, "EqQBCgIYAhIM");
    let ContentBlockDelta::CitationsDelta(d) = delta("stream_event_citations_delta") else {
        panic!()
    };
    assert_eq!(d.citation["type"], "char_location");
    let unknown = delta("stream_event_unknown_delta");
    assert_eq!(unknown.delta_type(), "future_delta");
    let ContentBlockDelta::Other(raw) = &unknown else {
        panic!()
    };
    assert_eq!(raw["bytes"], "AAEC");
    // `text()` is the one call that EO's delta mapping needs.
    assert_eq!(delta("stream_event_text_delta").text(), Some("Hello"));
    assert_eq!(delta("stream_event_thinking_delta").text(), Some("Let me"));
    assert_eq!(
        delta("stream_event_input_json_delta").text(),
        Some("{\"verdict\": \"pa")
    );
    assert_eq!(delta("stream_event_signature_delta").text(), None);
}

#[test]
fn stream_event_unknown_event_keeps_its_json() {
    let e = stream("stream_event_unknown_event");
    assert_eq!(e.event.event_type(), "future_event");
    let RawStreamEvent::Other(raw) = &e.event else {
        panic!()
    };
    assert_eq!(raw["data"]["k"], "v");
}

// ---- rate_limit_event -------------------------------------------------------

#[test]
fn rate_limit_event_keeps_every_field() {
    let Message::RateLimitEvent(e) = eo_message("rate_limit_event") else {
        panic!()
    };
    let i = &e.rate_limit_info;
    assert_eq!(i.status, Some(RateLimitStatus::AllowedWarning));
    assert_eq!(i.resets_at, Some(1764428400));
    assert_eq!(i.rate_limit_type, Some(RateLimitType::FiveHour));
    assert_eq!(i.utilization, Some(0.85));
    assert_eq!(i.overage_status, Some(RateLimitStatus::Rejected));
    assert_eq!(i.overage_resets_at, Some(1767225600));
    assert_eq!(
        i.overage_disabled_reason,
        Some(OverageDisabledReason::OutOfCredits)
    );
    assert_eq!(i.is_using_overage, Some(false));
    assert_eq!(i.overage_in_use, Some(false));
    assert_eq!(i.overage_enabled, Some(true));
    assert_eq!(i.surpassed_threshold, Some(0.8));
    assert_eq!(i.daily_cap_paused, Some(false));
    assert_eq!(i.rate_limit_grace_active, Some(false));
    assert_eq!(i.limit_scope.as_deref(), Some("service"));
    assert_eq!(i.error_code.as_deref(), Some("credits_required"));
    assert_eq!(i.can_user_purchase_credits, Some(true));
    assert_eq!(i.has_chargeable_saved_payment_method, Some(false));
    assert_eq!(
        i.overage_period_monthly.as_ref().unwrap().utilization,
        Some(0.1)
    );
    assert_eq!(
        i.member_spend_limit.as_ref().unwrap().period.as_deref(),
        Some("monthly")
    );
    assert_eq!(i.usage_credit_offer.as_ref().unwrap()["headlinePct"], 20);
    assert!(i.admin_request_offer.is_some());
    let windows = i.unified_windows.as_ref().unwrap();
    let five = windows.five_hour.as_ref().unwrap();
    assert_eq!(five.utilization, Some(0.85));
    assert_eq!(five.resets_at, Some(1764428400));
    assert_eq!(five.status, Some(RateLimitStatus::AllowedWarning));
    assert_eq!(
        windows.seven_day.as_ref().unwrap().status,
        Some(RateLimitStatus::Allowed)
    );
    assert_eq!(
        windows.seven_day_overage_included.as_ref().unwrap().status,
        None
    );
    assert!(e.extra.is_empty() && i.extra.is_empty());
}

#[test]
fn rate_limit_event_rejected_and_minimal() {
    let Message::RateLimitEvent(e) = eo_message("rate_limit_event_rejected") else {
        panic!()
    };
    assert_eq!(e.rate_limit_info.status, Some(RateLimitStatus::Rejected));
    assert_eq!(
        e.rate_limit_info.rate_limit_type,
        Some(RateLimitType::SevenDayOpus)
    );
    assert_eq!(
        e.rate_limit_info.overage_disabled_reason,
        Some(OverageDisabledReason::OrgLevelDisabled)
    );
    let Message::RateLimitEvent(e) = eo_message("rate_limit_event_minimal") else {
        panic!()
    };
    assert_eq!(e.rate_limit_info.status, Some(RateLimitStatus::Allowed));
    assert_eq!(e.rate_limit_info.resets_at, None);
    assert_eq!(e.rate_limit_info.utilization, None);
    assert_eq!(e.rate_limit_info.rate_limit_type, None);
}

// ---- the other top-level kinds ---------------------------------------------

#[test]
fn tool_progress() {
    let Message::ToolProgress(p) = eo_message("tool_progress") else {
        panic!()
    };
    assert_eq!(p.tool_name, "Bash");
    assert_eq!(p.elapsed_time_seconds, 31);
    assert_eq!(p.parent_tool_use_id, None);
    assert_eq!(p.task_id.as_deref(), Some("t1"));
    let retry = p.subagent_retry.as_ref().unwrap();
    assert_eq!((retry.attempt, retry.error_status), (1, None));
    // A hook heartbeat carries neither uuid nor session id, and still parses.
    let Message::ToolProgress(h) = eo_message("tool_progress_heartbeat") else {
        panic!()
    };
    assert_eq!(h.heartbeat, Some(true));
    assert!(h.uuid.is_empty() && h.session_id.is_empty());
    assert_eq!(Message::ToolProgress(h).session_id(), None);
}

#[test]
fn tool_use_summary_prompt_suggestion_auth_status_conversation_reset_keep_alive() {
    let Message::ToolUseSummary(s) = eo_message("tool_use_summary") else {
        panic!()
    };
    assert_eq!(s.preceding_tool_use_ids, ["toolu_01Read", "toolu_01Bash"]);
    assert!(s.summary.starts_with("Read 3 files"));

    let m = eo_message("prompt_suggestion");
    assert_eq!(m.session_id(), Some("8f2c7e0a-5b1d-4c3e-9a6f-0d4e2b7c1a90"));
    let Message::PromptSuggestion(p) = m else {
        panic!()
    };
    assert_eq!(p.suggestion, "Now run clippy");

    let Message::AuthStatus(a) = eo_message("auth_status") else {
        panic!()
    };
    assert!(a.is_authenticating);
    assert_eq!(a.output.len(), 1);
    assert_eq!(a.error.as_deref(), Some("timed out"));

    let Message::ConversationReset(r) = eo_message("conversation_reset") else {
        panic!()
    };
    assert_eq!(r.trigger, Some(ConversationResetTrigger::Clear));
    assert!(!r.new_conversation_id.is_empty());
    assert!(r.user_message_uuid.is_some());

    assert!(matches!(eo_message("keep_alive"), Message::KeepAlive(_)));
}

#[test]
fn unknown_type_arrives_whole() {
    let value = eo_messages_support::eo_fixture("unknown_type");
    let message = Message::from_value(value.clone());
    assert_eq!(message, Message::Unknown(value.clone()));
    assert_eq!(message.message_type(), "some_future_message");
    assert_eq!(message.session_id(), value["session_id"].as_str());
    assert_eq!(serde_json::to_value(&message).unwrap(), value);
}
