# Output messages and their parsing

EO's change to the vendored crate's output side: every message kind in the "Output" section of
`EO-REQUIREMENTS.md` is a typed variant, field-complete against the TypeScript SDK 0.3.329
declarations (`SDKMessage` and the types it names, read for interoperability, not copied) and
the CLI's own zod schemas in the pinned binary. Anthropic's Python SDK (MIT) was the second
reference: its `message_parser.py` and `types.py` for which fields it reads, and its
`test_message_parser.py` / `test_rate_limit_event_repro.py` for test cases. Nothing was run
against a model.

## Where it lives

| File | What |
| --- | --- |
| `src/types/messages.rs` | `Message`, assistant and user messages, content blocks, `ExtraFields`, the input types (unchanged) |
| `src/types/messages/system.rs` | `SystemMessage`, one variant per `system` subtype |
| `src/types/messages/result.rs` | `ResultMessage`, `ResultSubtype`, `Usage`, `ModelUsage`, `PermissionDenial`, `DeferredToolUse` |
| `src/types/messages/stream.rs` | `StreamEvent`, `RawStreamEvent`, `ContentBlockDelta` and every delta |
| `src/types/messages/events.rs` | `rate_limit_event`, `tool_progress`, `tool_use_summary`, `prompt_suggestion`, `auth_status`, `conversation_reset`, `keep_alive` |
| `src/types/messages/serde_util.rs` | `string_enum!`, `string_tagged!`, the lenient number readers |
| `src/internal/message_parser.rs` | `MessageParser::parse`, which no longer fails |

Everything is re-exported from the crate root through the existing `messages::*`.

## Forward compatibility

* **Unknown `type`** → `Message::Unknown(serde_json::Value)`, the whole object, `type`
  included. So is a known type whose payload does not fit (e.g. `assistant` with no
  `message`), and a line that is not an object at all.
* **Unknown `system` subtype** → `SystemMessage::Other(GenericSystemMessage)`: `subtype`,
  `uuid`, `session_id` and every other field in `extra`. So is a known subtype whose payload
  does not fit.
* **Unknown content block, stream event or delta** → the `Other(Value)` variant of
  `ContentBlock`, `RawStreamEvent`, `ContentBlockDelta`, JSON intact.
* **Unknown field** → `#[serde(flatten)] extra: ExtraFields` on every struct, written back on
  serialization.
* **Unknown enum value** → every enum over the CLI's strings (`string_enum!`) has
  `Other(String)`; they compare equal to `&str`.
* **Only a string tag selects a variant.** Serde's derive reads an integer tag as a variant
  index (`{"type": 7}` parsed as the eighth variant); `string_tagged!` guards the five tagged
  enums (`remote = "Self"`) so such a line is passed through instead.
* **Lenient numbers** where a failed parse would cost a turn: counts on `result`, `usage`,
  `modelUsage`, rate-limit readings, retries accept an integer, a float or `null`.
* Required fields that older CLIs omit default instead of failing; fields whose absence means
  something (e.g. `init.mcp_servers`: "none came up" vs "CLI too old to say") are `Option`.
* Serialization gives back what was read, up to `null` versus absent and number spelling;
  `T | null` fields (`parent_tool_use_id`, `result.stop_reason`, `api_retry.error_status`,
  `request_id`) serialize as `null`.

`MessageParser::parse` keeps its `Result` signature but always returns `Ok`; it logs a
`tracing::warn!` when a known type falls back to `Unknown`. The client streams
(`src/client.rs`, `src/query.rs`, `src/internal/client.rs`) still turn a parse error into an
error item (and `query_stream` stops at it) — they were not edited, since that is another
area, but with a parser that cannot fail that path is no longer reached.

## The kinds

Source: **TS** = the TypeScript SDK type; **CLI** = the zod schema in the pinned CLI binary;
**Py** = the Python SDK. Fixtures are in `fixtures/eo/`, one JSON line each.

| Kind | Rust | Source | Fixtures |
| --- | --- | --- | --- |
| `assistant` | `Message::Assistant(AssistantMessage)`; `message: AssistantMessageInner` (BetaMessage); `error: AssistantMessageError` (moved from the inner message, where the upstream crate had it and the CLI never sends it), `request_id`, `user_message_uuid(s)`, `resume_reason`, `supersedes`, `aborted`, `agent_id`, `subagent_type`, `task_description`, `timestamp`, `context_usage`, `usage_report` | TS `SDKAssistantMessage`, Py | `assistant_text`, `assistant_blocks`, `assistant_error`, `assistant_aborted` |
| content blocks | `ContentBlock::{Text, Thinking, RedactedThinking, ToolUse, ServerToolUse, ToolResult, Image, Other}` | TS `BetaContentBlock`, Py (`server_tool_use`, `advisor_tool_result`) | in the assistant/user fixtures |
| `user` | `Message::User(UserMessage)`; `message: UserMessageParam` with `UserContent::{Text, Blocks}`; `isSynthetic`, `tool_use_result`, `priority: MessagePriority`, `origin`, `shouldQuery`, `isReplay`, `timestamp`, ...; `content_blocks()`, `text()`. The upstream top-level `text`/`content` fields, which the CLI never sends, are gone | TS `SDKUserMessage`, `SDKUserMessageReplay`, Py | `user_tool_result`, `user_replay` |
| `result` | `Message::Result(ResultMessage)`: `subtype: ResultSubtype` (`success`, `error_during_execution`, `error_max_turns`, `error_max_budget_usd`, `error_max_structured_output_retries`, `Other`), `is_error`, durations, `num_turns`, `total_cost_usd`, `usage: Usage`, `model_usage: BTreeMap<String, ModelUsage>` (`modelUsage`), `result`, `structured_output`, `errors`, `stop_reason`, `api_error_status`, `permission_denials`, `deferred_tool_use`, `terminal_reason`, `startup_failure_reason`, `invalid_config_file`, `origin`, the timing fields, ...; `is_success()` | TS `SDKResultSuccess`/`SDKResultError`, `ModelUsage`, `BetaUsage`, Py | `result_success`, `result_success_api_error`, `result_error_max_budget_usd`, `result_error_during_execution`, `result_error_max_turns`, `result_error_max_structured_output_retries` |
| `system` / `init` | `SystemMessage::Init(InitSystemMessage)`: `cwd`, `session_id`, `tools`, `mcp_servers: Option<Vec<InitMcpServer>>`, `model`, `permissionMode`, `slash_commands`, `terminal_slash_commands`, `apiKeySource`, `betas`, `claude_code_version`, `output_style`, `agents`, `skills`, `plugins`, `plugin_errors`, `fast_mode_*`, `effort`, `view_mode`, `capabilities` | TS `SDKSystemMessage` | `system_init` |
| `system` / `compact_boundary` | `CompactBoundaryMessage` with `CompactMetadata` (`trigger`, `pre_tokens`, `post_tokens`, `duration_ms`, `preserved_segment`, `preserved_messages`) | TS | `system_compact_boundary` |
| `system` / `api_retry` | `ApiRetryMessage` (`attempt`, `max_retries`, `retry_delay_ms`, `error_status`, `error`, `no_response`) | TS | `system_api_retry`, `system_api_retry_connection` |
| `system` / others | `Status`, `Informational`, `LocalCommandOutput`, `HookStarted`, `HookProgress`, `HookResponse`, `TaskStarted`, `TaskProgress`, `TaskUpdated`, `TaskNotification`, `BackgroundTasksChanged`, `ThinkingTokens`, `SessionStateChanged`, `WorkerShuttingDown`, `CommandsChanged`, `Notification`, `FilesPersisted`, `MemoryRecall`, `ElicitationComplete`, `PermissionDenied`, `MirrorError`, `ModelRefusalFallback`, `ModelRefusalNoFallback`, `PluginInstall`, `ControlRequestProgress`, `SessionWritesLost`; `Other` for the rest. `subtype()`, `session_id()`, `uuid()`, `extra()` on all | TS (each `SDK…Message`), Py (task messages) | `system_<subtype>` for each, `system_unknown_subtype` |
| `stream_event` | `Message::StreamEvent(StreamEvent)` (`ttft_ms`, `user_message_uuid(s)`, `resume_reason` added); `event: RawStreamEvent::{MessageStart, MessageDelta, MessageStop, ContentBlockStart, ContentBlockDelta, ContentBlockStop, Ping, Error, Other}`; `delta: ContentBlockDelta::{TextDelta, ThinkingDelta, InputJsonDelta, SignatureDelta, CitationsDelta, CompactionDelta, Other}`; `event_type()`, `index()`, `delta_type()`, `text()` | TS `SDKPartialAssistantMessage`, `BetaRawMessageStreamEvent` | `stream_event_*` (14, incl. an unknown event and an unknown delta) |
| `rate_limit_event` | `Message::RateLimitEvent(RateLimitEvent)`; `RateLimitInfo` with every field: `status`, `resetsAt`, `rateLimitType`, `utilization`, `overageStatus`, `overageResetsAt`, `overageDisabledReason`, `isUsingOverage`, `overageInUse`, `overageEnabled`, `surpassedThreshold`, `limitScope`, `errorCode`, `canUserPurchaseCredits`, `hasChargeableSavedPaymentMethod`, and the CLI's `@internal` ones (`unifiedWindows` per window, `dailyCapPaused`, `rateLimitGraceActive`, `overagePeriodMonthly`/`Channel`, `memberSpendLimit`, `usageCreditOffer`, `adminRequestOffer`) | TS `SDKRateLimitInfo`, CLI, Py | `rate_limit_event`, `rate_limit_event_rejected`, `rate_limit_event_minimal` |
| `tool_progress` | `ToolProgressMessage` (`elapsed_time_seconds`, `task_id`, `heartbeat`, `subagent_type`, `subagent_retry`) | TS, CLI (hook heartbeats carry no uuid/session id) | `tool_progress`, `tool_progress_heartbeat` |
| `tool_use_summary` | `ToolUseSummaryMessage` | TS | `tool_use_summary` |
| `prompt_suggestion` | `PromptSuggestionMessage` | TS | `prompt_suggestion` |
| `auth_status` | `AuthStatusMessage` (`isAuthenticating`, `output`, `error`) | TS | `auth_status` |
| `conversation_reset` | `ConversationResetMessage` (`new_conversation_id`, `trigger`, `user_message_uuid`, `timestamp`) | TS, Py | `conversation_reset` |
| `keep_alive` | `KeepAliveMessage` (`startup_mark`) | TS `SDKKeepAliveMessage` | `keep_alive` |
| anything else | `Message::Unknown(Value)` | — | `unknown_type` |

`Message` also has `message_type()`, `session_id()`, `is_unknown()`, `KNOWN_TYPES` and the
infallible `Message::from_value`.

## Tests

* `tests/eo_messages_fixtures.rs` (26): every fixture parses into its typed variant with **no
  field left in `extra`** (field-completeness), round-trips, and carries the fields EO reads;
  one test per kind.
* `tests/eo_messages_compat.rs` (14): unknown type / subtype / field (injected into every
  fixture) / block / event / delta / enum value; non-object lines; integer tags; payloads that
  do not fit; lenient numbers; absent required fields; all 132 captured CLI messages in
  `fixtures/raw_messages/` round-trip and parse typed; session ids from every kind.
* `src/internal/message_parser.rs` (3): the parser never fails.
* Existing tests updated for the new shapes: `tests/real_fixtures_test.rs` (unknown type and
  malformed lines are now `Unknown`, not errors; user content, usage and stream events typed),
  `tests/error_handling_tests.rs`, `tests/integration_tests.rs`, `tests/mock_framework_tests.rs`,
  the unit tests in `src/types/messages.rs`, and the message builders in
  `src/testing/builders/` (struct literals gained `..Default::default()`; `SystemMessageBuilder`
  builds `Init` for subtype `init`, `Other` otherwise). Examples 03, 08, 11, 14, 20, 21, 22 were
  adjusted to compile.

## Breaking changes against upstream 0.6.4

`SystemMessage` is an enum (use `subtype()`, `session_id()`, or match the variant); `UserMessage`
holds `message` rather than `text`/`content`; `usage` is `Usage`, not `Value`;
`ResultMessage::subtype` is `ResultSubtype`; `StreamEvent::event` is `RawStreamEvent`;
`AssistantMessageError` lost `Copy` and moved to `AssistantMessage::error`; content-block structs
gained `extra`; `ContentBlock` and others gained `Other`, so exhaustive matches need a wildcard.
