# W7d: the loop, in slices

W7d is "the loop: the supervisor, the device record, side calls, the write bridge and the assistant"
(`CORE.md`, the W7 row). This file splits it into slices one agent session each can land as a
buildable, gated commit, and says what the flip needs. `CORE.md` stays the plan; this is its W7d
schedule.

## What shapes it

- **W5 never landed.** The developer pack's async surface (`workspaceKind.ts` prepare/attach/release,
  verifiers, forge) is still Node. The Rust supervisor reaches it by a Rust→Node `call pack.<kind>.<method>`
  carrying a cancel message; that seam stays until W8.
- **The harness gates nothing async under `core` yet.** It has no scripted provider host, no
  `closeRequested`/`recordServer` step, and none of §3.4's org, assistant, memory, guard or steering
  families. H1/H2 come first.
- **`core` lands early and dark.** The startMain skips and the RemoteEngine come with the spine (S5);
  the flip is a change to `owns.rs`'s `DEFAULTS`.
- **A ratchet:** `testing/scenarios/coreNotYet.json` lists the scenarios not yet expected to pass under
  `mixed:…,core`, under `knownDifferences.json`'s rule (an entry that now passes fails as stale). A
  slice's gate is "its entries removed, nothing else regresses in any `mixed`".
- **Seams in live runs** are Rust traits whose `Unwired` implementation panics with the function's
  name, so a scenario that reaches one fails loudly and stays listed. (`Unported` tables answer only
  replays.)
- **`core` implies** `provider-claude`, `provider-codex`, `mcp`, `runtimes`, `jobs`, `outbound` and
  `notifier`: the core drives the host and those subsystems locally, so `core` is one ownership unit
  and the slots are never split across processes.

## Slices (TypeScript lines; ∥ = can run alongside)

| Slice | What | Needs | Gate |
|---|---|---|---|
| **H1** harness for the core (~1.5k, ∥ S1–S4) | `closeRequested(kind, answer)` and `recordServer` steps; `testing/scriptedProviderHost.mjs` speaking `PROTOCOL.md`, `scriptToCli`; `mixed:…,core` and `rust` configurations; `coreNotYet.json`; `transitionApplied` in `ShellEffectSchema`/`observeShellEffects`/`applyShellEffect` | — | harness tests; every existing scenario still green |
| **H2a/H2b** §3.4 families (~20 scenarios, ∥ all) | guards, steering, clarification/rerun, interruption, quit ×3, system agent uncapped/paused, assistant, memory/learning review, module step + time limit, trial loop, org | H1 | green in `ts` and every `mixed` |
| **S1** supervisor helpers 1 (~4.5k, ∥ S2 S3) | `buildTickInput`, `dispatchBlockers`, `buildDispatchContext`, `threadReuse`, `routeResult`, `routeLimits`, `escalation`, `stepAttribution`, `stoppedByHand`, `attemptLimit`, `reviewCriteria`, `dependencyGates`, `manualDispatch`, `workspaceResolution`, `agentComments` → `core/supervisor/` | eo-engine, store | per-function replay `ported-supervisor-parts.json`; pack's `capacityKeyOf`/`dispatchGate` as tables |
| **S2** helpers 2: state, timers (~3.5k) | `itemLock`, `usageTally`, `runtimeBlocks`, `watches`, `liveDrafts`, `suggestedReplies`, `planUsage/store`, `sideCalls/slots`, `changeAnnouncers`, `coalesce`, workspace kinds and builtins (`noneKind`, `scratchKind`, `folderKind`, `testWorkspaceKinds`, `coreBuiltins`, `builtins`) | store | per-function replay with recorded `advance(ms)` under `tokio::time::pause` |
| **S3** the repo behind W7c's seams (~3.5k, ∥ S1 S2) | the ~69 names W7c asks through `Unported`; W7a's leftovers (`deleteComment`, `upsertReplicaMessage`, `forget*`, `runsNeedingSync`, `listRunEventsSince`, `lastMover`, `hasTransition`); real `BEGIN IMMEDIATE` for `transaction` | store | every W7c recording replayed through a `StoreUnported` answering from the DB, each answer equal to the recorded one |
| **S4** provider client + dispatch preparation (~4.5k) | Rust `ProviderHostClient` (inverse of `rustProvider.ts`, host as a `ProcessTree` child of the shell, its callbacks answered); `engine.ts`'s `providerForAgent`, `buildProvider`, `providerCacheKey`, `dispatchEnvironment`, `readAttachmentEnv`, `runtimePathFor`, `codexHomePreflight`, `sweepUnusedCodexHomes`; `agentAttachments/` writers; `mcp/serverSecrets.ts`, `policy/organisationSecrets.ts` | S3 | writers' files byte for byte; protocol transcript equal to `rustProvider.ts`'s in the CLI-mode scenarios |
| **S5a/S5b** the spine (~6k) | `runSupervisor.ts`: closure setup, one `Slots` owner, the tick (`runTickOnce`, `note*Holds`), `offerWork`/`dispatchRun`/`executeDispatch`, `openTurn`, `processStream`, `validateResult`/`settleItem`/`routeOnResult`, `runToCompletion`, cancel, start/stop/`waitForIdle`/`notifyStateChange`; `record/localRecord.ts`; the dark `core` wiring | S1–S4, H1 | `claude-run-to-completion`, `codex-run-to-completion`, `result-validation-guard`, `concurrency-one-holds-second-item`, `cancel-run` in `mixed:…,core` |
| **S6** write bridge + escalation (~2k) | `mcp/writeBridge.ts` on `core::mcp`'s listener; `handleAgentWrite`, `reviewWrite`, `noteMemory`, `checkoutForAgent`, `readSkillForAgent`, `liveTurns`; `runAttachments.ts`; `moduleChangeProposals.ts` | S5 | `escalation-ends-run`, `writeBridge.test.ts` tokens replayed, tool-directory scenario |
| **S7** mentions, resume, steering, reconcile (~3.5k, ∥ S8 S9 S12) | `executeRespond`/`Interpret`/`Rerun`; `continueOnThread`, `resumeItem`; `steerRun`; `reconcile`, `releaseStale`, `restartForcedRuns`, `closeAbandonedRun` | S5 | `comment-reply-resumes-run`, `crash-restart-reconciles`, `cli-crash-mid-run`, `quit-mid-run-resumes`, H2's steering/rerun/interruption |
| **S8** builtins, module steps, watches (~2k) | `runMockedStep`, `runBuiltin`, watches, `outOfMemory.ts`; module steps on `core/jobs/module_host.rs`; the pack over `call pack.*` | S5 | `watch-module-reads`, `watch-job-files-finding`, H2's module step |
| **S9** guards, blocks, inactivity (~1.8k) | `refuseDispatch`, `postRunFailure`, `postGuardEscalation`, budgets (`policy/personBudget.ts`); runtime blocks; `noteActivity`, `watchLiveRuns`, `noteWake` | S5 | runtime scenarios, `sleep-wake`, H2's guards |
| **S10a** side calls + memory (~2.5k) | `sideCalls/sideCall.ts`, `sideCallsFor`; the consolidator, duplicates, `extractMemory`, `writeMemoryNote`, `extractAfterRun` | S5 | memory scenarios under the invariant-10 oracle |
| **S10b** reviews + trials (~2k) | `reviewAfterRun`, `reviewOnFork`, `commitHeldWrites`, quiet chats; `trials/loop.ts` install, `discard`, design and publish cards | S5 | learning-review, quiet-chat and trial scenarios |
| **S10c** the memory consolidator (~3k) | `consolidator.ts`, the rest of `consolidation.ts` (prompts, answer schemas), `consolidationBatches.ts`, `memoryConsolidationsRepo.ts`, the full-text neighbours; `consolidateMemoryNow`/`memoryConsolidationPending` (panic by name under `core` until then) | S10a | per-function replay; a consolidation scenario under the invariant-10 oracle |
| **S11** assistant (~2k) | `prewarmConversation`, `warmedProviders`, suggested replies and live drafts wiring; `assistDeltas`, `conversationView`, `briefedChat`, `updateConflictChat`, `prompts.ts`'s files | S5 | H2's assistant scenarios |
| **S12a/S12b** device record (~6k, ∥ S7–S11) | a: `remoteRecord.ts` on reqwest, `drain.ts`; b: `deviceRecord.ts`, `outbound.ts` as bus listeners, assignment, versionMove, runCommand, stepAuthority, syncStatus, memoryReplica, `managed/*`, `policy/{sync,policy,forget}`, `recordRole.ts` | S5's record trait | a: replay with HTTP as tables; b: Rust device ↔ TS server scenarios, `arrival` exact (EO-618) |
| **S12c** published sections and project agents (~1.5k, ∥ S8–S11) | `managed/configuration.ts`'s `publishSection`/`applySectionDocument` (skills, modules, agents), `upsertReplicaProjectAgent`, `attachArrivedTools`, `getAgentAttachments` on the core's device record (S12b left them throwing by name) | S12b | a pull carrying a published section or a project's agents, replayed; an org scenario publishing a section |
| **S13a/S13b** the 65 channels (~6k, ∥ after S3) | a: `domainCommands.ts` + engine-named handlers; b: `assistCommands.ts`, `scenarioCommands.ts` | S3 | per-channel record/replay |
| **F1/F2** the flip | below | all | below |

## The flip

1. With S5, dark: `core` in `owns.rs` (not `DEFAULTS`), implying the subsystems above; the supervisor
   installed only when the core owns `core`.
2. startMain skips when `rust.has("core")`: `onRuntimeAuthInvalidated` (the core's push),
   `createDeviceRecord`, `createEngine` and its `notifyStateChange` wrapper, `installTrialLoop`, the
   shutdown coordinator (the shell answers `closeRequested`), `watchAssistDeltas`,
   `startAgentWriteBridge`, `engine.start`/`startPushes`/`startPlanUsage`, and `engine.shutdown`.
3. `registerAllHandlers` gets a RemoteEngine whose only live method is `notifyStateChange` (as
   `effect stateChanged`); a test asserts no Node handler reaches any other.
4. Effects: Rust→Node `commentPosted`, `commentPinned`, `commentsRemoved`, `mentionSettled`,
   `transitionApplied`, and `watchWritten`/`sideCallRecorded` while a Node listener remains;
   Node→Rust `commentsRemoved`, `itemAttachmentsChanged`; `call core.isReplica`/`isProjectReplica`/
   `sectionLock` replace `ipc/shellAnswers.ts`'s `ask`.
5. F1/F2: `coreNotYet.json` empty and `rust` green; fold the duplicate copies (`items_writes::post_comment`,
   the jobs/outbound copies, the two `postDiscussionQuestions`, `onBehalf`); `capabilities.json` and
   the Rust parity proofs (§3.6); `startMain.test` "with `rustOwns: core`, no engine loop starts"; a
   cross-launch scenario (crash under `core`, restart under `ts`, and back) proving `EO_RUST_OFF=core`;
   then `core` in `DEFAULTS` on Linux and the two-week soak. Done in F2, but for the soak: `core` is
   in `DEFAULTS` on Linux (`EO_RUST_OFF=core` the kill switch; an installation in organisation mode
   keeps the loop with Node at launch until the core serves the record's memory), and the two-week
   soak has not started (CORE.md, "Where W7d stands (F2)").

## Risks and the gates that hold them

- **Concurrency 1 and invariant 10's exception:** one `Slots` owner (S5a); S1 replays `buildTickInput`
  against W7b's `uncappedRoles` corpus; H2's system-agent family; the invariant-10 oracle on every
  observation; `core` is one ownership unit.
- **Escalation ends the run (inv. 9):** S6's `Turn::end()` drops the reader and the tree handle where
  it writes `awaiting_input`; H2's clarification scenario with an `ignoreSigterm` fake, the oracle
  checking no pid is alive.
- **Crash and restart:** S5a's `reconciling` barrier; S7's crash and quit scenarios; F's cross-launch
  scenario.
- **Timers:** S9 takes silences and watchdogs from `Clock`; `sleep-wake`; the 150 ms coalesce (S2), the
  16 ms drafts (S11), the `runs:progress` throttle and `RunEventBuffer` flush (S5b). Ordering
  differences go to `knownDifferences.json` only when both orders are correct.
- **Process trees:** the provider host is the shell's child from S4 under `ExitBackstop`; S8's module
  host children on the core's launcher; quit ×3 asserted on the process table.
- **`seq` allocation (inv. 3):** only S5b's buffer writes `run_events`; the harness trigger holds it.

## Size

About 45k lines of TypeScript move; 22 sessions planned (H 3, S1–S4 4, spine 2, S6–S11 7, device
record 2, channels 2, flip 2), about 27 with rework. Up to three run at once after S5.
