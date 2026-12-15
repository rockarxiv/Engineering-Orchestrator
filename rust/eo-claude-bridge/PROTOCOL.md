# eo-claude-bridge protocol

`eo-claude-bridge` runs one Claude Agent SDK query on the Rust SDK in `rust/claude-agent-sdk` and
serves it to EO's TypeScript adapter (`apps/desktop/src/main/providers/claudeRustSdk.ts`), which
presents it to `claude.ts` as the TypeScript SDK's `query()`. One bridge process is one query.

The goal is that the `claude` CLI cannot tell which SDK is driving it, and the adapter cannot
tell which SDK answered. `claudeRustSdk.test.ts` holds both: it drives the TypeScript SDK
0.3.329 and the bridge with the same options against `apps/desktop/src/main/testing/fakeClaudeCli.mjs`
and compares what reached the CLI (argv, environment, every stdin line) and what came back.

## The process

- EO starts the bridge where the TypeScript SDK would have started the CLI: through
  `options.spawnClaudeCodeProcess` when the adapter set one (so the bridge, and the CLI it starts,
  sit inside EO's process tree, EO-493), or directly otherwise. Its command line is empty.
- **The bridge's own environment is the query's environment.** EO spawns the bridge with
  `options.env` (or its own `process.env` when that is absent), plus whatever EO's spawner adds
  (the process-tree marker). The bridge hands that environment, whole, to the Rust SDK as
  `ClaudeAgentOptions.env`, replacing rather than merging, exactly as the TypeScript SDK does; the
  SDK then adds its own variables. `options.env` is therefore never sent on stdin.
- The bridge's working directory is irrelevant; `options.cwd` decides the CLI's.
- **stderr:** the CLI's stderr is copied to the bridge's stderr byte for byte, so EO's stderr tail
  reads the CLI. The bridge's own diagnostics go there too, each line prefixed `eo-claude-bridge: `.
- stdin and stdout carry the protocol: one JSON object per line, UTF-8, `\n`-terminated.
- When its stdin closes the bridge closes the CLI's stdin, waits for the CLI to exit, reports the
  exit and exits 0. When it is killed, the CLI's stdin closes with it, and EO's process tree ends
  whatever is left.
- **SIGTERM or SIGINT** (Ctrl-C on Windows), which is how an aborted spawn ends it, is the
  TypeScript SDK's `abortController`: the CLI's stdin is closed at once, the CLI gets SIGTERM if
  it is still running 2 s later and SIGKILL 5 s after that, and the bridge then reports the exit
  as usual. A second signal ends the bridge at once.

## EO → bridge (bridge stdin)

```jsonc
// First line, exactly once.
{ "type": "start",
  "options": { /* the TypeScript SDK Options, as JSON: every key except env,
                  abortController, spawnClaudeCodeProcess, hooks and stderr */ },
  "hooks": { "PreToolUse": [ { "matcher": "Grep|Glob", "callbacks": 1, "timeout": 30 } ] } }
//   hooks: the shape of options.hooks with each function list replaced by its length.
//   Callbacks are numbered in order: event by event as the object lists them, matcher by
//   matcher, function by function, from 0. The bridge registers them with the CLI as the
//   TypeScript SDK does (`hook_0`, `hook_1`, ...).
//   An option key the bridge does not translate is an error, never ignored.

{ "type": "user", "message": { /* an SDKUserMessage, written to the CLI verbatim */ } }
{ "type": "end_input" }   // the prompt stream ended; closed as the TypeScript SDK closes it
{ "type": "end_input", "afterResult": true }    // a string prompt's end (see below)
{ "type": "end_input", "afterResult": false }   // return(): close the CLI's stdin now
{ "type": "control", "id": "c1", "request": { "subtype": "interrupt" } }
//   any control request, sent to the CLI as `request` and answered with control_result
{ "type": "hook_result", "id": "h1", "output": { /* HookJSONOutput, verbatim */ } }
{ "type": "hook_result", "id": "h1", "error": "hook failed" }
```

A string prompt is sent as one `user` message (`{"type":"user","session_id":"","message":{"role":"user","content":[{"type":"text","text":...}]},"parent_tool_use_id":null}`) followed by `{"type":"end_input","afterResult":true}`.

When the CLI's stdin closes is something the CLI sees, and the TypeScript SDK 0.3.329 closes it
at three different moments, which only the adapter can tell apart:

- **The prompt stream ended** (`end_input`): now; or, while any hook is registered, once the
  first `result` has arrived, so the CLI can still call the hooks.
- **A string prompt** (`afterResult: true`): once the first `result` has arrived, hooks or
  not. Control requests sent before then (`get_usage` right after the prompt, say) still reach
  the CLI.
- **`return()`** (`afterResult: false`): now, even while a close above is waiting.

A later `end_input` replaces a close that is still waiting, so the adapter sends the
`afterResult: false` one even after it has sent another. Lines are handled in order: a `control`
is written to the CLI before the next line is read, and a close that happens "now" happens
before the next line is read.

## bridge → EO (bridge stdout)

```jsonc
{ "type": "initialized", "response": { /* the CLI's initialize answer, verbatim */ } }
{ "type": "message", "message": { /* one CLI stdout message, verbatim, every kind but control */ } }
{ "type": "hook", "id": "h1", "callback": 0, "input": { /* verbatim */ }, "toolUseId": "toolu_1" }
//   toolUseId is null when the CLI sent none. A hook line comes after every message the CLI
//   wrote before the hook call.
{ "type": "control_result", "id": "c1", "response": { /* verbatim */ } }
//   no "response" key when the CLI's answer had none
{ "type": "control_result", "id": "c1", "error": "message" }
//   the CLI's error text verbatim; "Query closed before response received" when the CLI's
//   stdin was closed or its output ended before it answered (the TypeScript SDK's words)
{ "type": "exit", "code": 0, "signal": null }   // the CLI exited; last line
//   signal is a name as Node gives it ("SIGTERM"); code is null when a signal ended it
{ "type": "error", "message": "..." }           // the bridge could not go on; then it exits 1
//   a CLI that cannot be started is reported here in the TypeScript SDK's words
//   ("Claude Code native binary not found at ..." / "... exists but failed to launch. ...")
```

A `hook_result` with neither `output` nor `error` (a hook that returned `undefined`) is answered
with `{}`. A line the bridge cannot read after `start` is reported on stderr and skipped.

"Verbatim" means the JSON value as the CLI or EO wrote it: same keys, same order, same numbers.
The Rust SDK parses messages for its own bookkeeping (results, session state), but what it hands
on is the value it read. A number is the same double it was; its text is the shortest that reads
back as that double, which is what JavaScript writes too, except for exponents (`1e+300` comes
out as `1e300`) and integers past 2^64 (written in exponent form), which parse the same.

A CLI that exits before it answers `initialize` is reported with `exit` alone (no `initialized`),
as the TypeScript SDK sees it: the process exiting.

## What the adapter makes of it

`claudeRustSdk.ts` turns these into the TypeScript SDK's surface, with the same wording:

- `message` → yielded by the query's async iterator.
- `exit` with a non-zero code → `Error("Claude Code process exited with code N")`; with a signal →
  `Error("Claude Code process terminated by signal SIG")`. When EO started the bridge itself, its
  stderr is appended as `. stderr: ...`, as the TypeScript SDK does.
- abort → `Error("Operation aborted")`, after the messages already read.
- `supportedModels()` → `initialized.response.models`.
- `interrupt()` → `control` `{ "subtype": "interrupt" }`.
- `usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({ skipBehaviors })` → `control`
  `{ "subtype": "get_usage", "skip_behaviors": ... }`.
- `return()` → `end_input` with `afterResult: false`, then the stream drains.
