# Moving the core to Rust

This is the plan for phase 3's hardest part (`rust/MIGRATION.md`). It covers the state the TypeScript backend keeps in memory: the engine, the supervisor, the providers, the process trees, the runtimes, the MCP host, the timers and the organisation's record. At the end of it the Tauri shell runs without the Node backend. Node is still started for one thing, the module host (`modules/moduleHost.mjs`), and nothing a person sees or does has changed.

All paths below are under `apps/desktop/src/main/` unless they start with `apps/`, `packages/` or `rust/`. Line numbers are those of commit `f1def15` on branch `claude/sharp-shannon-t6f59c`. An uncommitted change in the working tree at the time of writing, the Rust MCP supervisor, adds 4 lines near the top of `startMain.ts`, so `startMain.ts` references past line 133 read 4 higher there.

---

## 0. Where it starts

- **Channels.** `ipc/handlers.ts` registers 343 channels. Of these, 106 are answered in Rust, counted from the `CHANNELS`/`WRITES` constants in `apps/shell/src/ported/*.rs`, with `registry.rs`'s `CORE_ENTRY_RULE_KINDS` left out. That leaves 237 with the backend (`pipelineSteps:list` was being ported in the uncommitted working tree at the time of writing, which would make it 107 and 236). MIGRATION.md still says "6 channels" in one place; that figure is out of date. The 237 sort by what keeps them there (using the first match in each handler's registration body):

  | Held by | n | Channels |
  |---|---|---|
  | the engine (`engine` named in the handler) | 51 | `items:move/decide/hold/resume/delete`, `comments:post`, `runs:cancel`, `engine:pause/resume/status`, `assist:send/stop/prewarm/answer/approve/apply*/publish*/clear/remove*/suggestionUsed/openUpdateConflict`, `scenario:send/answer/apply/clear`, `work:submitItem/submitPlan`, `memory:consolidateNow/consolidations`, `jobs:runNow/testEvent`, `runtime:install/remove/setEnabled`, `projects:archive/delete/restore`, `agents:archive/delete`, `pipeline:save`, `sections:publish`, `jira:import`, `repositoryIntelligence:setConfig`, `gallery:openFirstItemChat`, `costs:getDaily` |
  | the record (served on the organisation server) | 23 | `record:*` |
  | runtimes and sign-in | 20 | `runtime:status/describe/startSignIn/submitSignInCode/cancelSignIn/signInWithApiKey/removeApiKey/setAutomaticUpdates`, `auth:*`, `planUsage:get`, `providers:capabilities/sandbox`, `sideCalls:smallModels`, `agents:save/setBinding`, `jobs:checks`, `pipelines:import*`, `pipeline:keepOwnVersion` |
  | the assistant's reads | 14 | `assist:list/open/new/fork/draft/card/proposal/...`, `scenario:open` |
  | network or file system | 28 | `jira:*`, `jiraConnections:*`, `mcp:*`, `repositoryIntelligence:*`, `worktrees:*`, `forge:detect`, `connectors:connectOAuth` |
  | window and platform | 21 | `canvas:*`, `view:*`, `updates:*`, `attachments:open/pick/save`, `dialog:pickDirectory`, ... |
  | modules | 6 | `modules:list/save/readiness`, `moduleTests:*` |
  | the rest: database-only, waiting for the database to move (PORTING.md) | 74 | `settings:get/set`, `memory:add/edit/...`, `people:*`, `policy:*`, `gallery:*`, ... |

- **Size.** The backend has 202k lines of non-test TypeScript. The parts this plan moves:

  | Part | Lines | Part | Lines |
  |---|---|---|---|
  | `supervisor/` | 21,264 (`runSupervisor.ts` 13,193) | `roles/` | 13,389 |
  | `providers/` | 15,828 | `mcpHost/` | 12,093 |
  | `record/` | 9,027 | `modules/` (TS) | 6,872 (+ `moduleHost.mjs`, 4,760, which stays) |
  | `memory/` | 5,237 | `jobs/` + `schedule/` | 4,330 |
  | `trials/` | 2,475 | `agentAttachments/` | 2,477 |
  | `process/` | 2,163 | `runtimes/` | 2,083 |
  | `packs/developer/` | 22,129 | `engine.ts` | 1,357 |
  | `db/repos/` | 25,503 | `ipc/` | 27,499 |

- **What already exists in Rust.** There are 102 gated pure units. Crates such as `desktop-supervisor-rs`, `desktop-record-rs`, `desktop-runtimes-rs`, `desktop-mcphost-rs` and `desktop-schedule-rs` hold the pure exports of those directories. Natively, as well as through WebAssembly, there are:
  - `rust/claude-agent-sdk`, which the Electron app already runs through `eo-claude-bridge`;
  - `rust/eo-mcp-server`, the `eo` server;
  - the shell's `Store`/`Writer` (`apps/shell/src/ported/store.rs`, `write.rs`);
  - the effect relay (`ipc/shellEffects.ts`), the `ask` path (`ipc/shellAnswers.ts`) and the shell's `monitor.rs`, which detects online status and wake.
- **The end state.** `apps/shell` hosts:
  - `eo-core`, a single-threaded actor that owns the database connection and every piece of state in §1;
  - `eo-process`, process trees;
  - `eo-providers`, the two adapters;
  - `eo-mcp-host`;
  - `eo-pack-developer`.

  The router answers every channel itself. `out/shell/index.js` is no longer started. Node runs only as `node moduleHost.mjs`, one child per module run, spawned by `eo-core`'s module launcher with the fd 3/4/6 protocol of `modules/runModule.ts`. Decision 3 in MIGRATION.md still applies: the Node used here is either shipped with the app or the person's own.

## Rules that make this tractable

These hold for every wave. The risks in §4 are each held by one of them, or by the harness in §3.

1. **One owner per subsystem per launch.**
   - The shell decides which subsystems Rust owns and puts the list in the link's first line, `hello.rustOwns: string[]`. Neither side can disagree with it, because neither side decides it.
   - Ownership never changes while the app runs.
   - The kill switches are `EO_RUST=off`, `EO_RUST_OFF=<subsystem>,…` and a `<userData>/rust-off` file. The file is there so support can roll back a person who cannot set environment variables. All three are read by the shell, which then leaves the subsystem out of `rustOwns`.
   - Electron's and the server's `Platform` always answer an empty set.
2. **All in-memory state is scoped to one launch.** Every row in §1 is either rebuilt from the database at start or is fine to lose at a restart. The TypeScript already depends on this: reconciliation (ARCHITECTURE.md §6.3), the notifier priming itself on its first pass, launch-scoped leases and plan-limit blocks.
   - So a change of owner happens at a launch, and no state has to cross from one process to the other.
   - A rollback is a relaunch with the kill switch set.
   - Each row in §1 has a column that says what is lost on a restart. Anything that cannot be lost has to be in the database before its wave ships.
3. **The core is one actor on one thread.**
   - It runs on a `current_thread` tokio runtime with a `LocalSet`. State is held in `RefCell`s, and SQLite is called synchronously on that thread, as better-sqlite3 is.
   - Node's run-to-completion is what the TypeScript's atomic sections rely on. One example is "From the last ask to the event, nothing is awaited" (`runSupervisor.ts:3080`). The actor keeps that guarantee.
   - Two lints are `deny`: `clippy::await_holding_refcell_ref` and `clippy::await_holding_lock`. They are how that guarantee is checked.
   - Network, process I/O and timers are `async`. Nothing that touches state runs on `tokio::spawn` (multi-thread); only `spawn_local` is used.
4. **Announcements cross the link in both directions, in one vocabulary.**
   - The `ShellEffectSchema` effects (`ipc/shellEffects.ts:24`) already flow shell → backend.
   - The new direction is backend → shell, `{ "t": "effect", "effect": … }`. Whenever any subsystem is Rust-owned, it is fed by the existing `observeShellEffects` (`ipc/shellEffects.ts:107`).
   - Requests from Node to a Rust-owned subsystem reuse `call`/`reply` with methods named `core.<subsystem>.<fn>`.
   - Facts that Node still owns stay on `ask`.
   - Every effect kind that is added is a lead's change to `shellEffects.ts`, as PORTING.md says.
5. **The clock and ids are injected.**
   - `Clock` gives wall time, the equivalent of `Date.now()`. Every silence, backoff and wake calculation uses it, as the TypeScript uses `Date.now()`. Scheduling uses tokio timers, which are monotonic, like libuv's.
   - `Ids` gives UUIDv7.
   - On the TypeScript side, every id already comes from `@eo/core`'s `uuidv7`: 73 import sites and one seam.
6. **Text counts as behaviour.** Every engine comment, refusal, prompt and validation message must be byte-identical. That is because a validation error is sent to the agent on stdin (§6.1, "re-prompted with the validation errors"), and a comment is the item's thread. Use the gated pure crates as native dependencies, and do not rewrite them.

---

## 1. Inventory of in-memory state

Each table below has these columns:

- **Where**: the file and line.
- **Kind**: the type of state.
- **R/W**: who reads it and who writes it.
- **Surface**: the channels, pushes and effects that depend on it.
- **Lost on restart?**: what happens to it at a relaunch (rule 2).

### 1.1 The composition root (`engine.ts`, `startMain.ts`) and process-wide registries

| State | Where | Kind | R/W | Surface | Lost on restart? |
|---|---|---|---|---|---|
| Installed registry (packs folded) | `registry.ts:47` `current`; set `engine.ts:296` | module `let` | W: `createEngine`. R: result validation, IPC reads | every read that names roles/actions | rebuilt from packs |
| Compiled output schemas | `registry.ts:327` `compiled` | Map cache | R/W: validation | agent results | cache |
| Workspace kinds | `workspaceKinds.ts:29`; set `engine.ts:301` | module `let` | IPC column heads ("EO checks") | `pipelines:*` reads | rebuilt |
| Dispatch gate, capacity key | `installedGate.ts:24`, `:43`; set `engine.ts:305` | module `let` | tick, board explanation | `items:resume`, board | rebuilt |
| Pack connectors | `connectors/declared.ts:21`; set `engine.ts:310` | module `let` | reach list, needs check | `gallery:needs`, steps | rebuilt |
| Pack decision briefs | `ipc/packBriefs.ts:61`; set `engine.ts:313` | module `let` | `items:brief` | `items:brief` | rebuilt |
| Provider cache, one per agent | `engine.ts:683` `providerCache` | Map | W/R: `providerForAgent` (`engine.ts:790`) | every dispatch | rebuilt |
| Side-call provider cache | `engine.ts:632` `built` (in `sideCallsFor`) | Map | side calls | `sideCalls:*`, suggestions | rebuilt |
| Change announcers (150 ms coalesce per item/run) | `engine.ts:339` → `changeAnnouncers.ts`, `coalesce.ts:45` (timers `:61`) | Map + timers | W: supervisor `onItemChanged`/`onRunChanged`, comment listeners `engine.ts:603-614` | pushes `items:changed`, `runs:changed`; `onDomainChange` → notifier | pending pushes lost |
| Module launcher config | `engine.ts:367`; `modules/entryChecks.ts:69` `configured`; `jobs/watch.ts:170` `configured` | module `let` | entry checks, watch checks | job firing, watch intake | rebuilt |
| Effect observers (the recorder) | `startMain.ts:554` | Set | `observeEffects` | recording only | n/a |
| Message answer handlers | `messages/messages.ts:142`; set `startMain.ts:633` | Map | `onMessageAnswered` | the inbox "answer" on a template update | rebuilt |
| Prompts directory | `roles/prompts.ts:43` | module `let` | prompt reads | every dispatch | rebuilt |
| IPC handler registry | `ipc/registry.ts:43` `registrations` | Map | `dispatchIpc` (also the MCP host's way in) | all channels | rebuilt; becomes the Router |
| Push emitter | `ipc/push.ts:4` `emitter` (EventEmitter); `onPush` users `startMain.ts:270`, `ipc/assistDeltas.ts:186` | emitter | every `emitPush` | every push | n/a |
| Data-directory lock | `server/dataDirectoryLock.ts:137` `ours` | Set | start/stop | — | released |
| Shutdown coordinator | `shutdownCoordinator.ts:39` `state` | closure `let` | link `closeRequested` → `decided` | quit dialog | n/a |
| `stopping`, keychain loops | `startMain.ts:853`, `:855` | closure | `stopBackgroundServices` | — | n/a |

### 1.2 The supervisor: closure state of `createRunSupervisor` (`supervisor/runSupervisor.ts:2070`)

This is the state that has to move as one piece. Everything below shares one accounting of slots and one item lock, so moving part of it to another process would break invariant 10.

| State | Where | Kind | R/W | Surface | Lost on restart? |
|---|---|---|---|---|---|
| `record` (local or device record) | `:2147` | object | tick, every transition and comment | all | rebuilt |
| `heldLeases` | `:2156` | Map item→lease | dispatch, `renewClaims`, slot counts | org: `record:renew/release` | lease expiry covers it (§17.4) |
| `drivenRuns` | `:2170` | Map run→item | extraction slots (`slotsOfFinishingRuns` `:2180`) | concurrency | yes, by design |
| `sideCallSlots`, `sideCaller` | `:2222`, `:2228` → `sideCalls/slots.ts:54` (queue, `held`, poll timer `:111`); `sideCalls/sideCall.ts:268` `live` | queue + timer + Set | side calls, tick `reservedSlots` | interpretations, suggestions, memory | in-flight calls abort |
| `memoryConsolidator` | `:2252` → `memory/consolidator.ts:427` queue, `:429` sequences, interval `:1279`, `soon` `:1246`, move listener `:1285` | Maps + timers + listener | tick, `consolidateMemoryNow` | `memory:consolidateNow/consolidations`, push `memory:changed` | `closeAbandonedConsolidations` at start |
| `coreKinds` | `:2428` | Map | workspace resolution | — | rebuilt |
| `liveTurns` | `:2802` | Map run→turn | **agent write bridge** (`handleAgentWrite`) | every `eo` tool write | yes; a late write is refused |
| `suggestedReplies` | `:2804` → `supervisor/suggestedReplies.ts:78` `asked` (WeakMap), `:80` readers, `:82` made, timer `:106` | Maps + timers | assist turns | push `assist:suggestion`, `assist:suggestionUsed` | shown, never stored |
| `reviewTurns` | `:2912` | Map | learning review writes | — | review restarts |
| `writingReviewNotes`, `reviewNoteFailures`, `unwrittenLookAt`, `writingUnwritten` | `:3089-3094` | Set/Map/`let` | tick | — | recomputed (looked for "at once in a new process") |
| `reviewControllers` | `:3301` | Set | shutdown | — | aborted |
| `quietChatReviews`, `settledChats`, `quietChatLookAt` | `:3706`, `:3712`, `:3718` | Map/`let` | tick, slots | assist chats | recomputed |
| `capturedRuns` | `:4074` | Set | debug capture | `debug:runs` | yes |
| `activeControllers` | `:4515` | Map run→AbortController | cancel, `activeRunCount`, reconcile | `runs:cancel`, `engine:status`, quit dialog | runs reconciled |
| `activeHandoverSyncs` | `:4534` | Map | cancel | `runs:cancel` | yes |
| `activeStreams` | `:4535` | Map run→stream | steering, interrupt | `comments:post` (deliver now), `assist:stop` | yes |
| `activeEventBuffers` | `:4547` | Map run→`RunEventBuffer` (`db/repos/runEventBuffer.ts:41`) | **`run_events.seq` allocated in memory**; steering writes through it | `runs:listEvents`, `runs:progress` | flushed; reconcile |
| `activeRestartIntents` | `:4548` | Map | forced restart | — | yes |
| `forcedCancellationRunIds` | `:4550` | Set | race with finishing backend | `runs:cancel` | yes |
| `inFlight` | `:4551` | Set<Promise> | `waitForIdle`, shutdown | quit | yes |
| `guardTripReasons` | `:4553` | Map | catch path tells guard from cancel | guard comments (inv. 8) | yes |
| `lastKnownThreadIds` | `:4565` | Map | closing a run without a terminal branch | — | the row holds it |
| `itemLock` | `:4570` → `supervisor/itemLock.ts:78` `held` | Map | every path to a process on an item | `items:delete` etc. (`ipc/domainCommands.ts:649`, `ipc/handlers.ts:503`) | yes |
| `adoptedHolds` | `:4583` | Map | reconcile, tick | — | rebuilt by reconcile |
| `rerunsInFlight` | `:4596` | Set | mention reruns | — | yes |
| Timers and listener disposers | `:4598-4603`; armed `:11856` (tick interval), `:11859` (watchdog), wake/sign-in/usage/regression listeners `:11861-11871` | timers | `start`/`stop` | all | rearmed |
| `runActivity` | `:4609` | Map | inactivity guard (silence, open calls, last word, `systemAgent`) | silence escalation | yes; reconcile carries runs on |
| `runSkills` | `:4632` | Map | `skill_loaded` holding | — | yes |
| `lastWakeAt`, `lastWatchdogPassAt`, `debounceTimer` | `:4634-4636` | `let` | wake handling | sleep/wake (§6.5) | yes |
| `tickInFlight`, `rerunRequested` | `:4655-4656` | `let` | `runTickOnce` `:10907` | `runOnce` callers | yes |
| `reconciling` | `:4680` | Promise barrier | **no dispatch before reconcile** (`:10926`) | — | set at start |
| `stopped`, `shuttingDown`, `paused`, `closing` | `:4681`, `:4688`, `:4689`, `:4695` | `let` | pause/close | `engine:pause/resume/status`, quit | `paused` persisted (`engineActivity.ts:11`) |
| `warmedProviders` | `:7370` | Map provider→agent | prewarm, pause, quit | `assist:prewarm` | processes end |
| `runtimeBlocks` | `:11434` | Map runtime→block | dispatch, sign-in lifting | board blocker text, inbox message | messages resolved at start (`:11869`) |
| `limitBlocks` | `:11579` | Map runtime→block | plan limits | same | same |
| Push throttle `lastPushAt` | `:6539` (per stream) | `let` | `runs:progress` throttle | push | yes |
| `device` | `:2301` | object | `offerWork` | `record:work` (server) | rebuilt |

The supervisor's module-level helpers and singletons:

| State | Where | R/W | Surface | Lost on restart? |
|---|---|---|---|---|
| `liveDrafts` (drafts, pending, counters, 16 ms timers) | `supervisor/liveDrafts.ts:84-86`, `:127`; singleton `:181`; wired `engine.ts:363` | stream deltas; read by `ipc/conversationView.ts:38` | push `runs:delta`; `runs:live`, the assistant's view | never stored, by design |
| `checksInFlight` | `supervisor/watches.ts:277` | `markCheckInFlight` (`runSupervisor.ts:9372`, `:9409`); read `watches.ts:340` | the card's "checking now" | yes, by design (comment there) |
| `attachmentQueues` | `supervisor/runAttachments.ts:235` | serialises `attach` per run | `eo` attachment tool | yes |
| `planUsage` store (backends, listeners, order) | `planUsage/store.ts:71-73`; singleton `:196` | W: supervisor `:6671`, side calls `sideCalls/sideCall.ts:469`, poller. R: `planUsage:get`, `limitBlocks` | `planUsage:get` | re-read by the poller |

### 1.3 Providers (`providers/`)

| State | Where | R/W | Surface | Lost on restart? |
|---|---|---|---|---|
| SDK module cache | `claudeSdk.ts:53` `loaded` | `loadClaudeSdk` | — | cache |
| Claude warm query, `turnsStarted`, idle timer | `claude.ts:2785-2786`, `:2789` | prewarm/adopt | `assist:prewarm` | process ends |
| Bridge control requests | `claudeRustSdk.ts:136` `controls` | per query | — | per process |
| Codex learned hook trust | `codex.ts:2516` | per provider | — | relearned |
| Codex prompt-suggestion controllers | `codex.ts:2972` `suggesting` | suggestions | `assist:suggestion` | yes |
| **Codex warm app-server, process-wide** | `codexClient.ts:512` `warmThread`, timer `:552` | prewarm across clients | `assist:prewarm` | process ends |
| Codex turn reader fields | `codexClient.ts:1134` `usageOwed`, `:1471` `compactionItems`, `:1498` `startups` | per turn | usage, compaction | per turn |
| App-server connection | `codexAppServer.ts:104` `pending`, `:105` `listeners` | JSON-RPC | — | per process |
| **Codex homes in use** | `codexHome.ts:162` `homesInUse`, `:716` `retiringNow` | spawn/exit; **read by the sweep** `engine.ts:1342` | — | sweep at start |
| Small-model list cache | `smallModels.ts:137` | side calls | `sideCalls:smallModels` | cache |
| Fake/scripted provider state (tests, demo) | `fake.ts:142`, `scripted.ts:25-26` | tests, e2e | — | n/a |

### 1.4 Process trees (`process/`)

| State | Where | R/W | Surface | Lost on restart? |
|---|---|---|---|---|
| Live trees (the quit path) | `processTree.ts:294` `live`, `:295` `exitHooked`, exit backstop `:727-729` (`process.once("exit")`) | every tree | quit (`quitEndsAgentTrees`) | trees must end with the process |
| A tree's known descendants and poll timer | `processTree.ts:343` `known`, `:387` | per tree | cancel, timeout | per tree |
| Run scopes (systemd) | `runScope.ts:107` `current`, `:272` `probes`, `:292` `watches`, sampler `:490`, expiry `:565` | `launchInRunScope`, `outOfMemory` | out-of-memory stop (EO-738) | re-probed |
| cgroup availability | `cgroupContainment.ts:36` `unavailable` | `contain` | log line | re-probed |
| Login shell PATH | `searchPath.ts:171-172` | every spawn's PATH | — | re-resolved |
| Per-command timers | `runCommand.ts:83`, `:96`; `endProcess.ts:69` | git etc. | — | n/a |

### 1.5 Runtimes (`runtimes/`, `ipc/runtimeCommands.ts`)

| State | Where | R/W | Surface | Lost on restart? |
|---|---|---|---|---|
| Auth probe answers, in-flight probes, generations | `runtimes/auth.ts:321`, `:322`, `:335`; `defaultRunner` `:116` | W: probes, `invalidateRuntimeAuth` (also from the supervisor `runSupervisor.ts:7310`, `:11527`). R: dispatch preflight, side calls (`providers/sideCallProviders.ts:56`), `runtime:status` | `runtime:status/describe`, dispatch | cache |
| Auth invalidation listeners | `runtimes/auth.ts:458` → `startMain.ts:276` | push `runtime:changed` | push | n/a |
| Sign-in sessions (child CLI) | `runtimes/signIn.ts:321` `sessions`, `:309` spawner, URL/code timers `:444`, `:466` | `runtime:startSignIn/submitSignInCode/cancelSignIn` | those channels | the child is killed |
| Signed-in listeners | `runtimes/signedIn.ts:20` → supervisor (`onRuntimeSignedIn`, lifts `runtimeBlocks`) | sign-in completion | blocks lift | n/a |
| Install/update in flight | `ipc/runtimeCommands.ts:76` `updates`, `:77` `inFlight` | `runtime:install`, reconciliation `:709` (`startMain.ts:282`) | `runtime:*`, `config:changed` | the install restarts |

### 1.6 MCP host (`mcpHost/`, `mcp/`)

| State | Where | R/W | Surface | Lost on restart? |
|---|---|---|---|---|
| Outside-client host: listener, protocol, problem, reconcile queue | `mcpHost/index.ts:60-62`, `:136` | `reconcile`, `stop` | `mcp:getStatus/setConfig` | rebound |
| Config listeners | `mcpHost/gate.ts:45` | `writeMcpConfig` | `mcp:setConfig` | n/a |
| MCP sessions, `reserved` | `mcpHost/server.ts:532`, `:544`; HTTP server `mcpHost/http.ts:181`, forced close `:232` | per client | every tool → `dispatchIpc` (`server.ts:273`) | the client reconnects |
| Admin host: leases (token→owner), agents, directories | `mcpHost/admin.ts:183`, `:189`, `:191` (listener `:173`) | W: per system-agent turn (`adminMcp`, `startMain.ts` engine options). R: auth | the `eo_admin` grant (inv. 11) | tokens die with the process |
| Agent write bridge HMAC secret and server | `mcp/writeBridge.ts:64-66` | tokens per turn; handler `engine.handleAgentWrite` (`startMain.ts:1002`) | every `eo` write tool | tokens die with the process |
| Chosen `eo` server binary | `mcp/serviceConfig.ts:155` | both adapters | — | rechosen |

### 1.7 Jobs, schedules, watches, modules

| State | Where | R/W | Surface | Lost on restart? |
|---|---|---|---|---|
| Job scheduler loop | `jobs/scheduler.ts` `startJobScheduler` → `schedule/interval.ts:65-67` (`running`, `stopped`, `timer`) | minute sweep, webhook release | `jobs:*` reads | catch-up at launch (§9.3) |
| Watch intake loop and its kick | `jobs/watch.ts:596` `kick`, `startWatchIntake` `pending` `:609` | `resumeWatch` `:589` → `kickWatchIntake` `:599` | `jobs:pause`/resume (ported in `jobs.rs`) | yes |
| Time-zone formatters | `schedule/timeZone.ts:36` | cron | — | cache |
| Module runs: child, watchdog/grace timers | `modules/runModule.ts:665-668` (spawn), `:1304-1327`; `modules/runModuleTests.ts:151-167` (also `process.once("exit")` `:167`) | module steps, entry checks, watch checks, `moduleTests:run` | those | the child is killed |

### 1.8 The record and organisation mode (`record/`, `managed/`, `policy/`)

| State | Where | R/W | Surface | Lost on restart? |
|---|---|---|---|---|
| Local record per db | `record/localRecord.ts:449` `records` | `recordFor` | — | rebuilt |
| Replica predicates | `db/recordRole.ts:61-62` (set by `deviceRecord.ts:327`) | `isReplica` (also the shell's `ask`, `ipc/shellAnswers.ts`) | section locks, every write's routing | rebuilt |
| Outbound queue subscriptions | `record/outbound.ts:116-199` (9 listeners on `db/*Events.ts`) | every write announcement → `enqueueCommand` | org sync | **the queue is a table; the subscription must hear every writer** |
| Drain serialisation, device id | `record/deviceRecord.ts:363` `draining`, `:189` | `sync` (called **from the tick**, `runSupervisor.ts:10947`), `flush` | `sync:status`, `items:changed`, `config:changed`, `runs:progress` | cursors are settings |
| Push client (SSE from the server) | `managed/pushClient.ts:100-116` | `startPushes` `startMain.ts:665` | prompts a sync | reconnects with `lastEventId` |
| Policy sync rate limit | `policy/sync.ts:296` `last` | on sync | `config:changed` | yes |
| Org server push stream (server build) | `server/pushStream.ts:82` clients, heartbeat `:125` | server only | browser clients | n/a |

### 1.9 Write announcement buses (`db/*Events.ts`)

Each bus is a `WeakMap<Db, Set<listener>>`. Each is fired after its write commits, and each is muted by `withEventsHeld` (`db/heldEvents.ts:7`). The listeners are why a write is not just a row.

| Bus | Where | Listeners today |
|---|---|---|
| comment posted / removed / pinned / mention settled | `db/commentEvents.ts:38`, `:39`, `:109`, `:193` | engine announcers `engine.ts:603-614`; suggested-reply drop `engine.ts:608`; outbound `record/outbound.ts:121-134`; trial loop `trials/loop.ts:93`; shell recorder `ipc/shellEffects.ts:109-112` |
| transition applied | `db/transitionEvents.ts:57` | outbound `:116`; trial loop `trials/loop.ts:92`; consolidator `memory/consolidator.ts:1285`; dependency regressions `supervisor/dependencyGates.ts:40` |
| assignment asked | `db/assignmentEvents.ts:27` | outbound `:157`; recorder |
| version move asked | `db/versionMoveEvents.ts:24` | outbound `:165`; recorder |
| watch written | `db/watchEvents.ts:19` | outbound `:179` |
| side call recorded | `db/sideCallEvents.ts:20` | outbound `:190` |
| item attachments changed | `db/itemAttachmentEvents.ts:18` | outbound `:199` |
| held | `db/heldEvents.ts:7` | every `notify…` |
| trial loop deps | `trials/loop.ts:102` `installed` | writes deep in a reply's posting |

### 1.10 IPC-side memory

| State | Where | Surface | Lost on restart? |
|---|---|---|---|
| Current view | `ipc/currentView.ts:103` `published` | `view:publish`, `view:current`; read by `ipc/assistCommands.ts` | yes, by design |
| Canvas tabs | `ipc/canvasWindow.ts:30` `carried`, `:33` `restoring` | `canvas:*`, push `canvas:changed` | yes |
| Live run events per run | `ipc/conversationView.ts:515` | the assistant's view, `runs:live` | yes |
| Finished turn lines | `ipc/conversationView.ts:639` | the assistant's view | cache |
| Assist delta snapshots and sequences | `ipc/assistDeltas.ts:78` (watch `:185`, wired `startMain.ts:937`) | push `assist:delta` | a `resync` delta |
| Cards being pressed | `ipc/assistCommands.ts:2368` `pressing` | `assist:applyCard` | yes |
| Repository index jobs in flight | `ipc/repositoryIntelligenceCommands.ts:255` | `repositoryIntelligence:*` | interrupted-row recovery |
| Jira pull kick | `packs/developer/jira/pullSchedule.ts:58`, `lastPullAt` `:103` | `jira:pull` | yes |
| Inbox notifier: `announced`, `primed`, coalesce | `notifications.ts:91-92`, `:142` | native notification, badge, push `navigate` | primes on its first pass |
| Updater status | `updater.ts:216-218`, interval `:360` | `updates:*` | yes |

### 1.11 The loops `startMain` starts

| Loop | Started | Stopped by | Reads the keychain |
|---|---|---|---|
| inbox notifier | `startMain.ts:236` | — | no |
| managed runtime reconciliation | `:282` | — | no |
| admin MCP host | `:317`, `:996` | `:870` | no |
| device record (outbound queue, replica) | `:410` | `record.stop()` | yes (device token) |
| engine (tick, watchdog, consolidator) | `:550`, `engine.start()` `:1041` | `engine.shutdown()` | yes |
| push client | `:665`, `:1043` | `pushes.stop()` | yes |
| outbox drain | `:712`, `:1044` | keychain loops | yes |
| archive sweep, message sweep | `:723`, `:726` | `:860-861` | no |
| job scheduler | `:733` | `:862` | no |
| watch intake | `:744`, `:1044` | keychain loops | yes |
| plan usage reads | `:758`, `:1044` | keychain loops | yes |
| Jira pull | `:772`, `:1044` | keychain loops | yes |
| trial loop | `:783` | `:863` | no |
| MCP host | `:798`, `:980` | `:867` | yes |
| updater | `:819` | `:864` | no |
| assist deltas | `:937` | `stopAssistDeltas` | no |
| agent write bridge | `:1002` | `stop()` | no |

The ordering rule of `startMain.ts:1033` (EO-793) applies here: nothing reads the keychain before the window has loaded. That rule holds for the Rust loops too, because the shell owns the window and the keychain.

---

## 2. Dependency order

```
W0 foundations ─┬─ W1 jobs + watch + module launcher
                ├─ W2 outbound/housekeeping loops + notifier + view
                ├─ W3 runtimes ──────────────┐
                ├─ W4 MCP host ──────────────┤
                └─ W5 pack run-time surface ─┤
                                             W6 providers (behind a bridge) ── W7 the core ── W8 the rest, lift
```

**What can move first, and why.** A subsystem can move ahead of the engine if it meets three conditions:

1. Its state is not shared with the supervisor's slot accounting.
2. What it writes reaches the engine only through the database and a `stateChanged` nudge.
3. What it needs from the engine is a request and an answer, not a synchronous read inside the tick.

Jobs, watch intake, the sweeps, the outbox, Jira, the notifier, the runtime manager and the MCP host all meet those conditions.

**What must move together.** The rest is W7. All of it shares one item lock (`itemLock`), one accounting of slots (`heldLeases`, `drivenRuns`, `sideCallSlots`, `quietChatReviews`, which are counted together by `slotsOfFinishingRuns` `:2180` and the tick's `reservedSlots`), one allocator of `run_events.seq` (`activeEventBuffers`), and one `liveTurns` behind the write bridge:

- the engine and supervisor;
- side calls, memory consolidation and extraction;
- learning and quiet-chat reviews;
- the trial loop;
- the assistant's turns and suggested replies;
- live drafts;
- the device record (its `sync` is called from the tick, `:10947`);
- the agent write bridge;
- the plan-usage store.

Splitting any of these across processes would let two runs start under concurrency 1, or let two writers hand out the same `seq`. The providers can move one step earlier only because the `AgentProvider` interface (`packages/core/src/agent-provider.ts:1569-1627`) is a stream with few callbacks. It can therefore cross a process boundary as eo-claude-bridge already does one level lower.

**A rule for every mixed step.** In Node, a read followed by a write was atomic because the code is synchronous and single-threaded. Across two processes it is not.

- Every pair in which a Node write and a Rust loop both read and then write the same rows must do the whole read-and-write in one `BEGIN IMMEDIATE` transaction on the Rust side.
- The Node side must already be inside `db.transaction`, or must be moved there in the same change.
- Each wave below names its pairs.

The table below covers each wave. **State** is what moves. **Link while mixed** lists the link messages needed while Node still owns everything else. **TS stops owning it** names the switch, where `rust` stands for `platform.rustOwns`. **Rollback** names the kill switch.

| Wave | State | Link while mixed | TS stops owning it | Rollback |
|---|---|---|---|---|
| **W0 Foundations** | none moves. Builds `eo-core` (actor, `Clock`, `Ids`, the Rust write-announcement bus with `events_held`, push emitter), `eo-store` (repo functions; moves the inline SQL out of `ported/*.rs`), `eo-process` (a port of `process/**`), and the harness (§3) | `hello.rustOwns`; backend→shell `effect`; `call core.*` dispatch on the shell side | `startMain` reads `platform.rustOwns` (a new optional `Platform` field; `platform/shell.ts` fills it from `hello`) | nothing to roll back |
| **W1 Jobs, watch intake, module launcher** | §1.7: the scheduler loop, the watch loop and kick; a Rust `ModuleHostLauncher` that spawns `node moduleHost.mjs` (fd 3 events, fd 4 result, fd 6 item reads answered by `eo-store`), entry checks, watch checks. Two launchers coexist: the TS supervisor's module steps keep the TS one until W7 | shell→backend `effect stateChanged` for `onFiled` (`startMain.ts:747-750`); `commentPosted` for module comments; pushes over `pushed`. backend→shell `call core.jobs.kickWatch` (from `resumeWatch`, `jobs/watch.ts:589`) | `startMain.ts:733` and `:744` skip when `rust.has("jobs")`; `kickWatchIntake` calls the link | `EO_RUST_OFF=jobs`. Pairs: `jobs:runNow`/`jobs:testEvent` vs the sweep (`recordOccurrence`); webhook holds vs release |
| **W2 Outbound and housekeeping** | outbox drain (`outbox/`), Jira pull and sender (`packs/developer/jira`), archive sweep, message sweep, inbox notifier (§1.10), current view and canvas tabs (window state belongs to the shell), updater (`tauri-plugin-updater`, phase 4) | The notifier refreshes on every `items:changed`/`runs:changed`/`messages:changed` push the shell relays. This is a superset of `onDomainChange`; refresh is idempotent per comment id, so a notification can come sooner, never twice. Rust→Node: `commentPosted { staysHere }` for comments mirrored from Jira. Node→Rust: `call core.jira.kick` (replacing `pullSchedule.ts:58`). Node asks `ask currentView` for `assistCommands.ts` until W7 | `startMain.ts:236-270`, `:712`, `:723`, `:726`, `:772`, `:819` skip; `view:*`, `canvas:*`, `updates:*` registered in the router | `EO_RUST_OFF=outbound,notifier,view`. Pair: outbox rows vs `jira:outbox` |
| **W3 Runtime manager** | §1.5 entirely: the auth cache, sign-in sessions and their children, installs, reconciliation at launch | Node→Rust `call core.runtimes.auth {provider, executablePath}` (dispatch preflight, `sideCallSignedIn`, the plan-usage poller `startMain.ts:766`); `call core.runtimes.invalidate` (`runSupervisor.ts:7310`, `:11527`). Rust→Node new effect `runtimeSignedIn {runtime}` (feeds `onRuntimeSignedIn`, lifting `runtimeBlocks`); `stateChanged` after install/remove/enable | `startMain.ts:276`, `:282` skip; the `runtime:*` channels go to the router; `runtimes/auth.ts` becomes a link client | `EO_RUST_OFF=runtimes` |
| **W4 MCP host** | §1.6 except the write bridge: the outside-client host and the admin host. A tool call is `router.dispatch`, so a tool whose channel is still in Node is forwarded there. That is why this does not have to wait for the channels | Node→Rust `call core.mcp.adminEndpoint`, `call core.mcp.adminLease {agentId, directory}` / `adminRelease` (replacing `engineOptions.adminMcp`). The admin `refuseCall`/`observeCall` (`startMain.ts:320-321`) are reads and move with the host | `startMain.ts:317`, `:798`, `:980-999` skip; `mcp:*` channels to the router | `EO_RUST_OFF=mcp` |
| **W5 The developer pack's run-time surface** | the async, process-heavy part of the pack: git worktree `prepare`/`attach`/`release`/`artifacts`/`referenceCheckout` (`supervisor/workspaceKind.ts:61-226`), the verifiers, the forge builtins, the repository index. `capacityKeyOf`, `refusesTurn` and the dispatch gate are synchronous inside the tick and stay TS until W7 | Node→Rust `call core.pack.<kind>.<method>`, one per async method, and `call core.pack.builtin.<name>`. Rust→Node: `commentPosted`, `itemAttachmentsChanged` (new). The calls carry their `AbortSignal` as a cancel message | `createEngine`'s `packs` (`startMain.ts:549`) gets a proxy `CodePack` whose async members call the link | `EO_RUST_OFF=pack-developer`. If the link surface grows past these ~12 methods, fold W5 into W7 |
| **W6 Providers behind a bridge** | §1.3, plus `agentAttachments/` (plugin dirs, `config.toml`, `.mcp.json`), plan-usage readers, `sideCallProviders`, `smallModels`. One long-lived `eo-provider-host` child of Node holds every Rust adapter instance. It is one process because `warmThread` and `homesInUse` are process-wide, and the codex-home sweep (`engine.ts:1342`) reads them | the provider-host protocol: `start`/`resume`/`steer`/`interrupt`/`fork`/`prewarm`/`dropWarm`/`sideCall`/`describeSession` → `AgentEvent` lines; callbacks `knows`, `onSkillsSection` as requests back. `call sweepCodexHomes` | `engine.ts:790` `providerForAgent` / `:1077` `buildProvider` return `rustProvider(…)`, presenting the host as `AgentProvider` (as `claudeRustSdk.ts` does for `query()`) | `EO_RUST_PROVIDERS=off`, or `EO_RUST_OFF=provider-claude`/`provider-codex` per backend |
| **W7 The core** | §1.1 (the engine-side rows), §1.2, §1.8 (device side), §1.9, the rest of §1.10, plus `roles/`, `memory/`, `trials/`, `sideCalls/`, the write bridge, the shutdown coordinator, the sync parts of the pack, `scheduler.ts`/`context.ts` from `packages/engine`, and the handlers of the 51 + 14 channels | Rust→Node: `commentPosted`/`Pinned`/`Removed`, `mentionSettled`, `transitionApplied` (new), `watchWritten`/`sideCallRecorded` (only while a Node listener remains). Node→Rust: the same vocabulary for writes Node still makes (`comments:delete` → `commentsRemoved`, `items:addAttachments` → `itemAttachmentsChanged`); `call core.isReplica`/`isProjectReplica`/`sectionLock` (the `ask` reversed); `notifyStateChange` becomes `effect stateChanged`. The shell answers `closeRequested` itself | `startMain.ts:410`, `:550`, `:783`, `:876-912`, `:937`, `:1002`, `:1033-1045` skip when `rust.has("core")`; `registerAllHandlers` gets a `RemoteEngine` with only `notifyStateChange` (as an effect). Every Node handler that names `engine` has moved, so nothing else is needed | `EO_RUST_OFF=core`. Relaunching on TS reconciles runs as after any restart (§6.3) |
| **W8 The rest, then lift** | the 74 database-only channels (they can move now that Rust is the writer the engine listens to), `record:*` and `serveRecord.ts`, `gallery/`, `connectors/`, `modules/pipelineTransfer.ts`, packs' `registerIpc`. Then the shell stops spawning Node (`apps/shell/src/shell.rs:91`) | none at the end | the router answers all 343 | `EO_RUST=off` brings Node back until the TS tree is deleted (MIGRATION.md phase 5) |

Notes on the waves:

- **Where W2 stands.** W2 is done: `notifier`, `view` and `outbound` are in the core and on by default on Linux (`apps/shell/src/core/notifier.rs`, `view/`, `outbound.rs`). Two things went differently from the row above. The notifier is told *when* to read by Node (`core.notifier.refresh`, from a coalescer kept on Node's timers beside the engine's announcements that drive it) rather than refreshing on every relayed push: the pushes are a superset that set the badge more often, and a window on the core's timers closes after Node's timers due at the same instant, so neither matched the recordings; the coalescer moves with its triggers in W7. And Node asks for the snapshot with `call core.view.published` rather than an `ask`, since the snapshot is now the core's. `outbound` holds the two sweeps, the outbox drain with its Jira sender, and the Jira pull with its kick (`core/outbound.rs`, `core/outbound/`), on reqwest 0.13 (HTTP/1.1, rustls with the `ring` provider, the operating system's certificate verifier); Node starts each where it would have started its own (`core.outbound.sweep`, `core.outbound.start`) and sends an attach's kick as `call core.jira.kick`. The pull's files are announced with the new effect `itemAttachmentsChanged` (both directions, `ipc/shellEffects.ts`), and it asks `isReplica` over `ask`. The pair "outbox rows vs `jira:outbox`" is one `BEGIN IMMEDIATE` per drain write in Rust, and `jira:outbox`, `deferPush` and `discardPushesForProject` are each one `db.transaction` in Node. The scenarios `jira-outbox-drain`, `jira-outbox-retry`, `jira-pull-mirrors` and `jira-pull-kick` run against a fake Jira on 127.0.0.1 (`testing/fakeJira.ts`) and match in every configuration. One difference is left and does not hold `outbound` back: the sweeps' launch pass, asked for at the line of `startMain` where the backend's ran, writes the same rows, but its announcements reach the backend's listeners and any window a moment after `startMain`'s synchronous start returns, where the backend's went out inside it and reached nothing outside the backend; no window is open then, and a person sees the same thing.

- **Where W3 stands.** W3 is done: `runtimes` is in the core and on by default on Linux (`apps/shell/src/core/runtimes/`). The router answers all eleven `runtime:*` channels there: the auth cache with its fifteen-second answers, joined probes and generations; the sign-in sessions and their children (spawned with `tokio::process` and `eo-process`'s `ChildProcess`, `windowsHide` included, so nothing here needs `spawn_with_pipes` and Windows is not held back by it); Claude's stored key, through the shell's own os_crypt; and installs, enable, disable and remove, with the reconciliation at launch. The installs fetch over reqwest as `outbound` does, verify the registry's sha512/384/256 integrity with `sha2` before anything is written, and unpack with a gzip decoder of the core's own (`runtimes/inflate.rs`: stored, fixed and dynamic blocks, the CRC and length checked, zlib's words for what it refuses), since the shell carries no compression crate; the tar reader is `tar.ts`'s, and `isSafeEntryPath` is the gated `desktop-runtimes-rs`. Node reaches the cache with `core.runtimes.auth` (the dispatch preflight and the Codex home preflight, through `runtimeAuth`) and `core.runtimes.cached` (`sideCallSignedIn`, whose own probe stays its own so its signal can end it), its own status reads with `core.runtimes.status` (the plan-usage reads, `signedInBackends`, `backendAuthKinds`), and the supervisor's two invalidations with `core.runtimes.invalidate`; `runtimes/auth.ts` is the link client (`useRuntimesCore`). Two things went differently from the row above. Whoever causes an invalidation announces it: the core pushes `runtime:changed` for what it does (a sign-in started, finished or abandoned, a key stored or removed, an install), and the backend keeps its `onRuntimeAuthInvalidated` push (`startMain.ts:276` is not skipped) for the supervisor's, at the moment its synchronous code made it — a push the core sent back would land after the `messages:changed` and the note the same code sends, where the TypeScript sent it before them. And the sign-in the CLI says worked crosses as the new effect `runtimeSignedIn {runtime}` (`ipc/shellEffects.ts`, both directions, observed by the harness), which the backend applies with `tellRuntimeSignedIn`, the listeners alone, since the core has already forgotten and announced. The scenarios `runtime-sign-in-lifts-block`, `runtime-signed-out-mid-run` and `runtime-install-enable-remove` (a fake npm registry on 127.0.0.1, `testing/fakeRegistry.ts`, served to the core with `--npm-registry`; the fake CLIs' `auth login`, `login` and signed-out probes) and `ported-runtimes.json` match in every configuration. Two differences are left, and neither is visible to a person. The launch reconciliation's announcements before its first request (the start of an update, and all of it for a copy already current) are not sent: the TypeScript made them inside `startMain`'s synchronous start, before any window or the link's push relay could hear a push. And a sign-in child the core spawns does not inherit `CLAUDE_AGENT_SDK_VERSION`, which the TypeScript Claude Agent SDK writes into its own process's environment on its first query; the Rust bridge production runs does not, and the harness (which runs the TypeScript SDK) leaves that variable out of what it observes of a sign-in's child.

- **Where W4 stands.** W4 is done: `mcp` is in the core and on by default on Linux (`apps/shell/src/core/mcp/`). Both MCP hosts are the core's: the loopback listener (`http.rs`, Node's `http` server as `startListener` configures it: `maxConnections`, the header and request timeouts, keep-alive, `Expect: 100-continue`, chunked bodies, the two-second forced close), the protocol host (`session.rs`: the listener's refusals, the sessions with their `reserved` slots, the cap and the idle eviction, the transport's validation and server-sent events and the protocol's JSON-RPC, each in the MCP SDK 1.32.2's words and JSON key order, zod's issues included where a request's params are of the wrong type), the gate and its settings, the token under `<userData>/mcp` with the keychain `hello` names, the reconcile queue and its `problem`, and the administrative host with its leases, agents and directories. The router answers `mcp:getStatus`, `mcp:setConfig` and `mcp:regenerateToken`; the backend starts the external host with `core.mcp.reconcile` where `startMain` reconciled its own, and asks `core.mcp.adminEndpoint` where it started the admin host (`startMain.ts`'s `mcpInRust`, `mcpHost/remote.ts`). What a client reads before a tool runs (`initialize`, `tools/list`, `prompts/*`) is served from `catalog.json`, which `mcpHost/catalogData.ts` writes out of `TOOLS`, `GUIDES` and the instructions and `catalogData.test.ts` holds byte for byte. Five things went differently from the row above. (1) A tool's run is not ported: `catalog.ts`'s 153 runs and `server.ts`'s layers under them (the narrowing split, key resolution, the legacy shape, the budget cut) parse with the contract's zod schemas, whose defaults, transforms and wording reach the client, so the core hands each `tools/call` to the backend (`ask mcpTool`, `remoteToolAnswer`), which answers it with the same `answerToolCall` and the SDK's `CallToolResultSchema`; every channel the tool reaches still goes through the router (`core.mcp.dispatch`): answered in Rust when ported and carrying none of the door's stamps (the ported handlers take `actingAgentId`, `pathsFrom` and `actingMcpClient` off, as a window's door must), by the backend's registry otherwise. (2) So the admin host's `refuseCall`/`observeCall` stay with the run in the backend: `observeCall` writes a conversation's spec (`recordScenarioApprovalWithdrawal`), which the host's lifted invariant forbids it, and both read run state the backend holds; and so does `recordToolCall`, `aliasUse.ts`'s note of which names a client calls. (3) `core.mcp.adminLease` carries the bearer, `{token, agentId?, directory?}`: both adapters ask for a lease synchronously (`options.admin?.(cwd)` in `providers/claude.ts` and `codex.ts`, W6's to make asynchronous), so the backend draws it as `newToken()` does and tells the core before the adapter spawns the CLI that presents it; lines are taken in order, so the lease is in place before the CLI's first request, and the core answers no bearer a lease does not name. The grant check stays where dispatch makes it (`adminDispatchFor`), the only caller. (4) `mcp:detectClients` and `mcp:registerWith` stay in the backend, which runs the clients' CLIs (`clients.ts`), and read the URL and token from `core.mcp.status`. (5) The core's keep-alive comments and idle eviction run on its timers, its socket timeouts on tokio's. `ported-mcp.json` (82 steps: the `mcp:*` channels and their refusals, the listener's and the transport's refusals, a session's every method, zod's issues, a batch, the cap of eight, a regenerated token closing every session, the gate opened and closed, and the admin host's bearers leased, used across sessions, released and refused; recorded by `shell/ported.mcp.test.ts`, which also checks `remoteToolAnswer` against what the TypeScript host sent) is replayed over real sockets by `tests/ported/mcp.rs`, every recorded `mcpTool` ask held to its arguments. The scenarios `mcp-outside-client` (Settings turns the server on, a client lists tools and calls ones answered by the core and by the backend, the switch widens the list mid-session, a port change rebinds and drops the session) and `mcp-admin-lease` (an agent holding the `eo_admin` grant is leased a bearer for its turn, uses it, loses it when the turn ends; the next agent, without the grant, is given none and refused) match in every configuration, the new `mixed:jobs,mcp,notifier,outbound,runtimes,view` among them. `core/mcp/tests.rs` lifts `mcpHost/invariants.test.ts`'s first check (no file of the host writes, but the gate's own settings) and invariant 11's host half; its second check (a hand-built tool answers in both doors) stays on `catalog.ts`, which stays TypeScript. Differences left, none of them in a recording or visible to a client: Node's own HTTP framing (its `Date` and `Keep-Alive` headers, its raw 400 for a request it cannot parse), the `could not start` sentence for a bind error other than `EADDRINUSE` (the OS's words rather than Node's `listen EACCES: …`), and zod's issues for a malformed request beyond the wrong-type ones (an unknown `_meta` shape, say), which the core does not reproduce.

- **Where W6 stands.** W6 is done on Linux: both halves, Claude's and Codex's, run in the provider host. `rust/eo-provider-host` is the one long-lived host the row asks for, a child of the backend spawned with `windowsHide` as the root of an uncontained `ProcessTree` (so EO's exit backstop ends it and, by parentage, every CLI it started), and it holds every Rust adapter instance: Claude's adapter, `providers/claude.ts` ported to `src/claude/` (`buildOptions` with `applyAttachments`, the compatibility holds of `claudeCompatibility.ts`, the sandbox and its refusal, `mapSdkMessage` with usage, deltas, quota, retries, compaction and sign-in errors, `answersTurn`, warm queries and their adoption and idle drop, steering, interrupts, forks, resumes with the lost-session translation, the skills read off the tool directory and the changes since the run before, the side call and `describeSession`), driving the Rust SDK in its own process through the bridge's library (`eo_claude_bridge::options`, now a library target beside the binary), so the CLI is spawned with exactly what `eo-claude-bridge` would spawn it with and the bridge's stdio hop is gone; a turn's CLI is spawned on `eo-process` (`launch_tree` through the run's scope, a `ProcessTree` per CLI, its stdin closed after a last look for descendants, SIGTERM, the grace, SIGKILL, survivors reported as `TurnNotEndedError`). `providers/rustProvider.ts` presents the host as `AgentProvider`s (`rustClaudeProvider`), each turn read as the TypeScript stream was pulled: its own query opened at the reader's first read, its processes ended and its bearers let go only once the reader asks past the last event or lets go (`read`, `over`, `finish`), and a turn cancelled unread letting its bearers go at once; and `engine.ts`'s `buildProvider` and `sideCallProviders.ts` return it for Claude when `rustOwns` has `provider-claude` (`useRustProviders`, set by `startMain`). The protocol is `rust/eo-provider-host/PROTOCOL.md`. Invariant 12 is held as §3.6 says: `providerParity.test.ts` proves all 69 capabilities on a third backend, `claude-rust`, with Claude's own proofs driving the host (their stand-in for the SDK served across the link, so a proof reads the options the Rust adapter built) and, for the four whose stand-in spawns the CLI itself, proofs of their own against a stub CLI the host spawns (`RUST_CLAUDE_OWN`); the meta-test names the three backends. Invariant 11 holds unchanged: the admin bearer is still minted by Node's `adminDispatchFor` (the grant check in `adminDelivery.ts` untouched) and only its environment crosses, the `.mcp.json` the host points the CLI at is still written by the dispatch, and nothing in the host adds to `allowedTools` beyond what `applyAttachments` adds. Every scenario passes in the new `mixed:jobs,mcp,notifier,outbound,provider-claude,runtimes,view`, the run, crash, cancel, quit, escalation, steering and comment-reply ones among them, with the provider host asked whether it is quiet as the core host is (`quiet`) and treated as known in the process table. Departures from the row: (1) the callbacks are not `knows` and `onSkillsSection`: what Node reads for a turn (the admin lease, the attached servers' values, the key, `uuidv7`, its own environment and search PATH, the chosen `eo` server and supervisor binaries) is sent with the turn at the moment the TypeScript read it, and the host asks back for only two judgements an adapter delivers rather than makes, the broad-search nudge (KAN-126) and the work fence (EO-926, shared with Codex's hook command), and for a uuid when a warm process died; (2) `describeSession` and the synchronous `onSkillsSection` cannot be a request over the link, so they are one-shot runs of the same binary (`eo-provider-host describe`, `skills-section`) with `spawnSync`, asked only by debug mode's capture; (3) the run scopes the host makes are asked through the link (`outOfMemory`) by `runSupervisor`'s default, before Node's own; (4) on stdin EOF the host ends nothing, as Node's own going ends nothing by itself — a quitting Node ends its runs and drops its warm processes first, and its exit backstop ends the host's tree — and a host that goes away fails its open turns closed as `TurnNotEndedError`; (5) the scenarios observe the Rust SDK's own `CLAUDE_AGENT_SDK_VERSION` read as the TypeScript SDK's, the one known difference (the production bridge already sends it). Codex's half has moved whole: Codex's adapter (`providers/codex.ts`) and what it reaches into run in the host (`src/codex/`) — its app-server client (`codexAppServer.ts`, `codexClient.ts`: the app-server spawned in its process tree through the run's scope, threads started, resumed and forked, notifications translated, steering, interrupts, sampling, and the warm thread, the host's for the whole process); the turn's options and `mcp_servers`, written inline as Codex takes them (EO-203); the strict answer schema and the answer read back; the hook's listener, refusals, fence and trust (`codexSearchHook.ts`); the budget's interrupt; the suggested next message, sampled or forked; the side calls' lockdown and one-model catalogue (`codexSideCallLockdown.ts`); pricing; the skills written into the worktree (`agentAttachments/worktreeSkills.ts`, the one writer under `agentAttachments/` an adapter calls per turn); and the Codex homes (`codexHome.ts`) — made ready before each turn, held while an app-server runs in each (`homesInUse`), and swept (`retiringNow`), the engine's preflight and `sweepUnusedCodexHomes` asking the host (`codexChooseHome`, `codexSweep`), which asks Node of each home whether it is kept, a preparation and a claim never running at once (`STEP`). What EO asks outside a turn moved too: Codex's models and the defaults priced from them (`codexModels.ts`, `smallModels.ts`'s `defaultSmallModel` and `defaultAgentModel`, and the ten-minute list), and both backends' plan usage (`planUsageReaders.ts`: Claude's `get_usage` on the Rust SDK, Codex's `account/rateLimits/read`). `rustCodexProvider` in `rustProvider.ts` is the provider Node is handed (`engine.ts`'s `buildProvider`, `sideCallProviders.ts`); Node keeps only what is its own to answer, asked when the TypeScript asked it — the bearer (`admin`), `serverSecret`'s declared values, a home where Node names one, the hook's trust where a caller supplies it, the nudge and the fence, `Date.parse` (a usage limit's reset) and `Date.now` (a suggestion's spend), and each turn's callbacks. A Codex turn is pulled (`pull`, PROTOCOL.md): the TypeScript's chain of generators did each step only when its reader asked past the last event, and the host's chain (`src/codex/pull.rs`) does the same steps at the same pulls, so a steer or an interrupt finds the turn where the TypeScript's would have and the `received` counting of the first Codex step is gone. Two things stay in Node on purpose: the hook's command (`codexSearchHookCommand.mjs`), an executable Codex runs that decides nothing and carries each call to the host's listener, so the command Codex is configured with and trusts is unchanged; and the reads that answer synchronously or from the database — `codexOwnSetupNotices`'s keyring read for the dispatch's notices, and `smallModels.ts`'s chosen model, a setting — which are W7's core's. Invariant 12 holds as before: `providerParity.test.ts` proves all 69 capabilities on four backends, `claude`, `codex`, `claude-rust` and `codex-rust` (Codex's own proofs driving `rustCodexProvider`, the stand-in app-server run by the host; its two run-scope proofs recording the host's scopes, `RUST_CODEX_OWN`); `rustCodexHost.test.ts` holds what no turn asks — the models, the small and default models, both backends' plan usage, a home made ready and the sweep — to what the TypeScript answers from the same CLI and the same files; the EO-198 and EO-203 spellings are the TypeScript's (`repo/x` from the tool's server name, EO's own tools by their bare names, the nudge's `repo/x` qualified by Node's `searchNudge` answer, `mcp_servers` written inline). Claude's side has nothing left in Node that its adapter built: its plan usage was the last. Every scenario passes in `mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view`. **W6 is complete on Linux**, as the row defines it: both adapters, and what EO asks of either backend outside a turn, run in the host, held to the TypeScript by the parity proofs; the TypeScript adapters stay as the reference the proofs hold the host to and as the rollback below, as every earlier wave kept its TypeScript, until W7 removes the hop. Not done, by decision: the writers of `agentAttachments/` (the tool directory and its `.mcp.json`), which stay TypeScript until W7; and default-on outside Linux — not on macOS, where the harness has not run, nor on Windows, where the Rust SDK bridge is not on either, the parity proofs skip both Rust backends as `claudeRustSdk.test.ts` skips the bridge, and a Codex home's `sessions` would be a symbolic link rather than the junction the TypeScript makes, which needs Developer Mode. **On by default on Linux** under the Tauri shell (`provider-claude` and `provider-codex` in `owns.rs`'s `DEFAULTS`), as each earlier wave was once its harness and replays passed there; the Electron build keeps the TypeScript adapters unless `EO_RUST_PROVIDERS=on`. Rollback: `EO_RUST_PROVIDERS=off` (both), `EO_RUST_OFF=provider-claude` or `provider-codex`, or either name in `<userData>/rust-off`; a backend that finds no built host (`pnpm rust:provider-host`) says so and runs its agents on the TypeScript adapter.

- **Where W7a stands.** W7a is done, dark. `eo-store` is `apps/shell/src/core/store/`, a module of the core beside the ported writes rather than a crate, because it builds on what they share: `ported::write::Writer` for the connection, `BEGIN IMMEDIATE` transactions, `Clock`, `Ids` and pushes (plus a new `Writer::read` outside a transaction), and the core's `Bus` for announcements, through an `Announce` trait whose `hold` is the Bus's, so `withEventsHeld` keeps one counter. It ports the repo functions the core calls: `transitionItem`, the only writer of `items.step_id` (both refusals, the version check skipped for mirrored moves, `versionForArrival` filing v1, the assignee on arrival, the Jira status enqueue gated on `isReplica`, read-back with rollback, `transitionApplied`); `postComment` with files, mentions, answered mentions and the Jira mirror, `postOutputComment`, the mention writes and reads, `setCommentPinned`; the runs and their sync bookmark; the `run_events` appends, append-only, and `RunEventBuffer`, whose flush timer belongs to its owner (`tick`); the seven lease functions; the core-side messages with zod's own error text and the `messages:changed` push; and `readGuards`. A write's announcement is a `Fired` carrying the whole payload a TypeScript listener receives, mapped by `Fired::announcement()` to the `ShellEffectSchema` effect the Bus relays to Node while Node holds the listeners; `transitionApplied` has no effect kind yet and must be added to `shellEffects.ts` before W7d. Parity is per-function record/replay: `apps/desktop/src/main/shell/ported.store.test.ts` records `tests/fixtures/ported-store.json` (47 cases, 208 calls, all 52 functions, with refusals, constraint failures, rollback, held announcements, replicas and boundaries; each call's result or throw, bus payloads, effects and pushes, and 27 tables' rows afterwards), and `tests/ported/store.rs` holds the store to it byte for byte. Source scans in `core/store/tests.rs` hold invariant 1 (only `store/transitions.rs` updates `items.step_id`) and invariant 3 (nothing in the shell updates, deletes or replaces `run_events`). Not yet ported: `deleteComment` (`comments:delete`), and the record's sync readers and writers (`upsertReplicaMessage`, `forget*`, `runsNeedingSync`, `listRunEventsSince`, `lastMover`, `hasTransition`), which move with the device record in W7d. `items_writes::post_comment` and the comment and version code in `core::jobs` and `core::outbound` keep their own copies until they are folded into the store at the flip.

- **Where W7b stands.** W7b is done, dark. `rust/eo-engine` is `packages/engine`'s callback-carrying functions as native code: `tick` and its dispatch checks (`dispatchBlocker`, `dispatchBlockers`, `hasDispatchableItem`, `touchesHold`, `touchesHolds`, `touchesHoldsOver`), `assembleContext`, `assembleFollowUpContext`, `assembleSeedContext`, and `validatePipeline` with `webhookReach`, `outsideReachByStep`, `entryRuleProblems` and `briefProblems`. Each callback is a closure (`capacityKeyOf`, `dispatchGate`, a `SectionRenderer`'s `render`, `moduleOf`, and `touchesHolds`' `stepFor`/`placeOf`/`waitsOnDependencies`/`related`), and the already-gated ports are path dependencies. Parity is held by recordings: `pnpm --filter @eo/engine record:native` runs the engine's own suites plus an edge-case corpus (concurrency at 1 and the system agent's `uncappedRoles` exception, every blocker needs-attention derives from, a step inserted into a graph with no code, the guards' refusals, overlap rings) with a recorder around every ported export, keeping each call's arguments, every callback's questions and answers as ordered tables, and its output (`rust/eo-engine/recordings/`: 5,934 scheduler calls, 152 context, 599 pipeline). `tests/replay.rs` answers the callbacks from the tables and holds the outputs and the questions asked, in order, equal; `packages/engine/src/record/replay.test.ts` replays the same files through the TypeScript in `pnpm test`, so a TypeScript change fails until it is re-recorded. `domainNeutrality.test.ts` scans the crate's sources too. Departures: typed top-level inputs over JSON entities read with `eo_js`; fallible callbacks; a dispatch's item and agent are copies; `touchesHoldsOver` borrows its input. Known differences: a seed comment cut inside a surrogate pair gets U+FFFD where the TypeScript keeps a lone surrogate (its own `estimateTokens` already throws on that with the WebAssembly ports on); `localeCompare` is `context-rs`'s approximation; Map/Set keys compare by content. CI's `shell-linux` lints and replays the crate. Nothing in production calls it; W7d's supervisor will.

- **Where W7c (roles) stands.** Partly done, dark: `apps/shell/src/core/roles/` holds the roles' synchronous functions on W7a's store, every write the store's (`postComment`, `appendRunEvent`, `transitionItem`, `updateItem`, `createItem`'s insert), so invariants 1 and 3 hold and W7a's scans cover the module. Ported: `answers.ts`; the one-comment posters (`postImplementHandoff`, `postClarificationNote`, `postMentionReply`, `postClarificationQuestions`, `unansweredQuestions`); `interpretation.ts`; `postReviewFeedback` with its coverage, `review_verdict` event and census; `postIntakeSummary` with the intake schemas, `resolveItemType` and `updateItem`; `specIssues`/`formatIssues` (Ajv for the keywords a spec shape holds, in Ajv's order and words; a validation keyword the port does not know is refused, not skipped); `proposal.ts` and `refine.ts` (`buildProposal`, `renderProposal`, `mergeRefineEdges`, `applyApprovedProposal`, judged before any write); `featureProgress`/`featureIsDone`; all of `itemDependencies.ts` (judging and applying a change, the gate warnings, the dependency reads and writes); `createItem` and its reads; `discussion.ts`'s `resolvePlacement`, `proposedPipelineProblem`, `applyNewItem`, `applyNewFeature`; `conversationThread.ts`; the assistant's room in `assist.ts` (expiry, chats, order, rooms, boards, `isAssistProposal`, `approvedModuleTestWriteRefusal`); `cliToolCards.ts`; `refuseIfUntouchable`, `promptHash`, `conversationSteps.ts`, `pipelineRead.ts`; the output schemas the posters read through; and the stand-in readers of `trials/onBehalf.ts` (folded into the trials' copy at the flip). The pack's `packMeaningInForce` and `reachedGateWarning` are callbacks answered from tables the recordings take, as W7b's are. Parity is per-function record/replay in three recordings: `ported.roles.test.ts` → `ported-roles.json` (42 cases, 187 calls, 30 functions), `ported.rolesApply.test.ts` → `ported-roles-apply.json` (19 cases, 126 calls, 19 functions), `ported.rolesAssist.test.ts` → `ported-roles-assist.json` (26 cases, 186 calls, 31 functions), each replayed byte for byte by `tests/ported/roles*.rs`. One deliberate departure: a plan refused after its feature would exist writes nothing first, where the TypeScript wrote the feature, announced it and rolled back; the replay holds the Rust to announcing nothing for those calls. Still TypeScript and still W7c's: `postAssistReply` and the module-change, draft and module-card readers of `assist.ts` (they wait on a gated port of `AssistOutputSchema`, about 1,000 lines of zod, as its own crate), `assistCards.ts`, `itemTypeCards.ts` (needs `itemTypeCommands`' problem functions), `jobCards.ts` (needs `jobs/placement` and `jobs/watch`), the rest of `discussion.ts` (amend, reorder, the card renderers, `postDiscussionQuestions`), `scenario.ts`, `architect.ts` and `moduleChange.ts`. W7d takes `moduleChangeProposals.ts`'s staging area and `prompts.ts`'s files, and `updateConflictChat.ts`/`briefedChat.ts`.
  Since then, also ported dark: `scenario.ts` whole (the module's thread with its `SCN-` key, the task appendix, the boundary on module writes, `scenarioResultProblem`, the withdrawn-approval record, `postScenarioReply` with its case record, evidence card, questions and change card, `scenarioChangeFor`/`applyScenarioChange`), with `ScenarioOutputSchema` native; `moduleChange.ts` whole (canonical JSON, manifests compared and diffed, `drawModuleChange`, `applyModuleChange`, `appliedChangeNote`), with `ModuleManifestSchema` and zod 4's issue wording; the module catalog's reads; and `architect.ts`'s `architectAgent`, `itemCounts` and `holdingPhrase`. Asked through `Unported`: `drawReferencedModuleChange` and `resolveModuleChangeProposal` (the staging area, W7d), and the catalog's writes `saveModule`, `deleteModuleTest` and `putModuleTests` inside `applyModuleChange`'s own `transaction`; W7d must run that function's post-write reads (`listModuleTests`, `getModule`) inside the same transaction. Parity: `ported.rolesBuild.test.ts` → `ported-roles-build.json` (11 cases, 185 calls, 29 functions, 50 questions), replayed by `tests/ported/roles_build.rs`. Known gap: `item_create::create_item` ignores `keyPrefix`, so the scenario room writes its thread itself, as the assistant's room does. Still TypeScript: the rest of `architect.ts` (`validateDraft`, `renderDraft` and their helpers), which needs the folded registry with proposed actions, `validatePipeline` over the catalog as it would be, and `configCommands`' judgements.
  `AssistOutputSchema` is now a gated crate, `rust/core-schemas-assist-rs`: a small interpreter of the zod 4.6.7 behaviour the schema uses, with every schema it pulls in and all its refinements, exposing `safeParse` for the output, the draft, the waiting module, the module change, every card kind and the job card parts; 22,821 recorded cases (from 54 desktop test files, the knowledge corpus and generated edge cases) match zod byte for byte, key order and issue lists included. It is not in `units.json` (nothing in EO rebinds to it); the roles call it natively once `postAssistReply` and the cards move.
  Then, also ported dark: `postAssistReply` and the readers of `assist.ts` (the change, module and draft cards, Apply, the read for Publish, the publishable graph, `assistTurnDraftAsPosted`, `modulesWaitingReason`; `assist_reply.rs`, `assist_drafts.rs`, `assist_output.rs`) and all of `assistCards.ts` (`assist_cards.rs`), reading answers through `core-schemas-assist-rs` with `undefined` keys dropped; the rest of `discussion.ts` (`proposalOfComment`, `applyDiscussionProposal` with `applyOne`, the amend and reorder paths and `reorderOnTheRecord`, `handedOver`, the added-field values, `renderProposal`/`summariseProposal`/`describeProposal`); `itemTypeCards.ts` whole, with `itemTypeCommands.ts`'s problem functions and `fieldsAsWritten` (`item_type_commands.rs`, rules from `core-itemtypeauthoring-rs`); and `jobCards.ts` whole, with `runsOnOf` and `core::jobs::watch`'s `unfitWatchModule`. Asked through `Unported`: the architect's `renderDraft`, `validateDraft` and publish helpers (with `draftAgentBinder` asked as itself and each step as `agentFor`); the staging area and the catalog's writes with the transactions of `saveProposedModules`, `applyModuleChange` and `applyDiscussionProposal`, which W7d must run as real transactions; the pipeline, version, workspace and project reads the assistant's drafts make (`listPipelines` carries the organisation's visibility rules); `builtinInputs`; `readTrialPublish`; `getAttachment`; the gallery's and divergence's reads; and the pack's `reachedGateWarning`. Parity: `ported.rolesAssistReply.test.ts` → `ported-roles-assist-reply.json` (16 cases, 181 calls, 259 questions, 21 functions) and `ported.rolesDiscussion.test.ts` → `ported-roles-discussion.json` (13 cases, 213 calls, 61 questions, 28 functions), replayed by `tests/ported/roles_assist_reply.rs` and `roles_discussion.rs`. `postDiscussionQuestions` exists in `scenario.rs` (used by discussion) and as a private copy in `assist_reply.rs`, to fold at the flip. With that, the only roles still TypeScript are the rest of `architect.ts` (`validateDraft`, `renderDraft` and their helpers, which need the folded registry with proposed actions, `validatePipeline` over the catalog as it would be, and `configCommands`' judgements) and W7d's file-system parts.
  Then the rest of `architect.ts`, dark: `validateDraft`, `renderDraft` and the publish helpers with every private helper (`architect.rs`), `validatePipeline` called natively from `eo-engine`, and `configCommands`' judgements (`traversalLimitProblems`, `stepAgentsForPipeline`, `itemTypesJudged`), `sideEffectingServersByStep` and the pipeline/route/hand-off/action-definition reads (`pipeline_judgements.rs`). `assist_reply.rs` and `assist_drafts.rs` call them natively. The roles' definitions with a draft's proposed actions laid over them are the backend's in-memory, ajv-compiled fold, asked as `withProposedActions` (written down by `testing/proposedActionsRecorder.ts`), which W7d must fold natively; `activeProjectId` (where `validateDraft` calls it itself), `pipelineHasWebhookEntry` and `getWorkspace` are asked too. Parity: `ported-roles-architect.json` (10 cases, 96 calls, 169 questions, 15 functions); `ported-roles-assist-reply.json` re-recorded with valid-graph drafts and real card bodies in place of the stubbed `renderDraft` (16 cases, 181 calls, 222 questions). With that, every synchronous function in `roles/` is ported.

- **Where W7c (memory and trials) stands.** Done for their synchronous functions, dark: `apps/shell/src/core/memory/` and `core/trials/`, on W7a's store. Memory: the container scope; the scopes, task and delivery of a dispatch's memory in two halves around the `memory_select` side call; what a run produced and whether extraction asks about it; `applyMemoryWrite`; the learning review's skill tools and `commitHeldSkillWrites` (read before write, a person's lock, the body limit, each write one restorable `saveSkill` version authored by the run, a quiet chat's review holding its writes); skill proposals applied, held back or refused; `quietChatReview`; the consolidation schedule's decisions. Trials: step modes and their secret scopes, the on-your-behalf note and acting agent, which module a trial runs, and the test-fix loop (both listeners, `wakeOnFiling`, `startTrialRound` with its guardrails and stop escalation, the stop's answers). What they call that is not ported yet is a question through `core::unported::Unported` (`call(name, args)`, named as the TypeScript function, with `db.transaction`'s boundaries, the callbacks and `engine.notifyStateChange` asked the same way), answered from the recordings as W7b's callbacks are; W7d turns each name into its port. Parity: `ported.memory.test.ts` and `ported.trials.test.ts` (with `testing/unportedRecorder.ts`) record `ported-memory.json` (20 cases, 223 calls, 548 questions) and `ported-trials.json` (10 cases, 111 calls, 443 questions), and `tests/ported/{memory,trials}.rs` hold results, throws, pushes, the questions in order and the rows to them byte for byte. Source scans hold invariants 1, 3 and 11 (only skills are attached). Left for W7d: `extractMemory`, `writeMemoryNote` and the consolidator (side calls, the record, files); the duplicate finders (they need the full-text index's fold); `discardTrial`; the trial design and publish cards with `saveTrialPlan` and `proposedTrialProblem` (built through `savePipeline` and the assistant's drafts). The gated memory crates brought `utf16_iter` and `write16` (from `icu_normalizer`'s defaults, already in those crates' own locks) into the shell's lock.

- **Where W7d stands (S1, S2).** W7d's schedule is `rust/W7D.md`. S1 and S2 are done, dark, in `apps/shell/src/core/supervisor/`. S1, the supervisor's synchronous helpers: `buildTickInput.ts` (with `tick_input` reading the result into `eo-engine`'s `TickInput`, the pack's `capacityKeyOf`/`dispatchGate` as closures over `PackScheduling`, and the composites `tick_of` and `dispatch_blocker_of`), `dispatchBlockers.ts` and `attemptLimit.ts` (over `desktop-supervisor-rs`), `routeLimits.ts`, `routeResult.ts` (over `routing-rs`), `escalation.ts`, `agentComments.ts` (`CommentToolArgsSchema` with zod 4's wording), `stepAttribution.ts`, `stoppedByHand.ts`, `reviewCriteria.ts`, `dependencyGates.ts`'s `noteDependencyRegression`, `manualDispatch.ts`, `workspaceResolution.ts`, `threadReuse.ts` and `buildDispatchContext.ts`'s `followUpComments`; parity `ported-supervisor-parts.json` (18 cases, 345 calls, 1,205 questions, 67 functions), covering concurrency at 1 and the system agent's `uncappedRoles` exception through `tick(buildTickInput)`, every blocker derived and worded, escalation and the mention-depth redirect, attempt and route limits, and the refusals. Seams: the async context builders (the pack over `call pack.*`), `buildFollowUpContext` (the registry's `actionOverridesFor`/`packMeaningInForce` and the pack's section renderers), `handOffModuleRefusal`, `watchDependencyRegressions` (S5 subscribes it). S2, state and timers: the item lock, the usage tally, runtime blocks, watches (`ChecksInFlight`), live drafts (16 ms, UTF-16 offsets), suggested replies over a `TurnStream`, the plan usage store, side-call slots with `AbortController`/`AbortSignal`, change announcers and `coalesce` on the core's `Timers`, the `none`, `scratch`, `folder` and stand-in workspace kinds behind a `WorkspaceKind` trait, and `wait_until`; parity `ported-supervisor-state.json` (17 scripts / 300 steps under fake timers replayed on `VirtualTime` timer by timer, Node's same-instant order kept; 10 cases / 143 calls / 92 questions with the directory tree written). Seams: the item-watch, transition and comment reads, `ownerOfItem`, `resumableRunCwds`, `filesUnder`, and the callbacks `stepFor`, `hasActiveRun`, `ensureRun`. Departures: `routeLimitComment`'s date is en-US UTC as `desktop-supervisor-rs`'s; a `NaN` give-up time is `null`; item holds are released explicitly.

- **Where W7d stands (S3).** Partly done, dark. `apps/shell/src/core/repo/` ports 100 of the names W7c/W7d ask through `Unported`, on W7a's store: settings, agents (and `assistAgent`), pipelines and steps with `listPipelines`' organisation rules, versions and the bound graph, projects and workspaces, items and dependencies, transitions, runs, the whole thread, attachments, item watches, `ownerOfItem`, the trials and the whole test-fix loop, and the module reads; and W7a's leftovers (`deleteComment`, `upsertReplicaMessage`, the message `forget*`, `runsNeedingSync`, `listRunEventsSince`, `lastMover`, `hasTransition`). `repo::StoreUnported` answers them and hands other names on. `Store::begin/end` make `transaction`/`transaction.end` a real `BEGIN IMMEDIATE`, and `Store::write` becomes a savepoint inside it, so `applyModuleChange`'s post-write reads run in its transaction. Parity: every W7c/W7d recording is replayed a second time with its questions answered from its rows (`tests/ported/repo_parity.rs`): 1,473 answers held; the 432 that 29 cases answered themselves are held instead by `ported.repo.test.ts` → `ported-repo.json` (15 cases, about 240 calls, every ported function), replayed by `tests/ported/repo.rs`. Still tables (`repo::TABLES`, each with its reason; a test holds every asked name to one list or the other): in-memory state and callbacks, files/async/side calls, and the database functions left to later slices — the module catalog writes (`saveModule`, `add/put/deleteModuleTest`, `moduleTestsWouldChange`), skills and `saveSkill`, skill proposals, memories and consolidation, agent attachments, `itemEntryRefusal`, `isDiverged`, `openUpdateConflict`. Departures: only the unwindowed thread read is answered; unreadable JSON throws in the port's words, not V8's.

- **Where W7d stands (H1).** The harness for the core is in place, dark. Steps: `closeRequested(kind, answer)` (the three choices answered as the person presses them; a `quit` ends the backend as the shell's closed link does) and `recordServer` (`start` with its own seed, `invoke` as the operator, `stop`; a headless `startServer` in its own module graph at `$RECORD_SERVER`, its tables observed as `record`). Scripted mode: `testing/scriptedProviderHost.mjs` plays scripted `AgentEvent` turns over `PROTOCOL.md`, optionally stepped; `scriptToCli` is held by a round trip through both TypeScript adapters. Configurations: `mixed:…,core` (`core` is in `owns.rs`, not `DEFAULTS`, with nothing installed yet; the harness fails a backend that calls `createEngine` under it, rule 1) and `rust` (the core host alone), both held to `testing/scenarios/coreNotYet.json`, which lists every scenario for both under `knownDifferences.json`'s stale rule. `transitionApplied` is in `ShellEffectSchema` and the bus, mapped from the store's `Fired`; nine scenario recordings and `ported-store.json` were re-recorded from the TypeScript to carry it (nothing else in them changed). Open for H2: the invariant-8 oracle refuses "Stop agents and close" (it cancels the run with no comment; the persisted pause carries the work on); a crash or quit clears an in-process record server's timers; `notification-once` flakes under load in the `mixed` configurations, as it does on the commit before.

- **Where W7d stands (H2a).** Twelve scenarios cover guards (attempt limit, budget, quota refusal, runtime limit), steering, clarification and rerun, interruption and orphan (a crash before the thread, the ceiling), and quit with each of the three choices; each is recorded from the TypeScript, green in `ts` and every `mixed`, and in `coreNotYet.json` with the slice expected to take it out. The invariant-8 oracle reads `engine.forced-restarts`: a run cancelled by "Stop agents and close" (or after a sleep) is carried on by the intent persisted beside the pause, not dropped; a cancellation that writes no such intent is still refused (held by `oracles.test.ts` and `scenarios.rs`). `notification-once` flaked for three reasons, all fixed in the harness and the fakes: lazy module loads in a fresh module graph were invisible to quiescence (the runner now counts Vitest's module RPC), unread stdin and exiting fakes read as idle, and an interrupt could arrive after the fake's turn had run out (the fake now holds a blocking comment's answer until EO interrupts). The harness records a backend's Platform calls after the notifier reads asked before them, and the fake CLI ends on SIGTERM as its close would when its stdin is already at EOF. Open for W2: the Rust notifier reads the inbox one pipe round trip after the TypeScript's leading edge, so it can notify one step earlier (`startMain.ts`'s `remoteInboxNotifier` comment says otherwise); `clarification-resumes-thread` runs with Do Not Disturb for it. Open for the app: the interruption ceiling's orphan note says "no thread to resume".

- **Where W7d stands (S4).** Partly done, dark, in `apps/shell/src/core/providers/`. `ProviderHostClient` is `rustProvider.ts` the other way round: it spawns `rust/eo-provider-host` with `windowsHide` as an uncontained `eo_process::ProcessTree` root (in the live list, killed when the client drops) and speaks `PROTOCOL.md` (providers, Claude turns read, Codex turns pulled, steer, interrupt, prewarm, side calls, the one-shot modes, the Codex requests and the sweep), answering the host's asks: the admin bearer leased from `core::mcp` and released on `release`, the nudge in the spelling the host names (EO-198), the fence (one that cannot decide is a `push_unverified` refusal, EO-926), `uuid`, `codexReads`, `codexHomeKept`, `dateParse`, `now`. Also ported: `engine.ts`'s `providerForAgent` with its one-per-agent cache, `buildProvider`, `providerCacheKey`, `dispatchEnvironment`/`readAttachmentEnv`, `runtimePathFor`, `codexServerSecretReader`, `codexHomePreflight`, `sweepUnusedCodexHomes`; the `agentAttachments/` writers (`pluginDirectory`, `serverEnvironment`, `cliTools`, the prompt sections, `adminDelivery` with `adminToolsEnabled` asked first, `fingerprint`); `mcp/serverSecrets.ts` and `policy/organisationSecrets.ts` behind a `SecretStore`. Parity: `ported-dispatch-prep.json` (8 cases, 164 calls, 62 functions; the files written compared byte for byte; the admin grant refused for every agent without it), replayed by `tests/ported/dispatch_prep.rs`; `ported-provider-transcript.json` (`rustProvider.ts` driving `scriptedProviderHost.mjs` and `tests/fixtures/asking-provider-host.mjs`: 181 lines, 32 asks), against which `tests/ported/provider_client.rs` holds the Rust client line for line, Claude's `mcp__repo__x` against Codex's `repo/x` included. Seams (`Unwired`): `repositorySearchNudge`, `fencedCall`, Node's context, `createDemoProvider`; questions: the attachments resolver, `listAgents`/`isItemLive`, and the pack's `repositoryIntelligenceFingerprint` as one question (invariant 13). Departures: the host is declared lost at stdout EOF; a failed `attachmentEnv` is warned, not thrown. Left for S5: the shell's `run()` must end the process trees on quit (it holds no `ExitBackstop`; Tauri exits through `process::exit`), and the attachments resolver moves into `core::repo`.

- **Where W7d stands (S13a).** Partly done, dark. `apps/shell/src/core/channels/` answers 14 of the channels whose handlers name the engine: `runs:cancel`, `engine:pause/resume/status`, `items:hold/resume`, `items:move`, `items:moveToVersion` (all of it, `planVersionMove` with `ensureCurrentVersion` included), `memory:consolidateNow`, `memory:consolidations`, `projects:archive/restore` and `agents:archive/delete`, as a core subsystem (`core.channels.answer`) on W7a's store, S3's repo, S1's `clearStop`/`resumeOutlook` and `core::jobs`' versions and entry-rule ports. `itemEntryRefusal` is ported: the data rules natively through `entryrules-rs`, the module rules through a seam. `channels::register(router, owns, core)` adds the channels only when the core owns `core`; S5 adds that line with `channels::install`. What they ask of the running supervisor is `channels::live::LiveSupervisor`; what answers elsewhere or later is `channels::live::Doors` (`moduleEntryRefusal` for S8, `notifyVersionMoveAsked` and the organisation record's consolidations for S12), both `Unwired` until then. Parity: `ported.coreChannels.test.ts` records through the real `registerAllHandlers`/`dispatchIpc` with foreign keys on and a stand-in supervisor kept as a table, into `ported-core-channels.json` (25 cases, 147 calls, 43 refusals, 120 supervisor questions), replayed by `tests/ported/core_channels.rs`. No recorded case reaches a `Doors` method, so the module-rule and replica paths wait for S8 and S12. Departures: the engine-less branches are not ported; throws answer in the packaged build's words; an `items:move` whose door stamped `actingDeviceId` is not answered (`refusedOnGroupStep` is the organisation server's). Replicated as the TypeScript behaves, and worth a ticket: `writeVersionMove`'s comment announces nothing, because it is posted on the transaction's own handle. Left: `items:decide`, `items:delete`, `comments:post`, `work:submitItem/submitPlan`, `jobs:runNow/testEvent`, `pipeline:save`, `sections:publish`, `jira:import`, `repositoryIntelligence:setConfig`, `projects:delete`, `gallery:openFirstItemChat`, `costs:getDaily`.

- **W1 and W2 are where the first production soak of the mixed state happens.** Two processes write SQLite there with their own loops. If something goes wrong, it goes wrong in loops nobody watches for seconds, not in a run.
- **W5 is optional, and the order is deliberate.** It moves the git-heavy code under the TypeScript supervisor, which is still the reference. A difference between TS and Rust there is then a pack difference and not a supervisor difference. It also exercises `eo-process` on real trees before W7.
- **W6 is phase 1's exit criterion, made shippable.** The Rust adapters run in production under the TS supervisor first. W7 then removes the hop.
- **W7 is developed in four dark sub-steps and ships in one flip.**
  - **W7a `eo-store`:** the repo functions the core calls (`transitionItem`, `postComment`, runs, `RunEventBuffer`, mentions, leases, messages, guards). Per-function record/replay fits these, because they are synchronous.
  - **W7b the engine:** `tick`, `assembleContext`, `validatePipeline` as native crates. They were not ported to WebAssembly only because their inputs carry callbacks (`rust/README.md`). Natively, a callback is a closure, and the recordings materialise the callback answers as tables.
  - **W7c roles, memory and trials:** their synchronous functions, by per-function replay.
  - **W7d the loop:** the supervisor, the device record, side calls, the write bridge and the assistant. This is the part the scenario harness gates.

---

## 3. Test strategy: a scenario-level differential harness

Per-channel record/replay compares one request with one answer. A dispatch loop has no single answer: it has a timeline of timers, child processes, streams, guards and restarts. The harness compares timelines instead.

### 3.1 Shape

- **Scenarios** are written in TypeScript as `apps/desktop/src/main/testing/scenarios/*.scenario.ts`, so they are type-checked against `@eo/core`. They are compiled to `apps/shell/tests/scenarios/*.json`.
- **Contents of a scenario:**
  - seed rows, inserted with raw SQL, fixed ids and fixed times, as PORTING.md's recipe does;
  - settings and guards;
  - a provider plan (§3.3);
  - a list of steps.
- **Steps:**
  - `invoke(channel, payload, window?)`
  - `advance(ms)`: virtual time
  - `release(cli, n)`: let a stepped fake CLI emit its next n lines
  - `cliExit(cli, code)`
  - `wake()`, `offline()`/`online()`
  - `crash()`: kill the backend and keep the database and the fake CLIs' state
  - `restart()`
  - `closeRequested(kind, answer)`
  - `recordServer(...)`: organisation mode, against a headless `startMain` on `platform/server.ts`
- **Observation after every step,** once the system is **quiescent**. That means all three of:
  - every fake CLI is blocked waiting for a release, or has exited;
  - `waitForIdle()` (in the `RunSupervisor` interface) has resolved;
  - no timer is due at the current virtual time.

  What is observed:
  - **Tables:** `items`, `transitions`, `runs`, `run_events` (by `run_id, seq`), `comments`, `mentions`, `messages`, `item_watches`, leases, the outbound queue, `settings`, `side_calls`, `memories`.
  - **Pushes**, in order per channel.
  - **Effects.**
  - **Platform calls** (`notify`, `setBadgeCount`, `askQuestion`, `openCanvas`).
  - **Spawned processes:** argv, the environment EO added, cwd, every stdin line. The fake CLIs log these, as `fakeClaudeCli.mjs` already does.
  - **Files EO wrote for an agent:** the plugin directory, codex `config.toml`, `.mcp.json`, codex homes.
  - **The process table:** which of a run's pids are alive. The pid files come from `testing/escapingDescendants.ts`.
- **Normalisation:**
  - ids become `<id#n>` by first appearance. This is the same rule as `replay_writes`, applied inside strings too, because worktree paths, `agent-tools/<itemId>` and tokens contain ids.
  - `<data>` replaces the scratch user-data path. `<port#n>` and `<token#n>` replace ports and bearers.
  - Pids are dropped.
  - Known deliberate differences are each listed with a reason in `scenarios/knownDifferences.json`, under the `backendBranching.test.ts` rules: a stale entry fails. An example is `ELECTRON_RUN_AS_NODE` in a module host's environment.
- **Configurations:**
  - `ts`: the reference. It writes the goldens with `EO_UPDATE_SCENARIOS=1`, the way `portedChannels.test.ts` writes fixtures.
  - `mixed:<owns>`: the shell's router and Rust subsystems plus Node with `rustOwns`. One per wave, kept until W8.
  - `rust`: from W7.

  Each wave's gate is "every scenario passes in `mixed` with this wave's subsystem added, and in every earlier mixed configuration".

### 3.2 Controlled time and ids

- **TS.** The reference runs `startMain` in the Vitest process over in-memory link streams, as `testing/portedRecorder.ts` does. So `vi.useFakeTimers({ toFake: ["Date", "setTimeout", "setInterval", "setImmediate"] })` controls every timer, and `advance` is `vi.advanceTimersByTimeAsync`.
- **Ids.** These come through one test-only seam on `@eo/core`'s `uuidv7` (73 import sites, one module), returning `<scenario>-<counter>` UUIDv7s. Adding the seam is a change to `packages/core` for the lead to make.
- **Rust.** `tokio::time::pause()` and `advance()` drive timers. `Clock` reads start plus virtual elapsed time, and `Ids` is the same counter.
- **Child processes run in real time** but never decide the timeline: they emit only when they are released, and their own timeouts are off. The one exception is the `crash`/`timeout` scenarios. Those release a fake that ignores SIGTERM (`ignoreSigterm`) and assert on the process table after the grace period, measured in real milliseconds.

### 3.3 Two provider modes

- **Scripted mode, which lifts the supervisor suites unchanged.** The 110 `supervisor/*.test.ts` files drive in-process `AgentProvider` fakes (`providers/scripted.ts`, `providers/fake.ts`, inline stubs).
  - In `ts` they run in-process, as today.
  - In `mixed`/`rust` the same scripted provider runs in a **TS provider host**, a small Node child that speaks the W6 provider-host protocol. The Rust core uses it exactly as it would use `eo-provider-host`.
  - The scripted agent events are therefore identical on both sides, and any difference is the core's. This is the reason W6's protocol is the provider seam rather than something internal.
- **CLI mode, for the adapter path end to end.** The real adapters run against stepped fakes:
  - **Claude:** extend `testing/fakeClaudeCli.mjs`, which today replays one fixed turn. It needs `FAKE_CLAUDE_SCRIPT`, a JSON-lines file of turns in stream-json, including a `result` with `structured_output`. It also needs `FAKE_CLAUDE_STEP`, a FIFO or control file the harness writes release tokens to.
  - **Codex:** `testing/fakeCodexAppServer.ts` already implements the app-server and takes its scenario as `argv[2]` (`SOURCE`, line 103). Extract `SOURCE` to `testing/fakeCodexAppServer.mjs` so that Rust can spawn it with `node`, and add the same step control.
  - Both must be started as `node <file>`, never through a shebang or a POSIX shell, so the harness runs on Windows.
  - A translator `scriptToCli(events, backend)` turns a scripted test's `AgentEvent[]` into fake-CLI turns. It is checked by a round trip through the TS adapters: `adapter(translate(e))` must equal `e`. That is how a supervisor scenario gets a CLI-mode twin when it matters.

### 3.4 Scenarios, and the suites they are lifted from

| Family | Lift from |
|---|---|
| Create → dispatch → run → result → route → transition (both backends) | `supervisor/runSupervisor.test.ts`, `engine.test.ts` (pushes announced, comment listeners), `buildDispatchContext.test.ts`, `resultValidation.test.ts`, `builtinSteps.test.ts`, `coreBuiltins.test.ts`, `workspaceKinds.test.ts`, `folderScratchKinds.test.ts` |
| A person's comment mid-run; steer now / next turn | `steering.test.ts`, `oneLiveTurn.test.ts`, `standInReply.test.ts`, `livePush.test.ts` |
| Escalation: blocking mention → `awaiting_input` → reply → same thread | `escalation.test.ts`, `escalationCost.test.ts`, `clarification.test.ts`, `interpretReply.test.ts`, `rerunMention.test.ts`, `threadReuse.test.ts`, `lostThread.test.ts`, `dispatchResume.test.ts`, `conversationThread.test.ts` |
| Cancel; stop by hand; quit with each of the three choices | `stoppedByHand.test.ts`, `quitEndsAgentTrees.test.ts`, `shutdownCoordinator.test.ts`, `interruptions.test.ts`, `streamFinalisation.test.ts` |
| Crash and reconcile (resume, orphan, interruption ceiling) | `reconcile.test.ts`, `recoveryClosingResult.test.ts`, `projectScopeRecovery.test.ts`, `outOfMemory.test.ts` |
| Sleep/wake: silence across a wake; a late watchdog pass; watches held after a wake | `inactivity.test.ts`, `watchSteps.test.ts`, `interruptions.test.ts` |
| Guards, each ending in a comment | `guardrails.test.ts`, `attemptLimit.test.ts`, `budgets.test.ts`, `codexBudget.test.ts`, `jobBudget.test.ts`, `quotaLimit.test.ts`, `runtimeLimit.test.ts`, `limitHoldLift.test.ts`, `routeTraversalLimit.test.ts`, `moduleTimeLimit.test.ts`, `policyGuards.test.ts`, `nonRetryableError.test.ts` |
| Concurrency 1, holds, locks | `itemLock.test.ts`, `touchesOverlapHold.test.ts`, `stackedPullRequestHold.test.ts`, `dependencyGates.test.ts`, `dispatchBlockers.test.ts`, `itemExclusion.test.ts` |
| The system-agent exception (uncapped, runs while paused, attempt limit only) | `pausedSystemAgent.test.ts`, `systemAgentGuardrails.test.ts` |
| Sign-in and runtime blocks | `runtimeSignIn.test.ts`, `runtimeSignInMidRun.test.ts`, `runtimeSignInRecord.test.ts`, `preflightRefusal.test.ts` |
| Assistant: streaming drafts, suggestions, prewarm, quiet-chat review | `assistChats.test.ts`, `streamingDeltas.test.ts`, `liveDrafts.test.ts`, `suggestedReplies.test.ts`, `suggestedReplyUses.test.ts`, `suggestionSpend.test.ts`, `prewarm.test.ts`, `quietChatReview.test.ts` |
| Memory and skills | `memoryNote.test.ts`, `memoryExtraction.test.ts`, `memoryDelivery.test.ts`, `learningReview*.test.ts`, `skillUsage.test.ts`, `sideCalls.test.ts` |
| Modules and watches | `moduleSteps.test.ts`, `moduleChecks.test.ts`, `moduleQuestion.test.ts`, `watchSteps.test.ts`, `jobs/watch.test.ts`, `jobs/scheduler.test.ts` |
| The agent's tool surface (files written, argv, the admin grant) | `toolDirectory.test.ts`, `runAttachments.test.ts`, `cliToolsAtDispatch.test.ts`, `agentSandbox.test.ts`, `sandboxRefusal.test.ts`, `runEnvironment.test.ts`, `codexHomePerItem.test.ts`, `mcpHost/invariants.test.ts` |
| Organisation: lease, renew, expiry, offline queue, superseded move, arrival positions, memory through the record | `recordDevice.test.ts`, `record/sync.test.ts`, `record/runCommand.test.ts`, `record/memory.test.ts`, `record/syncStatus.test.ts`, `record/watchSync.test.ts` |
| Start-up ordering (nothing reads the keychain before the window) | `startMain.test.ts` |
| Every child hides its window | `spawnInvariants.test.ts` (a source scan; see §3.6) |

### 3.5 Oracles that run on every observation of every scenario

These run on every observation, not only in the scenario named for them.

- **Invariant 10:** non-system runs with status `running` ≤ each cap, counted per agent and per capacity key. A system agent's runs may exceed the caps but still count.
- **Invariant 3:** the harness database gets a test-only `BEFORE UPDATE OR DELETE ON run_events` trigger that raises, except inside the delete-item path. The product schema does not change.
- **Invariant 8:** an item that is not terminal, not running and not moved since the last observation has an open mention, an engine comment after its last transition, or a blocker the board's own question (`dispatchBlockerFor`) explains. A work item that was dropped fails this.
- **Invariant 9:** after a blocking mention the run is `awaiting_input`, and none of its pids is alive.
- **Invariant 1:** `items.step_id` changes only together with a new `transitions` row.

### 3.6 How invariant 12's tests, and the other source scans, carry over

- **`providers/providerParity.test.ts`** has 69 capabilities, plus the `ABSENT` list and the meta-tests from `:5916` on.
  - In W6, `BACKENDS` (`:5851`) gains `claude-rust` and `codex-rust`. Their proofs are the existing `CLAUDE`/`CODEX` proofs run through `rustProvider`, because the proofs drive an `AgentProvider`. The `"is proved by exactly two backends"` meta-test becomes "by every backend", with the pairs named.
  - At W7, the list is exported as `providers/capabilities.json` (data). Both the TS test, for as long as it lives, and a new `apps/shell/tests/provider_parity.rs` read that file. The proofs are rewritten in Rust. The meta-tests are ported: adding a capability fails both backends, and a proof that shows something else fails.
- **`providers/backendBranching.test.ts`** gets a Rust twin that scans the shell's crates with `syn` for `== "claude"`, `match` arms on `"codex"`, `.contains(&"codex")` and similar.
  - Branching is allowed in `eo-providers`, in the runtime module and in the sign-in code.
  - Everywhere else a line needs an entry in a checked-in allowlist that says why. A stale entry fails.
  - The TS test keeps covering the renderer and whatever TS remains.
- **Invariant 13:**
  - `eo-core` must not depend on `eo-pack-developer`. A `cargo metadata` test checks this, and CI builds `cargo build -p eo-core` with no pack.
  - `domainNeutrality.test.ts`'s word list (`repositoryId`, `.branch`, `worktree`, `"feature"`, `"story"`) is grepped over `eo-core`'s sources.
- **Invariant 2:** `eo-engine` may depend only on `serde`/`serde_json`/`eo-js`. A test checks this, and also checks for `std::{fs,process,net}` and `tokio`.
- **Invariant 1:** `db/architecturalInvariants.test.ts`'s rule becomes a scan of `eo-store`. Only `transition_item` may contain an `UPDATE items` that sets `step_id`.
- **Spawns (`spawnInvariants.test.ts`, EO-204):** only `eo-process` may name `std::process::Command` or `tokio::process::Command`, which a scan checks. Its one builder always sets `CREATE_NO_WINDOW` (0x08000000) on Windows and the `EO_PROCESS_TREE` marker.

---

## 4. Risks, and how each is held

| Risk | How it is held |
|---|---|
| **Inv. 1: something other than the engine moves an item.** Ported writes and pack code in Rust could set `step_id`. | The `eo-store` scan (§3.6) and oracle §3.5. Until W7, `transitionItem` stays in Node: a Rust write that needs a move uses `call core.transition`, never its own SQL. |
| **Inv. 3: `run_events`.** Two writers could hand out the same `seq` (it is allocated in memory, `activeEventBuffers` `:4547`). A run event mirrored from the record must keep its `arrival` (EO-618). | Only the owner of the core writes `run_events`. Nothing in W1–W6 does: the TS writers are the supervisor, `watches.ts:118` and the record drain, all W7. The harness trigger (§3.5). The record scenarios compare `arrival` exactly. |
| **Inv. 5: verify, don't trust.** A verifier ported in W5 could pass what TS refused. | W5 runs the Rust verifiers under the TS supervisor. Pack scenarios script an agent claiming success over a failing check, and compare the verdict, the comment and the route. |
| **Inv. 8: silent drops.** These hide in error paths that no scenario walks. A Rust `?` that returns early does not post the comment that TS's `catch` did. | Oracle §3.5 on every scenario. A `#[must_use]` `Stop` type that only `post_guard_comment` or `send_message` can consume, so a guard that returns without one does not compile. `guardTripReasons` ports as an enum, not strings. |
| **Inv. 9: escalation ends the run.** | Oracle §3.5 (no live pid after a blocking mention). In Rust, the turn's stream reader drops the child's handle, and so ends its tree, in the same function that writes `awaiting_input`. |
| **Inv. 10: concurrency 1.** Slots are split across processes, or a loop runs twice (TS and Rust both). | Everything that takes a slot moves in W7 at once (§2). Ownership comes from `hello` only. `startMain.test.ts` gains "with `rustOwns: X`, no X starts". The harness counts each loop's starts. The system-agent exception (`uncappedRoles`, `runSupervisor.ts:1391`) is a scenario family of its own, and the oracle allows it and counts it. |
| **Inv. 11: tool surface.** A Rust adapter writes a plugin directory or `config.toml` that differs, so it widens or narrows what an agent has. `eo_admin` reaches a non-system agent. | The files EO writes for an agent, and the argv, are observed byte for byte (§3.1). W4 issues admin leases only on `adminLease` calls, and the grant check (`agentAttachments/adminDelivery.ts:130`) stays with dispatch. `mcpHost/invariants.test.ts` is lifted. |
| **Inv. 12: parity.** A capability exists on one Rust adapter only. | §3.6: parity with four backends during W6, then the JSON list shared by both languages. Windows: see the last row. |
| **Process trees on three OSes** | `eo-process` ports `processTree.ts` exactly: the marker, parentage with start times, Windows creation-time parents, the pinned SIGTERM → grace → SIGKILL order (EO-493), systemd scopes (EO-738) and cgroup `containedLaunch`. `processTree.test.ts`, `runScope.test.ts`, `endProcess.test.ts`, `codexAppServerTree.test.ts` and `quitEndsAgentTrees.test.ts` are lifted with `testing/escapingDescendants.ts`'s `owed` rules unchanged. Node's exit backstop (`processTree.ts:727`) becomes a shutdown path, a panic hook (`panic = "abort"` is not used, so the hook runs) and `Drop`. A SIGKILLed shell is no worse than a SIGKILLed Node today. |
| **Windows job objects and a Linux subreaper.** These were declined in EO-494 because Node could not reach them. Rust can (`windows-sys`, `prctl`). | Port parity first. Offering them is a separate decision for a person (§6), because it changes what `owed` asserts. |
| **Sleep/wake.** Tokio's `Instant` is monotonic and does not advance while the machine sleeps (Linux `CLOCK_MONOTONIC`, macOS mach time), and neither do Node's timers. The TypeScript measures silence and late passes on `Date.now()`. | `Clock` is wall time, and every comparison in the watchdog, the silence limit, backoffs, watch holds (`watch_held`) and lease ages uses it. Timers only schedule. Wake comes from the shell's `monitor.rs` (logind `PrepareForSleep`, or the wall clock outrunning the monotonic one), which is the same signal the link's `wake` event carries now. Scenarios: `wake()` plus `advance` with a wall-time jump that the monotonic time does not see. |
| **The organisation's record.** Mixed fleets: desktops update at different times, and the server build stays TS until it is ported. Cursors, leases, the offline queue and superseded moves. | The wire format is the `record:*` contract and does not change. Cursor settings keys and their schema (`RecordCursorsSchema`) are reused. The harness runs Rust device ↔ TS record server; after the server is ported it also runs TS device ↔ Rust server. The outbound queue's listeners (§1.9) hear every writer, because effects flow both ways (rule 4). Because `notify…` fires after commit in TS too (`commentsRepo.ts:652`), a crash between commit and enqueue loses a command in both. Rust does not make that worse. If the window should close, it is a separate change: enqueue inside the write's transaction. |
| **Two writers of SQLite** (W1–W7) | WAL, `busy_timeout` 5000 on both sides (`db/client.ts:27`, `write.rs:192`), `BEGIN IMMEDIATE` in Rust. The read-then-write pairs in §2 are named per wave and each is put in one transaction. A Node `SQLITE_BUSY` would throw inside a handler. `mixed` scenarios include a contention scenario that writes from both at once. |
| **Ordering.** JS microtask order versus `LocalSet` scheduling. The coalescing windows: 150 ms items/runs (`changeAnnouncers.ts`), 16 ms drafts (`liveDrafts.ts:74`), the `runs:progress` throttle. | One actor, same virtual time, and pushes compared in order per channel. Where TS's order depends on microtasks, the ordering is a race in TS too: the stepped fakes fix the external order, and a difference inside one quiescent step is reviewed. It is recorded in `knownDifferences.json` only if both orders are correct. Draft deltas are compared as concatenated text per block, not chunk by chunk. |
| **Text drift.** Validation messages go to the agent and are shown in the transcript. ajv/zod wording. | Rule 6. Agent-output validation uses `core-schemas-outputschema-rs`/`core-outcome-shape-rs` natively. The contract errors use the shell's `expected()` zod messages (`ported/mod.rs`). |
| **Windows** | The Rust SDK bridge and `eo-mcp-server` are opt-in on Windows today (`EO_RUST_SDK=on`, `EO_RUST_MCP=on`, `mcp/eoServerRust.ts`): their comparisons have never run there. So: the harness must run on a Windows CI job before W6/W7 is on by default there. `rustOwns` defaults per OS, so Windows can lag a wave. Watch for `CREATE_NO_WINDOW` on every spawn, `taskkill /T` before the root, codex-home hard links and EPERM scrubs (EO-774), the quoting of the search-hook command (`providers/codexSearchHook.ts:296`), and os_crypt on DPAPI (already in the shell). |
| **Node scripts that agents' CLIs run.** `superviseStdioServer.mjs` (806 lines), `codexSearchHookCommand.mjs` (113), `eoServer.mjs` (the fallback), and the repository index's agent server all run with `ELECTRON_RUN_AS_NODE=1` on Electron's binary. | Port the first two to Rust binaries (small and self-contained) in W6. `superviseStdioServer.mjs`'s port is under way in the working tree (`rust/eo-mcp-supervisor`, `mcp/superviseStdioServerRust.ts`, switched off with `EO_RUST_MCP_SUPERVISOR=off`); it was uncommitted at the time of writing. Retire `eoServer.mjs` once `eo-mcp-server` is the default everywhere. Anything left runs on the Node the module host uses. |

---

## 5. Waves, sizes and effort, in order

The sizes count non-test TypeScript lines that leave Node. The effort figures are engineer-weeks with agents assisting, at about 3k lines a week for loops and I/O and about 2k for the core, plus the harness work for each wave. Phase 0's pure ports ran faster (MIGRATION.md), and these figures assume they will not repeat that. They are rough.

| # | Wave | TS lines | Effort | Exit gate |
|---|---|---|---|---|
| W0 | Foundations: actor, `Clock`/`Ids`, bus, the link both ways, `eo-store` (first slice), `eo-process`, the harness, stepped fakes | 2.2k (`process/`) + harness | 5–7 | Harness green in `ts` on ~40 scenarios; `eo-process` passes the lifted tree tests on Linux, macOS and Windows |
| W1 | Jobs, watch intake, module launcher | 8.6k (`jobs/` 3.8k, `schedule/` 0.55k, launcher and checks 4.2k) | 3–4 | `mixed:jobs` green; `jobs/*.test.ts` and `modules/runModule*.test.ts` scenarios |
| W2 | Outbox, Jira, sweeps, notifier, view/canvas, updater | 4.9k | 2–3 | `mixed:+outbound,notifier,view`; notification-once scenario |
| W3 | Runtime manager | 3.0k | 2 | `runtime:*` replayed; sign-in scenarios with a fake CLI login |
| W4 | MCP host | 12.1k | 4–5 | `mcpHost/*.test.ts` (31 files) as MCP request/response replay (per-request record/replay fits here); admin lease scenarios |
| W5 | The pack's run-time surface (optional) | ~17k (`workspace` 6.4k, `forge` 4.4k, `repositoryIntelligence` 6.5k) | 5–6 | Pack scenarios with real git in scratch repos, `mixed:+pack-developer` |
| W6 | Providers behind `eo-provider-host`, `agentAttachments`, the two `.mjs` helpers | 18.3k + 0.9k | 6–8 | 69 capabilities on four backends; CLI-mode scenarios on Linux, macOS and Windows |
| W7 | The core (a–d dark, then one flip) | ~75k: `supervisor/` 20.2k, `roles/` 13.4k, `record/` device side 6.7k, `memory/` 5.2k, `trials/` 2.5k, `engine.ts` 1.4k, `sideCalls/` 0.7k, `managed/`+`policy/` 2.1k, `packages/engine` `scheduler`/`context`/`pipelineValidation` 4.5k, IPC handlers for the 65 channels ~6k, the `db/repos` they call ~12k | 30–40 (3–4 engineers, about a quarter) | Every scenario green in `rust` and in every `mixed`; the parity file shared; a two-week soak behind `rustOwns: core` on the maintainers' own installs before it is on by default |
| W8 | The rest (~140 channels, `serveRecord`, gallery, connectors, `pipelineTransfer`), stop spawning Node | ~25k | 8–12 | Fallback rate zero; Playwright against the Tauri build on three OSes (phase 4's exit criterion) |

That is about 166k lines and 65–90 engineer-weeks in total. W1 to W4 can run in parallel with W0's harness work once W0's link and bus have landed. W5 and W6 can run in parallel with each other. W7 cannot start its sub-step d until W6 has shipped.

---

## 6. For a person to decide

1. **Job objects on Windows and a subreaper on Linux.** EO-494 declined them as native components out of Node's reach. In Rust they are not out of reach, and they close the one named hole in "every descendant is ended". Adopting them changes `escapingDescendants.ts`'s `owed`, so it is a decision for a person and not a side effect of the move.
2. **The Node that runs modules.** The choice is between shipping Node, using the person's own Node, or an embedded engine (MIGRATION.md decision 3). With W6's two `.mjs` helpers ported, modules are the only remaining user of Node.
3. **The organisation server build.** `eo-core` takes a `Platform`, so an `eo-server` binary is a W9 (the HTTP door, the SSE push stream, webhooks: `server/` 2.4k). Until then the server stays on TypeScript, and the wire contract is what keeps mixed fleets working.
4. **Whether `mixed` configurations ship.** A wave can reach people on its own (MIGRATION.md decision 2), or stay dark until W7. This plan assumes W1–W6 ship one at a time, each with its kill switch, because that is where the first production evidence for two writers and the Rust adapters comes from.

### Decided (2026-11-30)

The person asked for the recommended defaults:

1. **Job objects and a subreaper: adopted, after parity.** `eo-process` first reproduces today's behaviour exactly, held by its differential test. Windows job objects and a Linux child subreaper are then a separate change, with their own test and a kill switch (`EO_RUST_OFF=process-containment`). The harness therefore never mistakes a deliberate improvement for a porting difference. `escapingDescendants.ts`'s `owed` changes with it, and that change is the step's whole subject.
2. **Modules run on a bundled Node.** It ships with the Tauri app as a sidecar, as `apps/shell` already needs for the backend while waves are mixed. A module therefore runs on the Node it was written and tested against. The person's own Node, or an embedded engine, would change what their code does.
3. **The organisation server stays TypeScript until after W7.** It becomes W9 (`eo-server` on `eo-core`). Until then the wire contract keeps mixed fleets working.
4. **Mixed waves ship one at a time.** In the Tauri shell, each wave from W1 to W6 is on by default once its harness and replays pass, each with its kill switch. The Electron build keeps the TypeScript backend throughout, so it stays the reference you can build and compare against.
5. **The exit backstop is a guard, not a panic hook** (`eo-process`'s `ExitBackstop`, plus `kill_all_process_trees_sync()` on every path that calls `process::exit`). A panic hook also fires for a panic tokio catches in one task, and would end every agent's tree for one failed task.
