# EO's changes to claude-agent-sdk-rs

Starting from upstream v0.6.4 (`VENDORED.md`), this crate was completed to the surface EO's Claude adapter uses (`EO-REQUIREMENTS.md`). The work came in four areas, each with its own record of sources and tests:

| Area | What changed | Record |
| --- | --- | --- |
| Options and process | Every option EO sets maps to the CLI flag both official SDKs use: `effort`, `thinking` and its `display`, `promptSuggestions`, `persistSession`, `strictMcpConfig`, `allowDangerouslySkipPermissions`, `skills`, MCP `alwaysLoad`/`timeout`, plugin `skipMcpDiscovery`, and the `dontAsk`/`auto` permission modes. Other changes: `env` replaces the inherited environment as in the TS SDK; a `ProcessSpawner` hook lets the caller own the process tree (`spawnClaudeCodeProcess`); a `CancellationToken` ends the turn and the process with the TS SDK's SIGTERM/SIGKILL timing (`abortController`). Transport fixes: no duplicate `--add-dir`, a per-message (not per-session) stdout limit, stderr always drained, non-JSON lines skipped. | `eo-changes/options.md` |
| Messages | A typed variant for every kind EO reads: `system` (29 subtypes), `result` (every subtype, usage, `modelUsage`, `structured_output`), `stream_event` (every event and delta), `rate_limit_event` (every field), `tool_progress`, `tool_use_summary`, `prompt_suggestion`, `auth_status`, `conversation_reset`, `keep_alive`. A kind, subtype, field or enum value this crate does not know arrives intact (`Message::Unknown`, `Other`, `extra`) instead of as an error that drops the payload. | `eo-changes/messages.md` |
| The TypeScript dialect and the raw surface (for `rust/eo-claude-bridge`) | `CliDialect::TypeScript`: the TS SDK 0.3.329's command line (its flag order, `--flag=value`), `jsonSchema`/`systemPrompt`/`appendSystemPrompt`/`agents`/`skills`/`promptSuggestions` in `initialize` instead of flags, no `hooks` key when there are none, `CLAUDE_CODE_SDK_READS_SESSION_STATE=1`, and its sandbox merge (`merge_sandbox_typescript`). `McpServers::Json` passes `mcpServers` as written. Raw hooks (`raw_hooks`, `RawHookCallback`): registered in list order, handed the CLI's input as it was, answered with the value or error text as given. `raw_message_stream()`, `ClaudeSender::send_raw`, and control requests answered as written (`control_request_raw`, `write_control_request` + `PendingControl::answer`, `ControlAnswer`). Control requests are written `request_id` first, as the TS SDK writes them. | `eo-changes/typescript-dialect.md` |
| Control and client | Send while reading: `split()` gives a cloneable `ClaudeSender` and a stream that borrows nothing. Steering with `priority`/`shouldQuery` (`steer()` sends exactly what EO's adapter sends). The control protocol is ported from the Python SDK: `initialize`, `interrupt`, `set_model`, `set_permission_mode`, `mcpServerStatus`, `supportedModels`, rewind, MCP reconnect and toggle, and more, with request ids, error answers and timeouts. Every request the CLI sends gets an answer. All 33 hook events are supported, with PreToolUse `additionalContext`. `can_use_tool` is answered. Host-only `session_state_changed` frames are consumed. | `eo-changes/control.md` |

When the three areas were merged, the steering input reuses the output side's `MessagePriority` (one type, with `Other` for values not known yet), and `effective_initialize_timeout` reads the now-optional `env`.

## How it is held

- 456 tests pass, and 17 more need a live CLI and model calls, so they stay ignored. The tests include:
  - 69 one-line fixtures of every message kind
  - a scripted fake CLI for every control request
  - argv tests for every option
- `tests/eo_options_cli_accepts.rs` checks each flag against the real CLI binaries' option tables, using `--version` only.
- `tests/eo_typescript_dialect.rs` holds the TypeScript dialect's command line, environment, sandbox merge and `initialize`, raw hooks, raw messages and raw control answers.
- `tests/eo_end_to_end.rs` is the whole path through a real child process (`tests/support/fake_claude.py`): options to argv, the `initialize` handshake, a streamed turn, a steer sent mid-turn while the reader is still reading, an unknown message kind kept intact, and the end of the turn.
- `cargo clippy --all-targets --all-features -- -D warnings` and `cargo fmt --check` are clean.
- No test makes a model call.

## Not done

- `mcpServersDelivery: "initialize"` returns an error rather than silently dropping servers. EO uses `"argv"`.
- `onFailure` and a typed `terminalSequence` on hooks are missing. EO uses neither, and `HookJsonOutput::Raw` carries the latter.
- The Python SDK holds stdin open for background agent tasks until the CLI reports idle. That is not ported; EO keeps its sessions open.
- No live run against a signed-in CLI has been made. The first one belongs in EO's own `claude-live-gate` (`scripts/claude-live-gate.mts`) once a Rust adapter uses this crate.
