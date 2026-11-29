# EO changes: the client, the control protocol, streaming input and steering

This area covers how EO's Rust adapter talks to a running `claude` process once it is started:
user messages in, messages out, control requests both ways, and hooks. Process startup
(options to flags, spawning) and message parsing belong to the other two areas and are used
here unchanged.

Sources, in the order the requirements rank them:

- **CLI** 2.1.329, the version EO pins. I read only `--help` and `--version`. No prompts or
  turns were run.
- **Python SDK** v0.2.189 (MIT, © 2025 Anthropic, PBC), `_internal/query.py`. This is what
  `src/internal/query_full.rs` is ported from, as its header says. The attribution is the one
  `VENDORED.md` already gives for the Python SDK.
- **TypeScript SDK** 0.3.329: `sdk.d.ts`, plus, for wire behaviour only, the request each
  `Query` method sends in `sdk.mjs`. I read these for interoperability and copied no code.
- **EO**: `claude.ts` (hooks ~1100–1340, steering ~2221–2268, `interrupt` ~2138/2186/2667) and
  `capabilities.ts:135` (`supportedModels`).

All tests named below are in `tests/eo_control_protocol.rs` unless another file is given. That
file has 31 tests. Each one drives a `ScriptedCli` transport that plays the CLI's side of the
protocol: it reads what the SDK writes, echoes request ids, answers or stays silent, and sends
its own control requests.

## 1. Sending and receiving at the same time

**Before.** `ClaudeClient::query*` took `&mut self`, and `receive_*` returned a stream that
borrowed `&self`. So nothing could be sent while a stream was being read.

**Now:**

- `ClaudeClient::sender()` returns a `ClaudeSender`. It is `Clone + Send + Sync + 'static`, and
  every clone writes to the same CLI. Writes are whole lines under the transport's stdin lock.
- `message_stream()` and `response_stream()` return a `MessageStream`, a `'static` boxed
  stream. `split()` returns a sender and a stream together.
- The old API stays and is built on top of these. `query`, `query_with_session`,
  `query_with_content*` and `new_session` now take `&self`. Existing callers still compile.
  Two existing tests had a `let mut` that was no longer needed, and I removed it
  (`tests/client_unit_tests.rs:142`, `tests/integration_tests.rs:894`). `receive_messages` and
  `receive_response` keep their signatures.
- **A stream now ends when the CLI's output ends.** Before, the query kept its own copy of the
  channel's sender, so a stream would wait forever after the process exited. Now the reader
  task owns the only sender.
- **Read errors no longer stop the reader.** An error the transport reports (a bad JSON line,
  for example) goes to the stream as an `Err`, and reading continues. Before, the first error
  stopped the reader silently.
- **One reader at a time.** A message goes to whichever stream asks for it first, so read with
  one stream at a time. This is documented on `message_stream`.

Tests: `steering_mid_stream_while_another_task_reads`, `many_concurrent_senders_write_whole_lines`,
`host_only_session_state_frames_are_consumed_and_recorded`,
`the_stream_ends_when_the_cli_output_ends`, `response_stream_stops_after_one_result`,
`keep_alive_is_dropped_and_read_errors_do_not_end_the_stream`, `not_connected_is_an_error_everywhere`.

## 2. Steering: `priority` and `shouldQuery`

The new file `src/types/input.rs` holds `UserInput` and `MessagePriority` (`now`, `next`,
`later`). `UserInput` is the outgoing form of `SDKUserMessage`:

- `message: {role: "user", content}`, `parent_tool_use_id` (`null` unless set) and
  `session_id` (default `"default"`, as the Python SDK uses). These are the fields every
  message has.
- `priority`, `shouldQuery`, `uuid` and `client_composed` are written only when they are set.
  So a plain prompt is byte-for-byte what the Python SDK sends.
- `with_field` adds any other top-level field. It can never override the fields above.

`UserInput::steering(text)` and `ClaudeSender::steer(text)` send what EO sends (claude.ts
2221–2268): a single text block, with `priority: "next"` and `shouldQuery: false`.

Tests: `priorities_and_should_query_serialise_as_the_cli_reads_them`,
`steering_mid_stream_while_another_task_reads` (this one checks the exact JSON). There are also
unit tests in `src/types/input.rs`.

## 3. Control requests

### How requests and answers are matched

- Request ids look like `req_<n>_<8 hex>`, the same form as the Python SDK.
- An answer is matched to its request by `request_id`, whatever order the answers arrive in.
  An answer to an id nobody is waiting for is ignored.
- An answer with `subtype: "error"` becomes
  `ClaudeError::ControlProtocol("control request `<subtype>` failed: <error>")`. Before, an
  error answer was handed back as if it had succeeded.
- What a call returns is the answer's `response` payload, or `{}` if there is none. This
  matches the Python SDK. Before, the payload came back wrapped as `{"response": ...}`, and
  `get_server_info` returned that wrapper.

### Timeouts

- Every request times out after 60 s, the Python SDK's default.
  `ClaudeClient::set_control_timeout` changes this.
- `initialize` waits for the larger of 60 s and `CLAUDE_CODE_STREAM_CLOSE_TIMEOUT`
  milliseconds, the same rule as the Python SDK. That variable is read from `options.env`
  first, then from the process environment. `set_initialize_timeout` overrides it.
- When a request times out, its entry is removed, so a late answer is ignored.
- If the CLI's output ends while requests are waiting, they fail at once and do not wait out
  their timeout. A request sent after that fails without being written.

### `initialize`

The request carries:

- the hooks, one callback id per function, with each matcher's `matcher` and `timeout`;
- any field the caller adds with `ClaudeClient::set_initialize_field`. These can never replace
  `subtype` or `hooks`. By default no other field is sent.

In-process MCP servers are **not** named in `initialize`. The TS SDK sends them there as
`sdkMcpServers`, but the transport already passes them in `--mcp-config` as `{"type":"sdk"}`,
which is how the Python SDK does it. The CLI does not need both, so they are not sent twice.
Likewise `promptSuggestions`, `systemPrompt` and `skills` are left to the options branch's CLI
flags. No `initialize` field is required by the CLI for anything EO uses.

A failed `initialize` makes `connect` fail. `reinitialize()` sends the same request again,
with the same callback ids.

### Every request

| Method (`ClaudeSender`; * also on `ClaudeClient`) | Wire request | Answer |
| --- | --- | --- |
| `interrupt`* / `interrupt_with_receipt(cancel_queued)` | `interrupt` (+`cancel_queued: true`) | `InterruptReceipt` from `still_queued` / `cancelled`; `None` from CLIs that send no receipt |
| `set_model`* | `set_model {model}` (`null` = default) | — |
| `set_permission_mode`* / `set_permission_mode_str` | `set_permission_mode {mode}`; the mode is serialised through serde, so modes the options area adds work unchanged | — |
| `set_max_thinking_tokens` | `set_max_thinking_tokens {max_thinking_tokens, thinking_display?}` | — |
| `mcp_server_status`* | `mcp_status` | `Vec<McpServerStatus>` read from `mcpServers`, as the TS SDK reads it |
| `supported_models`* | none: read from the `initialize` answer's `models`, as the TS SDK does | `Vec<ModelInfo>` |
| `supported_commands` / `supported_agents` / `account_info` / `initialization_result` | none (from the `initialize` answer) | JSON |
| `reinitialize` | `initialize` again | JSON |
| `get_context_usage(detail)` | `get_context_usage {detail?}` | JSON |
| `rewind_files`* / `rewind_files(id, dry_run)` | `rewind_files {user_message_id, dry_run?}` | JSON |
| `reconnect_mcp_server`, `toggle_mcp_server` | `mcp_reconnect {serverName}`, `mcp_toggle {serverName, enabled}` | — |
| `stop_task`, `background_tasks` | `stop_task {task_id}`, `background_tasks {tool_use_id?}` | `backgrounded` (default true) |
| `apply_flag_settings` | `apply_flag_settings {settings}` | — |
| `cancel_async_message` | `cancel_async_message {message_uuid}` | `cancelled` |
| `seed_read_state` | `seed_read_state {path, mtime}` | — |
| `control_request(json)` | anything else, as given | JSON |

The typed answers (`McpServerStatus`, `ModelInfo`, `InterruptReceipt`) are in the new file
`src/types/control.rs`. They keep fields they do not model in `extra` and do not fail on them.

### Requests the CLI sends

- **Every control request from the CLI gets an answer.** If it cannot be served (an unknown
  subtype, an unknown callback id, `can_use_tool` with no callback set), the answer is an
  error response. Before, those requests got no answer at all, which left the CLI waiting.
- **Each request is answered on a task of its own**, so a slow hook does not hold up the
  stream.
- **`control_cancel_request` aborts the task answering that request**, and no answer is
  written, which matches the Python SDK.
- **`keep_alive` is dropped** and not passed to the stream, as the TS SDK drops it.
- **`session_state_changed`.** Every one of these frames records its `state`, which
  `ClaudeSender::session_state()` reports. A frame marked `sdk_host_only: true` is consumed and
  not passed to the stream, as both official SDKs do. The CLI marks frames that way only when
  the host set `CLAUDE_CODE_SDK_READS_SESSION_STATE`, so this needs no separate check of that
  variable. Unmarked frames pass through. Nothing sets the variable today; the options/merge
  side may set it.
- **`mcp_message` behaves as in the Python SDK:**
  - an unknown server gets JSON-RPC error `-32601`;
  - a server error gets `-32603`;
  - a notification gets the acknowledgement `{"jsonrpc":"2.0","result":{}}`.
- **`can_use_tool`:**
  - an allow answer sends back `updatedInput`, which is the original input when the callback
    did not change it, plus `updatedPermissions` if it set any;
  - a deny answer carries `interrupt` only when it is true;
  - `ToolPermissionContext` now also carries `tool_use_id`, `agent_id`, `blocked_path`,
    `decision_reason`, `title`, `display_name`, `description` and the raw request;
  - `connect` adds `--permission-prompt-tool stdio` when a callback is set, as both official
    SDKs do, and refuses the combination with `permission_prompt_tool_name`.

Tests:

- requests and answers: `each_control_request_has_the_cli_shape_and_reads_its_answer`,
  `the_original_client_methods_send_the_same_requests`;
- `initialize`: `initialize_registers_hooks_sdk_servers_and_extra_fields`,
  `initialize_without_hooks_sends_null_hooks`, `initialize_error_fails_connect`,
  `reinitialize_resends_the_same_request_and_refreshes_the_answer`;
- interrupt: `interrupt_mid_stream_returns_the_receipt`,
  `interrupt_cancel_queued_and_old_cli_without_receipt`;
- matching, errors and timeouts: `answers_out_of_order_reach_the_request_they_answer`,
  `an_error_answer_is_an_error`,
  `an_unanswered_request_times_out_and_a_late_answer_is_ignored`,
  `a_request_pending_when_the_cli_exits_fails_at_once`;
- requests the CLI sends: `every_cli_request_is_answered_even_when_it_cannot_be_served`,
  `a_slow_hook_does_not_stall_the_stream_and_can_be_cancelled`,
  `can_use_tool_allow_and_deny_answer_in_the_cli_shape`,
  `can_use_tool_refuses_a_permission_prompt_tool_alongside_it`,
  `mcp_messages_reach_the_in_process_server`;
- unit tests in `src/types/control.rs`.

## 4. Hooks

Changes in `src/types/hooks.rs`:

- **Hook events.** `HookEvent` now has all 33 events in the TS SDK's `HOOK_EVENTS`, plus
  `as_str()` and `Display`.
- **Hook input.** `HookInput` has new typed variants: `PostToolUseFailure`, `SessionStart`,
  `SessionEnd`, `SubagentStart`, `Notification` and `PermissionRequest`.
  - Any other event, or an input that does not fit its type, arrives whole as
    `HookInput::Other(Value)`. It does not fail the callback.
  - The base fields (`session_id`, `transcript_path`, `cwd`) default when they are missing.
  - `PreToolUse` and `PostToolUse` now carry `tool_use_id`, which EO reads.
  - `hook_event_name()` names the event for every variant, `Other` included.
- **`additionalContext` on PreToolUse.** `PreToolUseHookSpecificOutput.additional_context` is
  new. This is EO's search nudge (claude.ts 1226).
  - `HookJsonOutput::pre_tool_use_context(text)` builds
    `{"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":text}}`.
  - `pre_tool_use_deny(reason)` builds EO's refusal shape (callRefusal.ts:56).
  - `empty()` builds `{}`.
- **More output shapes.**
  - `HookSpecificOutput` has new variants `PostToolUseFailure`, `SessionStart` and
    `SubagentStart`, each carrying `additionalContext`. `Other(Value)` covers any other event.
  - `HookJsonOutput::Raw(Value)` is written exactly as given, for fields this crate does not
    model, such as `terminalSequence`.
- **Hooks builder.** `Hooks::add(event, matcher, fn)` registers a hook for any event.

The answer to the CLI is the callback's output exactly as serialised, inside a
`control_response` success.

Tests:

- `pre_tool_use_hook_answers_with_additional_context` checks the exact answer, and that the
  hook sees `tool_use_id` both in its input and as an argument;
- `hook_outputs_serialise_exactly`, `a_hook_for_an_event_without_a_type_gets_the_whole_input`;
- the 9 `eo_tests` in `src/types/hooks.rs`.

## 5. Streaming input

- `ClaudeSender::stream_input(stream, end_input)` writes each message as the stream yields it.
  With `end_input`, it closes stdin once the stream ends.
  - Without callbacks, stdin closes as soon as the last message is written.
  - When hooks, in-process MCP servers or a permission callback are configured, stdin stays
    open until a `result` arrives after the last message, or the output ends. This is the
    Python SDK's `wait_for_result_and_end_input`, in its simple form.
- `query_with_input(stream, options)` returns a `StreamingQuery`, in `src/query.rs`. This is
  `query({prompt: AsyncIterable})`.
  - `StreamingQuery::from_client(client, stream)` does the same over a client that is already
    connected.
  - It is a `Stream` of messages, and `sender()` steers, interrupts and sends control requests
    while it runs.

Tests: `streaming_input_without_callbacks_closes_stdin_once_written`,
`streaming_input_with_hooks_keeps_stdin_open_until_the_result`,
`stream_input_can_leave_stdin_open`.

## Not done, and why

- **`onFailure` on hook matchers.** Adding the field to `HookMatcher` would break the struct
  literals in `src/types/efficiency.rs` and `tests/integration_tests.rs`, and neither file is
  in this area. EO does not set `onFailure` today. When it is added, it also needs the Python
  SDK's check of `hook_on_failure_supported` and `hooks_applied`.
- **Waiting for the CLI's `idle` state.** Session state is recorded, but stdin is not held open
  until the CLI reports `idle`, as in the Python SDK's #1190 logic (see the next point).
- **`terminalSequence` as a typed field.** It would break the struct literal in
  `src/testing/recorders/hooks.rs`. `HookJsonOutput::Raw` covers it in the meantime.
- **Tracking background tasks before closing stdin.** The Python SDK's #1088 / #1190 logic
  (in-flight agent tasks, `session_state_changed`, the run-end ceiling) is not ported, so
  `stream_input(.., true)` closes stdin at the first `result`. EO keeps sessions open, ends
  them with `interrupt` or by closing them, and does not depend on this.
- **No abort signal in hook and permission contexts.** A cancel aborts the callback's task
  instead; `HookContext.signal` is still `()`.
- **Requests not given a typed method:** `mcp_set_servers` (it needs SDK-side server
  lifecycle), `reload_plugins`, `reload_skills`, `read_file`, `get_usage`, `update_settings`,
  `elicitation`, `request_user_dialog`. The outgoing ones can be sent with
  `control_request(json)`. The incoming ones are answered with an error.
- **Points for the merge with the other areas:**
  - `connect` builds `SubprocessTransport::new(QueryPrompt::Streaming, options)`. If the
    spawn-hook work changes that constructor, `client.rs` has to change with it.
  - Options that the TS SDK sends in `initialize` rather than as CLI flags can be wired with
    `set_initialize_field` (for example `agents`, `systemPrompt`, `excludeDynamicSections`,
    `forwardSubagentText`, `skills`).
- **One small edit outside this area.** I removed two unneeded `mut`s in existing tests (see
  §1). Without that, clippy fails with `-D warnings`.

## Checks

- `cargo test --all-features`: 323 passed, 0 failed, 17 ignored. The ignored tests need a real
  CLI and were already ignored before this change. Before this change the suite had 275
  passing tests. The new suite, `tests/eo_control_protocol.rs`, now has 31 tests. The 30 tests
  it had before the session-state test was added passed 5 runs in a row.
- `cargo clippy --all-targets --all-features -- -D warnings`: clean.
- `cargo fmt`: applied.
