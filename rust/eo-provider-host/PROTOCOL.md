# eo-provider-host protocol

`eo-provider-host` runs EO's agent backends in Rust and serves them to the TypeScript supervisor
as `AgentProvider`s (`packages/core/src/agent-provider.ts`). It is rust/CORE.md's W6: the
adapters move one step ahead of the engine because the `AgentProvider` interface is a stream with
few callbacks, so it can cross a process boundary. `apps/desktop/src/main/providers/rustProvider.ts`
is the other half: it presents the host as `AgentProvider`s, as `claudeRustSdk.ts` presents
`eo-claude-bridge` as the SDK's `query()`.

The host runs **both adapters**: Claude's (`providers/claude.ts`, ported to `src/claude/`) and
Codex's (`providers/codex.ts` and the files it reaches into, ported to `src/codex/`, below), and
what EO asks either backend outside a turn — plan usage, Codex's models and the defaults priced
from them, and the Codex homes. Claude's adapter drives the Rust SDK in `rust/claude-agent-sdk`
in its own process with the bridge's library (`eo_claude_bridge::options`), so the CLI is
started with exactly what `eo-claude-bridge` would start it with and the bridge's stdio hop is
gone.

`providers/providerParity.test.ts` holds the Rust adapters to the TypeScript ones: every
capability on the shared list is proved on `claude-rust` and `codex-rust` too, by each backend's
own proofs driving the host. `providers/rustCodexHost.test.ts` holds what no turn asks.

## The process

- **One host per Node process**, started on first use by `ProviderHost.at(binary)` and
  started again if it ever exits (every turn open then fails with
  `The provider host exited (...)`). One process because what an adapter keeps across turns —
  a warm process, a turn's process tree — is the process's.
- Spawned with `windowsHide`, as the root of a `ProcessTree` (`process/processTree.ts`) that is
  **not contained**, so EO's exit backstop ends it and, by parentage, every CLI it started; the
  host itself, on stdin EOF, lets every warm process go, stops every turn and ends every process
  tree it holds (`eo_process::end_all_process_trees`), and its `ExitBackstop` kills what is left.
- stdin and stdout carry the protocol: one JSON object per line, UTF-8, `\n`-terminated.
  stderr is inherited: the host's `[eo] …` warnings go there, as the TypeScript's `console.warn`
  did.
- The host's own environment is Node's at the time it started, plus the tree marker. Nothing a
  turn reads comes from it: each turn carries Node's environment as it is then (`node`, below).

### One-shot modes

What the interface answers synchronously, which a request over the link cannot, is a one-shot
run of the same binary, with `spawnSync(…, { windowsHide: true })`:

| command | stdin | stdout |
| --- | --- | --- |
| `eo-provider-host describe` | `{ options, turn, node }`: the provider's data options, an `AgentSessionQuery`, Node's context | Claude's `AgentSessionDescription` |
| `eo-provider-host skills-section` | `{ kind: "start" \| "resume", toolDirectory, skillsBefore? }` | Claude's section, as a JSON string |
| `eo-provider-host codex-describe` | `{ options, turn, hasAdmin }` | Codex's `AgentSessionDescription` |
| `eo-provider-host codex-skills` | `{ kind: "start" \| "resume" \| "fork", attachedSkills, opts: { cwd?, skillScope?, skillsBefore?, refuseCallsExcept? } }` | `{ slugs, offered, section, warning }` |

Claude's two and `codex-describe` are asked only by debug mode's capture (`sentCapture.ts`), the
only caller of `describeSession` and of `onSkillsSection`. `codex-skills` is asked by every Codex
`start`, `resume` and `fork`: the TypeScript wrote the turn's skills into its worktree before
those returned and said the section it wrote synchronously (`onSkillsSection`), so the host writes
them then too. `warning` is what `warnAboutUndeliveredSkills` said, which Node prints.

## Node → host

```jsonc
// An adapter instance: the provider cache's entry for one agent (engine.ts `providerForAgent`).
// `options` is the data of ClaudeProviderOptions; a function is named by a flag.
{ "t": "provider", "provider": "p1", "backend": "claude",
  "options": { "config": {…}, "enableCommentTool": false, "eoMcp": {…}, "executablePath": "…",
               "processGraceMs": 5000,
               "searchNudge": true,      // the caller supplied a broad-search judgement
               "remoteQuery": false,     // the parity test's `runQuery` seam (below)
               "unkillable": false } }   // the parity test's CLI no signal reaches

// A turn, sent when the supervisor first reads it, steers it or interrupts it — when the
// TypeScript adapter built its turn (`deferred`). `opts` are the turn's options as data
// (functions, `signal` and `windDown` left out; `repositoryMcp.knows` as a boolean).
{ "t": "start",  "provider": "p1", "turn": "t1", "opts": {…}, "node": {…}, "lease": {…}|null,
  "attached": { "env": {…}, "withheld": […] }|null, "apiKey": "…"|null, "uuid": "…", "aborted"?: true }
{ "t": "resume", …the same…, "threadId": "…", "message": "…", "fork": false }   // fork: true is `fork`
{ "t": "sideCall", "provider": "p1", "turn": "t2", "opts": {…}, "node": {…}, "apiKey": "…"|null }
{ "t": "prewarm", "provider": "p1", "opts": { "kind": "start"|"resume", … }, "node": {…}, "lease", "attached", "apiKey" }
{ "t": "dropWarm", "provider": "p1" }

{ "t": "read", "turn": "t1" }          // the reader asked for the turn's first event: its own query is opened now
{ "t": "finish", "turn": "t1" }        // the reader asked past the last event of a turn that is `over`
{ "t": "steer", "id": 4, "turn": "t1", "message": "…", "attachments"?: […], "uuid": "…" }  // reply: true | false
{ "t": "interrupt", "id": 5, "turn": "t1" }                                              // reply: null, once told
{ "t": "windDown", "turn": "t2" }      // a side call's `windDown`: interrupted, not killed
{ "t": "abort", "turn": "t1" }         // the turn's `signal`
{ "t": "return", "turn": "t1" }        // the reader let go: `end` follows once its processes are gone
{ "t": "done", "turn": "t1" }          // Node read `end`; the host forgets the turn
{ "t": "outOfMemory", "id": 6, "runId": "…" }   // reply: the run's RunOutOfMemory, or null (EO-738)
{ "t": "quiet", "id": 9 }                        // reply: { busy, lines } — the scenario harness's question (below)
{ "t": "answer", "id": 3, "value": … }          // to the host's `ask`
{ "t": "answer", "id": 3, "error": "…" }
```

`node` is what the TypeScript adapter read from its own process at the moment it built the turn:

```jsonc
{ "env": { …process.env… }, "execPath": "…", "cwd": "…", "home": "…",
  "spawnPath": "…"|null,                                   // agentSpawnPath() (EO-906)
  "eoBinary": "…"|null,                                    // useEoMcpServerBinary
  "supervisor": { "binary": "…", "script": "…" }|null }    // useMcpSupervisorBinary
```

`lease` is the turn's bearer on EO's administrative server (EO-444), minted by Node's
`options.admin(cwd)` (and with W4, told to the core): `{ "id": "l1", "environment": {…} }`. Node
keeps the lease's `release`; the host says when to call it. `attached` is
`options.attachmentEnv(withoutReservedEnvironmentVariables(variables))`, and `apiKey`
`options.apiKey()` — read in that order, as the TypeScript adapter read them. Each `uuid` is
`uuidv7()`, the one seam the scenario harness counts ids through.

## host → Node

```jsonc
{ "t": "ready", "backends": ["claude", "codex"] }
{ "t": "event", "turn": "t1", "event": { …AgentEvent… } }
{ "t": "over", "turn": "t1" }                      // every event is sent; waiting for `finish` (or `return`)
{ "t": "end", "turn": "t1" }                       // the turn is over, its processes gone
{ "t": "end", "turn": "t1", "error": { "kind": "error", "message": "…" } }
{ "t": "end", "turn": "t1", "error": { "kind": "thread_not_found", "threadId": "…", "provider": "claude" } }
{ "t": "end", "turn": "t1", "error": { "kind": "turn_not_ended", "provider": "claude", "pids": [123] } }
{ "t": "release", "lease": "l1" }                  // call that lease's release()
{ "t": "unmapped", "provider": "p1", "message": {…} }   // options.onUnmappedMessage
{ "t": "reply", "id": 4, "value": … }              // to steer, interrupt, outOfMemory, describe, hook, test
{ "t": "ask", "id": 3, "q": "…", "args": {…} }     // answered with `answer`
```

**A turn is read as the TypeScript's stream was pulled.** The TypeScript adapter opened a turn's
query on the stream's first read, and ended its processes and let its bearers go in the stream's
`finally`, which ran when the reader asked past the last event or let go of the turn. The host keeps
both moments: a turn's own query is opened at `read` (what is said into it before — the prompt, a
steer — waits for it; an adopted warm query is said the prompt at once, as the TypeScript's
adoption did), and once its events are all sent it says `over` and ends nothing until `finish`
or `return`. A turn cancelled (`abort`) or let go of (`return`) before any `read` lets its bearers
go at once (`unread` in claude.ts) and opens nothing.

Node turns `end` back into what the TypeScript adapter threw: `Error(message)`,
`ThreadNotFoundError` (`isThreadNotFound`) or `TurnNotEndedError` (`isTurnNotEnded`), from the
`next()` that reads past the last event, or from `return()` for a turn Node let go of.

| `ask` | args | answer |
| --- | --- | --- |
| `searchNudge` | `{ turn, tool, input, root }` | the caller's `SearchNudge` (KAN-126) asked with the turn's `repositoryMcp` (`answers`, `knows`, `qualify` as `mcp__<name>__<tool>`): the interception, or null |
| `fencedCall` | `{ tool, input, fence, cwd }` | `callFence.ts`'s `fencedCall`, a fence that could not decide refusing (`push_unverified`): the refusal, or null |
| `uuid` | — | a `uuidv7()`, for a warm turn's message sent again after its process died |
| `queryInterrupt` | `{ query }` | the remote query's `interrupt()` (below) |

The two judgements stay in TypeScript on purpose: an adapter only delivers them (KAN-126,
EO-926), and the fence is shared with Codex's hook command.

## Codex's adapter

One provider per agent, as Claude's: `rustCodexProvider` registers its options' data and says
which of their functions Node holds; the host asks for those when the TypeScript called them.

```jsonc
// Node → host
{ "t": "codexProvider", "provider": "p2", "options": { "executablePath"?, "config"?, "eoMcp"?,
  "attachedServers"?, "attachedSkills"?, "searchHookCommandPath"?, "suggestionTimeoutMs"?,
  "codexHomes"?: { "roots", "agentId" },          // an agent's own home, made ready here (EO-378)
  "sideCallHomes"?: { "roots" },                  // the side calls' own (EO-477)
  "shutdownGraceMs"?, "killGraceMs"?,             // the parity test's
  "searchNudge": bool, "searchHookTrust": bool, "codexHome": bool, "reads": bool,
  "onUnmappedEvent": bool, "sideCallModelCaches": bool, "listSideCallModels": bool } }
{ "t": "codexForget", "provider": "p2" }
{ "t": "codexStart", "provider": "p2", "turn": "t5", "opts": {…}, "skills": {…codex-skills}, "node": {…},
  "fake"?: { "standIn": "f1", "node", "program", "scenario", "unkillable"? } }   // the parity test's stand-in
{ "t": "codexResume" | "codexFork", …, "threadId": "…", "message": "…" }
{ "t": "codexSideCall", "provider": "p2", "turn": "t6", "opts": {…}, "node": {…} }
{ "t": "codexPrewarm", "provider": "p2", "turn": "w3", "opts": {…AgentPrewarmTurn}, "node": {…} }
{ "t": "codexDropWarm" }                                       // dropWarm, and dropWarmCodexThread
{ "t": "pull", "turn": "t5" }                                  // the reader asks for the next event
// steer, interrupt, windDown, return, abort and done name a Codex turn as a Claude one.
// host → Node
{ "t": "event", "turn": "t5", "event": {…} }                   // one per pull, or:
{ "t": "end", "turn": "t5", "error"?: {…} }
{ "t": "release", "lease": "l4" }                              // the turn's bearer, after its app-server
{ "t": "codexUnmapped", "provider": "p2", "event": {…} }       // options.onUnmappedEvent
{ "t": "suggestionOutcome" | "suggestionSpend", "turn": "t5", … }   // opts.onSuggestionOutcome / Spend
{ "t": "codexSideCallCatalog", "provider": "p2", "turn": "t6", "path": "…" }   // the parity test's look
{ "t": "appServerLaunch", "client": "f1", "command", "args", "env", "pid" }   // the stand-in's launches
{ "t": "appServerSent", "client": "f1", "line": "…" }          // and every line it was sent
// asks
// codexReads { provider, turn, variables, home: bool, directory?, itemId? }
//   → { admin: { id, environment, url, envName } | null, values, withheld, home }
//   the bearer (`admin(directory)`), `declaredValues` over `serverSecret`, and `codexHome(itemId)`
//   where Node names the home — in `buildCodexOptions`'s order; a failure lets the bearer go
// codexHome { provider } → codexHome() (a side call's)
// codexHookTrust { provider, command, matcher } → searchHookTrust(command, matcher)
// codexModelCaches { provider, home } → sideCallModelCaches(home)
// codexListModels { provider, turn, home } → listSideCallModels(home, the turn's signal)
// searchNudge { turn, tool, input, root, spelling: "codex" } → the nudge, qualified `repo/x` (EO-198)
// fencedCall { tool, input, fence, cwd } → the fence's refusal or null (EO-926)
// dateParse { text } → Date.parse(text), or null       // a usage limit's reset, as V8 reads it
// now → Date.now()                                     // a suggestion's spend, on Node's clock
```

**A Codex turn is pulled.** The TypeScript built a turn as a chain of async generators — the
skills said first, the hook opened, the app-server started and the thread opened, `turn/start`
sent after `thread.started` was read, each notification translated and mapped as it was asked
for, the app-server shut down once the reader asked past the last event, the hook closed, a
suggested next message sampled after that — and each link did its work only when the reader asked
past what it had last handed out. The host keeps the chain (`src/codex/pull.rs`): Node's reader
sends `pull` when it wants an event, and the host answers with one `event` or the `end`; `return`
runs the chain's `finally`s and answers with the `end`, carrying `turn_not_ended` when an
app-server would not go. A turn's line is sent when it is built, as the TypeScript built its
generators, and nothing in it runs until it is pulled. A turn's errors cross with their `name`
(`AbortError`, `AppServerExitedError`, `AppServerRequestError`; `turn_not_ended`;
`thread_not_found` for a lost thread), which Node puts back on the error it throws.

What runs here: the turn's options and its `mcp_servers`, written inline as Codex takes them
(EO-203), the agent's servers under their own names with their declared names as `env_vars`, a
remote server's bearer by the variable that holds it and a header naming a variable expanded into
one of EO's own, the repository server, EO's own service and the administrative one; the spawn
environment, its withheld names and the sandbox's `permissions` profile and the check of Codex's
own configuration against it; the strict answer schema and the answer read back; the `PreToolUse`
hook's listener, its refusals and its trust (`hooks/list`, asked of Codex in a home of its own);
the budget's interrupt and the spend read after it; the suggested next message (`thread/sample`,
or a fork); the side call's lockdown and one-model catalogue; prices; the skills written into
the worktree; and the Codex homes — made ready, held while an app-server runs in each, and swept.
The hook's command is still `codexSearchHookCommand.mjs` on EO's Node: it decides nothing, carries
the call to the listener here and prints the answer.

## Codex outside a turn, and plan usage

```jsonc
// Node → host, each answered with a reply
{ "t": "codexChooseHome", "id", "roots", "agentId", "itemId"?, "node" }
//   → { kind: "own", path, credential, credentialPath } | { kind: "person", personHome }
//     | { kind: "unavailable", problem } | { kind: "thrown", message }
{ "t": "codexSideCallHome", "id", "roots", "node" }   → { ok: true, path } | { ok: false, problem }
{ "t": "codexSweep", "id", "sweep": "w1", "roots", "node" }   → what it removed
//   asking Node `codexHomeKept { sweep, agentId, itemId }` of each home before it is claimed
{ "t": "codexModels" | "codexModelsCached", "id", "executablePath", "node" }  // fetchCodexModels; cached ten minutes
{ "t": "claudeModels", "id", "executablePath", "node" }  // fetchClaudeModels: the initialize answer's models
{ "t": "smallModelDefault", "id", "backend", "claudeDefault", "executablePath", "node" }  // defaultSmallModel
{ "t": "defaultAgentModel", "id", "backend", "executablePath", "node" }
{ "t": "planUsage", "id", "backend": "claude" | "codex", "executablePath", "apiKey"?, "node" }  // a PlanUsageAnswer
```

A preparation and a sweep's claim never run at once (`STEP` in `src/codex/home.rs`): the sweep
holds the step from asking Node whether a home is kept to renaming it out of use, as the
TypeScript held the event loop for its synchronous step, so a home a dispatch makes ready after
Node's answer is made after the rename. Each request is counted as work while it runs (`quiet`).

## The parity seam: a remote query

A provider registered with `remoteQuery: true` (the parity test's `runQuery`) opens each query in
Node instead of on the Rust SDK. The options are those the Rust adapter built — what the
TypeScript adapter would have handed `sdk.query` — so a proof reads them as it reads the
TypeScript's:

```jsonc
// host → Node
{ "t": "query", "query": "q1", "provider": "p1", "turn": "t1", "options": {…}, "hooks"?: { "PreToolUse": [ { "matcher"?: "…", "callbacks": 1 } ] } }
{ "t": "queryInput", "query": "q1", "message": {…SDKUserMessage…} }
{ "t": "queryInputEnd", "query": "q1" }                       // the prompt stream ended
{ "t": "queryInputEnd", "query": "q1", "afterResult": false } // return(): stop the stand-in now
{ "t": "queryAbort", "query": "q1" }                          // the options' abortController
// Node → host
{ "t": "queryMessage", "query": "q1", "message": {…} }
{ "t": "queryEnd", "query": "q1" }                            // or with "error": "…"
{ "t": "hook", "id": 7, "query": "q1", "callback": 0, "input": {…}, "toolUseId": "…"|null }  // reply: the hook's output
{ "t": "test", "id": 8, "op": "recordScopes" | "scopesReport" | "restoreScopes" }          // reply
```

Node hands the stand-in `options.hooks` as functions calling `hook`, an `abortController`, and a
`spawnClaudeCodeProcess` that refuses: the host spawns its CLIs itself, so a proof whose stand-in
spawns one is proved against a stub CLI instead (`RUST_CLAUDE_OWN` in the parity test). `test`
swaps the host's run scopes for ones that record (`recordingRunScopes`, on this side).

## The scenario harness's question

`quiet` answers `{ "busy": n, "lines": n }`: `busy` counts the work in flight that nothing outside
the host can see — a CLI starting and answering `initialize`, a turn ending its processes, an open
turn whose CLI has exited and that the host has yet to end — and `lines` how many lines it has
written (the answer to `quiet` not among them). The harness asks it before it calls the system
quiet, as it asks the core host (rust/CORE.md §3.1), and treats the host as a known process.

## What the Claude adapter keeps

As claude.ts does: the warm query and its idle timer (`PREWARM_IDLE_MS`), each turn's process
trees (`claudeProcess.ts`, on `eo-process`: launched through the run's scope, `windowsHide`,
SIGTERM, the grace, SIGKILL), the turn's interceptions until the next message, the uuids it said
(`answersTurn`), the tool calls not yet answered, the open delta blocks, and whether a sign-in
failure was said. Nothing is kept between launches.
