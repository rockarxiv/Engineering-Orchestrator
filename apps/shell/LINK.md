# The shell link

`apps/shell` is EO's Tauri 2 shell: a Rust process that opens the unchanged renderer and owns
everything native (windows, dialogs, notifications, the badge, the OS keychain). Until the
backend is Rust (`rust/MIGRATION.md`, phase 3), EO's TypeScript backend runs beside it as a
plain Node process: `apps/desktop/out/shell/index.js`, built from
`apps/desktop/src/main/shell/index.ts`. It runs the same `startMain` the Electron app runs, on a
third `Platform` (`apps/desktop/src/main/platform/shell.ts`), and that `Platform` reaches the
shell through this link. Since `rust/W8.md`'s L1 it runs only where a kill switch is set
(`EO_RUST=off`, `EO_RUST_OFF=…`, `<userData>/rust-off`): a launch without one spawns no backend,
the Rust core answers the windows alone, and nothing in this document is spoken.

## The process

- The shell starts `node <out/shell/index.js>` with stdin and stdout as pipes and stderr
  inherited. **stdin and stdout carry the link and nothing else**: the backend sends its own
  `console.log` to stderr.
- One JSON object per line, UTF-8, `\n`-terminated, in both directions.
- The backend exits when its stdin closes. The shell kills it if it has not exited 10 s after
  that.
- The environment is the shell's own, plus nothing: no secret travels in the environment.

## Shell → backend

```jsonc
// First line, exactly once, before anything else.
{ "t": "hello",
  "userDataPath": "/home/me/.config/EO",   // the same directory the Electron app uses
  "version": "0.3.0",
  "isPackaged": false,
  "resourcesPath": null,                    // packaged: the directory holding app-resources/
  "platform": "linux",
  "keychain": {
    // The key Chromium's os_crypt uses for this user, which Electron's safeStorage encrypts
    // with, so secrets the Electron app stored stay readable. See "The keychain" below.
    "scheme": "linux" | "darwin" | "win32",
    "v10": "<base64 key or null>",          // linux: PBKDF2("peanuts"); darwin: PBKDF2(keychain password, 1003); win32: the DPAPI-unwrapped AES-256 key
    "v11": "<base64 key or null>",          // linux only: PBKDF2(libsecret / kwallet password), when there is one
    "backend": "gnome_libsecret" | "kwallet" | "kwallet5" | "kwallet6" | "basic_text" | "keychain" | "dpapi",
    "available": true                       // isEncryptionAvailable(), as Electron 45 answers it: false on
                                            // linux's basic_text (EO never calls setUsePlainTextEncryption)
  },
  "window": { "fullScreen": false, "canvas": false, "online": true },
  // The subsystems the Rust core owns this launch, sorted; empty while nothing has moved.
  // See "The core" below.
  "rustOwns": [] }

// A renderer's contract call. `window` is which window asked ("main", "canvas", "debug").
// `payload` is absent when the renderer passed undefined.
{ "t": "invoke", "id": 7, "window": "main", "channel": "items:list", "payload": { } }

// The answer to a backend `call`.
{ "t": "reply", "id": 3, "value": "/home/me/src/thing" }
{ "t": "reply", "id": 3, "error": "message" }

// Something happened that the backend's Platform reports.
// The person asked to close the main window ("window") or to quit ("quit": the app menu,
// Cmd+Q, the dock, the OS logging out). The shell does neither yet: it asks, and the backend
// answers with `decided`. Electron's main-window `close` and `before-quit` both reach
// startMain's shutdown coordinator, which prevents the close while agents work, asks the
// person, and later calls Platform.quit itself.
{ "t": "event", "name": "closeRequested", "id": 9, "kind": "window" | "quit" }
{ "t": "event", "name": "wake" }              // the machine woke (powerMonitor "resume")
{ "t": "event", "name": "state", "fullScreen": true, "canvas": false, "online": true, "mainWindow": true }
{ "t": "event", "name": "notificationClicked", "id": 4 }
// A write the shell answered in Rust (rust/eo-core/src/ported) caused this push. The backend emits it as its
// own (`emitPush`), so its own listeners hear it and every window gets it through the backend,
// exactly as if the backend had made the write. `channel` has no `push:` prefix. `heard`, when
// present, is the newest comment the Rust core had been told of (posted by itself, or announced
// by the backend's `effect`) when it pushed: what the push can announce of the backend's writes,
// which the backend may since have added to. The assistant's delta watcher works a chat's delta
// out as of it (`ipc/assistDeltas.ts`, `asOfHeard`; rust/W7D.md S13b).
{ "t": "event", "name": "pushed", "channel": "items:changed", "payload": { … }, "heard": "…" }
// What a write the shell answered in Rust caused that the backend's own listeners and engine
// must hear (`apps/desktop/src/main/ipc/shellEffects.ts`, `ShellEffectSchema`): a comment
// posted, pinned or removed, a mention settled, the engine told that state changed. The
// backend calls the same announcer its own writes call, after the shell has committed.
{ "t": "event", "name": "effect", "effect": { "kind": "commentPosted", "commentId": "…", "staysHere": false, "endsRun": false } }
// A question about what the backend holds in memory, or something only it can still do
// (`apps/desktop/src/main/ipc/shellAnswers.ts`, and the answers `startMain` adds to them),
// answered with `answered`.
{ "t": "ask", "id": 5, "question": "isReplica", "args": { "itemId": null } }
```

| question | args | answer value |
| --- | --- | --- |
| `isReplica` | `{itemId}` | whether this desktop (or the item) is a replica of an organisation's record |
| `isProjectReplica` | `{projectId}` | the same, of a project |
| `sectionLock` | `{channel, payload}` | the section-locked refusal, or `null` |
| `pullRequestTargetBranch` | `{itemId}` | the branch the item's pull request targets, or `null` |
| `mcpTool` | `{audience, client, name, arguments?, dangerousOperations, actingAgentId, pathsFrom}` | while the core owns `mcp`: one `tools/call`, run by `answerToolCall` (`mcpHost/remote.ts`): the `CallToolResult`, put through the SDK's `CallToolResultSchema`. `error` is what the tool threw |
| `mcpDispatch` | `{channel, payload?}` | while the core owns the loop and runs a tool itself (rust/W8.md M1c): one channel the tool reaches that the router does not answer and whose payload carries a host's stamps (`actingAgentId`, `pathsFrom`, `actingMcpClient`), handed to `dispatchIpc` with them (`mcpHost/remote.ts`): its `IpcResult`. A forwarded call is a window's and loses them (invariant 11) |

## Backend → shell

```jsonc
{ "t": "ready" }                              // startMain has served IPC; the shell may open the window
{ "t": "decided", "id": 9, "prevented": true }  // the answer to closeRequested: false means go ahead
{ "t": "result", "id": 7, "result": { "ok": true, "data": [] } }   // an IpcResult, verbatim
{ "t": "push", "channel": "push:items:changed", "payload": { } }   // to every window
// A Platform method the shell performs. Every call is answered with one reply.
{ "t": "call", "id": 3, "method": "pickDirectory", "args": { "title": "Choose a folder" } }
// A method of the Rust core (see "The core"), answered with one reply like any call.
{ "t": "call", "id": 4, "method": "core.jobs.kickWatch", "args": { } }
// What a write the backend made caused, in `ShellEffectSchema`'s vocabulary, for the core's
// subscribers to hear as the backend's own listeners did. The shell never echoes it back.
{ "t": "effect", "effect": { "kind": "stateChanged", "promptly": false } }
// The answer to an `ask`.
{ "t": "answered", "id": 5, "value": false }
{ "t": "answered", "id": 5, "error": "message" }
```

| method | args | reply value |
| --- | --- | --- |
| `pickDirectory` | `{title}` | path or `null` |
| `pickFile` | `{title, filters?, multiple?}` | `string[]` |
| `saveFile` | `{title, defaultPath?, filters?}` | path or `null` |
| `openPath` | `{path}` | `""`, or the error text, as Electron's `shell.openPath` |
| `openExternal` | `{url}` | `null` |
| `notify` | `{title, body, id}` | `null`; a click comes back as `notificationClicked` |
| `askQuestion` | `{title, message, detail, buttons, defaultIndex}` | the button index, or `null` |
| `showErrorBox` | `{title, message}` | `null` |
| `openUserInterface` | `{}` | `null`, once the main window's first page has loaded |
| `openCanvas` | `{path}` | `true` |
| `closeCanvas` | `{}` | `null` |
| `openDebug` | `{}` | `true` |
| `setTitleBarColours` | `{color, symbolColor}` | `true`, or `false` on macOS or with no window |
| `setBadgeCount` | `{count}` | `null` |
| `showWindow` | `{}` | `null` |
| `quit` | `{}` | `null`; the shell closes every window and the backend's stdin, asking nothing more |
| `exit` | `{code}` | none: the shell exits with `code` |

A method the shell does not have is answered `{ "t": "reply", "id", "error": "the shell has no
Platform method <name>" }`.

The `Platform`'s synchronous questions (`hasWindow`, `hasCanvas`, `isFullScreen`, `isOnline`) are
answered in the backend from the last `state` event, which the shell sends whenever one of them
changes.

## The core

The state the backend keeps in memory moves into Rust one subsystem at a time
(`rust/CORE.md`), into `rust/eo-core/src/core`: one actor on one thread. The core, the ported
channels, the router and this link's messages are the `eo-core` crate (`rust/eo-core`, a member of
this crate's workspace, rust/W8.md K1), which this crate re-exports as `eo_shell::{core, ported,
router, link}`. Which subsystems it owns is decided
by the shell, once, before the backend starts, and sent as `hello.rustOwns`. The backend reads it
as `platform.rustOwns` (`startMain`'s `rust.has(name)`) and does not start what Rust owns; the
shell starts only what is in it. Ownership never changes while the app runs.

A subsystem is in `rustOwns` when the shell's default table (`rust/eo-core/src/core/owns.rs`, `DEFAULTS`)
turns it on for this OS and no kill switch turns it off: on Linux today, `jobs` (W1), `notifier`,
`outbound` and `view` (W2), `runtimes` (W3), `mcp` (W4), and `provider-claude` and
`provider-codex` (W6). The kill
switches, read only by the shell:

- `EO_RUST=off`: Rust owns nothing.
- `EO_RUST_OFF=<subsystem>,…`: the subsystems named stay with the backend. The same variables
  turn the WebAssembly ports off (`@eo/rust`), so their names can share the list.
- `<userData>/rust-off`: an empty file means Rust owns nothing; otherwise the subsystems it
  names (separated by commas or line breaks) stay with the backend. For a person who cannot
  set an environment variable.
- `EO_RUST_PROVIDERS=off`: neither `provider-claude` nor `provider-codex` (W6).

Two names in `rustOwns` are not the core's: `provider-claude` and `provider-codex` (W6). The
agents' backends run in Rust in `rust/eo-provider-host`, a child of the backend that the backend
starts and speaks to itself (`rust/eo-provider-host/PROTOCOL.md`), so the shell installs nothing
for them and the core host answers them with no subsystem; the backend reads the name and builds
that backend's agents on the host (`providers/rustProvider.ts`): both adapters whole, and what
the backend asks either of them outside a turn (plan usage; Codex's models, homes and sweep).

Requests from the backend to a subsystem Rust owns are `call`s named
`core.<subsystem>.<method>`; everything after the subsystem's name is the method's
(`core.pack.git.prepare`). A method no subsystem has is answered `{ "error": "the shell has no
core method <name>" }`. The subsystems and the methods the backend calls:

| method | args | reply value |
| --- | --- | --- |
| `core.jobs.kickWatch` | `{}` | `null`; the watch intake sweeps now (`resumeWatch`) |
| `core.notifier.refresh` | `{}` | `null`; the inbox read, the badge set and what is new notified, when the backend would have read it (the baseline, and its coalesced reads) |
| `core.view.published` | `{}` | the snapshot the last `view:publish` held, or `null`; what `view:current` and the assistant's board resolve |
| `core.outbound.sweep` | `{}` | `null`; the archive and message sweeps' launch pass, and their daily loops, where `startMain` would have started its own (once) |
| `core.outbound.start` | `{}` | `null`; the outbox drain, every 20 s (`EO_OUTBOX_INTERVAL_MS`), and the Jira pull, now and every minute, from where `startMain` starts what reads the keychain (once) |
| `core.jira.kick` | `{}` | `null`; the Jira pull ticks now (`requestJiraPullDrain`, after a key is attached), unless a tick is in flight |
| `core.runtimes.auth` | `{provider, executablePath, storedKey}` | a `RuntimeAuthView`: the cached answer while it is fresh (15 s), else the probe of that binary (`runtimeAuth`), one probe for every caller asking meanwhile |
| `core.runtimes.cached` | `{provider, executablePath, storedKey}` | a `RuntimeAuthView`: the cached answer, or `unknown` with no problem when there is none (`cachedRuntimeAuth`) |
| `core.runtimes.invalidate` | `{provider?}` | `null`; the answers forgotten and a probe in flight not written back (`invalidateRuntimeAuth`). The backend, which caused it, announces it |
| `core.runtimes.status` | `{provider, executablePath?}` | `runtime:status`'s answer (`runtimeStatusWithAuth`), for the backend's own readers: the plan-usage reads, an import's sign-in check |
| `core.runtimes.reconcile` | `{}` | `null`; the managed runtimes brought to their pinned versions at launch (`startManagedRuntimeReconciliation`), where `startMain` would have started its own (once) |
| `core.mcp.adminEndpoint` | `{}` | `{url, problem}`: the administrative MCP host bound on a loopback port the OS picks (once, the first time it is asked, where `startMain` started its own), `url` `http://127.0.0.1:<port>/mcp` or `null` with the reason |
| `core.mcp.adminLease` | `{token, agentId?, directory?}` | `null`; from now until it is let go the admin host answers this bearer, files the sessions it opens under a new owner, and stamps the agent (EO-585) and the directory files may be named from (EO-700) on its calls. The backend asks only from `adminDispatchFor`, once the agent's grant is checked (invariant 11); the bearer is drawn there, because both adapters lease synchronously. An error when `token` is missing or empty |
| `core.mcp.adminRelease` | `{token}` | `null`; the lease let go and the sessions it opened closed (idempotent) |
| `core.mcp.reconcile` | `{}` | the outside-client host's status (`McpHostStatus` with the token): it started, stopped or rebound to what Settings says, where `startMain` reconciled its own, once the window has loaded |
| `core.mcp.status` | `{}` | the same status, unchanged: where `mcp:detectClients` and `mcp:registerWith` read the URL and the token a client is registered with |
| `core.mcp.dispatch` | `{channel, payload?}` | a channel a tool reaches (`mcpTool`), through the router: its `IpcResult` when the channel is ported and the payload carries none of the door's stamps (`actingAgentId`, `pathsFrom`, `actingMcpClient`, which the ported handlers take off as a window's door does), else `null`, and the backend's registry answers it |

While the core owns `view`, the router answers `view:publish`, `canvas:*` and `updates:*`, and the
shell tells the core every `state` it reports; while it owns `notifier`, a `notificationClicked`
goes to the core instead of the backend; while it owns `runtimes`, the router answers every
`runtime:*` channel, a sign-in's `openExternal` is the shell's to perform, and a sign-in the CLI
says worked reaches the backend as the effect `runtimeSignedIn {runtime}`; while it owns `mcp`, the
router answers `mcp:getStatus`, `mcp:setConfig` and `mcp:regenerateToken`, the core holds both MCP
listeners and their sessions, and every `tools/call` is the backend's to run (`ask mcpTool`) —
but while the core also owns the loop it runs every tool itself save `job_create` and `job_update`
(rust/W8.md M1c), and a stamped channel only the backend answers is `ask mcpDispatch`. The Platform calls these make (`notify`,
`setBadgeCount`, `showWindow`, `openCanvas`, `closeCanvas`) the shell performs itself.

Announcements cross in both directions in one vocabulary, `ShellEffectSchema`
(`apps/desktop/src/main/ipc/shellEffects.ts`): what Rust writes reaches the backend as the
`effect` event while the backend still holds that kind's listeners, and what the backend writes
reaches the core as the backend's `effect` line.

## The core host

`eo-core-host` (`src/bin/eo-core-host.rs`, `rust/eo-core/src/core/host.rs`) is the shell without windows, for
the scenario harness's `mixed:<owns>` configuration (rust/CORE.md §3.1). It is never shipped. It
starts the core with the subsystems it is told to own, opens the scenario's database through the
same ported `Store` and `Writer`, and does what `shell.rs` does with the backend's lines: it
answers `call core.*`, hears `effect`, sends the core's `effect`s and the ported writes' `pushed`,
asks `ask`, and carries a window's `invoke` through the same router (ported channels in Rust, the
rest to the backend).

```
eo-core-host [--owns <subsystem>,…] [--clock system | --clock virtual --start <ms>]
             [--ids uuidv7 | --ids harness:<address>] [--prompts <dir>] [--node <path>]
             [--module-host <moduleHost.mjs>] [--npm-registry <url>]
             [--rust-off <subsystem>,…] [--no-backend]
```

- `--owns`: what Rust owns (empty: nothing, `mixed:`). The host refuses to start when it names a
  subsystem the core cannot install (`core::host::subsystems`), and sends the set as
  `hello.rustOwns`, as the shell does.
- `--clock virtual --start <ms>`: `Date.now()` and the core's timers (`core::timers`) are the
  harness's virtual time, moved only by `time` and `sleep` below.
- `--ids harness:<address>`: every id the core or a ported write mints is asked of the harness, which
  answers from the counter the TypeScript backend mints from, so both sides share one sequence. The
  asks go on a connection of their own to `address` on the loopback, one JSON line each way
  (`{"id":1,"now":<ms>}` out, `{"id":1,"value":"<uuid>"}` back), not on stdin and stdout: the core
  can mint inside a write, holding SQLite's write lock until the answer comes, so the answer must
  come from a thread no backend write can hold up (`testing/scenarioIds.mjs`).
- `--prompts`: the role prompts the ported agent channels read.
- `--npm-registry`: where the runtime manager fetches runtimes from (`https://registry.npmjs.org`
  unless the harness serves a fake one on the loopback).
- `--rust-off`: `EO_RUST_OFF` for this launch, over what `--owns` names (`owns::with_rust_off`).
- `--no-backend`: there is no backend at the other end (the harness's `rust`, rust/W8.md H1). What
  the core would hand a backend to announce is observed on its side instead: a push is the
  harness's `push`, as the backend's own push would have reached the windows, and every effect
  it would relay to Node's listeners is the harness's `effect`. What it still asks or forwards
  goes out as a backend line as before, for the harness to refuse by name. A `closeRequested` is
  the core's to decide (`core::quit`, rust/W8.md D1): `decided` comes back from the host, the
  question is the host's `call` of `askQuestion`, and the quit is its `perform` of `quit`, on which
  the harness closes the host's input as the shell closes a backend's.

Its stdin and stdout carry two kinds of line, one JSON object each. The backend's lines (the
"Backend → shell" section) go in verbatim, and its lines to the backend ("Shell → backend") come
out verbatim; the harness relays both between the host and an in-process `startMain`. Beside them
are the harness's own lines, `{ "t": "harness", "op": … }`:

```jsonc
// harness → host
{ "t": "harness", "op": "hello", "hello": { …ShellHello } } // first line; sent on with rustOwns
{ "t": "harness", "op": "invoke", "id": 1, "window": "main", "channel": "…", "payload": … } // payload absent = undefined
{ "t": "harness", "op": "reply", "id": 3, "value": null }   // answers a `call` below (or "error")
{ "t": "harness", "op": "called", "method": "openUserInterface", "args": {} } // a Platform call the harness answered itself
{ "t": "harness", "op": "event", "event": { "name": "wake" } } // a shell event: wake, state, closeRequested, notificationClicked
                                                            // (--no-backend: a wake and the network are the core's supervisor's,
                                                            //  core.supervisor.noteWake / .online, as the Node-free shell's are)
{ "t": "harness", "op": "time", "now": 1793610001000 }     // virtual wall time moves to `now`; nothing fires yet
{ "t": "harness", "op": "sleep", "ms": 7200000 }           // the machine slept: wall time jumps, timers do not
{ "t": "harness", "op": "quiet", "id": 9 }                 // fires timers due now, then asks the core
{ "t": "harness", "op": "stop", "id": 2 }                  // --no-backend: `RunningMain.stop()`, the core's (core.quit.stop)

// host → harness
{ "t": "harness", "op": "result", "id": 1, "result": { "ok": true, "data": … } }
{ "t": "harness", "op": "push", "channel": "push:items:changed", "payload": … } // to every window
{ "t": "harness", "op": "call", "id": 3, "method": "notify", "args": { … } }    // a Platform call
{ "t": "harness", "op": "perform", "method": "setBadgeCount", "args": { "count": 1 } } // one the core made: nothing is read back
{ "t": "harness", "op": "decided", "id": 9, "prevented": false }
{ "t": "harness", "op": "stopped", "id": 2 }               // the `stop` above has: the services and the supervisor shut down
{ "t": "harness", "op": "effect", "effect": { "kind": "stateChanged", "promptly": false } } // the core's own nudge, observed
{ "t": "harness", "op": "quiet", "id": 9, "busy": 0, "calls": 1, "pending": 1, "fired": 0,
  "activity": 41, "nextDue": 1793610060000 }
```

`effect` is a nudge the core made of its own supervisor from outside its loop (a channel's
handler, the job scheduler, the runtime manager, the trial loop: `Bus::state_changed`), which is
told to no backend once the core owns `core`; and, with `--no-backend`, every other effect the core
would have relayed to the backend (`ShellEffectSchema`'s vocabulary), with `push` carrying the
pushes the backend would have emitted. The harness observes it as the `stateChanged` effect
the backend's handlers made, in order with the lines around it, so it is observed the same way with
or without a Node backend (rust/W7D.md, F1). A backend's own nudge is observed where it is made.

The quiescence answer comes after every line sent before the query has been taken, and after
whatever those lines or the fired timers woke on the actor has run as far as it can without
waiting. `busy` counts work a subsystem holds (`Core::busy`), and the core is not quiet while it is
above zero. `calls` counts `core.*` calls not yet answered, which may be waiting on a timer and so
are not work. `pending` counts the invokes and calls the host is still answering. `activity`
changes whenever the host or the core did anything, but not when a query is answered. `nextDue` is
the virtual wall time of the core's next timer, or `null`.

The harness advances time timer by timer, to whichever side's timer is due first. It sends `time`
before moving Node's fake timers, so a call the backend makes from a timer reads the same time on
both sides. The host's timers due at that instant then fire at the `quiet` that follows.

## The renderer's side

The shell gives each window a `window.eo` before any page script runs, with the shape the Electron
preload had (`apps/desktop/src/preload/index.d.ts`): `ipc.invoke(channel, payload)` resolves with the
`IpcResult`, and `ipc.subscribe(channel, callback)` receives the payloads pushed on
`push:<channel>`. The renderer therefore takes its desktop path (`renderer/src/ipc/bridge.ts`,
`machineAvailable: true`) and shows exactly what the Electron app shows.

The shell itself pushes `push:window:changed` (`{}`) to every window when the main window enters
or leaves full screen, as Electron's platform does from `enter-full-screen`/`leave-full-screen`,
and sends the `state` event that says so first, so a `window:state` the push prompts is answered
from it. The backend does not push it.

## The keychain

Electron's `safeStorage` is Chromium's os_crypt. The backend implements its formats
(`apps/desktop/src/main/secrets/osCrypt.ts`); the shell only finds the key:

- **linux:** `v10` is AES-128-CBC with PBKDF2-HMAC-SHA1(`"peanuts"`, `"saltysalt"`, 1 iteration,
  16 bytes) and an IV of 16 spaces: the `basic_text` backend. `v11` is the same with the password
  libsecret (or KWallet) keeps for the app, when one exists. New secrets are written as `v11` when
  there is a `v11` key, `v10` otherwise, as Chromium does.
- **darwin:** `v10` is AES-128-CBC with PBKDF2-HMAC-SHA1(the Keychain password of
  `"EO Safe Storage"`, `"saltysalt"`, 1003 iterations, 16 bytes) and an IV of 16 spaces.
- **win32:** `v10` is AES-256-GCM with a 12-byte nonce after the prefix and the 16-byte tag at the
  end; the key is `os_crypt.encrypted_key` in `<userData>/Local State`, base64, without its
  `DPAPI` prefix, passed through `CryptUnprotectData`.
