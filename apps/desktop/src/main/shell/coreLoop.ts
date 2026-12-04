import { appendFileSync } from "node:fs";
import { sql } from "drizzle-orm";
import type { Agent, AgentProviderStartOptions, EntryDoor, Item, PipelineStep, RepositoryMcpServer, Uuid } from "@eo/core";
import { DEFAULT_CLAUDE_SMALL_MODEL, DEFAULT_JOB_RUNS_ON, RepositoryIndexActionSchema, isSystemAgent, outputSchemaFor, REFINE_ACTION, refineChildren, actionLearningReviewed, actionSchemaName, builtinResults, definedActionFor, isBuiltinAction, reusesThreadPerItem, UNKNOWN_ITEM_TYPE, validateActionResult } from "@eo/core";
import { validateRefineGraph, type ModuleEntryCheck, type SectionRenderInput } from "@eo/engine";
import type { Db } from "../db/client.js";
import { getAgent, getItem, getItemType, getProject, getRun, getStep, listActiveRuns, listItems, listPipelineSteps, postOutputComment, stepForItem, sumCostCentsForItem, sumCostCentsSince, type PostCommentInput } from "../db/repos/index.js";
import { skillsGivenBefore } from "../db/repos/skillUsageRepo.js";
import { forkColumns, recordSideCall, type RecordSideCallInput } from "../db/repos/sideCallsRepo.js";
import { startOfDay } from "../dateUtils.js";
import { readGuards } from "../ipc/configCommands.js";
import { managedProviderReady } from "../ipc/runtimeCommands.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { itemWorkDoors, type HeldWorktree, type ItemWorkDoors } from "../ipc/deleteItemCommand.js";
import type { AssistDoors } from "../ipc/assistCommands.js";
import type { ScenarioDoors } from "../ipc/scenarioCommands.js";
import type { RepositoryIndexDoors, RepositoryIndexVerb } from "../ipc/repositoryIntelligenceCommands.js";
import { suggestionDoors, type SuggestionDoors } from "../ipc/suggestionCommands.js";
import { moduleEntryRefusal } from "../modules/entryChecks.js";
import type { DiscardTrialResult } from "../trials/discard.js";
import { observeShellEffects, type ShellEffect } from "../ipc/shellEffects.js";
import { packMeaningInForce, proposedActionsProblem, registry, registryForItem } from "../registry.js";
import { proposedTrialProblem } from "../trials/design.js";
import { nodeContext, rustProviderHostPath } from "../providers/rustProvider.js";
import { qualifyForSpelling, type SearchNudge } from "../providers/searchNudge.js";
import { demoScriptFor } from "../providers/demo.js";
import type { RouteOverrun } from "../supervisor/routeLimits.js";
import { sandboxAvailability } from "../providers/sandboxAvailability.js";
import { effectiveRunMemoryMaxMb } from "../process/runScope.js";
import { buildTurnContext, packDependencyNotes, packTaskFraming } from "../supervisor/buildDispatchContext.js";
import { withAgentSandbox } from "../supervisor/agentSandbox.js";
import { composeOutputBody, copyArtifactFilesInto, safeTurnAttachments, type SteerResult } from "../supervisor/runSupervisor.js";
import { resolveItemWorkspace, skillRunScope } from "../supervisor/workspaceResolution.js";
import { conversationTurnOptions, CONVERSATION_SETTINGS_KEY, ASSIST_STEP, SCENARIO_STEP } from "../roles/conversationSteps.js";
import { stepScopeFor } from "../trials/stepModes.js";
import { missingPackRefusal, type CodePack } from "../packs/pack.js";
import { verifyRun, type Artifact, type PreparedWorkspace, type WorkspaceAttachment } from "../supervisor/workspaceKind.js";
import { moduleStepAnswers, type ModuleStepDeps } from "./coreModuleSteps.js";
import { routeLimitNoteAnswers } from "./coreRouteLimitNotes.js";
import { checkAgentAuth, codexHomeRootsOf, codexOwnSetupNotices, configuredExecutablePath, runEnvironmentFor, runtimePathFor, runtimeSourceForAgent, withheldFor, type EngineOptions, type InstalledPacks } from "../engine.js";

/**
 * The backend's half of the loop while the Rust core owns it (`rustOwns: core`, rust/W7D.md S5).
 *
 * The run supervisor is the core's. What it still asks of this process is what only this
 * process can answer until later slices port it: the developer pack and the registry it folds
 * (W5 never landed, so the pack is reached over a Rust→Node `call pack.<kind>.<method>`, the
 * link's `ask` of `pack`, with a cancel message), and the engine's composition — the paths,
 * secrets and runtime checks `engine.ts` builds a dispatch from. Each answer is the TypeScript the
 * supervisor in this process would have called, unchanged.
 *
 * And the other way, what this process's writes announce (a comment a handler posted, a move a
 * person made) is told to the core, whose listeners now announce items and nudge the tick: the
 * link's `effect`. What the core told this process is not told back.
 */

/** What the pack answers are given. */
export interface CoreLoopDeps {
  db: Db;
  packs: readonly CodePack[];
  installed: InstalledPacks["installed"];
  options: EngineOptions;
  /** The developer pack's switch the provider cache is keyed on, handed in by the composition root, the one place that may name the pack (invariant 13). */
  repositoryIntelligenceFingerprint: () => string;
  /** What a module step's host is launched with, and who its creations are asked of (S8). */
  moduleLauncher?: ModuleStepDeps["moduleLauncher"];
  record?: ModuleStepDeps["record"];
  /** What deleting items asks of the developer pack and Jira, for the core's `items:delete` and `projects:delete` (S13a). */
  itemWorkDoors?: ItemWorkDoors;
  /** The assistant's and a module's scenario chat's rooms and views, for the core's `assist:*` and `scenario:*` channels that stop a turn or remove a chat (S13b). */
  assistDoors?: AssistDoors;
  scenarioDoors?: ScenarioDoors;
  /** The developer pack's indexer, for the core's repositoryIntelligence index channels, which claim the item themselves (F1b). */
  repositoryIndexDoors?: RepositoryIndexDoors;
  /** The judgement about a broad search (KAN-126), handed in by the composition root, which may name the pack (invariant 13), as `engine.ts` hands it to both adapters (F2). */
  searchNudge?: SearchNudge;
  /** The developer pack's `pullRequestTargetBranch`, handed in by the composition root (invariant 13), for a module's item read the core answers (`forge.targetBranch`, rust/W8.md P2b); absent, every target is unknown (null). */
  pullRequestTargetBranch?: (item: Item) => Promise<string | null>;
  /** The needs check's forge CLI lines for a project's repositories (`forge.needs`, rust/W8.md P2b), handed in by the composition root, which may name the pack (invariant 13). */
  forgeNeeds?: (projectId: Uuid) => Promise<unknown[]>;
  /**
   * Whether the Rust core owns `pack-developer` (rust/W8.md P5). The answers its pack gives whole
   * — `scheduling.answers` and `routeLimit.notes` — are then refused here, naming the method, so
   * one asked of this process is a gap someone sees rather than two packs answering. The ones it
   * gives in part are still answered here, for the calls it hands on.
   */
  rustPack?: boolean;
}

/** What the Rust pack answers whole under `pack-developer` (rust/W8.md P5; the git kind's checkouts, P1a). */
const RUST_PACK_ANSWERS: ReadonlySet<string> = new Set([
  "scheduling.answers",
  "routeLimit.notes",
  "kinds.prepare",
  "kinds.attach",
  "kinds.syncIndexAtHandover",
  "kinds.release",
  "kinds.releaseStale",
  "kinds.referenceCheckout",
  "items.heldWorktrees",
  "items.removeWorktree",
  "items.releaseReferenceCheckouts",
  // rust/W8.md P4: Jira's door, through the pack's own client.
  "items.deleteJiraIssue",
  // rust/W8.md P3a: the index's switch. `kinds.lend`, `kinds.syncIndex`, the index step and
  // `repositoryIndex.*` are answered there in part, and handed here whole where a binary is
  // needed (P3b), so they stay answered here.
  "pack.intelligenceFingerprint",
  // rust/W8.md P2b: the branch a pull request targets, as a module's item read asks it.
  "forge.targetBranch",
  "forge.needs",
]);

/** What a repository server is known by on the link: `knows` is a function the link cannot carry. */
function serverKey(server: Pick<RepositoryMcpServer, "name" | "command" | "args" | "env">): string {
  return JSON.stringify([server.name, server.command, server.args, server.env]);
}

class PackCallCancelled extends Error {
  constructor() {
    super("The call was cancelled: the run it was for has been stopped.");
    this.name = "AbortError";
  }
}

function requireItem(db: Db, itemId: unknown): Item {
  const item = getItem(db, String(itemId) as Uuid);
  if (!item) throw new Error(`item ${String(itemId)} not found`);
  return item;
}

function requireAgent(db: Db, agentId: unknown): Agent {
  const agent = getAgent(db, String(agentId) as Uuid);
  if (!agent) throw new Error(`agent ${String(agentId)} not found`);
  return agent;
}

/** `runsOn(agent, item)`: a preview runs on `fake` (EO-313). */
function runsOn(agent: Agent, item: Item): Agent {
  return item.previewAt === null ? agent : { ...agent, provider: "fake" };
}

/**
 * The answers to the core's `ask` of `pack`: `{ call, kind, method, args }`, answered with
 * `{ value }`; `{ cancel: call }` aborts the call it names.
 */
export function packAnswers(deps: CoreLoopDeps): (args: unknown) => Promise<unknown> {
  const { db, installed, options } = deps;
  const running = new Map<number, AbortController>();
  const attachments = new Map<string, WorkspaceAttachment>();
  let nextAttachment = 1;
  // Each repository server's way of asking its index (EO-173), by the server it was attached
  // with: the core is told `knows` as a flag, as `rustProvider.ts` tells the host, and asks
  // `search.nudge` with the server back (F2). Bound to its checkout, so one server's is never
  // asked about another's search; a later attachment of the same server replaces it.
  const knowsOf = new Map<string, NonNullable<RepositoryMcpServer["knows"]>>();
  const carried = (attached: WorkspaceAttachment) => ({
    ...attached,
    mcpServers: attached.mcpServers.map(({ knows, ...server }) => {
      if (knows !== undefined) knowsOf.set(serverKey(server), knows);
      return { ...server, knows: knows !== undefined };
    }),
  });
  const runtimeRoot = options.runtimeRoot ?? "";
  const codexHomeRoots = codexHomeRootsOf(options);
  const kindOf = (slug: unknown) => {
    const kind = installed.kinds.get(String(slug));
    if (!kind) throw new Error(`no installed pack has the workspace kind "${String(slug)}"`);
    return kind;
  };
  const remainingBudgetCents = (itemId: Uuid): number | null => {
    const guards = readGuards(db);
    let remaining: number | null = null;
    if (guards.perItemBudgetCents != null) remaining = guards.perItemBudgetCents - sumCostCentsForItem(db, itemId);
    if (guards.dailyBudgetCents != null) {
      const today = guards.dailyBudgetCents - sumCostCentsSince(db, startOfDay(Date.now()));
      remaining = remaining === null ? today : Math.min(remaining, today);
    }
    return remaining === null ? null : Math.max(0, remaining);
  };
  const methods: Record<string, (args: Record<string, unknown>, signal: AbortSignal) => unknown> = {
    // ── Builtin and module steps (S8): the pack's functions, a module's writes ──
    ...moduleStepAnswers({ db, installed, moduleLauncher: deps.moduleLauncher, record: deps.record }),
    // ── What deleting items asks of the pack and Jira (S13a: the core's items:delete, projects:delete) ──
    ...itemWorkAnswers(deps.itemWorkDoors ?? itemWorkDoors(db, undefined)),
    // ── What the assistant's and the scenario chat's channels ask of their rooms (S13b) ──
    ...(deps.assistDoors === undefined ? {} : assistAnswers(deps.assistDoors)),
    ...(deps.scenarioDoors === undefined ? {} : scenarioAnswers(deps.scenarioDoors)),
    // ── What the index channels ask of the developer pack's indexer, around the claim the core holds (F1b) ──
    ...(deps.repositoryIndexDoors === undefined ? {} : repositoryIndexAnswers(deps.repositoryIndexDoors)),
    // ── What approving a suggestion asks: the document applied and published (F1b) ──
    ...suggestionAnswers(suggestionDoors(db)),
    // ── A destination's module entry rules at a door the core runs: a move, a decision, a run's hand-off (F1b) ──
    "modules.entryRefusal": ({ door, item, fromStepId, checks }) =>
      moduleEntryRefusal(db, {
        door: door as EntryDoor,
        item: item as Item,
        creating: false,
        fromStepId: typeof fromStepId === "string" ? fromStepId : null,
        checks: checks as ModuleEntryCheck[],
      }),
    // ── A broad search a turn's repository server could answer, judged as rustProvider.ts answers the host's searchNudge (F2) ──
    "search.nudge": async ({ server, tool, input, root, spelling }) => {
      const named = server as RepositoryMcpServer;
      const knows = knowsOf.get(serverKey(named));
      if (deps.searchNudge === undefined || knows === undefined || !named.answers) return null;
      // Each backend's own spelling of a tool on the repository server (EO-198).
      const qualify = qualifyForSpelling(named.name, spelling);
      return deps.searchNudge({ tool: String(tool), input, answers: named.answers, knows, qualify, root: String(root) });
    },
    // ── The demo provider's route for a turn's context and its answer, for an agent on `fake` and every preview (F2) ──
    "demo.script": ({ context }) => demoScriptFor(String(context)),
    // ── The installed packs' paragraphs on an item a route's limit holds, as noteRouteLimitHolds asks them (F1b) ──
    // Each installed pack's paragraph as it said it; which go into the hold's comment is the core's (R3).
    "routeLimit.notes": ({ item, overrun }) => routeLimitNoteAnswers(installed.routeLimitNotes, db, item as Item, overrun as RouteOverrun),
    // ── The pack's scheduling callbacks, for one tick ──
    "scheduling.answers": () => {
      const capacityKeys: { itemId: string; stepId: string | null; answer: unknown }[] = [];
      const gates: { itemId: string; stepId: string | null; answer: unknown }[] = [];
      const gate = installed.dispatchGate;
      for (const item of listItems(db)) {
        const step = stepForItem(db, item);
        // Only an item whose kind is a pack's: the core answers for its own kinds.
        const kind = item.previewAt === null ? installed.kinds.get(resolveItemWorkspace(db, item).kind) : undefined;
        if (kind !== undefined) capacityKeys.push({ itemId: item.id, stepId: item.stepId, answer: kind.capacityKeyOf(item) });
        if (gate && step) gates.push({ itemId: item.id, stepId: item.stepId, answer: gate(item, step) });
      }
      return { capacityKeys, gates, gated: gate !== undefined };
    },
    // ── The registry the packs fold: the core answers most of it itself since W8's R1 ──
    ...capturedWhenAsked(db, registryAnswers(deps)),
    // ── The context a turn opens with, the pack's section renderers in it ──
    "context.buildTurnContext": async ({ itemId, agentId, action, resumingRunId }) => {
      const item = requireItem(db, itemId);
      const agent = requireAgent(db, agentId);
      const resuming = typeof resumingRunId === "string" ? (getRun(db, resumingRunId as Uuid) ?? null) : null;
      return buildTurnContext(db, item, agent, String(action), resuming, installed.sectionRenderers);
    },
    // The pack's parts of it, where the core builds the rest (rust/W8.md R2): each renderer's
    // text for the core's one render input, the item's resolved overrides arriving as a map's
    // entries; the pack's framing of the task line; where a stacked dependency stands.
    "context.sections": ({ input }) => {
      const given = input as Omit<SectionRenderInput, "item"> & { item: Omit<SectionRenderInput["item"], "actionOverrides"> & { actionOverrides: [string, never][] } };
      const rendered: SectionRenderInput = { ...given, item: { ...given.item, actionOverrides: new Map(given.item.actionOverrides) } };
      return installed.sectionRenderers.map((renderer) => ({ id: renderer.id, after: renderer.after, volatile: renderer.volatile === true, text: renderer.render(rendered) }));
    },
    "context.taskAppendix": ({ itemId, action, role }) => packTaskFraming(db, requireItem(db, itemId), String(action), typeof role === "string" ? role : null),
    "context.dependencyNotes": ({ itemId }) => packDependencyNotes(db, requireItem(db, itemId)),
    // ── What the pack leaves in the thread ──
    "pack.onRunSucceeded": ({ itemId, agentId, action, parsedResult, runId }) => {
      installed.onRunSucceeded(requireItem(db, itemId), requireAgent(db, agentId), String(action), parsedResult, String(runId) as Uuid);
      return null;
    },
    // ── The pack's workspace kinds ──
    "kinds.prepare": ({ slug, itemId, action }, signal) => kindOf(slug).prepare(requireItem(db, itemId), String(action), { signal }),
    "kinds.attach": async ({ slug, itemId, agentId, workspace }) => {
      const attached = await kindOf(slug).attach(requireItem(db, itemId), requireAgent(db, agentId), workspace as never);
      const id = `a${nextAttachment++}`;
      attachments.set(id, attached);
      return { ...carried(attached), attachmentId: id };
    },
    "kinds.releaseStale": async () => {
      const hasActiveRun = (itemKey: string): boolean => listActiveRuns(db).some((run) => getItem(db, run.itemId)?.key === itemKey);
      for (const kind of installed.kinds.values()) await kind.release({ what: "stale", hasActiveRun });
      return null;
    },
    // What a run on a pack's kind is held to and produced (EO-297, EO-299), as the supervisor's
    // `checkWorkspace` and `postArtifacts` ask the kind; the core's own kinds are answered there.
    "kinds.verify": ({ slug, itemId, runId, cwd, action, result, ended, role }) => {
      const item = requireItem(db, itemId);
      const kind = kindOf(slug);
      return verifyRun(kind, item, {
        id: String(runId) as Uuid,
        action: String(action),
        packAction: packMeaningInForce(db, item, (role as string | null) ?? null, String(action)),
        workspace: { cwd: String(cwd), kind: kind.slug, workspaceId: item.workspaceId },
        result,
        ended: ended === "escalated" ? "escalated" : "succeeded",
      });
    },
    "kinds.artifacts": ({ slug, itemId, runId, cwd, action, result, role }) => {
      const item = requireItem(db, itemId);
      const kind = kindOf(slug);
      return kind.artifacts(item, {
        id: String(runId) as Uuid,
        action: String(action),
        packAction: packMeaningInForce(db, item, (role as string | null) ?? null, String(action)),
        workspace: { cwd: String(cwd), kind: kind.slug, workspaceId: item.workspaceId },
        result,
        ended: "succeeded",
      });
    },
    // `release({ what: "settled" })` once an item reaches a terminal step, `release({ what:
    // "collected" })` once a run's output is EO's.
    "kinds.release": ({ slug, what, itemId, stepId, workspace }) => {
      const item = requireItem(db, itemId);
      if (what === "collected") return kindOf(slug).release({ what: "collected", item, workspace: workspace as PreparedWorkspace });
      const step = getStep(db, String(stepId));
      if (!step) throw new Error(`step ${String(stepId)} not found`);
      return kindOf(slug).release({ what: "settled", item, step });
    },
    "kinds.syncIndexAtHandover": async ({ attachment }, signal) => {
      const id = (attachment as { attachmentId?: string } | null)?.attachmentId;
      const attached = id === undefined ? undefined : attachments.get(id);
      if (id !== undefined) attachments.delete(id);
      if (attached?.sync === undefined) return { notice: null };
      return attached.sync(signal);
    },
    // What the Rust git kind asks back while parts of it are Node's still (rust/W8.md P1a, P1b):
    // the repository index `attach` lends, its servers carried as `kinds.attach` carries them, and
    // the index's sync at handover, with what the Rust attachment table held, by value.
    "kinds.lend": async ({ slug, itemId, agentId, workspace }) => {
      const kind = kindOf(slug);
      if (kind.lend === undefined) return { mcpServers: [], notices: [] };
      const lent = carried({ skills: [], ...(await kind.lend(requireItem(db, itemId), requireAgent(db, agentId), workspace as PreparedWorkspace)) });
      return { mcpServers: lent.mcpServers, notices: lent.notices };
    },
    "kinds.syncIndex": async ({ slug, itemId, agentId, cwd }, signal) => {
      const kind = kindOf(slug);
      if (kind.syncIndex === undefined) return { notice: null };
      const item = requireItem(db, itemId);
      return kind.syncIndex(item, requireAgent(db, agentId), { cwd: String(cwd), kind: kind.slug, workspaceId: item.workspaceId }, signal);
    },
    // ── The engine's composition ──
    "engine.isAgentAvailable": ({ agentId }) => {
      const agent = requireAgent(db, agentId);
      return options.provider ? true : managedProviderReady({ root: runtimeRoot, db, configuredPath: configuredExecutablePath(agent) }, agent.provider);
    },
    "engine.checkAuth": ({ agentId, itemId }) => {
      const agent = requireAgent(db, agentId);
      return typeof itemId === "string"
        ? checkAgentAuth(agent, runtimeRoot, db, options.apiKeys, codexHomeRoots, itemId)
        : checkAgentAuth(agent, runtimeRoot, db, options.apiKeys, codexHomeRoots);
    },
    "engine.dispatchNotices": ({ agentId }) => (codexHomeRoots ? codexOwnSetupNotices(requireAgent(db, agentId)) : []),
    "engine.runtimeSource": ({ agentId, itemId }) => {
      if (options.provider) return null;
      return runtimeSourceForAgent(runsOn(requireAgent(db, agentId), requireItem(db, itemId)), runtimeRoot, db);
    },
    "engine.withAgentSandbox": async ({ attachment, agentId, itemId, cwd, checkSandbox }) => {
      const agent = requireAgent(db, agentId);
      const item = requireItem(db, itemId);
      const attached = withAgentSandbox(attachment as WorkspaceAttachment, agent, (cwd as string | null) ?? null);
      // Not asked for a prewarm (`checkSandbox: false`), which never launches a sandboxed turn.
      if (attached.sandbox === undefined || options.provider || checkSandbox === false) return attached;
      const running = runsOn(agent, item);
      let answer: Awaited<ReturnType<typeof sandboxAvailability>> | null;
      try {
        answer = await sandboxAvailability(running.provider, runtimePathFor(running.provider, runtimeRoot, db, configuredExecutablePath(running)));
      } catch (error) {
        answer = { available: false, reason: `EO could not check whether it can start: ${error instanceof Error ? error.message : String(error)}.`, fix: "Check again from the agent's settings." };
      }
      if (answer === null || answer.available) return attached;
      return {
        ...attached,
        sandboxRefusal:
          `${running.name} runs sandboxed, and its "${running.provider}" sandbox cannot start on this machine, so EO did not start the run: ` +
          `it never runs a sandboxed agent unsandboxed. ${answer.reason} ${answer.fix} ` +
          `Or turn the sandbox off in ${running.name}'s settings. Nothing was sent to the backend.`,
      };
    },
    "engine.safeTurnAttachments": ({ attachments: given }) => safeTurnAttachments(given as never),
    "engine.skillsGivenBefore": ({ runId }) => skillsGivenBefore(db, String(runId)),
    "engine.outOfProjectWords": ({ agentId, itemId }) => {
      const agent = requireAgent(db, agentId);
      const item = requireItem(db, itemId);
      const agentProject = agent.projectId === null ? undefined : getProject(db, agent.projectId);
      const itemProject = item.projectId === null ? undefined : getProject(db, item.projectId);
      return { agentName: agent.name, agentProject: agentProject?.name ?? "another", itemProject: itemProject?.name ?? null };
    },
    "engine.discussionTurnOptions": ({ itemId, agentId }) => {
      const item = requireItem(db, itemId);
      const agent = requireAgent(db, agentId);
      const { suggestNextMessage, ...conversation } = conversationTurnOptions(item);
      const isChat = Object.keys(conversationTurnOptions(item)).length > 0;
      const remaining = item.previewAt !== null || isSystemAgent(agent) || isChat ? null : remainingBudgetCents(item.id);
      const scope = stepScopeFor(db, item, item.stepId);
      const runEnvironment = options.moduleSecrets ? runEnvironmentFor(options.moduleSecrets) : undefined;
      const runEnvironmentWithheld = options.moduleSecrets ? withheldFor(options.moduleSecrets) : undefined;
      const environmentVariables = (scope.trialScope === undefined ? runEnvironment?.(scope.stepId) : runEnvironment?.(scope.stepId, scope.trialScope)) ?? {};
      const withheld = scope.trialScope !== undefined && scope.stepId !== null ? (runEnvironmentWithheld?.(scope.stepId, scope.trialScope) ?? []) : [];
      const turnItem = item.stepId === ASSIST_STEP || item.stepId === SCENARIO_STEP ? undefined : item.id;
      return {
        streamDeltas: true,
        ...conversation,
        ...(suggestNextMessage === true && isSystemAgent(agent) ? { suggestNextMessage: true } : {}),
        ...(remaining === null ? {} : { budgetCents: remaining }),
        skillScope: skillRunScope(db, item),
        ...(Object.keys(environmentVariables).length > 0 ? { environmentVariables } : {}),
        ...(withheld.length > 0 ? { withheldEnvironmentVariables: withheld } : {}),
        ...(turnItem === undefined ? {} : { itemId: turnItem }),
      } satisfies Partial<AgentProviderStartOptions>;
    },
    "engine.processScope": ({ runId }) => {
      const guards = readGuards(db);
      return { runId, memoryMaxMb: effectiveRunMemoryMaxMb({ runMemoryMaxMb: guards.runMemoryMaxMb, globalConcurrency: guards.globalConcurrency }) };
    },
    // Node's context for a turn (PROTOCOL.md, `node`) and the developer pack's switch the provider
    // cache is keyed on, read when a turn is built, as `providerForAgent` reads them.
    "engine.providerFacts": () => ({ node: nodeContext(), intelligence: deps.repositoryIntelligenceFingerprint() }),
    // The same switch alone, for the core's own `providerFacts` (rust/W8.md R2).
    "pack.intelligenceFingerprint": () => deps.repositoryIntelligenceFingerprint(),
    // The branch an item's pull request targets, as a module's item read asks it (rust/W8.md P2b),
    // answered as `shellAnswers.ts` answers the backend's `pullRequestTargetBranch`: null for an
    // item that is gone, and for a forge that could not be asked.
    "forge.targetBranch": async ({ itemId }) => {
      const item = getItem(db, String(itemId) as Uuid);
      if (item === undefined || deps.pullRequestTargetBranch === undefined) return null;
      try {
        return await deps.pullRequestTargetBranch(item);
      } catch {
        return null;
      }
    },
    // The needs check's forge CLI lines, one per repository of the project (rust/W8.md P2b).
    "forge.needs": ({ projectId }) => {
      if (deps.forgeNeeds === undefined) throw new Error("the backend was handed no forge lines to answer forge.needs with");
      return deps.forgeNeeds(String(projectId) as Uuid);
    },
    // What a learning review's fork spent (EO-718), in the side calls' table (S10a's).
    "engine.recordSideCall": ({ totals, fork, ...rest }) => {
      const spent = totals as { tokensIn: number; tokensOut: number; cacheReadTokens?: number | null; cacheWriteTokens?: number | null };
      recordSideCall(db, {
        ...(rest as Omit<RecordSideCallInput, "tokensIn" | "tokensOut">),
        tokensIn: spent.tokensIn,
        tokensOut: spent.tokensOut,
        cacheReadTokens: spent.cacheReadTokens ?? null,
        cacheWriteTokens: spent.cacheWriteTokens ?? null,
        ...forkColumns((fork as Parameters<typeof forkColumns>[0]) ?? null),
      } as RecordSideCallInput);
      return null;
    },
    // What a run produced, posted as the item's output (EO-298): the files copied into this
    // process's attachment store and the output comment over them. Answers whether every file was
    // kept, which is what lets the core release the workspace after.
    "engine.postArtifacts": async ({ itemId, runId, author, artifacts }) => {
      const item = requireItem(db, itemId);
      const produced = artifacts as Artifact[];
      const copied = await copyArtifactFilesInto(options.artifactStore, produced);
      postOutputComment(db, {
        itemId: item.id,
        runId: String(runId) as Uuid,
        author: author as PostCommentInput["author"],
        body: composeOutputBody(produced) + copied.notice,
        parseBodyMentions: false,
        ...(copied.records.length > 0 ? { attachmentRecords: copied.records } : {}),
      });
      return { complete: copied.complete };
    },
    // ── What the assistant's answer is held to that the core has not ported (S11) ──
    // A design card's trial, made by Approve design's own work and rolled back (EO-833): the
    // trial design's, S10b's.
    "assist.proposedTrialProblem": ({ itemId, runId, value }) => proposedTrialProblem(db, requireItem(db, itemId), String(runId) as Uuid, value),
    // ── A `repository_checkout` over the core's write bridge (EO-633, S6) ──
    // Made by the kind that lends one: the item's own where it can, else any installed kind that
    // can (`checkoutForAgent`); null where none can.
    "kinds.referenceCheckout": async ({ slug, itemId, repository, branch }) => {
      const own = installed.kinds.get(String(slug));
      const lender = own?.referenceCheckout ? own : [...installed.kinds.values()].find((kind) => kind.referenceCheckout !== undefined);
      if (!lender?.referenceCheckout) return null;
      return lender.referenceCheckout(requireItem(db, itemId), { repository: String(repository), branch: String(branch) });
    },
  };

  return async (raw: unknown): Promise<unknown> => {
    const asked = (raw ?? {}) as { call?: number; cancel?: number; kind?: string; method?: string; args?: Record<string, unknown> };
    if (typeof asked.cancel === "number") {
      running.get(asked.cancel)?.abort(new PackCallCancelled());
      return null;
    }
    const name = `${String(asked.kind)}.${String(asked.method)}`;
    if (deps.rustPack === true && RUST_PACK_ANSWERS.has(name)) {
      throw new Error(`pack.${name} is the Rust developer pack's under pack-developer (rust/W8.md P5); the backend does not answer it`);
    }
    const method = methods[name];
    if (method === undefined) throw new Error(`the backend has no pack answer "${name}"`);
    const controller = new AbortController();
    const call = typeof asked.call === "number" ? asked.call : -1;
    running.set(call, controller);
    try {
      return { value: (await method(asked.args ?? {}, controller.signal)) ?? null };
    } finally {
      running.delete(call);
    }
  };
}

/**
 * The registry the packs fold, as the core asks it (`call pack.registry.<method>`). Since W8's R1
 * the core answers most of these itself (`rust/eo-core/src/core/supervisor/registry_answers.rs`)
 * and asks here only where it cannot vouch for an answer — a role's own definition ajv would
 * compile, a trial's proposed actions, a draft's proposals — and for what is the pack's code
 * (`resolveNextState`, through the Rust `Pack` trait's defaults). Since R4 it answers
 * `outputSchemaFor` and `validateActionResult` too (`rust/eo-core/src/core/output_schemas/`), and
 * asks here for a schema it cannot read — the assistant's preprocess, a decomposition's graph, a
 * definition outside its grammar. Exported for `ported.registryFold.test.ts` and
 * `ported.outputSchemas.test.ts`, which hold the core's answers to these.
 */
export function registryAnswers(deps: Pick<CoreLoopDeps, "db" | "packs" | "installed">): Record<string, (args: Record<string, unknown>) => unknown> {
  const { db, installed } = deps;
  const typeOf = (item: Item) => getItemType(db, item.typeId) ?? UNKNOWN_ITEM_TYPE;
  return {
    // `isBuiltinAction(registry, action)` and `builtinResults(registry, action)`.
    "registry.builtin": ({ action }) => {
      const named = typeof action === "string" ? action : null;
      return { builtin: isBuiltinAction(registry, named), results: builtinResults(registry, named) };
    },
    "registry.outputSchemaFor": ({ itemId, action, role }) => {
      const item = requireItem(db, itemId);
      return outputSchemaFor(registryForItem(db, item), String(action), typeOf(item), (role as string | null) ?? null) ?? null;
    },
    "registry.validateActionResult": ({ itemId, action, raw, role }) => {
      const item = requireItem(db, itemId);
      const reg = registryForItem(db, item);
      const parsed = validateActionResult(reg, String(action), raw, typeOf(item), (role as string | null) ?? null);
      if (!parsed.ok) return parsed;
      if (actionSchemaName(reg, String(action), typeOf(item), (role as string | null) ?? null) === REFINE_ACTION) {
        const graph = validateRefineGraph(refineChildren(parsed.value));
        if (!graph.ok) return { ok: false, error: `The children parsed, but their dependency graph is invalid:\n${graph.error}` };
      }
      return parsed;
    },
    // `role` null for a `builtin` or `module` step, which nobody owns (S8).
    "registry.dispatchRefusal": ({ role, action }) => missingPackRefusal(deps.packs, { role: typeof role === "string" ? role : null, action: String(action) }),
    // An assistant draft's proposed action definitions, held to the save's rules (EO-426, S11).
    "registry.proposedActionsProblem": ({ itemId, value }) => proposedActionsProblem(registryForItem(db, requireItem(db, itemId)), value),
    "registry.reusesThreadPerItem": ({ agentId, action }) => reusesThreadPerItem(registry, requireAgent(db, agentId), String(action)),
    "registry.definedActionFor": ({ itemId, role, action }) =>
      definedActionFor(registryForItem(db, requireItem(db, itemId)), (role as string | null) ?? null, String(action)) !== undefined,
    "registry.actionLearningReviewed": ({ itemId, role, action }) =>
      actionLearningReviewed(registryForItem(db, requireItem(db, itemId)), (role as string | null) ?? null, String(action)),
    "registry.packMeaningInForce": ({ itemId, role, action }) =>
      packMeaningInForce(db, requireItem(db, itemId), (role as string | null) ?? null, String(action)),
    "registry.resolveNextState": ({ currentStepId, parsedResult, action, itemId, role }) => {
      const item = requireItem(db, itemId);
      const roleName = (role as string | null) ?? null;
      if (!packMeaningInForce(db, item, roleName, String(action))) return { claimed: false };
      const steps = listPipelineSteps(db);
      const current = stepForItem(db, item) ?? steps.find((step) => step.id === currentStepId);
      if (!current) return { claimed: false };
      const claimed = installed.resolveNextState(current as PipelineStep, steps, parsedResult, String(action), item, roleName);
      return claimed === undefined ? { claimed: false } : { claimed: true, next: claimed };
    },
  };
}

/** The tables a `registry.*` answer reads, as `ported.registryFold.test.ts` records them. */
export const REGISTRY_TABLES = ["items", "pipelines", "agents", "item_types", "action_definitions", "action_settings"] as const;

/**
 * Each `registry.*` answer written down with the rows it read, one JSON line each, to the file
 * `EO_REGISTRY_CAPTURE` names (rust/W8.md R1): how `ported.registryFold.test.ts`'s cases are
 * gathered from the scenarios. The core host hands every `registry.*` call to the backend while
 * the variable is set, so the scenarios' calls arrive here. Off, the answers are returned as they are.
 */
function capturedWhenAsked(db: Db, answers: Record<string, (args: Record<string, unknown>) => unknown>): Record<string, (args: Record<string, unknown>) => unknown> {
  const file = process.env.EO_REGISTRY_CAPTURE;
  if (file === undefined || file === "") return answers;
  const rowsOf = (table: string, where: string, value: unknown): unknown[] => (typeof value === "string" ? db.all(sql.raw(`SELECT * FROM "${table}" WHERE ${where} = '${value.replaceAll("'", "''")}'`)) : []);
  return Object.fromEntries(
    Object.entries(answers).map(([name, answer]) => [
      name,
      (args: Record<string, unknown>) => {
        const answered = answer(args);
        const items = rowsOf("items", "id", args.itemId) as { pipeline_id?: unknown }[];
        const tables = {
          items,
          pipelines: rowsOf("pipelines", "id", items[0]?.pipeline_id),
          agents: rowsOf("agents", "id", args.agentId),
          item_types: db.all(sql.raw(`SELECT * FROM "item_types" ORDER BY rowid`)),
          action_definitions: db.all(sql.raw(`SELECT * FROM "action_definitions" ORDER BY rowid`)),
          action_settings: db.all(sql.raw(`SELECT * FROM "action_settings" ORDER BY rowid`)),
        };
        appendFileSync(file, JSON.stringify({ method: name.slice("registry.".length), args, answer: answered === undefined ? null : answered, tables }) + "\n");
        return answered;
      },
    ]),
  );
}

/** The core's `call pack.items.*`: `ItemWorkDoors`, each answered as the TypeScript answers it. */
export function itemWorkAnswers(doors: ItemWorkDoors): Record<string, (args: Record<string, unknown>) => unknown> {
  return {
    "items.heldWorktrees": ({ doomed }) => doors.heldWorktrees(doomed as Parameters<ItemWorkDoors["heldWorktrees"]>[0]),
    "items.removeWorktree": ({ entry, force }) => doors.removeWorktree(entry as HeldWorktree, force === true),
    "items.releaseReferenceCheckouts": async ({ item }) => {
      await doors.releaseReferenceCheckouts(item as Parameters<ItemWorkDoors["releaseReferenceCheckouts"]>[0]);
      return null;
    },
    "items.deleteJiraIssue": ({ projectId, jiraKey }) => doors.deleteJiraIssue(String(projectId), String(jiraKey)),
  };
}

/** The core's `call pack.assist.*`: `AssistDoors`, each answered as the TypeScript answers it. */
/**
 * The core's `repositoryIntelligence:initializeRepositoryIndex`, `…:syncRepositoryIndex` and
 * `…:rebuildRepositoryIndex` (F1b): the core claims the item and stops what holds the checkout,
 * and asks the indexer's half here, before and after the claim (`RepositoryIndexDoors`).
 */
export function repositoryIndexAnswers(doors: RepositoryIndexDoors): Record<string, (args: Record<string, unknown>) => unknown> {
  return {
    "repositoryIndex.prepare": ({ id, verb }) => doors.prepare(String(id), verb as RepositoryIndexVerb),
    // Held to the contract's answer, as `handleIpcRequest` holds the handler's.
    "repositoryIndex.finish": async ({ id, verb, refused }) =>
      RepositoryIndexActionSchema.parse(await doors.finish(String(id), verb as RepositoryIndexVerb, typeof refused === "string" ? refused : null)),
  };
}

/**
 * The core's `items:decide` approving a suggestion (EO-331, F1b): whether it can be published,
 * asked where the TypeScript asks it, and the document applied and published after the person's
 * words and before the move (`SuggestionDoors`). The core never stamps a device on the request.
 */
export function suggestionAnswers(doors: SuggestionDoors): Record<string, (args: Record<string, unknown>) => unknown> {
  return {
    "suggestions.refusal": ({ itemId, resultKey }) => doors.refusal(String(itemId), String(resultKey)),
    "suggestions.settle": ({ itemId, resultKey }) => {
      doors.settle(String(itemId), String(resultKey));
      return null;
    },
  };
}

export function assistAnswers(doors: AssistDoors): Record<string, (args: Record<string, unknown>) => unknown> {
  const ids = (value: unknown): string[] => (Array.isArray(value) ? value.map(String) : []);
  return {
    "assist.view": ({ conversationId, announce }) =>
      doors.view(String(conversationId), typeof announce === "object" && announce !== null ? (announce as { itemId?: string }) : undefined),
    "assist.clearRoom": () => doors.clearRoom(),
    "assist.sendPrepare": ({ page, conversationId, body, attachmentIds }) =>
      doors.sendPrepare({
        page: page as Parameters<AssistDoors["sendPrepare"]>[0]["page"],
        conversationId: typeof conversationId === "string" ? conversationId : null,
        body: String(body),
        attachmentIds: ids(attachmentIds),
      }),
    "assist.sendPost": ({ conversationId, commentId, body, attachmentIds, agentId, deliver }) =>
      doors.sendPost({ conversationId: String(conversationId), commentId: String(commentId), body: String(body), attachmentIds: ids(attachmentIds), agentId: String(agentId), deliver: deliver === true }),
    "assist.agentId": () => doors.agentId(),
    "assist.shownId": () => doors.shownId(),
    "assist.freshView": () => doors.freshView(),
  };
}

/** The core's `call pack.scenario.*`: `ScenarioDoors`, each answered as the TypeScript answers it. */
export function scenarioAnswers(doors: ScenarioDoors): Record<string, (args: Record<string, unknown>) => unknown> {
  const ids = (value: unknown): string[] => (Array.isArray(value) ? value.map(String) : []);
  return {
    "scenario.view": ({ conversationId }) => doors.view(String(conversationId)),
    "scenario.clearRoom": ({ moduleId }) => doors.clearRoom(String(moduleId)),
    "scenario.sendPrepare": ({ moduleId, conversationId, body, attachmentIds }) =>
      doors.sendPrepare({ moduleId: String(moduleId), conversationId: typeof conversationId === "string" ? conversationId : null, body: String(body), attachmentIds: ids(attachmentIds) }),
    "scenario.sendPost": ({ conversationId, body, attachmentIds, agentId }) =>
      doors.sendPost({ conversationId: String(conversationId), body: String(body), attachmentIds: ids(attachmentIds), agentId: String(agentId) }),
  };
}

/** Whether a step is a conversation (`CONVERSATION_SETTINGS_KEY`). */
export function isConversationStep(stepId: string | null): boolean {
  return stepId !== null && Object.hasOwn(CONVERSATION_SETTINGS_KEY, stepId);
}

/**
 * The engine the IPC handlers are given while the loop is the core's (rust/W7D.md, "The flip",
 * step 3): `notifyStateChange` is the link's `effect stateChanged`, and `resumeItem` and
 * `steerRun` (S7) are calls of the core's supervisor (`core.supervisor.resumeItem`, started there
 * and not awaited, as `comments:post` never awaited it; `core.supervisor.steerRun`, answered with
 * the delivery's outcome), as are the assistant's `prewarmConversation` and `suggestedReplyMade`
 * (S11; the second answered asynchronously, where the supervisor's own answers at once), and
 * a trial's discard (`core.channels.discardTrial`, S13b), whose runs the core stops. Every
 * other method refuses, naming itself, so a handler that still reaches one fails where it is
 * reached rather than doing nothing.
 */
export function createRemoteEngine(
  tellCore: (effect: ShellEffect) => void,
  callCore: (method: `core.${string}`, args: Record<string, unknown>) => Promise<unknown> = () => Promise.reject(new Error("this process has no Rust core")),
): EngineHandle {
  const refuse = (method: string) => (): never => {
    throw new Error(`${method} is the Rust core's now (rust/W7D.md, S5): no handler of this process may reach it`);
  };
  const itemLock = new Proxy({} as EngineHandle["itemLock"], {
    get: (_target, property) => refuse(`itemLock.${String(property)}`),
  });
  return {
    notifyStateChange: (options) => tellCore({ kind: "stateChanged", promptly: options?.promptly === true }),
    resumeItem: (itemId, opts) => callCore("core.supervisor.resumeItem", { itemId, requestedBy: opts?.requestedBy ?? null }).then(() => undefined),
    cancelRun: refuse("cancelRun"),
    steerRun: (runId, message) => callCore("core.supervisor.steerRun", { runId, message }) as Promise<SteerResult>,
    pause: refuse("pause"),
    resume: refuse("resume"),
    isPaused: refuse("isPaused"),
    dispatchBlockerFor: refuse("dispatchBlockerFor"),
    activeRunCount: refuse("activeRunCount"),
    finishingRunCount: refuse("finishingRunCount"),
    prewarmConversation: (itemId, agentId) => callCore("core.supervisor.prewarmConversation", { itemId, agentId }).then((warming) => warming === true),
    suggestedReplyMade: (conversationId, runId) => callCore("core.supervisor.suggestedReplyMade", { conversationId, runId }).then((made) => made === true),
    // A trial's discard stops runs, which are the core's: asked of its channels (S13b).
    discardTrial: (input) => callCore("core.channels.discardTrial", { trialPipelineId: input.trialPipelineId }) as Promise<DiscardTrialResult>,
    itemLock,
    offerWork: refuse("offerWork"),
    consolidateMemoryNow: refuse("consolidateMemoryNow"),
    memoryConsolidationPending: refuse("memoryConsolidationPending"),
  };
}

/**
 * Tells the core about this process's own writes (a comment, a pin, a removal, a settled mention,
 * a move, a file on an item), except those the core told it about, which it heard first.
 * Returns the stop.
 */
export function tellCoreOfWrites(db: Db, tellCore: (effect: ShellEffect) => void, relaying: () => boolean): () => void {
  return observeShellEffects(db, new Set(), (effect) => {
    if (relaying() || effect.kind === "runtimeSignedIn") return;
    tellCore(effect);
  });
}

/** What `core.supervisor.start` is told: where the backend keeps what a dispatch is prepared from. */
export function supervisorStartOptions(options: EngineOptions): Record<string, unknown> {
  return {
    eoMcpServerPath: options.eoMcpServerPath,
    dbPath: options.dbPath ?? null,
    runtimeRoot: options.runtimeRoot ?? null,
    codexHomeRoots: codexHomeRootsOf(options) ?? null,
    codexSearchHookCommandPath: options.codexSearchHookCommandPath ?? null,
    apiKeysDirectory: options.apiKeys?.directory ?? null,
    mcpServerSecretsDirectory: options.mcpServerSecrets?.directory ?? null,
    organisationSecretsDirectory: options.organisationSecrets?.directory ?? null,
    runsWhere: options.runsWhere ?? DEFAULT_JOB_RUNS_ON,
    // The provider host this process would have started (W6), so the core starts the same one.
    providerHost: rustProviderHostPath(),
    // Node's context for a turn as it is at the start (F2): the core reads it again before each
    // turn it builds (`engine.providerFacts`), and has it from here on, so nothing the provider
    // host is asked before the first turn finds it unsaid.
    node: nodeContext(),
    // Claude's small model when the person chose none (S10a's side calls): EO's default, which
    // the core asks the provider host's `smallModelDefault` with, as Node's sources do.
    claudeSmallModel: DEFAULT_CLAUDE_SMALL_MODEL,
  };
}
