# What EO's Claude backend needs from this SDK

EO's Claude adapter (`apps/desktop/src/main/providers/claude.ts`, ~3,100 lines, plus
`claudeProcess.ts`, `claudeSdk.ts`, `claudeUsage.ts`, `threadFork.ts`, `capabilities.ts`) is built
on `@anthropic-ai/claude-agent-sdk` 0.3.329. This crate is done when it gives a Rust adapter
everything below, behaving as the TypeScript SDK does against the same `claude` CLI.

References, in this order of authority:

1. **The CLI itself:** `claude --help` and the CLI's stream-json protocol. The CLI EO pins is
   `node_modules/.pnpm/@anthropic-ai+claude-agent-sdk-linux-x64@0.3.329/node_modules/@anthropic-ai/claude-agent-sdk-linux-x64/claude`.
   A newer one is on PATH as `claude`. Do **not** make model calls with it: no prompts and no
   turns. `--help`, `--version` and the `initialize` control handshake are fine.
2. **Anthropic's Python SDK (MIT):**
   `/tmp/claude-0/-home-user-Engineering-Orchestrator/8de8d16e-c8c4-5009-adcb-783fcdeb5242/scratchpad/sdk-src/py`
   (`src/claude_agent_sdk/_internal/transport/subprocess_cli.py` for options→flags,
   `_internal/message_parser.py` for messages, `_internal/query.py` for the control protocol,
   `types.py` for shapes). You may port code from it, keeping its MIT attribution in `VENDORED.md`.
3. **The TypeScript SDK's type declarations:** `node_modules/.pnpm/@anthropic-ai+claude-agent-sdk@0.3.329_*/node_modules/@anthropic-ai/claude-agent-sdk/*.d.ts`.
   This is the specification of the option and message shapes EO uses. It is © Anthropic PBC and
   all rights reserved: read it for interoperability, but never copy its code.
4. **How EO uses each thing:** the lines of `claude.ts` named below.

## Options (`Options` in the TS SDK → `ClaudeAgentOptions` here)

| Option | Where EO sets it | Notes |
| --- | --- | --- |
| `cwd`, `env`, `model`, `systemPrompt` | claude.ts ~1505–1760 | `env` is set 14 times; it must replace, not merge into, the inherited environment exactly as the TS SDK does |
| `pathToClaudeCodeExecutable` | 1517 | EO resolves its own runtime |
| `spawnClaudeCodeProcess` | 2857, 2993, `claudeProcess.ts` | a hook that spawns the CLI, so EO owns the process tree and kills it (EO-493). In Rust, a trait or closure that is handed the command, args, cwd and env and returns the child's stdin/stdout/stderr and a kill handle |
| `abortController` | `options.abortController` | cancellation: a `tokio_util::sync::CancellationToken` or equivalent that ends the turn and the process |
| `permissionMode: "bypassPermissions"`, `allowDangerouslySkipPermissions: true` | 1557 | |
| `allowedTools`, `disallowedTools`, `tools` | 1035–1058, 1661; `tools: []` for side calls | `tools: []` means no built-in tools |
| `settingSources: ["project"]`, `settings`, `strictMcpConfig: true` | 1074–1075 | |
| `mcpServers` | 974–1000 | stdio and http servers, each with `alwaysLoad` (0.3.318); `mcpServersDelivery` — read claude.ts ~990–1010 to see whether it is EO's or the SDK's, and support what the SDK does with it |
| `plugins: [{ type: "local", path, skipMcpDiscovery: true }]` | 993 | |
| `skills`, `sandbox`, `extraArgs`, `hooks` | `options.*` | `hooks` includes PreToolUse with `additionalContext` |
| `resume`, `forkSession` | 1662, `threadFork.ts` | |
| `outputFormat: { type: "json_schema", schema }` | 1663 | |
| `includePartialMessages: true` | 1675 | |
| `maxBudgetUsd` | 1693 | |
| `effort` | 1511–1519 | low / medium / high / xhigh / max, as the TS type allows |
| `thinking` (incl. `display`) | ~1697–1720 | adaptive / summarized thinking as the TS type allows |
| `promptSuggestions` | 2621 | |
| `persistSession: false` | side calls (`apps/desktop/src/main/sideCalls/`) | |

## Input: streaming user messages

- A turn's prompt is an async stream of `SDKUserMessage` (claude.ts 2473).
- Steering a running turn sends `{ ...userMessage(text), priority: "next", shouldQuery: false }` (2239–2268).
- `interrupt()` (2138, 2186, 2667).
- A message must be sendable **while** the output stream is being read: concurrent send and receive.

## Output: every message kind EO handles

`system` (subtypes `init`, `compact_boundary`, `api_retry`, and any others passed through), `assistant`,
`user`, `result` (`success`, `error_max_budget_usd`, the other error subtypes, `structured_output`,
usage, cost, `modelUsage`), `stream_event` (`message_start`, `content_block_start`, `content_block_delta`
with `text_delta` / `thinking_delta` / `input_json_delta`, `content_block_stop`), `rate_limit_event`,
`tool_progress`, `tool_use_summary`, `prompt_suggestion`, `auth_status`, `conversation_reset`.

A message type the crate does not know must come through as a raw JSON variant, never as an error
that drops the payload. The CLI adds types faster than any SDK does.

## Control

`interrupt`, `setModel`, `setPermissionMode`, `supportedModels`, `mcpServerStatus`, and the
`initialize` handshake with hooks and in-process MCP servers. Read claude.ts for which of these EO
calls.
