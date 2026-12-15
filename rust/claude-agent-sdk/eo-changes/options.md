# Options: CLI flags and process spawning

This covers every option in the Options table of `EO-REQUIREMENTS.md`: the CLI flag, environment variable or stdin field it turns into, where that mapping comes from, and the tests that cover it.

## Sources

- **py**: the Python SDK at `sdk-src/py` (v0.2.189), `src/claude_agent_sdk/_internal/transport/subprocess_cli.py`, cited by line. It is MIT licensed, and the attribution is in `VENDORED.md`.
- **help**: `claude --help`, cited by line. The output is identical for the pinned CLI 2.1.329 and for 2.1.332 on `PATH`.
- **d.ts**: `@anthropic-ai/claude-agent-sdk@0.3.329/sdk.d.ts`, cited by line. It was read for the option shapes. None of its code was copied.
- **cli-bin**: a flag that `--help` does not list but that appears in the option table of both CLI binaries. `tests/eo_options_cli_accepts.rs` checks it against both.

## How the tests check the command line

The real CLI checks every option value before it prints its version, as long as `--version` comes last. `tests/eo_options_cli_accepts.rs` relies on this: it runs each command line this crate builds as `<cli> <args> --version` against both CLIs. Set `EO_CLAUDE_CLIS=path1:path2`; without it the test uses `claude` on `PATH`.

That check makes no model call and starts no session. It catches bad values, such as choices that do not exist. It does not catch flags the CLI does not know, because the CLI ignores unknown flags when given `--version`.

## Options

Each option links to a test in one of these files:

| Short name | File |
| --- | --- |
| *flags* | `tests/eo_options_flags.rs` |
| *env* | `tests/eo_options_env.rs` |
| *spawn* | `tests/eo_options_spawn.rs` |
| *cli* | `tests/eo_options_cli_accepts.rs` |
| *unit* | `src/internal/transport/subprocess.rs` (tests module) |

| TS option → Rust field | Becomes | Source | Tests |
| --- | --- | --- | --- |
| `cwd` → `cwd` | The process's working directory, not a flag. It is checked to exist only when the default spawner is used. | d.ts 1737 | flags `cwd_is_the_working_directory_not_an_argument`; spawn `the_spawner_is_handed_…`, `without_cli_path_…` |
| `env` → `env: Option<HashMap>` | The whole environment of the CLI process. The default spawner calls `env_clear()` first. See the `env` section below. | d.ts 1786-1803 | env (8 tests); unit `default_spawn_gives_exactly_the_built_environment`; spawn `…env replaces, never merges` |
| `model` → `model` | `--model <m>` | py 571; help 134 | flags `model`; cli |
| `systemPrompt` → `system_prompt` | A string becomes `--system-prompt <s>`. A preset with `append` becomes `--append-system-prompt <s>`. A preset without `append` adds nothing, so the CLI uses its default prompt. **Unset becomes `--system-prompt ""`**, which is a change from this crate before: both official SDKs give an empty prompt when none is set. | py 525-538; help 25, 233 | flags `system_prompt_*` (4) |
| `pathToClaudeCodeExecutable` → `cli_path` (kept) | The spawn `command`. Without it, the CLI is looked up on the machine. With a spawner set and no `cli_path`, the command is the string `claude` and nothing is looked up. | d.ts 2150 | flags `path_to_executable_is_the_command`; spawn `without_cli_path_…` |
| `spawnClaudeCodeProcess` → `spawn_claude_code_process: Option<Arc<dyn ProcessSpawner>>` | See the `spawnClaudeCodeProcess` section below. | d.ts 2656, 10380, 10432 | spawn (5 tests) |
| `abortController` → `abort_controller: Option<CancellationToken>` | See the `abortController` section below. | d.ts 1665; the SpawnOptions `signal` doc in d.ts | spawn `cancelling_the_abort_token_…`, `an_already_cancelled_token_…`; unit `abort_*` |
| `permissionMode` → `permission_mode` | `--permission-mode <mode>`. The variants `DontAsk` and `Auto` were added, and `PermissionMode::as_str()` gives the CLI spelling. | py 585-586; help 150; d.ts 2165, PermissionMode type | flags `every_permission_mode_spelling`; cli (all 6 modes) |
| `allowDangerouslySkipPermissions` → `allow_dangerously_skip_permissions` | `--allow-dangerously-skip-permissions`. Nothing ties it to the permission mode, which matches the TS SDK. | help 18; d.ts 2177 | flags `bypass_permissions_with_its_companion`; cli |
| `allowedTools` / `disallowedTools` | `--allowedTools a,b` / `--disallowedTools a,b` | py 556-557, 565-566; help 22, 82 | flags `allowed_and_disallowed_tools_are_comma_joined`; cli |
| `tools` | A list becomes `--tools a,b`. `[]` becomes `--tools ""` (no built-in tools). The preset becomes `--tools default`. | py 541-550; help 256 | flags `empty_tools_means_no_built_in_tools`, `tools_list_and_preset`; cli |
| `settingSources` → `setting_sources` | `--setting-sources=a,b`, with an equals sign so that `[]` becomes `--setting-sources=` (load nothing). Unset passes no flag, so the CLI loads all sources. The old doc comment said "None loads nothing", which was wrong and has been fixed. | py 678-679; help 227; d.ts 2464 | flags `setting_sources_*`, `empty_setting_sources_…`, `unset_setting_sources_…`; cli |
| `settings` | `--settings <path-or-json>`, passed through unchanged. Pass a settings object as a JSON string. | py 606-609; help 229 | flags `settings_json_or_path_pass_through` |
| `strictMcpConfig` → `strict_mcp_config` (new) | `--strict-mcp-config` | py 649-650; help 231 | flags `strict_mcp_config`; cli |
| `mcpServers` | One `--mcp-config <json>` flag holding `{"mcpServers":{…}}`. Each external server gets its `type`. SDK servers carry only `type` and `name`. | py 616-641; help 132 | flags `mcp_servers_go_in_one_mcp_config_flag_with_always_load`, `sdk_servers_…`, `empty_mcp_servers_…` |
| `alwaysLoad` and `timeout` on stdio, http and sse servers → `always_load`, `timeout` (new) | Written into that server's JSON as `"alwaysLoad"` and `"timeout"`. The three config structs now derive `Default`, so `..Default::default()` works. | d.ts 1306, 1460, 1476 | same flags test; cli (agent turn) |
| `mcpServersDelivery` → `mcp_servers_delivery` (new) | `Argv`, which is also what an unset value does, gives the `--mcp-config` flag. `Initialize` is **refused with an error** (see Unresolved). EO sets `"argv"` (claude.ts 1755). | d.ts 2128 | flags `mcp_servers_delivery_argv_is_the_default`, `…_initialize_is_refused_not_dropped` |
| `plugins`, with `skipMcpDiscovery` → `SdkPluginConfig::Local { path, skip_mcp_discovery }` | `--plugin-dir <path>`. A plugin with `skip_mcp_discovery` becomes `--plugin-dir-no-mcp=<path>`. This uses a struct field, so `Local { path }` patterns need `..`. | py 681-687; help 162; d.ts 6184; cli-bin | flags `plugins_with_and_without_mcp_discovery`; plugin.rs `test_plugin_skip_mcp_discovery_serde`; cli |
| `skills` → `skills: Option<Skills>` (new) | `All` adds `Skill` to `--allowedTools`. A list adds `Skill(<name>)` for each name, after names are checked with the Python SDK's validation rules. Unlike Python, `setting_sources` is not defaulted, which matches the TS SDK. The `initialize` half is noted under Unresolved. | py 476-517, 112-174; d.ts 2487 | flags `skills_*` (4); unit `skill_names_are_validated` |
| `sandbox` | Merged into `--settings` under the `sandbox` key. A settings file is read relative to `cwd`. A file that cannot be read or parsed is now an error; before, it was silently ignored. | py 451-474 | flags `sandbox_*` (3); cli (side call) |
| `extraArgs` → `extra_args` | A key with no value becomes `--k`. A value starting with `-` becomes `--k=v`. Any other value becomes `--k v`. Keys are sorted so the command line is deterministic. | py 689-704 | flags `extra_args_in_key_order_…`; cli `the_check_catches_a_bad_value` |
| `hooks` | No flag. Hooks are sent in the `initialize` control request, which belongs to the control area. | — | flags `hooks_add_no_arguments` |
| `resume`, `forkSession` | `--resume=<id>`, with an equals sign so a value starting with `-` cannot inject a flag; `--fork-session` | py 591-598, 652-653; help 103, 210 | flags `resume_uses_the_equals_form`, `resume_and_fork`; cli |
| `outputFormat` | `--json-schema <schema>` | py 729-738; help 126 | flags `output_format_json_schema`; cli |
| `includePartialMessages` | `--include-partial-messages` | py 643-644; help 119 | flags `include_partial_messages`; cli |
| `maxBudgetUsd` | `--max-budget-usd <n>` | py 562-563; help 130 | flags `max_budget_usd`; cli |
| `effort` → `effort: Option<Effort>` (new) | `--effort <low\|medium\|high\|xhigh\|max>` | py 726-727; help 85; d.ts 760 | flags `every_effort_level`; cli (all 5) |
| `thinking`, with `display` → `thinking: Option<ThinkingConfig>` (new) | `Adaptive` becomes `--thinking adaptive`. `Enabled{budget: n}` becomes `--max-thinking-tokens n`. `Enabled` with no budget becomes `--thinking adaptive`, as the TS SDK does, because its `budgetTokens` is optional. `Disabled` becomes `--thinking disabled`. Unless disabled, `display` adds `--thinking-display <summarized\|omitted>`. `thinking` takes precedence over `max_thinking_tokens`. | py 706-724; d.ts 2046, 10641-10670; cli-bin (`--thinking <mode>` choices are enabled, adaptive and disabled) | flags `thinking_*` (4); cli |
| `promptSuggestions` → `prompt_suggestions: Option<bool>` (new) | `--prompt-suggestions=true\|false`. The flag's value is optional, so it is always attached with `=`. | help 180; d.ts 2243 | flags `prompt_suggestions_on_and_off`; cli |
| `persistSession` → `persist_session` (new, default `true`) | `false` becomes `--no-session-persistence` | help 143; d.ts 1957 | flags `persist_session_false`; cli |

`tests/eo_options_flags.rs` also has two tests that pin the entire command line EO builds, token by token: `eo_agent_turn_exact_command_line` (from `buildOptions`) and `eo_side_call_exact_command_line` (from `buildSideCallOptions`).

## `env`, with the TS SDK's semantics (d.ts 1786-1803)

- **`None`:** the CLI process inherits this process's whole environment.
- **`Some(map)`:** the map **replaces** the environment. It is not merged in. This matches the TS SDK and differs from the Python SDK, which merges.

After either case, the following adjustments are made. They match what the TS SDK does at 0.3.329:

- `CLAUDE_CODE_ENTRYPOINT=sdk-rs` and `CLAUDE_AGENT_SDK_VERSION` are set only if they are absent.
- `CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=true` is set when file checkpointing is on.
- `NODE_OPTIONS` is removed.
- `DEBUG` becomes `1` if `DEBUG_CLAUDE_AGENT_SDK` is `1`, `true`, `yes` or `on`; otherwise `DEBUG` is removed.

The result is exactly the environment handed to the spawner. `examples/10_include_partial_messages.rs` now starts from `std::env::vars()`. `API.md` (lines 189 and 763) still shows the old merge-style use.

## `spawnClaudeCodeProcess`

The spawn types live in `src/internal/transport/spawn.rs` and are re-exported from the crate root:

- **`SpawnOptions`:** `{ command, args, cwd, env }`, where `env` is the complete environment. It has `has_flag` and `flag_value` helpers.
- **`ProcessSpawner`:** the hook. It is implemented for any `Fn(SpawnOptions) -> io::Result<SpawnedProcess> + Send + Sync`.
- **`SpawnedProcess`:** what the hook returns: `{ stdin, stdout, stderr: Option, handle }`.
- **`ProcessHandle`:** `kill(KillSignal)` and a cancel-safe `async wait()`.
- **`KillSignal`:** `Terminate` or `Kill`.
- **`ProcessExit`:** how the process ended.
- **`default_spawn`:** the spawner used when none is set. It starts a tokio child process with `env_clear` and piped stdio, with `kill_on_drop` set, and on Windows with no console window. `Terminate` sends SIGTERM through `kill(2)`, so no `libc` dependency is needed.

`ClaudeAgentOptions::to_spawn_options()` returns what the spawner would be handed for a streaming session, without starting anything.

When a spawner is set, the transport does not:

- run `<cli> --version`,
- search for the CLI, or
- check that `cwd` exists.

These match the TS SDK, where those checks belong to the default spawn only.

Stderr is now always drained. Before, it was piped but read only when a callback was set, so a CLI writing a lot of stderr could block on a full pipe.

## `abortController`

The new field is `abort_controller: Option<CancellationToken>`, using `tokio-util 0.7`, which is a new dependency named in `EO-REQUIREMENTS.md`. The transport takes a child token of it. Cancelling the token does the following:

1. `read_messages` yields `Transport("Claude Code process aborted by user")` once and ends.
2. `write` fails.
3. `is_ready()` becomes false.
4. The process is shut down. `close()` uses the same sequence:
   1. stdin is closed;
   2. after 2 s, `Terminate` is sent;
   3. after 5 s more, `Kill` is sent.

If the token is already cancelled, `connect()` fails without spawning anything. The timings are the TS SDK's (2000 ms, then 5000 ms).

## Other transport fixes made while here

- `--add-dir` was emitted twice. It is now emitted once.
- The stdout size bound applied to the whole session, so a long session ended at 10 MB in total. It now applies to each message, as in py 1065-1073.
- Non-JSON stdout lines are skipped, as in py 213-235.
- `close()` no longer waits forever. It escalates as described in the `abortController` section.

## Files touched outside this area

Each of these is a one-line change:

- `src/internal/query_full.rs`: two match arms for the new permission modes.
- `tests/integration_tests.rs`: `skip_mcp_discovery: false` added to one `Local { … }` literal.
- `examples/10_include_partial_messages.rs`: updated for the `env` change.
- `Cargo.toml`: the `tokio-util` dependency.
- `src/lib.rs`: `pub use` lines only.

## Unresolved

- **`mcpServersDelivery: "initialize"`.** The TS SDK starts the CLI with `--await-initialize` and puts the servers in the `initialize` request. The field name for them is not in the d.ts `SDKControlInitializeRequest` (line 4898), and the request itself belongs to the control area. Until that is wired, `Initialize` returns an error instead of silently dropping the servers.
- **Left for the control area:**
  - The skills list in `initialize` (`skills`, d.ts 4898+): `Skills::names()` gives it.
  - `hooks`.
  - `canUseTool` → `--permission-prompt-tool stdio`: not wired; setting the flag with nobody answering would hang the session.
  - `CLAUDE_CODE_SDK_READS_SESSION_STATE=1`: the TS SDK sets it. The Python dialect does not; `CliDialect::TypeScript` does (the reader consumes the `sdk_host_only` frames), see `typescript-dialect.md`.
- **`promptSuggestions` and `systemPrompt`.** The TS SDK sends both in `initialize`; this crate's default (Python) dialect uses the CLI flags `--prompt-suggestions=` and `--system-prompt`. `CliDialect::TypeScript` sends them in `initialize` instead and passes neither flag (`typescript-dialect.md`).
