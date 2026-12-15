import { useEoMcpServerBinary, useMcpSupervisorBinary } from "./mcp/serviceConfig.js";
import { rustMcpServerPath } from "./mcp/eoServerRust.js";
import { rustMcpSupervisorPath } from "./mcp/superviseStdioServerRust.js";
import { rustProviderBackends, rustProviderHostPath, useRustProviders } from "./providers/rustProvider.js";
import { shellAnswers } from "./ipc/shellAnswers.js";
import { applyShellEffect, observeShellEffects, type ShellEffect } from "./ipc/shellEffects.js";
import { homedir } from "node:os";
import { startAgentWriteBridge, type AgentWriteBridge } from "./mcp/writeBridge.js";
import { join } from "node:path";
import { aliasNotice, aliasRetirementReached, ViewSnapshotSchema, type JobRunsOn } from "@eo/core";
import { announceSweep, startArchiveSweep } from "./archive/schedule.js";
import { onMessageAnswered, startMessageSweep } from "./messages/messages.js";
import { chooseTemplateAgent, TEMPLATE_AGENT_CHOICE_SOURCE } from "./gallery/updateAgents.js";
import { removeRetiredAttachmentFiles } from "./attachments/retiredFiles.js";
import { onPush } from "./ipc/push.js";
import { AttachmentStorage } from "./attachments/storage.js";
import { getSchemaVersion, isNewDatabase, openDb, runMigrations } from "./db/index.js";
import { markEveryMessageOwn, syncItemTypes } from "./db/repos/index.js";
import { migrateCarriedSchemas } from "./actionDefinitionAdoption.js";
import { loadTemplateHistory } from "./gallery/history.js";
import { backfillPipelineOrigins, rebaseUnknownOrigins } from "./gallery/origins.js";
import { splitSharedPipelinesOrHold } from "./gallery/sharedPipelines.js";
import { applyTemplateUpdates } from "./gallery/templateUpdates.js";
import { repositoryForgeLines } from "./gallery/forgeNeeds.js";
import { codexHomeRootsOf, createEngine, installPacks, packSearchNudge, sweepUnusedCodexHomes } from "./engine.js";
import { createRemoteEngine, packAnswers, supervisorStartOptions, tellCoreOfWrites } from "./shell/coreLoop.js";
import { itemWorkDoors } from "./ipc/deleteItemCommand.js";
import { repositoryIndexDoors } from "./ipc/repositoryIntelligenceCommands.js";
import { detectForge } from "./ipc/forgeCommands.js";
import { listActiveRuns } from "./db/repos/runsRepo.js";
import type { EngineHandle } from "./ipc/domainCommands.js";
import type { ShutdownEngine } from "./shutdownCoordinator.js";
import type { Db } from "./db/client.js";
import { installTrialLoop } from "./trials/loop.js";
import { createDeviceDirectory } from "./identity/callers.js";
import { createManagedDirectory } from "./managed/directory.js";
import { deviceIdentity, markRevoked, readSecretsKey, readToken, sessionStatus } from "./managed/session.js";
import { createPushClient, type PushClient } from "./managed/pushClient.js";
import { createDeviceRecord, createHandlersRecord, type DeviceRecordOptions } from "./record/deviceRecord.js";
import { organisationSecretValues } from "./policy/organisationSecrets.js";
import { configuredWatchCheck, kickWatchIntakeWith, startWatchIntake } from "./jobs/watch.js";
import { forgetOrganisationState } from "./policy/forget.js";
import { createPolicySync } from "./policy/sync.js";
import { persistEnginePause } from "./engineActivity.js";
import { settleDailyBudgetNotice } from "./guardDefaultNotice.js";
import { emitPush, registerAllHandlers, type Platform } from "./ipc/index.js";
import { runtimeStatusWithAuth, startManagedRuntimeReconciliation } from "./ipc/runtimeCommands.js";
import { startPlanUsageReads } from "./planUsage/poller.js";
import { loadClaudeSdk } from "./providers/claudeSdk.js";
import { planUsageReaders } from "./providers/planUsageReaders.js";
import { readApiKey } from "./runtimes/apiKey.js";
import { CLAUDE_SDK, resolvePackageSet } from "./runtimes/packages.js";
import { announceAddedFieldCollisions } from "./ipc/itemTypeCommands.js";
import { createInstallRequest, quitOrInstall } from "./ipc/updateCommands.js";
import { assistDeltaView, assistDoors } from "./ipc/assistCommands.js";
import { scenarioDoors } from "./ipc/scenarioCommands.js";
import { readPublishedViewFrom } from "./ipc/currentView.js";
import { watchAssistDeltas } from "./ipc/assistDeltas.js";
import { startJobScheduler } from "./jobs/scheduler.js";
import { receiveWebhook, webhookAnswerWord } from "./jobs/webhook.js";
import { createAdminMcpHost } from "./mcpHost/admin.js";
import { approvedModuleTestWriteRefusal } from "./roles/assist.js";
import { recordScenarioApprovalWithdrawal, scenarioModuleWriteRefusal } from "./roles/scenario.js";
import { createModuleChangeStaging } from "./roles/moduleChangeProposals.js";
import { createMcpHost } from "./mcpHost/index.js";
import { remoteAdminHost, remoteDispatchAnswer, remoteToolAnswer } from "./mcpHost/remote.js";
import { createInboxNotifier, notificationFor, notificationForMessage, readInboxForNotifier, remoteInboxNotifier } from "./notifications.js";
import { startOutboxDrain } from "./outbox/drainLoop.js";
import { retireForgeQueue } from "./outbox/retireForgeQueue.js";
import { retireConversationRooms } from "./ipc/retireConversationRooms.js";
import { developerPack } from "./packs/developer/index.js";
import { hasToken, rekeyJiraTokens } from "./packs/developer/jira/credentials.js";
import { forgetLegacyJiraTokenOwners, legacyJiraTokenOwners } from "./packs/developer/jira/legacyTokenOwners.js";
import { kickJiraPullWith, startJiraPull } from "./packs/developer/jira/pullSchedule.js";
import { createJiraSender } from "./packs/developer/jira/sender.js";
import { readRepositoryIntelligenceConfig, repositoryIntelligenceFingerprint, repositoryIntelligenceRoot } from "./packs/developer/repositoryIntelligence/index.js";
import { checkGitAvailable } from "./packs/developer/workspace/index.js";
import { pullRequestTargetBranch } from "./packs/developer/forge/openForItem.js";
import { itemTypeContributions } from "./packs/pack.js";
import { preflightPackPrompts, promptReader } from "./packs/promptPreflight.js";
import { syncRolePrompts, usePromptsDir } from "./roles/prompts.js";
import { resolveSearchPath } from "./process/searchPath.js";
import { runtimeRoot } from "./runtimes/install.js";
import { onRuntimeAuthInvalidated, useRuntimesCore } from "./runtimes/auth.js";
import { ACTIVE_RUNS_QUESTION, createShutdownCoordinator, shutdownChoiceOf, type ShutdownChoice } from "./shutdownCoordinator.js";
import { startAutoUpdate, startDeferredAutoUpdate, type UpdateController } from "./updater.js";

/**
 * What `startMain` hands back to whoever started it.
 *
 * There is exactly one member, and it exists for the reason phase 7a
 * exists: a caller that is not Electron has to be able to bring the
 * process down again. The desktop never calls it — the shutdown
 * coordinator inside owns every path out of an Electron process, and
 * `platform.quit()` is the last thing it does — but a test, and a
 * server binary asked to stop, need the same work done without an
 * `app.quit()` on the end of it.
 */
export interface RunningMain {
  /**
   * Stops everything this call started: the schedulers, the MCP
   * listeners, the update timer and the engine, in that order. Does not
   * end the process, and deliberately does not close the database.
   *
   * The database outlives it because the supervisor's stale-worktree
   * sweep is unawaited on purpose — releasing a directory is not
   * something the first tick may wait behind (runSupervisor.ts) — so
   * there is no moment this function can prove nothing will read a table
   * again. A closed handle would turn that into "The database connection
   * is not open" thrown from a sweep nobody is holding. The process
   * exiting is what closes it, which is what has always closed it.
   */
  stop(): Promise<void>;
  /**
   * Every effect this backend's writes cause, as the Tauri shell would announce it
   * (ipc/shellEffects.ts). For the recorder that holds ported writes to the TypeScript.
   */
  observeEffects(listener: (effect: ShellEffect) => void): () => void;
  /** What the Rust core owns this launch, as this call read it from the platform. */
  readonly rust: RustSide;
}

/**
 * Which subsystems the Rust core owns this launch (rust/CORE.md, rule 1), as `startMain` asks
 * it: a subsystem the core owns is one this process does not start. Read once from
 * `platform.rustOwns`, which the Tauri shell decided before this process started and which
 * never changes while it runs; every other platform owns nothing in Rust.
 */
export interface RustSide {
  has(subsystem: string): boolean;
}

export function rustSide(platform: Platform): RustSide {
  const owns = platform.rustOwns ?? new Set<string>();
  return { has: (subsystem) => owns.has(subsystem) };
}

/**
 * EO's main process, composed out of nothing but a `Platform`
 * (EO-318, `ARCHITECTURE.md`, "The server").
 *
 * This is the body index.ts used to hold, with every Electron call in it
 * replaced by a member of the interface. The value of the move is
 * exactly the acceptance criterion it was written to: this file can be
 * imported and run under plain Node, with a fake machine, and it serves
 * a real request over `dispatchIpc` — which is what a server binary will
 * do with the record half of the contract in the next story
 * (`ARCHITECTURE.md`, "The server").
 *
 * The order below is load-bearing and is the order it has always been
 * in. Migrations before anything reads a table; the registry filled
 * before `serveIpc` hangs a door on it; the door before
 * `openUserInterface`, because a renderer invokes IPC the moment it
 * loads. And after the window, the housekeeping no screen's first read
 * depends on (EO-566), so it does not delay the first paint — and, once
 * the window has loaded, everything that reads the OS keychain (EO-793),
 * so a keyring still starting at login cannot stall the first page.
 */
export function startMain(platform: Platform): RunningMain {
  const resources = platform.resources;
  // Nothing has moved yet (rust/CORE.md §2): each wave skips its loop below when this says so.
  const rust = rustSide(platform);
  // Set once, before anything reads a prompt: every reader — the startup
  // sync, and the Agents screen offering the default — has to resolve the
  // same directory, and in a packaged build it is not the source tree.
  usePromptsDir(resources.prompts);
  // EO's MCP service as the Rust binary when one is built (rust/eo-mcp-server), chosen once
  // here for both backends; EO_RUST_MCP=off keeps the Node file.
  useEoMcpServerBinary(rustMcpServerPath());
  // And the supervisor every delivered stdio server is wrapped in (rust/eo-mcp-supervisor),
  // in place of superviseStdioServer.mjs; EO_RUST_MCP_SUPERVISOR=off keeps the file.
  useMcpSupervisorBinary(rustMcpSupervisorPath(), resources.mcpServerSupervisor);
  // And the agents' backends that run in the Rust provider host this launch (rust/CORE.md, W6):
  // the Tauri shell says which in `rustOwns` (`provider-claude`); EO_RUST_PROVIDERS=off, or
  // EO_RUST_OFF=provider-claude, keeps the TypeScript adapter.
  const providerHost = rustProviderHostPath();
  const providerBackends = rustProviderBackends(platform.rustOwns);
  if (providerHost === null && providerBackends.size > 0) {
    console.warn("[eo] rust/eo-provider-host is not built (pnpm rust:provider-host), so this launch runs every agent on its TypeScript adapter.");
  }
  useRustProviders(providerHost === null ? null : { host: providerHost, backends: providerBackends });

  // EO-655: ask the person's login shell for its PATH, so the tools EO
  // runs for them — `gh`, `glab`, a module's binaries — are found where
  // their terminal finds them. In the background and under a time limit:
  // startup never waits, and until it answers everything searches the
  // inherited PATH plus the fixed folders.
  void resolveSearchPath();

  const userDataPath = platform.userDataPath;
  console.log(`[eo] userData path: ${userDataPath}`);

  const dbPath = join(userDataPath, "eo.db");
  const dbHandle = openDb(dbPath);
  const { db } = dbHandle;

  // Asked before the migrations and answered after them, because this
  // is the only moment a database EO is creating can be told from one
  // it is upgrading (EO-211). A default guard applied to an
  // installation that ran without one is news; the same default on a
  // database being born with it is not.
  const newInstallation = isNewDatabase(db);

  try {
    runMigrations(db, resources.migrations);
  } catch (error) {
    console.error("[eo] migration failed, refusing to start:", error);
    platform.showErrorBox(
      "EO failed to start",
      "A database migration failed. EO will not start with a " + `partially migrated database.\n\n${String(error)}`,
    );
    platform.exit(1);
    // Reached only where `exit` does not end the process — a fake
    // machine in a test. The handle is closed rather than leaked, and
    // the caller gets a `stop` that has nothing left to do.
    dbHandle.close();
    return { stop: () => Promise.resolve(), observeEffects: () => () => undefined, rust };
  }

  // Immediately after the migrations, because `app_settings` does not
  // exist until they have run. Nothing said here, ever — this is the
  // installation writing down that it was born under the ceiling, so
  // the first tick has nothing to announce.
  if (newInstallation) settleDailyBudgetNotice(db);

  // KAN-22: tokens are files, so migration 0017 could not move them
  // from the repositories that held them to the connections that now do.
  // Idempotent and skipped entirely once done, so it costs a few
  // statements on every launch and saves everyone re-entering a
  // credential they already gave us.
  //
  // The pairing comes from what 0072 wrote down, not from the
  // bindings. A token file is named after the repository that held it,
  // and a workspace keeps the id its repository had (KAN-130) — but
  // which *connection* that repository's token was for is no longer in
  // the schema to be read, since a project keeps one binding and the
  // rest of the `jira_connection_id` values went with the table. A
  // project whose repositories used two Jira accounts would otherwise
  // have the first one's token moved onto the survivor's connection
  // and the correct one deleted behind it.
  //
  // Moving a token decrypts it, so this waits for the window like
  // everything else that reads the keychain (EO-793): see
  // `startWhatReadsTheKeychain`.
  const settleLegacyJiraTokens = (): void => {
    const credentials = { directory: join(userDataPath, "credentials"), store: platform.keychain };
    const legacyOwners = legacyJiraTokenOwners(db);
    if (legacyOwners.length === 0) return;
    const rekeyed = rekeyJiraTokens(credentials, legacyOwners);
    if (rekeyed > 0) console.log(`[eo] moved ${rekeyed} Jira token(s) onto their connections`);

    // Forgotten only once none of them has a file left. A pass that
    // could not store one — the keychain unavailable — keeps the record
    // so the next launch can finish, since nothing else knows the
    // pairing any more.
    if (legacyOwners.every((owner) => !hasToken(credentials, owner.repositoryId))) {
      forgetLegacyJiraTokenOwners(db);
    }
  };

  const { migrationsApplied, latestMigrationAt } = getSchemaVersion(db);
  const latest = latestMigrationAt ? new Date(latestMigrationAt).toISOString() : "n/a";
  console.log(`[eo] schema version: ${migrationsApplied} migration(s) applied, latest at ${latest}`);

  // G-01: verify git at startup. Every worktree operation needs it, so
  // one clear line at boot beats an opaque ENOENT on the first
  // dispatch. Not fatal — EO is still usable for intake and refinement
  // without a workspace.
  void checkGitAvailable().then((result) => {
    console.log(result.ok ? `[eo] ${result.stdout}` : `[eo] ${result.error}`);
  });

  // R-01: every prompt EO wrote is brought up to the version this build
  // ships. Anything a human edited is left exactly as they left it
  // (U-06) and reported, since the Agents screen offers it there.
  const { updated, customised } = syncRolePrompts(db);
  if (updated.length > 0) console.log(`[eo] updated default prompts for: ${updated.join(", ")}`);
  if (customised.length > 0)
    console.log(`[eo] kept your edited prompt for: ${customised.join(", ")} (a newer default ships with this build)`);

  // U-04: the badge and notifications follow the inbox. Created before
  // the engine so it can be driven by engine changes rather than
  // polled — the engine already knows when a mention appeared.
  // While the Rust core owns the notifier (rust/CORE.md W2) it reads the inbox and shows what is
  // new itself, and this side tells it when to read: the baseline, and the same coalesced reads
  // the engine's announcements and messages ask for. `EO_RUST_OFF=notifier` brings it back.
  const notifier = rust.has("notifier") ? notifierInRust(platform, db) : createInboxNotifier(db, {
    // What it says is notifications.ts's (the file about when somebody
    // is interrupted); showing it is the platform's (KAN-127). Composed
    // here, which is the one place that has both.
    notify: (item) =>
      platform.notify({
        ...notificationFor(item),
        onClick: () => {
          platform.showWindow();
          // Through `emitPush` like every other push. This was a bare
          // `webContents.send` on a channel that was not in the contract
          // and that nothing subscribed to, so clicking a notification
          // raised the window and then did nothing at all.
          emitPush("navigate", { to: `/items/${item.itemId}` });
        },
      }),
    // A message from EO (EO-725) has no item: clicking it opens the Inbox.
    notifyMessage: (message) =>
      platform.notify({
        ...notificationForMessage(message),
        onClick: () => {
          platform.showWindow();
          emitPush("navigate", { to: "/inbox" });
        },
      }),
    // The dock or taskbar count, the platform's since EO-318 for the
    // same reason the toast above is.
    setBadge: (count) => platform.setBadgeCount(count),
  });
  // A message sent, answered, dismissed or swept changes the badge, and a
  // new one notifies; no item changed, so the engine's hook above does not
  // hear it.
  //
  // While the Rust core owns the loop (rust/W7D.md) the engine's announcements are the core's,
  // read in the supervisor's window: a message asks that same window, so the inbox is read once
  // a window whichever asked, as it is in one process.
  const askCore = platform.callCore;
  onPush("messages:changed", () => {
    if (!rust.has("core") || askCore === undefined) {
      notifier.scheduleRefresh();
      return;
    }
    askCore("core.supervisor.scheduleRefresh", {}).catch((error: unknown) => {
      console.error("[eo] the Rust core could not be asked to read the inbox:", error);
    });
  });

  // EO-903: whatever moves a runtime's sign-in — a sign-in finished or
  // abandoned, a key stored or removed, an install, a run refused for
  // being signed out — forgets the cached answer, and every window is
  // told to ask that runtime's status again.
  // While the Rust core owns `runtimes` (rust/CORE.md W3) the cache is the core's and what the
  // core does it announces itself; what this process still does to a runtime's sign-in (the
  // supervisor forgetting an answer a run disproved) is announced here, as it always was.
  const stopRuntimeAuthPushes = onRuntimeAuthInvalidated((provider) => emitPush("runtime:changed", { provider }));
  const runtimesInRust = rust.has("runtimes");
  const runtimesCall = platform.callCore;
  if (runtimesInRust && runtimesCall !== undefined) useRuntimesCore({ call: (method, args) => runtimesCall(method, args) });

  const managedRuntimeRoot = runtimeRoot(userDataPath);
  // The automatic update at launch: nobody pressed anything, so without
  // `runtime:changed` a window that read the status before the update
  // finished would keep the old answer until reloaded (EO-903). The core's
  // own when it owns `runtimes`, asked for here, where this one started.
  if (runtimesInRust) {
    platform.callCore?.("core.runtimes.reconcile", {}).catch((error: unknown) => {
      console.error("[eo] the Rust core could not reconcile the managed runtimes:", error);
    });
  } else {
    startManagedRuntimeReconciliation({
      root: managedRuntimeRoot,
      fetchImpl: (url, init) => fetch(url, init),
      db,
      onChanged: (provider) => {
        emitPush("config:changed", {});
        emitPush("runtime:changed", { provider });
      },
    });
  }

  // Staging areas for module changes (EO-813), in this profile. Every one
  // left on disk is a previous process's, abandoned, so they go at start;
  // the proposals frozen from them are in the database and stay.
  const moduleStaging = createModuleChangeStaging({ db, root: join(userDataPath, "module-staging") });
  moduleStaging.sweep();

  // EO-182: EO's own administrative MCP server — the whole mcpHost
  // catalogue, ungated, on a loopback port, for the system agent.
  //
  // Built here rather than beside its start below for the same reason
  // its neighbour is, plus one of its own: the engine is constructed
  // on the next line and has to close over `endpoint`, while the
  // socket cannot be bound until `registerAllHandlers` has filled the
  // registry it dispatches through. Construction starts nothing, so
  // the closure simply answers null until it does.
  // A scenario chat never changes its module itself (EO-356): while one
  // is running, this server refuses to save, approve or archive that
  // module before anything is written.
  let agentWriteBridge: AgentWriteBridge | null = null;
  // And in the help chat, an approved module's test cases are changed on
  // a card the person applies (EO-499): `module_test_save` and
  // `module_test_delete` are refused on one unless its scenario chat is
  // the turn running. When that turn's case write withdraws the approval,
  // EO records it against the turn from the call's own answer, so the
  // scenario chat can say so under the reply (EO-501).
  const refuseAdminCall = (tool: string, args: unknown): string | null =>
    scenarioModuleWriteRefusal(db, tool, args) ?? approvedModuleTestWriteRefusal(db, tool, args);
  const observeAdminCall = (tool: string, args: unknown, data: unknown): void => recordScenarioApprovalWithdrawal(db, tool, args, data);
  const adminMcpHost = createAdminMcpHost({ db, version: platform.version, refuseCall: refuseAdminCall, observeCall: observeAdminCall });
  // While the Rust core owns `mcp` (rust/CORE.md W4) both hosts are the core's: the admin host's
  // URL and its per-turn leases are asked of it, and a tool call is answered here when it asks
  // (`mcpHost/remote.ts`). `adminMcpHost` and `mcpHost` below are then never started.
  const mcpInRust = rust.has("mcp") && platform.callCore !== undefined;
  const callMcpCore = (method: string, args: unknown): Promise<unknown> =>
    platform.callCore === undefined ? Promise.reject(new Error("no Rust core")) : platform.callCore(method as `core.${string}`, args as Record<string, unknown>);
  const remoteAdmin = remoteAdminHost(callMcpCore);

  // One store, built before the record and the engine because both
  // write into it: the files a run produced are copied here and
  // attached to the item's output (EO-299), and a file that arrives
  // from another desktop lands here too (EO-324). The Jira pull below
  // is handed the same instance — two would be two views of one
  // directory, which is a thing to avoid rather than a thing that
  // happens to work.
  const attachmentStorage = new AttachmentStorage(join(userDataPath, "attachments"));

  // EO-526: Discussions and the Architecture panel are gone, and so are
  // their conversations. As soon as there is somewhere to remove their
  // files from, and long before the engine starts: every row is deleted
  // by the time this call returns, so nothing can reconcile or dispatch
  // against one, and only the files are left to go in the background. On
  // the organisation server as well, which starts here too.
  void retireConversationRooms(db, attachmentStorage).then(
    (count) => {
      if (count > 0) console.log(`[eo] deleted ${count} conversation(s) from Discussions and the Architecture panel, which no longer exist`);
    },
    (error: unknown) => console.error("[eo] could not finish deleting the conversations Discussions and the Architecture panel left behind:", error),
  );

  // EO-730: the files on the project and job threads migration 0168
  // retired. Their rows went with the threads; their bytes go here.
  void removeRetiredAttachmentFiles(db, attachmentStorage).then(
    (count) => {
      if (count > 0) console.log(`[eo] removed ${count} file(s) from retired project and job threads`);
    },
    (error: unknown) => console.error("[eo] could not remove the files the retired project and job threads left behind:", error),
  );

  // This machine's sign-in to an organisation server, if it has one
  // (EO-323). Its own directory under `userData`, beside the other
  // secret stores and for the same reason: clearing one kind of secret
  // must not be able to disturb another.
  //
  // Built before the engine since EO-324, because the engine needs the
  // record and *which* record this is depends on the sign-in.
  const session = { db, directory: join(platform.userDataPath, "managed"), store: platform.keychain };
  // Where the organisation's named values live on this machine (EO-328,
  // ARCHITECTURE.md, "Secrets"). Built here because three things need the same one: the engine
  // spends them, the IPC handlers list their names, and — on a server —
  // the door hands them to the devices that asked.
  const organisationSecrets = { directory: join(userDataPath, "organisation-secrets"), store: platform.keychain };
  /**
   * What this machine does when it learns it was turned out (EO-323,
   * EO-328).
   *
   * Two things, and the second was missing. It **announces**, because a
   * revocation is a state change nobody asked for: every open window is
   * rendering a signed-in session and nothing else would tell them
   * otherwise. And it **forgets what the organisation gave it** — the
   * secret values and the cached policy — because a revoked desktop that
   * kept them would go on injecting somebody else's credentials into
   * every module it ran for the projects it still schedules, and go on
   * enforcing an allowed-backends list from a record it no longer
   * belongs to (review).
   *
   * One function, passed to both seams that can learn it: the ordinary
   * request client's `onRevoked` and the push stream's `onSignedOut`.
   * Either can be the first to meet the 401, and `markRevoked` answers
   * whether the transition was this one — so this runs once per
   * revocation however many requests were in flight when the admin
   * pressed the button.
   */
  const turnedOut = (): void => {
    forgetOrganisationState(db, organisationSecrets);
    emitPush("config:changed", {});
  };
  const managed = createManagedDirectory(session, { onRevoked: turnedOut });

  /**
   * The record this desktop talks to (EO-324, ARCHITECTURE.md, "The record").
   *
   * One object for both topologies, because that is the whole claim of
   * this phase: solo mode is this process being its own record with a
   * local lease, and managed mode is the same interface with a network
   * in the middle. Nothing downstream — the supervisor, the IPC
   * commands behind a drag — asks which it has.
   *
   * The sign-in is read per call rather than captured, so signing in
   * and out takes effect on the next tick rather than on the next
   * launch. That matters more than it sounds: a signed-in desktop still
   * scheduling locally is invariant #1 broken, and a relaunch is not
   * something a person knows they owe.
   */
  // While the Rust core owns the loop (rust/W7D.md, "The flip", step 2) the device record is the
  // core's: it syncs, queues and answers its supervisor, and reads this machine's sign-in itself.
  // What this process keeps is the record the IPC handlers ask (`createHandlersRecord`): the same
  // routing per item, the replica marker, and the queue for what only it writes.
  const recordInCore = rust.has("core") && platform.callCore !== undefined && platform.tellCore !== undefined;
  const recordOptions: DeviceRecordOptions = {
    db,
    // A server *is* the record; a desktop has one elsewhere. Not
    // inferable from the transport, which is null in both cases for
    // opposite reasons — see `DeviceRecordOptions.isTheRecord`.
    isTheRecord: !platform.hasMachine,
    transport: () => managed.client(),
    deviceId: () => deviceIdentity(session),
    // Where a file this desktop posts is read from on its way to the
    // record, and where one from another desktop is written (EO-324,
    // `ARCHITECTURE.md`, "The record": attachments sync because they are
    // comments). The same store every other attachment lives in.
    attachments: attachmentStorage,
    // Both halves of what a sync changes are things an open screen is
    // already showing: the board (an item that moved on the record) and
    // the sync line itself (how long this machine has been out of touch,
    // and how much is queued behind it).
    onSyncChange: () => {
      emitPush("items:changed", {});
      emitPush("config:changed", {});
    },
    // A transcript hears this rather than either of those, and a run
    // going on another machine reaches it by no other way.
    onRunEvents: (runId) => emitPush("runs:progress", { runId }),
    // …and the organisation's policy, taken on the same tick (EO-328,
    // ARCHITECTURE.md, "Policy"). Rate-limited on its own terms — see `createPolicySync` —
    // because the engine ticks far more often than an admin publishes.
    policySync: createPolicySync({
      db,
      client: () => managed.client(),
      secrets: organisationSecrets,
      // The secrets key, never the device token (EO-328, ARCHITECTURE.md, "Secrets"): the
      // token is what a renderer holds, and the route deliberately
      // refuses it.
      secretsKey: () => readSecretsKey(session),
      // Where a publish this machine could not take is said out loud.
      // `readAttachmentEnv`'s precedent: the log is the right place for
      // a fact about the installation rather than about somebody's work.
      onProblem: (line) => console.warn(`[eo] ${line}`),
    }),
  };
  const deviceRecord = recordInCore ? null : createDeviceRecord(recordOptions);
  const record = deviceRecord ?? createHandlersRecord(recordOptions);
  /** `record.sync(reason)`, whichever process holds the device record. */
  const syncRecord = async (reason: "published"): Promise<void> => {
    if (deviceRecord !== null) {
      await deviceRecord.sync(reason);
      return;
    }
    await platform.callCore?.("core.supervisor.syncRecord", { reason }).catch((error: unknown) => {
      console.warn(`[eo] the Rust core's device record could not sync: ${String(error)}`);
    });
  };

  const demoProviderDelayMs = Number.parseInt(process.env["EO_E2E_AGENT_DELAY_MS"] ?? "", 10);
  // What this installation is *about*, as a value (KAN-144). The
  // engine takes whatever packs it is given and folds them into the
  // supervisor's options; naming the developer one here rather than
  // letting `createEngine` assume it is what makes the choice a line
  // somebody can read, and what a second pack will be added to.
  const engineOptions = {
    db,
    dbPath,
    onWake: (listener: () => void) => platform.onWake(listener),
    isOnline: () => platform.isOnline(),
    sleeps: platform.sleeps,
    eoMcpServerPath: resources.eoMcpServer,
    mcpServerSupervisorPath: resources.mcpServerSupervisor,
    codexSearchHookCommandPath: resources.codexSearchHookCommand,
    moduleHostPath: resources.moduleHost,
    // Beside the Jira token, under the same keychain and the same rule:
    // secrets go to the OS keychain and never into SQLite (ARCHITECTURE.md, "Secrets").
    moduleSecrets: { directory: join(userDataPath, "module-secrets"), store: platform.keychain },
    // EO-328: and what the organisation published, which wins over both
    // of the person's own. Filled by `policy/sync.ts` from the record
    // rather than by anybody typing into a field, and its own directory
    // so that signing out can forget all of these and none of theirs.
    organisationSecrets,
    // EO-84: the Claude API key, if there is one. Read at each spawn
    // and injected as ANTHROPIC_API_KEY — the same keychain, the same
    // directory as the Jira tokens, and never the database.
    apiKeys: { directory: join(userDataPath, "credentials"), store: platform.keychain },
    // EO-104: the values behind the variable names an attached MCP
    // server declares, spent by both providers. The same directory the
    // Servers screen writes into — a second one would have the screen
    // say a value is set while the dispatch found none. Read at spawn
    // and put in the CLI's environment: never on its command line and
    // never in the generated files.
    mcpServerSecrets: { directory: join(userDataPath, "mcp-server-secrets"), store: platform.keychain },
    // And where those generated files go (EO-107). Under `userData`
    // rather than in the item's checkout, which `verify.ts` requires
    // to be clean before anything merges.
    toolDirectoryRoot: join(userDataPath, "agent-tools"),
    // EO-378: and where each locked-down Codex agent's own Codex home
    // goes — its sign-in and saved conversations linked in from the
    // person's, and nothing else of theirs.
    codexHomeRoot: join(userDataPath, "codex-homes"),
    // And where one goes instead when it cannot be made there: EO's
    // folder in their profile (until EO-774, also where a Windows hard
    // link went that could not cross drives).
    codexHomeAlternateRoot: join(homedir(), ".eo", "codex-homes"),
    // And where EO's own administrative server is, for the one agent
    // whose allowlist names it (EO-182). Asked per dispatch: this is
    // null until the socket below is bound.
    adminMcp: () => (mcpInRust ? remoteAdmin.endpoint() : adminMcpHost.endpoint()),
    // EO-543: where the `eo` server hands every write an agent asks for,
    // so the tool answers with what EO actually wrote. Null until the
    // socket below is bound.
    agentWriteBridge: () => agentWriteBridge,
    // EO-813: where assistant and scenario turns stage a module change
    // before freezing it. Swept below: nothing staged outlives a process.
    moduleStaging,
    // A-08: fetched agent CLIs live beside the app's other state, not
    // inside the bundle, which on macOS is signed and read-only.
    runtimeRoot: managedRuntimeRoot,
    // EO-149: and where the fetched index binary goes. Beside the
    // runtimes rather than inside them — it is not an agent runtime,
    // and it must not appear in that settings screen.
    repositoryIntelligenceRoot: repositoryIntelligenceRoot(userDataPath),
    // Where the files a run produced are kept (EO-299): the same
    // managed store every other attachment goes into, so a report
    // drafted on a folder workspace is a file on the item like any
    // other rather than a second kind of thing with its own lifetime.
    artifactStore: attachmentStorage,
    // Coalesced (EO-557): a burst of changes reads the inbox once a window.
    onDomainChange: () => notifier.scheduleRefresh(),
    // The record, and which device this machine is on it (EO-324).
    // Shared with the IPC commands rather than a second one: a person
    // dragging a card and an agent finishing a run are talking to the
    // same record.
    record,
    deviceId: () => deviceIdentity(session),
    // …and whether this process is a device at all (EO-324, ARCHITECTURE.md, "The record"), and
    // which kind of one (EO-330, ARCHITECTURE.md, "Where a job runs").
    //
    // Both processes run a device loop now. A server is still the
    // record — it schedules, it leases, and almost all of the work
    // happens on the desktops that ask it for some — but placement gave
    // it work of its own: a job a person deliberately put on the
    // organisation server, checked when they put it there against
    // everything the pipeline needs. A server that ran no device loop
    // would file those items every morning and leave them standing.
    //
    // What stops it contending for a desktop's work is not this flag
    // but `runsWhere`: the record offers a server only server-placed
    // items, so the loop below is never handed a dispatch that needs
    // somebody's login or somebody's disk.
    dispatches: true,
    runsWhere: (platform.hasMachine ? "device" : "server") as JobRunsOn,
    ...(Number.isFinite(demoProviderDelayMs) && demoProviderDelayMs > 0 ? { demoProviderDelayMs } : {}),
  };
  const packs = [developerPack(engineOptions)];
  // The loop itself (rust/W7D.md, S5): where the Rust core owns `core`, its supervisor is the
  // loop, and this process starts none. The packs are still folded and installed here — the IPC
  // handlers read the registry, the kinds and the gate with no engine in hand, and the core asks
  // the pack over `call pack.*` (`shell/coreLoop.ts`) — and the handlers get an engine whose only
  // live method is `notifyStateChange`, the link's `effect stateChanged`.
  const coreInRust = rust.has("core") && platform.callCore !== undefined && platform.tellCore !== undefined;
  const callCore = (method: `core.${string}`, args: Record<string, unknown> = {}): Promise<unknown> =>
    platform.callCore?.(method, args) ?? Promise.reject(new Error("this platform has no Rust core"));
  const tellCore = (effect: ShellEffect): void => platform.tellCore?.(effect);
  const localEngine = coreInRust ? null : createEngine(engineOptions, packs);
  const installedPacks = coreInRust ? installPacks(engineOptions, packs) : null;
  // The engine's nudges, as the Tauri shell's recorder hears them (ipc/shellEffects.ts): a
  // handler that tells the engine something changed is observed doing so, so a write ported to
  // Rust is held to telling it too. Nothing observes outside a recording. Under `core` the
  // handler's nudge is the RemoteEngine's effect to the core, observed as it is told (S7); a
  // nudge the core makes itself is observed on the core's side and never told to this process
  // (`Bus::state_changed`, rust/W7D.md, F1), so each is observed once, where it is made.
  const effectObservers = new Set<(effect: ShellEffect) => void>();
  const nudgeCore = (effect: ShellEffect): void => {
    for (const observe of effectObservers) observe(effect);
    tellCore(effect);
  };
  const engine: EngineHandle = localEngine ?? createRemoteEngine(nudgeCore, callCore);
  if (localEngine !== null) {
    const notifyEngine = localEngine.notifyStateChange;
    localEngine.notifyStateChange = (options) => {
      for (const observe of effectObservers) observe({ kind: "stateChanged", promptly: options?.promptly === true });
      notifyEngine(options);
    };
  }
  // What this process writes, told to the core's listeners while it owns the loop; what the
  // core told this process is not told back (`relayingFromCore`).
  let relayingFromCore = false;
  const stopTellingCore = coreInRust ? tellCoreOfWrites(db, tellCore, () => relayingFromCore) : () => {};
  /**
   * The shutdown coordinator's engine while the core owns the loop: each step asked of the core's
   * supervisor, until the flip has the shell answer `closeRequested` itself. The one question the
   * coordinator asks synchronously, how many runs are going, is answered from the rows the core
   * keeps them in (every run it drives is `queued` or `running` there).
   */
  const coreStep = (method: `core.${string}`, args: Record<string, unknown> = {}): Promise<void> =>
    callCore(method, args).then(
      () => undefined,
      (error: unknown) => console.warn(`[eo] the Rust core's supervisor did not answer ${method}: ${String(error)}`),
    );
  const shutdownEngine: ShutdownEngine =
    localEngine ??
    {
      activeRunCount: () => listActiveRuns(db).length,
      beginClose: (opts) => void coreStep("core.supervisor.beginClose", { cancelRunning: opts?.cancelRunning === true }),
      waitForIdle: () => coreStep("core.supervisor.waitForIdle"),
      shutdown: () => coreStep("core.supervisor.shutdown"),
    };

  // KAN-129: every installed pack's item types, on first run and on
  // upgrade — the same bargain `syncRolePrompts` makes above. After
  // the fold, so two packs claiming one slug are refused before either
  // is written, and before `start()`, so nothing dispatches against a
  // project whose types have not arrived yet.
  const seeded = syncItemTypes(db, itemTypeContributions(packs));
  if (seeded.created.length > 0) console.log(`[eo] seeded item types: ${[...new Set(seeded.created)].join(", ")}`);
  // EO-735: a pack field that would share a name with one a project
  // added is refused, and the person told why.
  announceAddedFieldCollisions(db, seeded.collisions, !platform.hasMachine);

  // EO-421: the output schemas a role's agent used to carry in its
  // config become that role's action definitions. After the fold for the
  // reason above and one more — which entries are a pack's own role
  // restating its own shipped action depends on the fold — and before `start()`, so
  // no dispatch is resolved against a role whose definitions have not
  // been written yet.
  const adopted = migrateCarriedSchemas(db);

  // EO-531: pipelines that predate template origins get one, once, by
  // matching their step ids against the template versions the app ships.
  // On a new installation this is what gives the seeded Delivery its
  // origin. Before `start()`, for no stronger reason than that nothing
  // after it should see a pipeline half-way through being given one.
  const templateHistory = loadTemplateHistory(resources.gallery);
  const backfilled = backfillPipelineOrigins(db, templateHistory);
  for (const origin of backfilled.recorded) console.log(`[eo] pipeline ${origin.pipelineId} comes from template ${origin.slug} ${origin.version}`);
  // EO-939: a base recorded under a version number this build's history
  // does not have, or has with another graph, is moved onto the shipped
  // version it matches, so the updates below compare from a base EO
  // shipped rather than skipping every version numbered below it.
  for (const rebased of rebaseUnknownOrigins(db, templateHistory, { isTheRecord: !platform.hasMachine })) {
    console.log(
      rebased.outcome === "rebased"
        ? `[eo] pipeline ${rebased.pipelineId}: template ${rebased.slug} base ${rebased.from} is not a shipped version; re-based onto ${rebased.to}`
        : `[eo] pipeline ${rebased.pipelineId}: template ${rebased.slug} base ${rebased.from} matches no shipped version; its updates cannot be applied`,
    );
  }

  // EO-766: no pipeline is shared between projects any more. Where one
  // still is — the seeded Delivery, on an installation whose first
  // project was not made from its template — the oldest project keeps it
  // and every other gets its own copy, with its work moved onto it.
  // After the backfill, so each copy remembers the template its original
  // does; before the template updates, so the copies take them too.
  // Each copied step takes its original's module secrets with it, so
  // this is the same directory the engine reads them from. Should the
  // split fail, it is undone whole, the pipeline stays shared among the
  // projects as before, the person is told, and it is tried again on the
  // next launch (`splitSharedPipelinesOrHold`).
  for (const split of splitSharedPipelinesOrHold(db, { moduleSecrets: engineOptions.moduleSecrets, isTheRecord: !platform.hasMachine })) {
    const copies = split.copies.map((copy) => `${copy.pipelineId} for project ${copy.projectId} (${copy.movedItems} items moved)`).join(", ");
    console.log(`[eo] pipeline ${split.pipelineId} is project ${split.keptBy}'s now${copies === "" ? "" : `; copies: ${copies}`}`);
  }

  // EO-918: the record holds no copies of anybody's messages, whatever
  // 0186's backfill — which cannot tell its database from a desktop's —
  // took some of them for.
  if (!platform.hasMachine) markEveryMessageOwn(db);

  // EO-532: and each pipeline whose template has shipped a newer version
  // than its base is compared three ways and, where nothing conflicts,
  // updated as a new version — the way template changes reach installed
  // pipelines now, instead of a guarded migration. After the backfill, so
  // a pipeline given its origin this launch is compared this launch.
  // A desktop leaves alone what it follows from its organisation's
  // record; the record compares those itself, running this same line.
  const updateTemplates = (): void => {
    for (const update of applyTemplateUpdates(db, templateHistory, { isTheRecord: !platform.hasMachine })) {
      const what =
        update.outcome === "applied"
          ? `updated as v${update.version}`
          : update.outcome === "caught-up"
            ? "already had every change"
            : update.outcome === "waiting"
              ? `waiting for the person to choose the ${update.kinds.join(", ")} agent`
              : "held: it conflicts";
      console.log(`[eo] pipeline ${update.pipelineId}: template ${update.slug} ${update.from} → ${update.to}, ${what}`);
    }
  };
  updateTemplates();
  // An update that waited on the person's choice of agent for the steps
  // it adds (EO-877) is compared again the moment they answer.
  onMessageAnswered(TEMPLATE_AGENT_CHOICE_SOURCE, (answeredIn, message) => {
    if (answeredIn === db && chooseTemplateAgent(db, message)) updateTemplates();
  });
  const named = (entries: readonly { role: string; action: string }[]): string => entries.map(({ role, action }) => `${role}/${action}`).join(", ");
  if (adopted.defined.length > 0) console.log(`[eo] action definitions written from agent config: ${named(adopted.defined)}`);
  for (const refused of adopted.refused) {
    console.warn(`[eo] could not turn the ${refused.role} role's "${refused.action}" schema into an action definition, so it is left in the agent's config and is not in force: ${refused.problems.join(" ")}`);
  }

  /**
   * And this desktop listening to its organisation's record (EO-324,
   * ARCHITECTURE.md, "The record", "The server").
   *
   * The inbound half. Without it everything this machine does reaches
   * the record within a tick and nothing the record has reaches this
   * machine until its own tick comes round — so a colleague's move
   * appeared here five seconds late at best, and the first acceptance
   * criterion's *"a move on one appears on the other"* was true only in
   * the way a clock is right twice a day.
   *
   * A push carries no data (`ipcPushContract`), so the whole of what it
   * does with one is sync: the same sync the tick does, which is what
   * keeps a pushed change and a polled one from being two paths that
   * could disagree.
   *
   * Inert on a solo desktop: `session()` answers null, and the loop
   * waits rather than ends — somebody may sign in without relaunching.
   *
   * Started with the engine, once the window has loaded (EO-793): its
   * first `session()` reads the device token out of the keychain.
   */
  let pushes: PushClient | null = null;
  const startPushes = (): PushClient => createPushClient({
    session: () => {
      const status = sessionStatus(session);
      if (status.state !== "signed-in") return null;
      const token = readToken(session);
      return token === null ? null : { address: status.address, token };
    },
    onChanged: async () => {
      // `published`, not a poll (EO-328, review). A push is the record
      // saying *this changed*, and the policy sync's rate limit — which
      // is there to stop a laptop asking for a list of credentials every
      // few seconds — was swallowing it. An admin who disallowed a
      // backend then watched this device go on dispatching to it for up
      // to a minute, and the acceptance criterion is that it *cannot*
      // dispatch rather than that it stops shortly.
      //
      // Awaited before the tick below, so the dispatch that follows
      // reads the policy that has just arrived rather than the one it
      // replaced.
      await syncRecord("published");
      // And the tick, because what arrived may be work: an item the
      // record has just moved onto a step this machine staffs is a
      // dispatch that should not wait for the interval.
      engine.notifyStateChange();
    },
    onSignedOut: () => {
      // The push stream's own path to the same fact, and the same
      // answer to it — see `turnedOut`. A device can be revoked while
      // it is holding a stream open and making no requests at all.
      if (markRevoked(session)) turnedOut();
    },
  });

  // J-04: whatever the outbox is still holding, including anything a
  // previous process queued and never got to send.
  const jiraContext = { credentials: { directory: join(userDataPath, "credentials"), store: platform.keychain } };
  // The interval is settable so an end-to-end test does not have to
  // wait out twenty seconds to watch one push land. Nothing else
  // reads it, and the default is what ships.
  // Before the drain, not after: a queue must not be half in the old
  // world and half in the new one while something is reading it.
  const retired = retireForgeQueue(db);
  if (retired > 0) console.log(`[eo] retired ${retired} pull request(s) the old forge queue was still holding`);

  // While the Rust core owns `outbound` (rust/CORE.md W2) it runs the outbox drain, the Jira
  // pull and both sweeps, each started when this process would have started its own
  // (`callOutbound`), and an attach's kick goes to its pull (`core.jira.kick`);
  // `EO_RUST_OFF=outbound` brings them all back here. The forge queue's retirement above stays
  // here: it runs once, before anything drains, and writes rows nothing drains any more.
  const outboundInRust = rust.has("outbound");
  const callOutbound = (method: `core.${string}`): void => {
    platform.callCore?.(method, {}).catch((error: unknown) => {
      console.error(`[eo] the Rust core could not answer ${method}:`, error);
    });
  };
  const stopRustJiraKick = outboundInRust ? kickJiraPullWith(() => callOutbound("core.jira.kick")) : () => {};

  const drainInterval = Number.parseInt(process.env["EO_OUTBOX_INTERVAL_MS"] ?? "", 10);
  // Its launch tick reads the Jira token, so it waits for the window
  // (EO-793), like the Jira pull and the watch jobs below.
  const startOutbox = (): (() => void) => outboundInRust ? () => {} : startOutboxDrain(
    db,
    { jira: createJiraSender(jiraContext, (itemId) => emitPush("items:changed", { itemId })) },
    Number.isFinite(drainInterval) && drainInterval > 0 ? drainInterval : undefined,
  );

  // KAN-33: finished work leaves the project on its own. At launch as
  // well as on the timer — a desktop app closed every evening would
  // otherwise never reach a daily tick.
  // `announceSweep` logs it and pushes `items:changed` (EO-384), so a
  // window open across the sweep stops counting what it put away.
  // While the Rust core owns `outbound` it runs both sweeps, their launch pass asked for here,
  // where this process's own would have run (`core.outbound.sweep`).
  if (outboundInRust) callOutbound("core.outbound.sweep");
  const stopArchiveSweep = outboundInRust ? () => {} : startArchiveSweep(db, { onSwept: announceSweep });
  // EO-725: a handled message is deleted 7 days after it was handled, and
  // nobody keeps more than 100 handled ones. Open ones are never touched.
  const stopMessageSweep = outboundInRust ? () => {} : startMessageSweep(db);

  // EO-304's loop, now that EO-306 has given it something to fire: a
  // `schedule` job's occurrences, caught up within their grace or
  // skipped out loud. At launch as well as every minute, which is what
  // makes a laptop opened at 09:10 file the 08:00 report within
  // seconds (ARCHITECTURE.md, "Schedules, and a machine that was off").
  // While the Rust core owns `jobs` (rust/CORE.md §2, W1) it runs this loop and the watch intake
  // below, and a resumed watch job's kick goes to it; `EO_RUST_OFF=jobs` brings both back here.
  const jobsInRust = rust.has("jobs");
  const stopJobScheduler = jobsInRust
    ? () => {}
    : startJobScheduler(db, {
        // Where a released webhook event's payload is kept (EO-332, ARCHITECTURE.md, "Webhooks").
        // The same instance everything else attaches through — two would be
        // two views of one directory.
        webhooks: { storage: attachmentStorage },
      });
  const stopRustWatchKick = jobsInRust
    ? kickWatchIntakeWith(() => {
        platform.callCore?.("core.jobs.kickWatch", {}).catch((error: unknown) => {
          console.error("[eo] the Rust core's watch intake could not be kicked:", error);
        });
      })
    : () => {};

  // EO-753: each watch job's module, run as an intake check while EO is
  // open, and what it finds filed on the job's pipeline. On a machine
  // only — a watch job runs on the person's, never the organisation
  // server — and outside the dispatcher, so it takes no item's slot.
  const startWatches = (): (() => void) => platform.hasMachine && !jobsInRust
    ? startWatchIntake(db, {
        check: configuredWatchCheck(db),
        onFiled: (itemId) => {
          emitPush("items:changed", { itemId });
          engine.notifyStateChange();
        },
      })
    : () => {};

  // EO-896: each signed-in backend's plan windows, read at start and
  // every five minutes so the rail's Usage bars move while nothing runs.
  // On a machine only — the CLIs are this desktop's — and with the
  // keychain's loops, since a Claude read on a key EO holds reads it.
  const startPlanUsage = (): (() => void) => {
    if (!platform.hasMachine) return () => {};
    // Under `core` with `runtimes` the core reads them into its own store, which `planUsage:get` answers from (W8 C4b).
    if (coreInRust && rust.has("runtimes")) return () => {};
    const apiKeys = { directory: join(userDataPath, "credentials"), store: platform.keychain };
    return startPlanUsageReads({
      readers: planUsageReaders({
        claudeQuery: async () => (await loadClaudeSdk(resolvePackageSet(managedRuntimeRoot, CLAUDE_SDK))).query,
        claudeApiKey: () => readApiKey(apiKeys, "claude"),
      }),
      status: async (provider) => (await runtimeStatusWithAuth({ root: managedRuntimeRoot, fetchImpl: (url, init) => fetch(url, init), db, apiKeys }, { provider })).runtime,
    });
  };

  // Jira, the other way round: comments and edits written there reach
  // the project without anyone asking. Reads only — status stays EO's.
  const startJiraPullLoop = (): (() => void) => outboundInRust ? () => {} : startJiraPull(db, jiraContext, {
    attachmentStorage,
    onPulled: (result) => {
      if (result.comments > 0 || result.edits > 0 || result.attachments > 0) emitPush("items:changed", {});
    },
  });

  // A draft's test-fix loop (EO-586): a trial item ending, parking, failing
  // past its attempts or reaching a person's step wakes the assistant in
  // the conversation the trial came from, and a person's answer to a
  // guardrail stop is read. Hooked at the writes, so every path is.
  // Under `core` the core listens (S10b); this process keeps only what its handlers reach.
  const stopTrialLoop = installTrialLoop(db, { engine, attachmentStorage }, { listen: !coreInRust });

  // The MCP server for external clients (Claude Code, Codex, Claude
  // Desktop). Built here rather than beside its start below, because
  // the shutdown coordinator closes over it and is registered on
  // `before-quit` before that point — constructing it later would put
  // a temporal-dead-zone reference in the one path that runs when the
  // app is already trying to exit.
  //
  // Building it starts nothing. It is off unless someone has turned it
  // on, and `reconcile` never throws: a busy port or a missing keychain
  // leaves it stopped with a reason, and the app carries on. Nothing in
  // EO calls through it, so there is no state where the app is degraded
  // because a socket did not open.
  const mcpTokens = { directory: join(userDataPath, "mcp"), store: platform.keychain };
  const mcpHost = createMcpHost({ db, version: platform.version, tokens: mcpTokens });

  // P-01: check for updates on a packaged build only. Failures are
  // logged, never fatal — the user's agents are mid-run.
  //
  // EO-201: and nothing is downloaded by it. The six-hourly check stays
  // — it is what lets the Updates section already know an update is
  // waiting the first time somebody opens it — but fetching a release
  // is now a decision somebody makes.
  //
  // Built here because both the shutdown coordinator below and the
  // update handlers close over it, and built *synchronously* so that
  // there is never a moment where an installed build has no answer:
  // the updater arrives through the platform's dynamic import, and
  // until it does `startDeferredAutoUpdate` stands in with an error.
  //
  // The same two variables electron-updater reads for itself, and in
  // the same order. Neither is needed — the release feed is public — and
  // electron-updater uses whichever is set without being told; it is
  // read here only so the startup log says which way the feed is read.
  const updateToken = process.env["GH_TOKEN"] ?? process.env["GITHUB_TOKEN"];
  // While the Rust core owns `view` (rust/CORE.md W2) the shell answers `updates:*` itself, and
  // what is left here is a controller that never stages anything, for the quit path's question.
  const viewInRust = rust.has("view");
  const updates = viewInRust ? noUpdater() : startDeferredAutoUpdate({
    deps: {
      isPackaged: platform.isPackaged,
      ...(updateToken ? { token: updateToken } : {}),
      // EO-698: the Mac builds are ad-hoc signed and electron-updater
      // cannot install over them, so there EO checks and never downloads,
      // and the renderer sends the person to the release page. Decided
      // here and carried on the status, so the renderer never sniffs it.
      manual: process.platform === "darwin",
      // The one push that carries state rather than saying "ask again"
      // — see the argument beside `updates:progress` in the contract.
      // The updater's event stream is the only copy of a download's
      // progress there is.
      onProgress: (percent) => emitPush("updates:progress", { percent }),
      // And the one that does follow the rule. This is what reaches a
      // Settings section that was already open when the six-hourly
      // check answered.
      onStatusChange: () => emitPush("updates:changed", {}),
    },
    // Whatever this platform replaces itself with, if anything (EO-318).
    // The dynamic import of electron-updater that used to be written out
    // here went with the Electron build (rust/W8.md L2): no platform
    // loads an updater now, so this answers `undefined`.
    load: () => platform.loadAutoUpdater(),
    // The placeholder answered while the module loaded; whatever
    // replaced it is a different answer, and an open section should not
    // have to wait for a refetch to hear it.
    onReplaced: () => emitPush("updates:changed", {}),
  });

  // The snapshot of the screen is the core's while it owns `view`: `view:current` and the
  // assistant's board ask it for what it holds.
  if (viewInRust) {
    readPublishedViewFrom(async () => {
      const held = await (platform.callCore?.("core.view.published", {}) ?? Promise.resolve(null));
      return ViewSnapshotSchema.nullable().parse(held);
    });
  }

  /**
   * Set once the process is on its way down, by whichever way out came
   * first: nothing that has not started yet starts after it.
   */
  let stopping = false;
  /** The loops `startWhatReadsTheKeychain` started, for stopping. */
  const keychainLoops: (() => void)[] = [];
  /**
   * Under `core`, the core's supervisor started and its reconcile done (S7): `engine.start()`
   * reconciles before the inbox baseline below is read, in one process, and the core's start
   * answers once its reconcile has, so the baseline reads what the reconcile said. Settled at
   * once without the core, and by a stop that comes first.
   */
  let coreStartSettled: () => void = () => {};
  const coreStarted = coreInRust
    ? new Promise<void>((resolve) => {
        coreStartSettled = resolve;
      })
    : Promise.resolve();

  const stopBackgroundServices = (): void => {
    stopping = true;
    coreStartSettled();
    for (const stop of keychainLoops.splice(0)) stop();
    stopArchiveSweep();
    stopMessageSweep();
    stopJobScheduler();
    stopRustWatchKick();
    stopRustJiraKick();
    stopTrialLoop();
    updates.current().stop();
    // An MCP client holding the notification stream open would
    // otherwise keep the socket — and so the app — from closing.
    void mcpHost.stop();
    // The same for the internal one, which is always listening when
    // the app is up (EO-182).
    void adminMcpHost.stop();
  };

  // EO-696: set only by *Restart and update*, so an ordinary quit
  // leaves a downloaded update on disk rather than installing it.
  const installRequest = createInstallRequest();
  const shutdown = createShutdownCoordinator({
    engine: shutdownEngine,
    // Nobody to ask drains rather than keeping EO open (EO-318, `shutdownChoiceOf`).
    showActiveRunsDialog: async (): Promise<ShutdownChoice> => shutdownChoiceOf(await platform.askQuestion(ACTIVE_RUNS_QUESTION)),
    persistPause: () => persistEnginePause(db),
    stopBackgroundServices,
    // EO-201: the only place a staged update is ever installed —
    // reached after the active-agents question has already been asked
    // and answered, which is the whole reason the button routes here.
    // EO-696: and only when the button is what led to this quit.
    quit: quitOrInstall(updates.current, installRequest, () => platform.quit()),
    // *Keep EO open* withdraws a pending restart for an update, so the
    // next ordinary quit does not install it.
    onStayOpen: installRequest.withdraw,
  });
  // Every way out of the process — a window closing, the menu, the OS
  // asking — through the one coordinator that can tell a second request
  // from the first.
  platform.onBeforeQuit(shutdown.requestClose);

  registerAllHandlers(db, engine, {
    // The machine, as the handlers are allowed to see it (KAN-127).
    platform,
    session,
    // How the pickers reach the organisation's people list when this
    // installation is signed in to one. Inert otherwise: `client()`
    // answers null and every read is answered from here.
    managed,
    moduleHostPath: resources.moduleHost,
    galleryDirectory: resources.gallery,
    mcp: {
      host: mcpHost,
      tokens: mcpTokens,
      ...(mcpInRust
        ? {
            registration: async () => {
              const status = (await callMcpCore("core.mcp.status", {})) as { listeningPort?: unknown; token?: unknown } | null;
              if (typeof status?.listeningPort !== "number" || typeof status.token !== "string") return null;
              return { url: `http://127.0.0.1:${status.listeningPort}/mcp`, token: status.token };
            },
          }
        : {}),
    },
    // EO-201. `requestClose` rather than anything of the updater's own:
    // restarting into an update is a way out of the process, and the
    // coordinator owns all of those.
    updates: { controller: updates.current, requestClose: () => shutdown.requestClose(), installRequest },
    // EO-471. What has to be asked of whichever record owns a project —
    // its thread — rather than written to this database.
    record,
  });
  // An assistant chat's changes, sent as numbered deltas after every
  // `items:changed` that names one a window has open (EO-553). Before the
  // door opens, so the first view served is numbered against a watcher
  // that is already listening.
  const stopAssistDeltas = watchAssistDeltas(db, (conversationId) => assistDeltaView(db, conversationId));

  // Only now, because the registry every door dispatches through is what
  // `registerAllHandlers` just filled — a request arriving earlier would
  // find it empty.
  // The door, and who may open it besides whoever started the process
  // (EO-323). The desktop's platform ignores the argument — its door is
  // its own window — and the server's hands it to `createRequestListener`.
  platform.serveIpc({
    // What a write the Tauri shell made in Rust caused, applied here as this process's own
    // writes apply it (ipc/shellEffects.ts). The other platforms have no shell and ignore it.
    effects: (effect) => {
      relayingFromCore = true;
      try {
        return applyShellEffect({ db, notifyStateChange: (options) => engine.notifyStateChange(options) }, effect);
      } finally {
        relayingFromCore = false;
      }
    },
    // And the developer pack's target branch, which a module's item read in Rust asks for.
    answers: {
      ...shellAnswers(db, { targetBranch: (item) => pullRequestTargetBranch(db, item) }),
      // A tool call the Rust core's MCP host hands this process to run (rust/CORE.md W4).
      ...(mcpInRust ? { mcpTool: remoteToolAnswer({ db, callCore: callMcpCore, refuseCall: refuseAdminCall, observeCall: observeAdminCall }) } : {}),
      // A stamped channel a tool the core runs reaches, which only this process answers (rust/W8.md M1c).
      ...(mcpInRust ? { mcpDispatch: remoteDispatchAnswer() } : {}),
      // The developer pack, its registry and the engine's composition, as the Rust core's
      // supervisor asks them while it owns the loop (rust/W7D.md, S5).
      ...(installedPacks !== null
        ? {
            pack: packAnswers({
              db,
              packs,
              installed: installedPacks.installed,
              options: engineOptions,
              repositoryIntelligenceFingerprint: () => repositoryIntelligenceFingerprint(readRepositoryIntelligenceConfig(db)),
              moduleLauncher: installedPacks.moduleLauncher,
              // The core's items:delete and projects:delete (S13a): git and Jira, as the handlers reach them.
              itemWorkDoors: itemWorkDoors(db, jiraContext),
              // The core's assist:* and scenario:* channels that stop a turn or remove a chat (S13b):
              // the rooms and the views, as the handlers reach them.
              assistDoors: assistDoors(db, engine, attachmentStorage, () => emitPush("items:changed", {})),
              scenarioDoors: scenarioDoors(db, attachmentStorage),
              // The core's repositoryIntelligence index channels (F1b): the indexer, around the claim the core holds.
              repositoryIndexDoors: repositoryIndexDoors(db, { root: repositoryIntelligenceRoot(platform.userDataPath) }),
              // The judgement about a broad search a turn's repository server answers (F2), as engine.ts hands it to both adapters.
              searchNudge: packSearchNudge,
              // The branch a pull request targets, for a module's item read the core answers (rust/W8.md P2b).
              pullRequestTargetBranch: (item) => pullRequestTargetBranch(db, item),
              // The needs check's forge CLI lines, from forge:detect as the gallery reads them (rust/W8.md P2b).
              forgeNeeds: (projectId) => repositoryForgeLines(db, projectId, (repositoryId) => detectForge(db, { repositoryId })),
              // What the Rust developer pack answers whole while the core owns it (rust/W8.md P5).
              rustPack: rust.has("pack-developer"),
            }),
          }
        : {}),
    },
    devices: createDeviceDirectory(db),
    // What this process hands a signed-in device (EO-328, ARCHITECTURE.md, "Secrets"). Read
    // afresh per request rather than captured, so a value an admin
    // cleared a second ago is not still being handed out — the same rule
    // every other secret read in this app follows. A desktop's platform
    // ignores it: a desktop is nobody's record, and receives these
    // rather than serving them.
    organisationSecrets: () => organisationSecretValues(organisationSecrets),
    // And where a webhook delivery goes (EO-332,
    // `ARCHITECTURE.md`, "Webhooks"). Built here for
    // `organisationSecrets`' reason exactly: it needs the database and
    // the attachment directory in one hand, and this is the only place
    // that has both. The desktop's platform ignores it — a machine with
    // no public address is a machine no webhook can arrive at — and the
    // server's hands it to `createRequestListener`.
    webhooks: {
      receive: async (delivery) => {
        const answer = await receiveWebhook(db, delivery, { storage: attachmentStorage });
        return { status: answer.status, say: webhookAnswerWord(answer.outcome) };
      },
    },
  });

  // Unconditional, because `reconcile` on a database nobody has turned
  // it on in does nothing at all. What decides whether a socket opens
  // is Settings → MCP server, which is where someone can also see why
  // it did not.
  //
  // Once the window has loaded (EO-793): reconciling reads its token.
  let mcpReconciled: Promise<void> = Promise.resolve();
  const reconcileMcpHost = (): Promise<void> =>
    (mcpInRust ? (callMcpCore("core.mcp.reconcile", {}) as Promise<{ listeningPort: number | null; problem: string | null }>) : mcpHost.reconcile()).then(
      (status) => {
        if (status.listeningPort !== null) console.log(`[eo] MCP server listening on 127.0.0.1:${status.listeningPort}`);
        else if (status.problem !== null) console.warn(`[eo] MCP server not listening: ${status.problem}`);
      },
      (error: unknown) => console.warn(`[eo] MCP server not listening: ${String(error)}`),
    );

  // And EO's own, for the same reason and at the same moment: it
  // dispatches through the registry `registerAllHandlers` just filled.
  // Unconditional — there is no setting, because this listener is not
  // an accessory a person turns on but the tool surface EO's system
  // agent is dispatched with. It still cannot fail startup: a port
  // that will not bind is a warning here and an agent that finds no
  // administrative tools, exactly as if it held no grant.
  //
  // The port is not logged. Nothing needs to reach it by hand, and the
  // one thing that does reach it is handed the URL directly.
  const adminStarted = (mcpInRust ? remoteAdmin.start() : adminMcpHost.start().then((status) => status.problem)).then(
    (problem) => {
      if (problem !== null) console.warn(`[eo] EO's administrative MCP server is not listening: ${problem}`);
    },
    (error: unknown) => console.warn(`[eo] EO's administrative MCP server is not listening: ${String(error)}`),
  );
  // The agent write bridge (EO-543), which cannot fail startup either: a
  // turn with no bridge has write tools that answer that nothing was
  // written, because nothing could write it — never that it was.
  // Under `core` the bridge is the Rust core's (rust/W7D.md, S6): it listens on the core's own
  // loopback port and answers its own addresses, so this process starts none.
  const writeBridgeStarted =
    localEngine === null
      ? Promise.resolve()
      : startAgentWriteBridge((itemId, request, writes) => localEngine.handleAgentWrite(itemId, request, writes)).then(
          (bridge) => {
            agentWriteBridge = bridge;
          },
          (error: unknown) => console.warn(`[eo] EO's agent write bridge is not listening: ${error instanceof Error ? error.message : String(error)}`),
        );

  // Last of what the first read needs: a renderer invokes IPC as soon as
  // it loads, and the door above is what answers it.
  const interfaceLoaded = platform.openUserInterface();

  /**
   * Everything startup does that reads the OS keychain, once the window
   * has loaded (EO-793).
   *
   * `safeStorage`'s reads are synchronous, and the first one can hold the
   * main thread for seconds while the keyring is still starting — on KDE
   * at login, KWallet is being activated by that very read. A window
   * whose first page load is stalled behind it can lose that load and
   * stay white. So nothing above `openUserInterface` touches the
   * keychain, and what would touch it in the first moments after — the
   * engine's first tick (an agent's API key and secrets, the record's
   * device token), the push stream's sign-in, the Jira outbox and pull,
   * the watch jobs' module secrets, the MCP server's token and the old
   * Jira tokens' move — starts here instead. A read after this point can
   * still be slow, but it holds up a page that is already drawn.
   *
   * `startMain.test.ts` fails if a keychain call comes back ahead of the
   * window. Reads a screen asks for go through IPC, so they arrive from
   * a renderer that has loaded.
   */
  const startWhatReadsTheKeychain = (): void => {
    if (stopping) return;
    // While the Rust core owns `outbound`, the developer pack's outbound contribution moves them
    // as the loops start (rust/W8.md P4), which is after the window too.
    if (!outboundInRust) settleLegacyJiraTokens();
    // The engine itself. start() reconciles anything a previous process
    // left mid-run before it dispatches anything new (E-04). Nothing it
    // is asked before now is lost: `notifyStateChange` on an engine that
    // has not started is a no-op, and its first tick reads everything
    // afresh.
    if (localEngine !== null) localEngine.start();
    else
      callCore("core.supervisor.start", supervisorStartOptions(engineOptions))
        .catch((error: unknown) => {
          console.error(`[eo] the Rust core's supervisor could not start: ${String(error)}`);
        })
        .finally(coreStartSettled);
    console.log("[eo] engine started");
    pushes = startPushes();
    keychainLoops.push(startOutbox(), startJiraPullLoop(), startWatches(), startPlanUsage());
    // The Rust core's drain and pull, at the moment this process's would have started.
    if (outboundInRust) callOutbound("core.outbound.start");
    mcpReconciled = reconcileMcpHost();
  };
  // And once the agent write bridge has bound, or failed to. The engine's
  // start reconciles what a previous process left mid-run, and every turn
  // it sends reads the bridge's address there and then (`writeBridgeOption`):
  // a recovery sent before the socket bound would run its whole turn with
  // an `eo` server whose `comment`, `attachment_add` and `memory_note`
  // answer that nothing could be written — on a relaunch whose window
  // happened to load first, and not on one whose bridge did. Binding a
  // loopback port takes a moment, and `writeBridgeStarted` never rejects,
  // so this waits on nothing that can hold startup.
  void Promise.all([interfaceLoaded, writeBridgeStarted])
    .then(startWhatReadsTheKeychain)
    .catch((error: unknown) => {
      console.error("[eo] could not start the work that waits for the window:", error);
    });

  /**
   * Startup housekeeping that no screen's first read depends on (EO-566).
   *
   * Everything above runs before the window opens, and so delays the
   * first paint; this is what did not have to. Deferred a turn rather
   * than run inline, so the window gets the event loop first. What stays
   * above — the migrations, the backfills and template updates, the
   * prompt and item-type syncs, the retirements — either changes what
   * a screen reads or has to be in place before `engine.start()`.
   *
   * Skipped when `stop()` arrives first: a process stopped during startup
   * has nobody to show a badge to, and a database a caller is about to
   * close is no place to start reading.
   */
  const housekeeping = new Promise<void>((resolve) => setImmediate(resolve)).then(async () => {
    if (stopping) return;
    // After the core's reconcile, as after `engine.start()`'s in one process (S7).
    if (coreInRust) {
      await coreStarted;
      if (stopping) return;
    }
    try {
      // The inbox baseline, so a relaunch does not re-announce old
      // questions. The badge and the toasts are all it feeds; every
      // screen reads the inbox through its own request. Whichever read
      // comes first is the baseline — this one, or a change the engine
      // announced since it started — so nothing is announced twice.
      notifier.refresh();
    } catch (error) {
      console.error("[eo] could not read the inbox for the badge:", error);
    }

    // KAN-178: what the packs this build installed still tell an agent
    // to call. Runs where a pack's prompts enter the installation, which
    // is here until packs are importable — and says it out loud, because
    // a prompt naming a tool that is about to be retired is a thing only
    // the person who owns the prompt can fix. A line in the log and
    // nothing else: the Agents screen works the same warning out for
    // itself, beside the instructions it is about.
    try {
      for (const warning of preflightPackPrompts(packs, promptReader(resources.prompts))) {
        const pairs = warning.names.map((name) => `${name.deprecated} → ${name.replacement}`).join(", ");
        console.log(
          `[eo] the ${warning.pack} pack's ${warning.role} prompt (${warning.file}) ${aliasNotice("pack", aliasRetirementReached(platform.version))}: ${pairs}`,
        );
      }
    } catch (error) {
      console.error("[eo] could not check the installed packs' prompts for retiring tool names:", error);
    }

    // Codex homes left behind by agents that were deleted, moved to
    // Claude or ticked over to the person's own setup while EO was not
    // running (EO-378). The dispatch preflight sweeps too; this is the
    // one that runs when no Codex agent is ever dispatched again. Never
    // rejects.
    const codexHomeRoots = codexHomeRootsOf(engineOptions);
    if (codexHomeRoots && !stopping) await sweepUnusedCodexHomes(db, codexHomeRoots);
  });

  return {
    rust,
    observeEffects: (listener) => observeShellEffects(db, effectObservers, listener),
    async stop() {
      stopping = true;
      coreStartSettled();
      // Awaited before anything is stopped, so a listener whose socket
      // was still binding cannot outlive the stop that was meant to
      // close it — the one race a fire-and-forget start can lose. The
      // housekeeping with them, so nothing is still reading the database
      // once this resolves.
      await Promise.allSettled([mcpReconciled, adminStarted, writeBridgeStarted, housekeeping]);
      stopBackgroundServices();
      // Stop listening for what this device does. The subscriptions are
      // keyed on the database, so a process that re-opened one without
      // this would queue every move twice.
      record.stop();
      pushes?.stop();
      stopAssistDeltas();
      stopRuntimeAuthPushes();
      if (runtimesInRust) useRuntimesCore(null);
      await Promise.allSettled([mcpHost.stop(), adminMcpHost.stop(), agentWriteBridge?.close() ?? Promise.resolve()]);
      stopTellingCore();
      await shutdownEngine.shutdown();
    },
  };
}

/** An updater for a process whose `updates:*` the Rust core answers: nothing is ever staged. */
function noUpdater(): { current: () => UpdateController } {
  const none = startAutoUpdate({ isPackaged: false, log: () => {} });
  return { current: () => none };
}

/**
 * The inbox notifier while the Rust core owns it: each read taken here at the moment
 * `createInboxNotifier` would have read, and carried to the core, which shows what is new
 * (`core.notifier.refresh`, `remoteInboxNotifier`).
 */
function notifierInRust(platform: Platform, db: Db): { refresh: () => void; scheduleRefresh: () => void } {
  return remoteInboxNotifier(
    () => readInboxForNotifier(db),
    (inbox) => {
      platform.callCore?.("core.notifier.refresh", { inbox }).catch((error: unknown) => {
        console.error("[eo] the Rust core's notifier could not read the inbox:", error);
      });
    },
  );
}
