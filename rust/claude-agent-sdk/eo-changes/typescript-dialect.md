# The TypeScript dialect and the raw surface

Added for `rust/eo-claude-bridge`, which serves one query to EO's TypeScript adapter and must
look, to the `claude` CLI, exactly like the TypeScript SDK 0.3.329. Everything here is additive:
the default dialect (`CliDialect::Python`) and every existing API behave as before, and the
earlier tests pass unchanged. Tests: `tests/eo_typescript_dialect.rs` (11).

## Source

The TypeScript SDK 0.3.329 (`@anthropic-ai/claude-agent-sdk`, all rights reserved) was **run and
observed, not read or copied**: it was driven against EO's recording fake CLI
(`apps/desktop/src/main/testing/fakeClaudeCli.mjs`) with one option at a time and with all of
them together, and the argv, environment and stdin lines the fake wrote down are what this
dialect reproduces. The bridge's comparison (every options object in
`apps/desktop/src/main/providers/claudeSdkOptions.corpus.jsonl`, streamed and as a string prompt)
is identical apart from `CLAUDE_AGENT_SDK_VERSION`.

## `ClaudeAgentOptions::cli_dialect` (new, default `Python`)

`CliDialect::TypeScript` changes where and how options are written, not which:

| | Python (as before) | TypeScript |
| --- | --- | --- |
| Flag order and spelling | the Python SDK's, mostly `--flag value` | the TS SDK's: `--output-format stream-json --verbose --input-format stream-json`, then thinking (`--thinking=` / `--max-thinking-tokens=`, `--thinking-display=`), `--effort=`, `--max-turns=`, `--max-budget-usd=`, `--model=`, `--betas=`, `--json-schema=`, `--permission-prompt-tool=`, `--continue`, `--resume=`, `--allowedTools=`, `--disallowedTools=`, `--tools=`, `--mcp-config <json>`, `--setting-sources=`, `--strict-mcp-config`, `--permission-mode=`, `--allow-dangerously-skip-permissions`, `--fallback-model=`, `--include-partial-messages`, `--add-dir=`…, `--plugin-dir=` / `--plugin-dir-no-mcp=`…, `--fork-session`, `--no-session-persistence`, `extra_args`, `--settings <json>` |
| System prompt | `--system-prompt` (`""` when unset), `--append-system-prompt` | `initialize`: `systemPrompt: [text]` (`[""]` when unset); a preset's `append` as `appendSystemPrompt` |
| `prompt_suggestions` | `--prompt-suggestions=` | `initialize`: `promptSuggestions` |
| `agents` | `--agents` | `initialize`: `agents` |
| `skills` list | `--allowedTools` rules only | the rules, and `initialize`: `skills` (not for `Skills::All`) |
| `output_format` | `--json-schema` | `--json-schema=`, and `initialize`: `jsonSchema` |
| `initialize` without hooks | `"hooks": null` | no `hooks` key; `"hooks": {}` when `raw_hooks` is an empty list |
| Environment | as before | also `CLAUDE_CODE_SDK_READS_SESSION_STATE=1` unless set (the reader already consumes the `sdk_host_only` frames it asks for) |
| `sandbox` | merged by the Python SDK's rules | `merge_sandbox_typescript`: into the settings' own `sandbox` object, `failIfUnavailable: true` added when `enabled` is `true` and it says nothing, and a settings path beside a sandbox refused in the TS SDK's words |

The `initialize` fields come in the TS SDK's order (`hooks`, `jsonSchema`, `systemPrompt` or
`appendSystemPrompt`, `agents`, `skills`, `promptSuggestions`), ahead of any
`set_initialize_field` extras. `CLAUDE_CODE_ENTRYPOINT` and `CLAUDE_AGENT_SDK_VERSION` are not the
dialect's business: the caller sets them in `env` if it means something other than `sdk-rs` and
this crate's version.

`extra_args` is still a `HashMap` written in key order, where the TS SDK keeps insertion order;
the two differ only for more than one extra argument, and the CLI does not read flag order across
different flags.

Files: `src/types/config.rs` (`CliDialect`, the field), `src/internal/transport/subprocess.rs`
(`build_command_typescript`; the `--mcp-config` value, `json_schema`, `push_extra_args` and
`setting_source_name` became helpers both dialects share; the Python command line is unchanged),
`src/client.rs` (`typescript_initialize_fields`).

## `McpServers::Json` (new variant)

The `mcpServers` object as JSON, written into `--mcp-config` as given (`{"mcpServers": …}`): keys
in the order written when serde_json keeps order, no `type` added, nothing dropped. This is what
the TS SDK does with its servers. An in-process (`"type": "sdk"`) server is refused, since it has
no instance here; an empty object passes nothing. Both dialects accept it.

## Raw hooks (`ClaudeAgentOptions::raw_hooks`, new)

`RawHooks = Vec<(event, Vec<RawHookMatcher>)>`, `RawHookMatcher { matcher, hooks, timeout }`,
`RawHookCallback = Fn(Value, Option<String>) -> BoxFuture<Result<Value, String>>`.

- Registered after the typed `hooks`, in list order, so `hook_<n>` ids follow it (the typed
  `hooks` are a `HashMap`, whose order is not the caller's). A matcher is written
  `{"matcher"?, "hookCallbackIds", "timeout"?}`, the timeout as the number given.
- The callback is handed the `hook_callback` request's `input` exactly as the CLI sent it.
- `Ok(value)` is the answer's `response`, as given. `Err(text)` is answered
  `{"subtype": "error", "request_id": …, "error": text}` with the text unchanged (it travels as
  `ClaudeError::Other`, whose display is the message alone).
- They count for `has_bidirectional_needs`.

Files: `src/types/hooks.rs`, `src/internal/query_full.rs` (`RegisteredHook`, `set_raw_hooks`,
`set_omit_absent_hooks`, `register_hook`).

## Raw messages, raw sends, raw control answers

- `ClaudeClient::raw_message_stream()` (`RawMessageStream`): the same messages as
  `message_stream()`, as the JSON values the CLI wrote.
- `ClaudeSender::send_raw(&Value)`: one line, as given.
- `ClaudeSender::control_request_raw(request) -> ControlAnswer`, and
  `write_control_request(request) -> PendingControl` with `PendingControl::answer()`, which writes
  the request at once and waits for the answer separately, so a caller can keep its writes in
  order. `ControlAnswer::Success(Option<Value>)` is the payload as written (absent and non-object
  payloads included); `ControlAnswer::Error(text)` the CLI's error text unchanged. The existing
  `send_control_request` is now built on these and answers exactly as before.
- Each waiter is handed the CLI's `response` object (`PendingResponses` carries a `Value`, not a
  `Result`).
- A control request is written `{"request_id", "type", "request"}`, the TS SDK's key order (seen
  only where serde_json keeps order).
