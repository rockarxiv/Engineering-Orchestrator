import { createHash } from "node:crypto";
import { LOCAL_PERSON_ID, type Item, type Uuid } from "@eo/core";
import { tick, dispatchBlocker, type CapacityKeyOf, type DispatchGate, type TickInput } from "@eo/engine";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { getItem } from "../db/repos/index.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { attemptLimitStop, isAttemptLimitStop } from "../supervisor/attemptLimit.js";
import { writeAgentComment } from "../supervisor/agentComments.js";
import { followUpComments } from "../supervisor/buildDispatchContext.js";
import {
  archivedProjectBlocker,
  buildEligibilityInput,
  buildTickInput,
  dispatchedPlaces,
  freezeLegacyDispatches,
  namedBlocker,
  retryBackoffFor,
  touchesHoldsOf,
  type PackScheduling,
} from "../supervisor/buildTickInput.js";
import { noteDependencyRegression } from "../supervisor/dependencyGates.js";
import {
  archivedAgentRefusal,
  blockerWords,
  gateRefusalLine,
  gateWords,
  mentionDepthRefusal,
  outOfProjectDispatchRefusal,
  outOfProjectMentionRefusal,
  outOfProjectRecoveryNote,
  pullRequestHoldNote,
  rerunRefusal,
  resumeOutlook,
  stoppedByHandNote,
  touchesHoldLine,
  touchesHoldNote,
  unrunnableStepNote,
} from "../supervisor/dispatchBlockers.js";
import { agentMentionChain, computeMentionDepth, resolveAndValidateMentions } from "../supervisor/escalation.js";
import { conversationActionFor, findPendingInterpretations, findPendingResponses, newestParkedRun, rerunContract } from "../supervisor/manualDispatch.js";
import { declaresNoCriteria, isMissingCriteriaAsk, missingCriteriaRefusal, parkedForMissingCriteria } from "../supervisor/reviewCriteria.js";
import { routeLimitComment, routeOverrunFor, routeOverruns } from "../supervisor/routeLimits.js";
import { handOffRefusal, reportedResultKey, routeResult } from "../supervisor/routeResult.js";
import { createStepAttribution, humanCommentsSince, lastRunOf, latestCommentPerStep } from "../supervisor/stepAttribution.js";
import { clearStop, recordStop, stopStands } from "../supervisor/stoppedByHand.js";
import { EMPTY_ITEM_FILES_HASH, findReusableThread, itemFilesHash, staleAttachmentsRefusal, toolsChangedRefusal } from "../supervisor/threadReuse.js";
import {
  projectWorkspaceKind,
  resolveItemWorkspace,
  skillRunScope,
  stepPickedWorkspace,
  stepWorkspaceKind,
  workspaceFor,
  worksOnABranch,
} from "../supervisor/workspaceResolution.js";
import { promptHash } from "../roles/prompts.js";
import { holdTo } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, inUnported, json, recordTransactions, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7d S1, the supervisor's helpers, part 1 (rust/W7D.md): the synchronous functions of
 * `buildTickInput.ts`, `dispatchBlockers.ts`, `buildDispatchContext.ts` (`followUpComments`),
 * `threadReuse.ts`, `routeResult.ts`, `routeLimits.ts`, `escalation.ts`, `stepAttribution.ts`,
 * `stoppedByHand.ts`, `attemptLimit.ts`, `reviewCriteria.ts`, `dependencyGates.ts`,
 * `manualDispatch.ts`, `workspaceResolution.ts` and `agentComments.ts`, recorded function by
 * function for rust/eo-core/src/core/supervisor, as `ported.trials.test.ts` records the trials'.
 *
 * Each case arranges rows with fixed ids and times, then calls one function after another with
 * the clock stopped, and records for each call its arguments, what it returned or threw, what it
 * announced on the write buses, and every question it asked of a function not ported yet, with the
 * answer (`testing/unportedRecorder.ts`). The installed pack's two callbacks, `capacityKeyOf` and
 * `dispatchGate`, are answered by the case and written down as questions too, as W7b's recordings
 * hold them as tables. The rows the calls leave in the tables they write are recorded once the
 * case is over.
 *
 * Two composites are recorded besides the exports, because they are how the supervisor asks:
 * `tickOf` is `tick(buildTickInput(...))` (concurrency at 1, the system agent's uncapped
 * exception, invariant 10), and `dispatchBlockerOf` is `dispatchBlockerFor`'s
 * `archivedProjectBlocker ?? namedBlocker(dispatchBlocker(buildEligibilityInput(...)))`.
 *
 * W7c's roles that these call and that are already ported (`unansweredQuestions`,
 * `pendingInterpretation`) run as themselves, their own reads unrecorded: the Rust calls the
 * roles' ports on the same rows.
 *
 * Not recorded, and left as seams: the asynchronous halves of `buildDispatchContext.ts`
 * (`buildDispatchContext`, `buildSeedContext`, `buildTurnContext`) and `buildFollowUpContext`,
 * which renders the item through the registry and the pack's sections; `handOffModuleRefusal`
 * (module entry rules, asynchronous); and `watchDependencyRegressions`, the bus subscription.
 */

const { wrap, passThrough } = vi.hoisted(() => ({
  wrap: async (importOriginal: () => Promise<object>) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal()),
  // W7c's ports: run as they are, nothing they ask written down.
  passThrough: async (importOriginal: () => Promise<object>) => {
    const module = (await importOriginal()) as Record<string, unknown>;
    const wrapped: Record<string, unknown> = { ...module };
    for (const [name, value] of Object.entries(module)) {
      if (typeof value !== "function" || /^[A-Z]/.test(name)) continue;
      const original = value as (...args: unknown[]) => unknown;
      wrapped[name] = function (this: unknown, ...args: unknown[]): unknown {
        const state = (globalThis as Record<symbol, { recording: boolean; inside: number } | undefined>)[Symbol.for("eo.unportedRecorder")];
        if (!state?.recording) return original.apply(this, args);
        state.inside += 1;
        try {
          return original.apply(this, args);
        } finally {
          state.inside -= 1;
        }
      };
    }
    return wrapped;
  },
}));
vi.mock("../db/repos/index.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/agentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/commentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/projectsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/agentAttachmentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../agentAttachments/fingerprint.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../supervisor/watches.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../roles/clarificationQuestions.js", async (importOriginal) => passThrough(importOriginal));
vi.mock("../roles/interpretation.js", async (importOriginal) => passThrough(importOriginal));

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER = id(0x92);
const SHELVED = id(0x93);
const TYPE = id(0x71);
const PIPELINE = id(0x50);
const CONVERSATIONS = id(0x51);
const ELSEWHERE = id(0x52);
const VERSION = id(0x53);
const W_GIT = id(0x31);
const W_FOLDER = id(0x32);
const W_OTHER = id(0x33);
const S_IMPL = id(0x61);
const S_REVIEW = id(0x62);
const S_CHECK = id(0x63);
const S_SYS = id(0x64);
const S_WAIT = id(0x65);
const S_DONE = id(0x66);
const S_SCRATCH = id(0x67);
const S_GONE = id(0x68);
const S_LANDING = id(0x69);
const IMPL = id(0xe1);
const REV = id(0xe2);
const SYS = id(0xe3);
const RETIRED = id(0xe4);
const FOREIGN = id(0xe5);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MOVE = (n: number): string => id(0x5000 + n);
const FILE = (n: number): string => id(0x6000 + n);
const MISSING = id(0xfff);

/** Every table the functions, and what they post through, read and write. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "step_routes",
  "items",
  "item_extensions",
  "item_deps",
  "transitions",
  "comments",
  "comment_mentions",
  "attachments",
  "jira_comment_links",
  "outbox",
  "runs",
  "run_events",
];

/** What the functions write through the store, held to the TypeScript's rows. */
const WRITTEN = ["comments", "comment_mentions", "attachments", "outbox"];

type Row = Record<string, unknown>;

function insert(db: Db, table: string, row: Row): void {
  const columns = Object.keys(row);
  db.run(
    sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
      columns.map((column) => sql.identifier(column)),
      sql`, `,
    )}) VALUES (${sql.join(
      columns.map((column) => sql`${row[column]}`),
      sql`, `,
    )})`,
  );
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    insert: (table: string, row: Row) => insert(db, table, row),
    base(): void {
      insert(db, "people", { id: LOCAL_PERSON_ID, name: "You", created_at: 1, is_admin: 0 });
      insert(db, "projects", { id: PROJECT, name: "Shop", key_prefix: "SHOP", created_at: 1, updated_at: 1 });
      insert(db, "projects", { id: OTHER, name: "Garden", key_prefix: "GDN", created_at: 1, updated_at: 1 });
      insert(db, "projects", { id: SHELVED, name: "Attic", key_prefix: "ATT", archived_at: 5, created_at: 1, updated_at: 1 });
      insert(db, "workspaces", { id: W_GIT, project_id: PROJECT, kind: "git-worktree", config: JSON.stringify({ name: "shop", repoPath: "/repos/shop" }), position: 0, created_at: 1, updated_at: 1 });
      insert(db, "workspaces", { id: W_FOLDER, project_id: PROJECT, kind: "folder", config: JSON.stringify({ path: "/drafts" }), position: 1, created_at: 1, updated_at: 1 });
      insert(db, "workspaces", { id: W_OTHER, project_id: OTHER, kind: "git-worktree", config: JSON.stringify({ name: "garden", repoPath: "/repos/garden" }), position: 0, created_at: 1, updated_at: 1 });
      insert(db, "item_types", { id: TYPE, project_id: PROJECT, pack_slug: "developer", slug: "story", label: "Story", plural: "Stories", container: 0, spec_shape: "[]", action_overrides: "{}", created_at: 1 });
      const agent = (agentId: string, name: string, role: string, extra: Row = {}) =>
        insert(db, "agents", { id: agentId, name, role, provider: "claude", model: "m", instructions: `Be ${name}.`, config: "{}", enabled: 1, updated_at: 0, ...extra });
      agent(IMPL, "Implementer", "implementer");
      agent(REV, "Reviewer", "reviewer");
      agent(SYS, "Assistant", "system", { config: JSON.stringify({ allowedTools: ["mcp__eo_admin"] }) });
      agent(RETIRED, "Old hand", "implementer", { archived_at: 9 });
      agent(FOREIGN, "Gardener", "implementer", { project_id: OTHER });
      insert(db, "pipelines", { id: PIPELINE, project_id: PROJECT, name: "Delivery", created_at: 1, updated_at: 1 });
      insert(db, "pipelines", { id: CONVERSATIONS, project_id: null, name: "Conversations", created_at: 1, updated_at: 1 });
      insert(db, "pipelines", { id: ELSEWHERE, project_id: PROJECT, name: "Release", created_at: 1, updated_at: 1 });
      const step = (stepId: string, pipelineId: string, position: number, name: string, type: string, extra: Row = {}) =>
        insert(db, "pipeline_steps", { id: stepId, pipeline_id: pipelineId, position, name, type, ...extra });
      step(S_IMPL, PIPELINE, 0, "Implement", "agent", { agent_id: IMPL, entry_action: "implement", workspace_id: W_GIT });
      step(S_REVIEW, PIPELINE, 1, "Review", "agent", { agent_id: REV, entry_action: "review", workspace_mode: "read" });
      step(S_CHECK, PIPELINE, 2, "Check", "builtin", { entry_action: "check" });
      step(S_SYS, PIPELINE, 3, "Triage", "agent", { agent_id: SYS, entry_action: "triage" });
      step(S_WAIT, PIPELINE, 4, "Sign off", "user");
      step(S_DONE, PIPELINE, 5, "Done", "user", { is_terminal: 1 });
      step(S_SCRATCH, PIPELINE, 6, "Draft", "agent", { agent_id: IMPL, entry_action: "draft", workspace_id: "none" });
      step("assist", CONVERSATIONS, 0, "Assistant", "agent", { off_board: 1 });
      step(S_LANDING, ELSEWHERE, 0, "Land", "user");
      const route = (n: number, from: string, key: string, target: string, extra: Row = {}) =>
        insert(db, "step_routes", { id: id(0x9000 + n), pipeline_id: PIPELINE, from_step_id: from, result_key: key, label: key[0]!.toUpperCase() + key.slice(1), target, position: n, ...extra });
      route(1, S_IMPL, "done", S_REVIEW);
      route(2, S_REVIEW, "approve", S_DONE);
      route(3, S_REVIEW, "reject", S_IMPL, { traversal_limit: 1 });
      route(4, S_REVIEW, "ask", "user_attention");
      route(5, S_CHECK, "pass", "terminal");
      route(6, S_CHECK, "ship", S_LANDING);
      route(7, S_SYS, "nowhere", S_GONE);
    },
    item(n: number, fields: Row = {}): void {
      insert(db, "items", {
        id: ITEM(n),
        key: `SHOP-${n}`,
        type_id: TYPE,
        title: `Change ${n}`,
        body: "Body",
        project_id: PROJECT,
        workspace_id: null,
        spec: "{}",
        pipeline_id: PIPELINE,
        step_id: S_IMPL,
        created_at: 10 + n,
        updated_at: 10 + n,
        ...fields,
      });
    },
    run(n: number, itemN: number, fields: Row = {}): void {
      insert(db, "runs", {
        id: RUN(n),
        item_id: ITEM(itemN),
        agent_id: IMPL,
        action: "implement",
        step_id: S_IMPL,
        status: "succeeded",
        thread_id: `thread-${n}`,
        provider: "claude",
        started_at: 100 + n,
        ended_at: 200 + n,
        updated_at: 200 + n,
        ...fields,
      });
    },
    comment(n: number, itemN: number, fields: Row = {}): void {
      insert(db, "comments", {
        id: COMMENT(n),
        item_id: ITEM(itemN),
        author_type: "human",
        author_id: null,
        run_id: null,
        body: `Comment ${n}`,
        kind: "note",
        attachments: "[]",
        pinned: 0,
        created_at: 300 + n,
        ...fields,
      });
    },
    mention(commentN: number, targetType: string, targetId: string | null, status = "open"): void {
      insert(db, "comment_mentions", { comment_id: COMMENT(commentN), target_type: targetType, target_id: targetId, status });
    },
    move(n: number, itemN: number, from: string | null, to: string, fields: Row = {}): void {
      insert(db, "transitions", { id: MOVE(n), item_id: ITEM(itemN), from_step_id: from, to_step_id: to, actor: "engine", ts: 400 + n, ...fields });
    },
    dependency(itemN: number, onN: number, wait = "finished", waitStepId: string | null = null): void {
      insert(db, "item_deps", { item_id: ITEM(itemN), depends_on_id: ITEM(onN), wait, wait_step_id: waitStepId });
    },
    setting(key: string, value: unknown): void {
      insert(db, "app_settings", { key, value: JSON.stringify(value), updated_at: 0 });
    },
  };
}

/** The board most cases stand on: work in flight, parked, held, shelved, finished and waiting. */
function board(r: Rows): void {
  r.base();
  r.item(1, { spec: JSON.stringify({ touches: ["src/cart"] }), workspace_id: W_GIT });
  r.item(2, { spec: JSON.stringify({ touches: ["src/cart/total.ts"] }), workspace_id: W_GIT, created_at: 5 });
  r.item(3, { step_id: S_SYS });
  r.item(4, { step_id: S_IMPL, priority: 1 });
  r.item(5, { step_id: S_CHECK });
  r.item(6, { archived_at: 7 });
  r.item(7, { project_id: SHELVED });
  r.item(8, { held_at: 9 });
  r.item(9, { step_id: S_IMPL });
  r.item(10, { step_id: S_DONE });
  r.item(11, { step_id: S_REVIEW });
  r.item(12, { step_id: S_WAIT });
  r.item(90, { key: "CHAT-1", pipeline_id: CONVERSATIONS, step_id: "assist", project_id: null });
  // Working now: SHOP-1 in the repository.
  r.run(1, 1, { status: "running", ended_at: null, dispatched_in: JSON.stringify([W_GIT]), dispatch_basis: "stamped" });
  // SHOP-2 implemented before the stamp; SHOP-9 failed a minute ago.
  r.run(2, 2, { dispatch_basis: "legacy", started_at: 50, ended_at: 60 });
  r.run(9, 9, { status: "failed", attempt: 1, started_at: NOW - 20_000, ended_at: NOW - 10_000, error: "boom" });
  // SHOP-5's check stopped and asked; a person answered in their own words.
  r.run(5, 5, { agent_id: null, action: "check", step_id: S_CHECK, status: "awaiting_input", thread_id: null, provider: null, started_at: 500, ended_at: 510 });
  r.comment(50, 5, { author_type: "engine", kind: "escalation", run_id: RUN(5), body: "Which environment?", options: JSON.stringify(["staging", "production"]), created_at: 511 });
  r.mention(50, "human", null);
  r.comment(51, 5, { body: "the usual one", parent_id: COMMENT(50), created_at: 512 });
  // SHOP-4 sent back from review twice since anybody spoke.
  r.move(1, 4, S_IMPL, S_REVIEW, { result_key: "done" });
  r.move(2, 4, S_REVIEW, S_IMPL, { result_key: "reject" });
  r.move(3, 4, S_IMPL, S_REVIEW, { result_key: "done" });
  r.move(4, 4, S_REVIEW, S_IMPL, { result_key: "reject" });
  // SHOP-11 waits on SHOP-1 finishing; SHOP-12 on SHOP-4 reaching review.
  r.dependency(11, 1);
  r.dependency(12, 4, "reached", S_REVIEW);
}

// ── The pack's callbacks, as a case answers them ────────────────────

const capacityKeyOf = (item: Item): string | null => (item.workspaceId === null ? null : `repo:${item.workspaceId}`);
const dispatchGate = (item: Item): unknown => (item.id === ITEM(9) ? { kind: "no_acceptance_criteria" } : null);

interface Scheduling {
  capacity?: boolean;
  gate?: boolean;
}

function scheduling(given: Scheduling): PackScheduling {
  return {
    ...(given.capacity ? { capacityKeyOf: askedOf("capacityKeyOf", capacityKeyOf) as CapacityKeyOf } : {}),
    ...(given.gate ? { dispatchGate: askedOf("dispatchGate", dispatchGate) as unknown as DispatchGate<never> } : {}),
  };
}

interface TickOptions extends Scheduling {
  paused?: boolean;
  now?: number;
  attemptLimit?: number;
  watchHold?: unknown;
  pauseExemptRoles?: string[];
  limits?: TickInput["limits"];
  trialsFirst?: boolean;
  uncappedRoles?: string[];
}

const ONE = { globalConcurrency: 1, perAgentConcurrency: 1, perRepositoryConcurrency: 1 };

function eligibility(db: Db, o: TickOptions) {
  return buildEligibilityInput(db, o.paused ?? false, scheduling(o), o.now ?? NOW, o.attemptLimit, o.watchHold as never, o.pauseExemptRoles ? new Set(o.pauseExemptRoles) : undefined);
}

function tickInput(db: Db, o: TickOptions) {
  return buildTickInput(
    db,
    o.limits ?? ONE,
    o.paused ?? false,
    scheduling(o),
    o.now ?? NOW,
    o.attemptLimit,
    o.watchHold as never,
    o.trialsFirst,
    o.pauseExemptRoles ? new Set(o.pauseExemptRoles) : undefined,
    o.uncappedRoles ? new Set(o.uncappedRoles) : undefined,
  );
}

/** An item by id, or the subject as given. */
function subject(db: Db, value: unknown): Item {
  return (typeof value === "string" ? getItem(db, value as Uuid) : value) as Item;
}

function itemsOf(db: Db, ids: unknown): Item[] {
  return (ids as string[]).map((itemId) => getItem(db, itemId as Uuid)).filter((item): item is NonNullable<typeof item> => item !== undefined) as Item[];
}

const step = (stepId: string, pipelineId: string, position: number, name: string, type: string, fields: Row = {}) => ({
  id: stepId,
  pipelineId,
  position,
  name,
  type,
  agentId: null,
  entryAction: null,
  isTerminal: false,
  ...fields,
});
const REVIEW_STEP = step(S_REVIEW, PIPELINE, 1, "Review", "agent", { agentId: REV, entryAction: "review" });
const CHECK_STEP = step(S_CHECK, PIPELINE, 2, "Check", "builtin", { entryAction: "check" });
const SYS_STEP = step(S_SYS, PIPELINE, 3, "Triage", "agent", { agentId: SYS, entryAction: "triage" });
const LANDING_STEP = step(S_LANDING, ELSEWHERE, 0, "Land", "user");
const IMPL_STEP = step(S_IMPL, PIPELINE, 0, "Implement", "agent", { agentId: IMPL, entryAction: "implement" });
const WAIT_STEP = step(S_WAIT, PIPELINE, 4, "Sign off", "user");
const DONE_STEP = step(S_DONE, PIPELINE, 5, "Done", "user", { isTerminal: true });
/** Every step the routes may land on, as the supervisor hands them over. */
const STEPS = [IMPL_STEP, REVIEW_STEP, CHECK_STEP, SYS_STEP, WAIT_STEP, DONE_STEP, LANDING_STEP];
const OVERRUN = {
  hold: { fromStepId: S_REVIEW, fromStepName: "Review", resultKey: "reject", label: "Reject", count: 3, limit: 2, since: null },
  route: {},
  fromStep: null,
  traversals: [],
};
const AGENT_VIEW = { id: IMPL, name: "Implementer", provider: "claude", instructions: "Be Implementer." };
/** What a run born on the implementer's instructions recorded. */
const SAME_PROMPT = promptHash("Be Implementer.");
/** SHOP-4's one file, as a run born with it recorded. */
const FILES_OF_4 = createHash("sha256").update(FILE(1)).digest("hex");
const MISSING_N = 0xfff - 0x1000;

// ── The cases ───────────────────────────────────────────────────────

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
  answers?: Record<string, Answer>;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  answers?: Record<string, Answer>;
  calls: Call[];
}

const transition = (n: number, itemN: number, from: string | null, to: string) => ({ id: MOVE(n), itemId: ITEM(itemN), fromStepId: from, toStepId: to, ts: 400 + n, actor: "engine" });
const comment = (n: number, fields: Row = {}) => ({ id: COMMENT(n), itemId: ITEM(1), authorType: "agent", authorId: IMPL, runId: null, parentId: null, body: `Said ${n}`, kind: "note", attachments: [], pinned: false, createdAt: 300 + n, ...fields });
const run = (n: number, fields: Row = {}) => ({
  id: RUN(n),
  itemId: ITEM(1),
  agentId: IMPL,
  stepId: S_IMPL,
  status: "succeeded",
  threadId: `thread-${n}`,
  threadLost: false,
  dryRun: false,
  provider: "claude",
  instructionsHash: null,
  agentAttachmentsHash: null,
  itemFilesHash: null,
  cwd: null,
  startedAt: 100 + n,
  endedAt: 200 + n,
  ...fields,
});

const BLOCKERS: unknown[] = [
  { kind: "paused" },
  { kind: "unknown_step" },
  { kind: "step_not_dispatchable", stepId: S_WAIT },
  { kind: "open_dependency", dependsOnId: ITEM(1), wait: "finished", waitStepId: null, dependencyKey: "SHOP-1", nowAt: "Implement", gateStepName: null },
  { kind: "open_dependency", dependsOnId: ITEM(4), wait: "reached", waitStepId: S_REVIEW, dependencyKey: "SHOP-4", nowAt: null, gateStepName: "Review" },
  { kind: "touches_overlap", holderId: ITEM(1), path: "src/cart/total.ts", holderPath: "src/cart", holderKey: "SHOP-1" },
  { kind: "touches_overlap", holderId: ITEM(1), path: "src/cart", holderPath: "src/cart", holderKey: "SHOP-1" },
  { kind: "awaiting_input" },
  { kind: "held" },
  { kind: "retry_backoff", until: NOW + 30_000 },
  { kind: "watching", nextCheckAt: NOW + 60_000, giveUpAt: null },
  { kind: "watching", nextCheckAt: NOW + 60_000, giveUpAt: NOW + 3_600_000 },
  { kind: "watch_held", reason: "offline" },
  { kind: "route_limit", fromStepId: S_REVIEW, fromStepName: "Review", resultKey: "reject", label: "Reject", count: 2, limit: 1, since: null },
  { kind: "no_agent" },
  { kind: "agent_unavailable", agentId: RETIRED, agentName: "Old hand", why: "archived" },
  { kind: "agent_unavailable", agentId: MISSING, agentName: null, why: "missing" },
  { kind: "agent_unavailable", agentId: FOREIGN, agentName: "Gardener", why: "other_project" },
  { kind: "agent_unavailable", agentId: IMPL, agentName: "Implementer", why: "disabled" },
  { kind: "no_acceptance_criteria" },
  { kind: "dependency_pull_request_pending", dependencyKey: "SHOP-4" },
  { kind: "project_archived", projectName: "Attic" },
  { kind: "agent_disabled", agentName: "Reviewer" },
  { kind: "agent_archived", agentName: "Old hand", role: "implementer" },
  { kind: "step_moved", nowAt: "Review", rerunWith: "Reviewer" },
  { kind: "step_moved", nowAt: "Done", rerunWith: null },
  { kind: "step_reassigned", stepName: "Implement", rerunWith: null },
  { kind: "mention_depth", agents: ["Implementer", "Reviewer"], hops: 6, cap: 5 },
  { kind: "mention_depth", agents: [], hops: 6, cap: 5 },
  { kind: "watch_held", reason: "waking", until: NOW + 90_000 },
];

const CASES: Case[] = [
  {
    what: "the scheduler's input from the board, with and without the pack",
    arrange: board,
    calls: [
      { fn: "buildEligibilityInput", args: [{}] },
      { fn: "buildEligibilityInput", args: [{ capacity: true, gate: true, paused: true, pauseExemptRoles: ["system"], attemptLimit: 3 }] },
      { fn: "buildEligibilityInput", args: [{ attemptLimit: 1, watchHold: { reason: "offline" } }] },
      { fn: "buildEligibilityInput", args: [{ now: NOW + 200_000 }] },
      { fn: "buildTickInput", args: [{ uncappedRoles: ["system"], trialsFirst: true, capacity: true }] },
      { fn: "buildTickInput", args: [{ limits: { globalConcurrency: 3, perAgentConcurrency: 2, perRepositoryConcurrency: 1 } }] },
    ],
  },
  {
    what: "concurrency at 1, and the system agent's uncapped exception (invariant 10)",
    arrange: board,
    calls: [
      { fn: "tickOf", args: [{}] },
      { fn: "tickOf", args: [{ uncappedRoles: ["system"] }] },
      { fn: "tickOf", args: [{ uncappedRoles: ["system"], capacity: true, gate: true }] },
      { fn: "tickOf", args: [{ limits: { globalConcurrency: 4, perAgentConcurrency: 4, perRepositoryConcurrency: 4 }, capacity: true, gate: true }] },
      { fn: "tickOf", args: [{ paused: true, uncappedRoles: ["system"] }] },
      { fn: "tickOf", args: [{ paused: true, pauseExemptRoles: ["system"], uncappedRoles: ["system"] }] },
      { fn: "tickOf", args: [{ limits: { globalConcurrency: 0, perAgentConcurrency: 0, perRepositoryConcurrency: 0 }, uncappedRoles: ["system"] }] },
    ],
  },
  {
    what: "why each item is not moving, named (every blocker the board derives)",
    arrange: board,
    calls: [
      ...[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 90].map((n) => ({ fn: "dispatchBlockerOf", args: [{ capacity: true, gate: true }, ITEM(n)] })),
      { fn: "dispatchBlockerOf", args: [{ paused: true }, ITEM(3)] },
      { fn: "dispatchBlockerOf", args: [{}, MISSING] },
      { fn: "dispatchBlockerOf", args: [{ paused: true }, MISSING] },
      { fn: "archivedProjectBlocker", args: [ITEM(7)] },
      { fn: "archivedProjectBlocker", args: [ITEM(1)] },
      { fn: "namedBlocker", args: [{ kind: "open_dependency", dependsOnId: ITEM(4), wait: "reached", waitStepId: S_REVIEW }] },
      { fn: "namedBlocker", args: [{ kind: "open_dependency", dependsOnId: MISSING, wait: "finished", waitStepId: null }] },
      { fn: "namedBlocker", args: [{ kind: "open_dependency", dependsOnId: ITEM(90), wait: "reached", waitStepId: S_GONE }] },
      { fn: "namedBlocker", args: [{ kind: "touches_overlap", holderId: ITEM(1), path: "a", holderPath: "a" }] },
      { fn: "namedBlocker", args: [{ kind: "touches_overlap", holderId: MISSING, path: "a", holderPath: "b" }] },
      { fn: "namedBlocker", args: [{ kind: "held" }] },
      { fn: "namedBlocker", args: [null] },
    ],
  },
  {
    what: "where work is in flight, and the overlap hold it puts on others (EO-912)",
    arrange: (r) => {
      board(r);
      r.run(20, 2, { status: "failed", dispatch_basis: "inferred", dispatched_in: JSON.stringify(["repo:elsewhere"]), started_at: 70, ended_at: 80 });
      r.run(21, 2, { action: "respond", step_id: S_IMPL, dispatch_basis: null, started_at: 81, ended_at: 82 });
      r.run(22, 1, { action: "implement", step_id: S_IMPL, dispatch_basis: null, started_at: 83, ended_at: 84 });
    },
    calls: [
      { fn: "dispatchedPlaces", args: [[ITEM(1), ITEM(2), ITEM(3)], false] },
      { fn: "dispatchedPlaces", args: [[ITEM(1), ITEM(2), ITEM(3)], true] },
      { fn: "dispatchedPlaces", args: [[ITEM(3), ITEM(4)], true] },
      { fn: "touchesHoldsOf", args: [[ITEM(1), ITEM(2), ITEM(6)], true] },
      { fn: "touchesHoldsOf", args: [[ITEM(1), ITEM(2)], false] },
      { fn: "touchesHoldsOf", args: [[ITEM(3)], true] },
      { fn: "freezeLegacyDispatches", args: [true] },
      { fn: "freezeLegacyDispatches", args: [false], answers: { listLegacyDispatches: () => [] } },
      {
        fn: "freezeLegacyDispatches",
        args: [false],
        answers: {
          listLegacyDispatches: () => [
            { id: RUN(2), itemId: ITEM(2), stepId: S_IMPL, action: "implement" },
            { id: RUN(30), itemId: MISSING, stepId: S_IMPL, action: "implement" },
            { id: RUN(31), itemId: ITEM(2), stepId: S_REVIEW, action: "implement" },
            { id: RUN(32), itemId: ITEM(3), stepId: S_SCRATCH, action: "draft" },
          ],
          setInferredDispatch: () => undefined,
        },
      },
      {
        fn: "freezeLegacyDispatches",
        args: [true],
        answers: {
          listLegacyDispatches: () => [{ id: RUN(2), itemId: ITEM(2), stepId: S_IMPL, action: "implement" }],
          setInferredDispatch: () => {
            throw new Error("database is locked");
          },
        },
      },
    ],
  },
  {
    what: "a failed run's retry waits, attempt by attempt, until the limit (attempt limits)",
    arrange: (r) => {
      board(r);
      r.item(13, { step_id: S_IMPL });
      r.run(13, 13, { status: "failed", attempt: 3, started_at: NOW - 300_000, ended_at: NOW - 100_000, error: "again" });
      r.item(14, { step_id: S_IMPL });
      r.run(14, 14, { status: "failed", attempt: 2, started_at: NOW - 30_000, ended_at: NOW - 20_000, error: "Sign-in stopped: the token expired" });
      r.item(15, { step_id: S_IMPL });
      r.run(15, 15, { status: "failed", attempt: 2, action: "respond", started_at: NOW - 30_000, ended_at: NOW - 20_000 });
      r.item(16, { step_id: S_IMPL });
      r.run(16, 16, { status: "failed", attempt: 1, started_at: NOW - 30_000, ended_at: NOW - 20_000 });
      r.move(16, 16, S_REVIEW, S_IMPL, { ts: NOW - 15_000 });
      r.item(17, { step_id: S_IMPL });
      r.run(17, 17, { status: "failed", attempt: 1, started_at: NOW - 30_000, ended_at: NOW - 20_000 });
      r.run(18, 17, { status: "succeeded", started_at: NOW - 15_000, ended_at: NOW - 14_000 });
      r.item(19, { step_id: S_IMPL });
      r.run(19, 19, { status: "failed", attempt: 1, started_at: NOW - 30_000, ended_at: NOW - 20_000 });
      r.run(23, 19, { status: "awaiting_input", thread_id: null, started_at: NOW - 10_000, ended_at: NOW - 9_000 });
    },
    calls: [
      { fn: "buildEligibilityInput", args: [{ attemptLimit: 3 }] },
      { fn: "buildEligibilityInput", args: [{ attemptLimit: 2 }] },
      { fn: "buildEligibilityInput", args: [{}] },
      ...[0, 1, 2, 3, 4, 7, -1, 1.5].map((attempt) => ({ fn: "retryBackoffFor", args: [attempt] })),
      { fn: "attemptLimitStop", args: [3, "implement", 3] },
      { fn: "attemptLimitStop", args: [0, "a \"quoted\" action", 1] },
      { fn: "isAttemptLimitStop", args: [attemptLimitStop(3, "implement", 3)] },
      { fn: "isAttemptLimitStop", args: ["Stopped after many attempt(s) in this \"x\" initiation (limit: 3)."] },
      { fn: "isAttemptLimitStop", args: ["Stopped after 2 attempt(s) in this \"x\" initiation (limit: 3). And more."] },
    ],
  },
  {
    what: "a route taken past its traversal limit holds the item and says so (route limits)",
    arrange: (r) => {
      board(r);
      // SHOP-11 came back once only; SHOP-12's count restarted when a person spoke.
      r.item(20, { step_id: S_IMPL });
      r.move(20, 20, S_REVIEW, S_IMPL, { result_key: "reject" });
      r.item(21, { step_id: S_IMPL });
      r.move(21, 21, S_REVIEW, S_IMPL, { result_key: "reject" });
      r.move(22, 21, S_REVIEW, S_IMPL, { result_key: "reject", ts: 430 });
      r.comment(21, 21, { created_at: 425 });
      r.move(23, 21, S_REVIEW, S_IMPL, { result_key: "reject", ts: 440 });
      // SHOP-22 arrived from a step its pipeline has since lost.
      r.item(22, { step_id: S_IMPL });
      r.move(24, 22, S_GONE, S_IMPL, { result_key: "reject" });
      r.move(25, 22, S_GONE, S_IMPL, { result_key: "reject" });
    },
    calls: [
      { fn: "routeOverruns", args: [[ITEM(4), ITEM(20), ITEM(21), ITEM(22), ITEM(1)]] },
      { fn: "routeOverrunFor", args: [ITEM(4)] },
      { fn: "routeOverrunFor", args: [ITEM(20)] },
      {
        fn: "routeOverruns",
        args: [[ITEM(4), ITEM(22)]],
        answers: {
          latestResultArrivals: () => [
            { itemId: ITEM(22), fromStepId: S_GONE, resultKey: "reject", fromPipelineVersionId: VERSION, ts: 425 },
            { itemId: ITEM(4), fromStepId: S_LANDING, resultKey: "back", fromPipelineVersionId: null, ts: 404 },
          ],
          getPipelineVersion: () => ({ id: VERSION, pipelineId: ELSEWHERE }),
          graphForItem: (bound: { pipelineId: string }) =>
            bound.pipelineId === ELSEWHERE
              ? { steps: [LANDING_STEP], routes: [{ id: id(0x9100), pipelineId: ELSEWHERE, fromStepId: S_LANDING, resultKey: "back", label: "Back", target: S_IMPL, position: 0, traversalLimit: 0 }] }
              : { steps: [REVIEW_STEP], routes: [] },
        },
      },
      { fn: "routeLimitComment", args: [{ name: "Implement", runs: true }, OVERRUN, []] },
      { fn: "routeLimitComment", args: [{ name: "Sign off", runs: false }, { ...OVERRUN, hold: { ...OVERRUN.hold, since: NOW } }, ["The reviewer keeps asking for the same thing.", "Say so."]] },
    ],
  },
  {
    what: "where a result sends its item, and the escalations that park it instead (invariant 8)",
    arrange: (r) => {
      board(r);
      r.insert("pipelines", { id: id(0x54), project_id: PROJECT, name: "Gated", created_at: 1, updated_at: 1 });
    },
    calls: [
      { fn: "routeResult", args: [REVIEW_STEP, STEPS, "approve", ITEM(11)] },
      { fn: "routeResult", args: [REVIEW_STEP, STEPS, "reject", ITEM(11)] },
      { fn: "routeResult", args: [REVIEW_STEP, STEPS, "ask", ITEM(11)] },
      { fn: "routeResult", args: [REVIEW_STEP, STEPS, "explode", ITEM(11)] },
      { fn: "routeResult", args: [REVIEW_STEP, STEPS, null, ITEM(11)] },
      { fn: "routeResult", args: [IMPL_STEP, STEPS, null, ITEM(4)] },
      { fn: "routeResult", args: [CHECK_STEP, STEPS, "pass", ITEM(5)] },
      { fn: "routeResult", args: [CHECK_STEP, STEPS, "ship", ITEM(5)] },
      { fn: "routeResult", args: [CHECK_STEP, STEPS, "ship", ITEM(5)], answers: { itemEntryRefusal: () => "Land needs a release note." } },
      { fn: "routeResult", args: [CHECK_STEP, [CHECK_STEP], "pass", ITEM(5)] },
      { fn: "routeResult", args: [SYS_STEP, STEPS, "nowhere", ITEM(3)] },
      { fn: "routeResult", args: [SYS_STEP, STEPS, null, ITEM(3)], answers: { boundGraphForItem: () => ({ steps: [SYS_STEP, { ...CHECK_STEP, position: 4 }], routes: [] }) } },
      { fn: "routeResult", args: [WAIT_STEP, STEPS, null, ITEM(12)] },
      { fn: "routeResult", args: [{ ...LANDING_STEP, name: "Land" }, STEPS, null, ITEM(3)] },
      { fn: "handOffRefusal", args: [ITEM(5), { stepId: S_LANDING, pipelineId: ELSEWHERE }] },
      { fn: "handOffRefusal", args: [ITEM(5), { stepId: S_LANDING, pipelineId: ELSEWHERE }], answers: { itemEntryRefusal: () => "Release takes bugs only." } },
      { fn: "reportedResultKey", args: [{ result: "approve" }] },
      { fn: "reportedResultKey", args: [{ result: 7 }] },
      { fn: "reportedResultKey", args: [null] },
      { fn: "reportedResultKey", args: [[]] },
    ],
  },
  {
    what: "mentions resolved, refused, and how deep the agents' chain runs (escalation)",
    arrange: (r) => {
      board(r);
      r.comment(60, 1, { created_at: 600 });
      r.comment(61, 1, { author_type: "agent", author_id: IMPL, kind: "escalation", created_at: 601 });
      r.mention(61, "agent", REV);
      r.comment(62, 1, { author_type: "agent", author_id: REV, kind: "escalation", created_at: 602 });
      r.mention(62, "agent", IMPL);
      r.mention(62, "agent", MISSING);
      r.comment(63, 1, { author_type: "agent", author_id: IMPL, kind: "note", created_at: 603 });
      r.mention(63, "agent", IMPL);
      r.mention(63, "human", null);
      r.comment(64, 1, { author_type: "agent", author_id: MISSING, kind: "escalation", created_at: 604 });
      r.mention(64, "agent", IMPL);
      r.comment(65, 1, { author_type: "engine", kind: "escalation", created_at: 605 });
    },
    calls: [
      { fn: "resolveAndValidateMentions", args: [[]] },
      { fn: "resolveAndValidateMentions", args: [["user", "Human", "implementer", "@Reviewer", "assistant"]] },
      { fn: "resolveAndValidateMentions", args: [["old-hand", "nobody", "reviewer"]] },
      { fn: "computeMentionDepth", args: [ITEM(1)] },
      { fn: "computeMentionDepth", args: [ITEM(4)] },
      { fn: "agentMentionChain", args: [ITEM(1), COMMENT(64)] },
      { fn: "agentMentionChain", args: [ITEM(1), COMMENT(61)] },
      { fn: "agentMentionChain", args: [ITEM(1), MISSING] },
      { fn: "agentMentionChain", args: [ITEM(4), MISSING] },
    ],
  },
  {
    what: "an agent's comment tool: refused, posted, blocking, and redirected past the cap",
    arrange: (r) => {
      board(r);
      r.run(3, 3, { agent_id: SYS, action: "triage", step_id: S_SYS, status: "running", ended_at: null });
      for (let n = 0; n < 5; n += 1) r.comment(70 + n, 3, { author_type: "agent", author_id: SYS, kind: "escalation", created_at: 700 + n });
    },
    calls: [
      { fn: "writeAgentComment", args: [{ itemId: ITEM(1), runId: RUN(1), agentId: IMPL }, null] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(1), runId: RUN(1), agentId: IMPL }, { mentions: ["reviewer", 4], kind: "rejection", options: "yes", blocking: 1 }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(1), runId: RUN(1), agentId: IMPL }, { body: "Hi", mentions: ["nobody"] }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(1), runId: RUN(1), agentId: IMPL }, { body: "Done the cart. @reviewer will see.", mentions: ["reviewer"], options: ["Ship", "Hold"], extra: true }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(1), runId: RUN(1), agentId: IMPL }, { body: "The diff", kind: "output" }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(1), runId: RUN(1), agentId: IMPL }, { body: "Which tax rate?", mentions: ["user"], blocking: true }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(1), runId: RUN(1), agentId: IMPL }, { body: "Please look", mentions: ["reviewer"], blocking: true }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(3), runId: RUN(3), agentId: SYS }, { body: "Over to you", mentions: ["implementer"], blocking: true }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(3), runId: RUN(3), agentId: SYS }, { body: "The report", kind: "output", mentions: ["implementer"], blocking: true }] },
      { fn: "writeAgentComment", args: [{ itemId: ITEM(3), runId: RUN(3), agentId: SYS }, { body: "The report", kind: "output", mentions: ["user"], blocking: true }] },
    ],
  },
  {
    what: "which step each comment was written at, and the newest word from each",
    arrange: (r) => r.base(),
    calls: (() => {
      const item = { id: ITEM(1), stepId: S_REVIEW };
      const moves = [transition(3, 1, S_IMPL, S_REVIEW), transition(1, 1, null, S_IMPL), { ...transition(2, 1, S_IMPL, S_IMPL), ts: 403 }];
      const runs = [run(1, { stepId: S_IMPL }), run(2, { stepId: S_REVIEW, dryRun: true }), run(3, { stepId: null })];
      const comments = [
        comment(1, { createdAt: 300 }),
        comment(2, { createdAt: 402, runId: RUN(1) }),
        comment(3, { createdAt: 403, authorType: "engine", authorId: null, id: id(0x5001) }),
        comment(4, { createdAt: 403, authorType: "engine", authorId: null, id: id(0x5003) }),
        comment(5, { createdAt: 404, runId: RUN(2) }),
        comment(6, { createdAt: 410, authorType: "human", authorId: null }),
        comment(7, { createdAt: 411, authorType: "engine", authorId: null, kind: "rejection" }),
        comment(8, { createdAt: 412, runId: MISSING }),
        comment(9, { createdAt: 413, authorType: "engine", authorId: null }),
        comment(10, { createdAt: 405, runId: RUN(3) }),
      ];
      return [
        { fn: "stepsOf", args: [item, moves, runs, comments] },
        { fn: "stepsOf", args: [item, [], runs, comments] },
        { fn: "stepsOf", args: [{ id: ITEM(1), stepId: null }, [transition(9, 1, null, S_DONE)], [], comments] },
        { fn: "latestCommentPerStep", args: [comments, item, moves, runs] },
        { fn: "latestCommentPerStep", args: [[comments[2], comments[3], comments[8]], item, moves, runs] },
        { fn: "latestCommentPerStep", args: [[], item, [], []] },
        { fn: "humanCommentsSince", args: [comments, run(4, { endedAt: 410, id: COMMENT(5) })] },
        { fn: "humanCommentsSince", args: [comments, null] },
        { fn: "humanCommentsSince", args: [comments, run(4, { endedAt: null })] },
        { fn: "lastRunOf", args: [[run(1, { endedAt: 5 }), run(2, { endedAt: 5 }), run(3, { endedAt: null }), run(4, { threadLost: true }), run(5, { threadId: null }), run(6, { agentId: REV })], IMPL] },
        { fn: "lastRunOf", args: [[], IMPL] },
      ];
    })(),
  },
  {
    what: "a run stopped by hand: recorded, standing, overtaken and cleared",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2);
    },
    calls: [
      { fn: "stopStands", args: [ITEM(1), "a"] },
      { fn: "recordStop", args: [ITEM(1), "a"] },
      { fn: "stopStands", args: [ITEM(1), "a"] },
      { fn: "recordStop", args: [ITEM(2), "b"] },
      { fn: "recordStop", args: [ITEM(1), "c"] },
      { fn: "stopStands", args: [ITEM(1), "a"] },
      { fn: "stopStands", args: [ITEM(2), "b"] },
      { fn: "clearStop", args: [ITEM(1)] },
      { fn: "clearStop", args: [ITEM(2)] },
      { fn: "clearStop", args: [ITEM(2)] },
      {
        fn: "recordStop",
        args: [ITEM(1), "d"],
        answers: { getSetting: () => [{ itemId: MISSING, initiationId: "x" }, { itemId: ITEM(2), initiationId: "y" }, { itemId: ITEM(1), initiationId: "z" }] },
      },
      { fn: "stopStands", args: [ITEM(2), "y"], answers: { getSetting: () => [{ itemId: ITEM(2), initiationId: "z" }] } },
      { fn: "stoppedByHandNote", args: ["Implement", null] },
      { fn: "stoppedByHandNote", args: ["Implement", "@implementer"] },
    ],
  },
  {
    what: "a review with no criteria is refused, recognised, and not held as a park",
    arrange: (r) => {
      board(r);
      r.item(30, { step_id: S_REVIEW });
      r.run(30, 30, { agent_id: REV, action: "review", step_id: S_REVIEW, status: "awaiting_input", thread_id: null, error: "EO did not start this review: it declares nothing.", started_at: 700 });
      r.item(31, { step_id: S_REVIEW });
      r.run(31, 31, { agent_id: REV, action: "review", step_id: S_REVIEW, status: "awaiting_input", thread_id: "live", error: "EO did not start this review: quoted.", started_at: 700 });
      r.item(32, { step_id: S_REVIEW });
      r.run(32, 32, { agent_id: REV, action: "review", step_id: S_REVIEW, status: "awaiting_input", thread_id: null, error: null, started_at: 700 });
      r.run(33, 32, { agent_id: REV, action: "review", step_id: S_REVIEW, status: "awaiting_input", thread_id: null, error: "EO did not start this review: newer.", started_at: 700 });
    },
    calls: (() => {
      const shape = (offer: boolean, required: boolean) => ({
        type: "object",
        properties: {
          acceptance_criteria: { type: "array", items: { type: "string" }, "x-eo-criteria": true },
          ...(offer ? { expected: { type: "string", "x-eo-criteria-offer": true } } : {}),
        },
        required: required ? ["acceptance_criteria"] : [],
      });
      const bug = { type: "bug", spec: { expected: "  Totals add up.\nTax included. " } };
      return [
        { fn: "missingCriteriaRefusal", args: [bug, shape(true, false)] },
        { fn: "missingCriteriaRefusal", args: [bug, shape(true, true)] },
        { fn: "missingCriteriaRefusal", args: [bug, shape(false, false)] },
        { fn: "missingCriteriaRefusal", args: [{ type: "bug", spec: { expected: "   " } }, shape(true, false)] },
        { fn: "missingCriteriaRefusal", args: [{ type: "bug", spec: null }, shape(true, false)] },
        { fn: "missingCriteriaRefusal", args: [{ type: "story", spec: {} }, { type: "object", properties: {}, required: [] }] },
        { fn: "declaresNoCriteria", args: [{ spec: { acceptance_criteria: ["adds up"] } }, shape(true, false)] },
        { fn: "declaresNoCriteria", args: [{ spec: { acceptance_criteria: [] } }, shape(true, false)] },
        { fn: "declaresNoCriteria", args: [{ spec: {} }, { type: "object", properties: {}, required: [] }] },
        { fn: "declaresNoCriteria", args: [{ spec: { acceptance_criteria: ["  ", "adds up"] } }, shape(false, true)] },
        { fn: "isMissingCriteriaAsk", args: ["EO did not start this review: x"] },
        { fn: "isMissingCriteriaAsk", args: ["eo did not start this review: x"] },
        { fn: "parkedForMissingCriteria", args: [ITEM(30)] },
        { fn: "parkedForMissingCriteria", args: [ITEM(31)] },
        { fn: "parkedForMissingCriteria", args: [ITEM(32)] },
        { fn: "parkedForMissingCriteria", args: [ITEM(1)] },
        { fn: "buildEligibilityInput", args: [{}] },
      ];
    })(),
  },
  {
    what: "a dependency that released its waiting items goes back, and they are told",
    arrange: (r) => {
      r.base();
      r.item(1, { step_id: S_IMPL });
      r.item(2, { step_id: S_IMPL });
      r.item(3, { step_id: S_DONE });
      r.item(4, { step_id: S_IMPL });
      r.dependency(2, 1, "reached", S_REVIEW);
      r.dependency(3, 1, "reached", S_REVIEW);
      r.dependency(4, 1, "finished");
      r.move(1, 1, S_IMPL, S_REVIEW);
      r.move(2, 1, S_REVIEW, S_IMPL);
      r.move(3, 1, S_IMPL, S_CHECK);
      r.item(5, { step_id: S_REVIEW });
      r.item(6, { step_id: S_IMPL });
      r.dependency(6, 5, "reached", S_REVIEW);
      r.move(5, 5, S_REVIEW, S_IMPL);
      r.item(7, { step_id: S_IMPL });
      r.item(8, { step_id: S_IMPL });
      r.dependency(8, 7, "reached", S_GONE);
      r.move(7, 7, S_IMPL, S_GONE);
      r.move(8, 7, S_GONE, S_IMPL);
    },
    calls: [
      { fn: "noteDependencyRegression", args: [transition(2, 1, S_REVIEW, S_IMPL)] },
      { fn: "noteDependencyRegression", args: [transition(1, 1, S_IMPL, S_REVIEW)] },
      { fn: "noteDependencyRegression", args: [transition(3, 1, S_IMPL, S_CHECK)] },
      { fn: "noteDependencyRegression", args: [transition(9, 1, S_REVIEW, S_IMPL)] },
      { fn: "noteDependencyRegression", args: [transition(5, 5, S_REVIEW, S_IMPL)] },
      { fn: "noteDependencyRegression", args: [transition(8, 7, S_GONE, S_IMPL)] },
      { fn: "noteDependencyRegression", args: [transition(2, 4, S_REVIEW, S_IMPL)] },
      { fn: "noteDependencyRegression", args: [transition(2, 1, S_REVIEW, S_IMPL)], answers: { isFinishedOnItsVersion: () => false, getStep: () => undefined } },
    ],
  },
  {
    what: "mentions and parked replies become dispatches, reruns refused or honoured (refusals)",
    arrange: (r) => {
      board(r);
      // SHOP-1 is busy: a question waits, a rerun request does not.
      r.comment(80, 1, { body: "@implementer how is it going?", created_at: 800 });
      r.mention(80, "agent", IMPL);
      r.comment(81, 1, { body: "@implementer please run it again", created_at: 801 });
      r.mention(81, "agent", IMPL);
      // SHOP-4 is idle: two questions to the same agent are one run; a rerun of the wrong agent is a question.
      r.comment(82, 4, { body: "@reviewer rerun", created_at: 802 });
      r.mention(82, "agent", REV);
      r.comment(83, 4, { body: "@implementer one", created_at: 803 });
      r.mention(83, "agent", IMPL);
      r.comment(84, 4, { body: "@implementer two", created_at: 804 });
      r.mention(84, "agent", IMPL);
      // An agent never answers itself; the archived one is still offered.
      r.comment(85, 4, { author_type: "agent", author_id: REV, body: "@reviewer note to self", created_at: 805 });
      r.mention(85, "agent", REV);
      r.comment(86, 4, { body: "@old-hand still there?", created_at: 806 });
      r.mention(86, "agent", RETIRED);
      // The chat is a conversation; a mention on an item nobody listed is ignored.
      r.comment(87, 90, { body: "@assistant hello", created_at: 807 });
      r.mention(87, "agent", SYS);
      r.comment(88, 9, { body: "@implementer rerun it", created_at: 808 });
      r.mention(88, "agent", IMPL);
      r.comment(89, 10, { body: "@implementer re-run", created_at: 809 });
      r.mention(89, "agent", IMPL, "addressed");
      // SHOP-12's reply waits on an agent's own unanswered question.
      r.run(40, 12, { agent_id: null, action: "check", step_id: S_WAIT, status: "awaiting_input", thread_id: null, provider: null, started_at: 900 });
      r.comment(90, 12, { author_type: "agent", author_id: IMPL, kind: "question", body: "Which?", created_at: 901 });
      r.mention(90, "human", null);
    },
    calls: [
      { fn: "conversationActionFor", args: ["assist"] },
      { fn: "conversationActionFor", args: ["scenario"] },
      { fn: "conversationActionFor", args: [S_IMPL] },
      { fn: "conversationActionFor", args: [null] },
      { fn: "findPendingResponses", args: [[ITEM(1), ITEM(4), ITEM(90), ITEM(10), ITEM(3)]] },
      { fn: "findPendingResponses", args: [[]] },
      { fn: "rerunContract", args: [ITEM(1), IMPL, S_IMPL] },
      { fn: "rerunContract", args: [ITEM(1), IMPL, S_REVIEW] },
      { fn: "rerunContract", args: [ITEM(1), REV, S_IMPL] },
      { fn: "rerunContract", args: [ITEM(5), IMPL, S_CHECK] },
      { fn: "rerunContract", args: [ITEM(10), IMPL, S_DONE] },
      { fn: "rerunContract", args: [MISSING, IMPL, S_IMPL] },
      { fn: "rerunContract", args: [ITEM(4), IMPL, S_IMPL], answers: { getAgent: () => ({ id: IMPL, name: "Implementer", role: "implementer", projectId: OTHER, enabled: true, archivedAt: null }) } },
      { fn: "rerunContract", args: [ITEM(4), IMPL, S_IMPL], answers: { stepForItem: () => ({ ...REVIEW_STEP, id: S_IMPL, agentId: IMPL, pipelineId: ELSEWHERE }) } },
      { fn: "newestParkedRun", args: [ITEM(5)] },
      { fn: "newestParkedRun", args: [ITEM(1)] },
      {
        fn: "newestParkedRun",
        args: [ITEM(5)],
        answers: { listRunsForItem: () => [run(1, { status: "awaiting_input", startedAt: 5, id: RUN(1) }), run(2, { status: "awaiting_input", startedAt: 5 }), run(3, { status: "awaiting_input", startedAt: null })] },
      },
      { fn: "findPendingInterpretations", args: [[ITEM(5), ITEM(12), ITEM(1), ITEM(4)], true] },
      { fn: "findPendingInterpretations", args: [[ITEM(5)], false] },
    ],
  },
  {
    what: "the words for every reason an item is not moving, and the refusals",
    arrange: (r) => r.base(),
    calls: [
      ...BLOCKERS.filter((blocker) => (blocker as { kind: string }).kind !== "run_active").map((blocker) => ({ fn: "blockerWords", args: [blocker] })),
      ...BLOCKERS.map((blocker) => ({ fn: "resumeOutlook", args: ["Implement", blocker] })),
      { fn: "resumeOutlook", args: ["Implement", null] },
      { fn: "resumeOutlook", args: ["Implement", { kind: "run_active" }] },
      ...BLOCKERS.map((blocker) => ({ fn: "rerunRefusal", args: [{ name: "Review" }, blocker] })),
      { fn: "rerunRefusal", args: [{ name: "Review" }, { kind: "run_active" }] },
      ...BLOCKERS.slice(14, 19).map((blocker) => ({ fn: "unrunnableStepNote", args: ["Implement", blocker] })),
      { fn: "gateRefusalLine", args: [{ kind: "no_acceptance_criteria" }] },
      { fn: "gateRefusalLine", args: [{ kind: "dependency_pull_request_pending", dependencyKey: "SHOP-4" }] },
      { fn: "touchesHoldLine", args: [BLOCKERS[5]] },
      { fn: "touchesHoldLine", args: [BLOCKERS[6]] },
      { fn: "gateWords", args: [BLOCKERS[3]] },
      { fn: "gateWords", args: [BLOCKERS[4]] },
      { fn: "gateWords", args: [{ ...(BLOCKERS[4] as object), gateStepName: null }] },
      { fn: "pullRequestHoldNote", args: ["Open pull request", BLOCKERS[20]] },
      { fn: "touchesHoldNote", args: ["Implement", BLOCKERS[5]] },
      { fn: "archivedAgentRefusal", args: [BLOCKERS[23], "answer this mention"] },
      { fn: "outOfProjectMentionRefusal", args: [{ agentName: "Gardener", agentProject: "Garden", itemProject: "Shop" }] },
      { fn: "outOfProjectDispatchRefusal", args: [{ agentName: "Gardener", agentProject: "Garden", itemProject: null }] },
      { fn: "outOfProjectRecoveryNote", args: [{ agentName: "Gardener", agentProject: "Garden", itemProject: "Shop" }, "The parked run", "implementer"] },
      { fn: "mentionDepthRefusal", args: [BLOCKERS[27]] },
      { fn: "mentionDepthRefusal", args: [BLOCKERS[28]] },
    ],
  },
  {
    what: "which workspace a run works in, and how",
    arrange: (r) => {
      board(r);
      r.item(40, { step_id: S_REVIEW, workspace_id: W_FOLDER });
      r.item(41, { step_id: S_SCRATCH, workspace_id: W_GIT });
      r.item(42, { step_id: S_IMPL, project_id: OTHER, workspace_id: W_OTHER });
      r.item(43, { step_id: S_IMPL, project_id: null, workspace_id: W_GIT });
      r.item(44, { step_id: S_CHECK, project_id: null, workspace_id: null });
      r.item(45, { step_id: S_CHECK, workspace_id: MISSING });
    },
    calls: [
      ...[1, 40, 41, 42, 43, 44, 45, 90].flatMap((n) => [
        { fn: "workspaceFor", args: [ITEM(n)] },
        { fn: "resolveItemWorkspace", args: [ITEM(n)] },
      ]),
      { fn: "stepPickedWorkspace", args: [ITEM(1)] },
      { fn: "stepPickedWorkspace", args: [ITEM(42)] },
      { fn: "skillRunScope", args: [ITEM(43)] },
      { fn: "skillRunScope", args: [ITEM(44)] },
      { fn: "worksOnABranch", args: [ITEM(1)] },
      { fn: "worksOnABranch", args: [ITEM(40)] },
      { fn: "worksOnABranch", args: [{ container: true, workspaceId: W_GIT, projectId: PROJECT, pipelineId: PIPELINE, stepId: S_IMPL, pipelineVersionId: null }] },
      { fn: "worksOnABranch", args: [{ container: false, workspaceId: null, projectId: PROJECT, pipelineId: PIPELINE, stepId: S_CHECK, pipelineVersionId: null }] },
      { fn: "projectWorkspaceKind", args: [PROJECT] },
      { fn: "projectWorkspaceKind", args: [SHELVED] },
      { fn: "projectWorkspaceKind", args: [null] },
      { fn: "stepWorkspaceKind", args: [{ workspaceId: null }, "folder"] },
      { fn: "stepWorkspaceKind", args: [{ workspaceId: "none" }, "folder"] },
      { fn: "stepWorkspaceKind", args: [{ workspaceId: W_FOLDER }, "git-worktree"] },
      { fn: "stepWorkspaceKind", args: [{ workspaceId: MISSING }, "git-worktree"] },
    ],
  },
  {
    what: "whether a thread is carried on, and the sentence when it is not",
    arrange: (r) => {
      board(r);
      r.insert("attachments", { id: FILE(1), item_id: ITEM(4), comment_id: null, storage_path: "a", name: "spec.pdf", mime_type: "application/pdf", size: 3, managed: 1, created_at: 1 });
    },
    answers: { toolSurfaceVerdict: () => "same" },
    calls: (() => {
      const query = (itemN: number, cwd = "/work/shop-4") => ({ itemId: ITEM(itemN), agent: AGENT_VIEW, cwd });
      return [
        { fn: "itemFilesHash", args: [ITEM(4)] },
        { fn: "itemFilesHash", args: [ITEM(1)] },
        { fn: "emptyItemFilesHash", args: [] },
        { fn: "findReusableThread", args: [query(3)] },
        { fn: "findReusableThread", args: [query(1)] },
        { fn: "findReusableThread", args: [query(9)] },
        { fn: "findReusableThread", args: [query(MISSING_N)] },
        {
          fn: "findReusableThread",
          args: [query(4)],
          answers: {
            listRunsForItem: () => [
              run(1, { itemId: ITEM(4), provider: "claude", instructionsHash: "h", itemFilesHash: null, cwd: "/work/shop-4" }),
              run(2, { itemId: ITEM(4), agentId: REV }),
              run(3, { itemId: ITEM(4), status: "running" }),
            ],
          },
        },
        {
          fn: "findReusableThread",
          args: [query(1)],
          answers: {
            listRunsForItem: () => [
              run(1, { provider: null }),
              run(2, { provider: "codex" }),
              run(3, { instructionsHash: null }),
              run(4, { dryRun: true }),
              run(5, { status: "awaiting_input", threadId: null }),
              run(6, { status: "awaiting_input" }),
              run(7, { threadId: null, status: "failed" }),
              run(8, { threadId: "lost", threadLost: true }),
              run(9, { threadId: "lost" }),
            ],
          },
        },
        { fn: "findReusableThread", args: [query(1)], answers: { listRunsForItem: () => [run(1, { instructionsHash: "stale" })] } },
        { fn: "findReusableThread", args: [query(1)], answers: { listRunsForItem: () => [run(1, { instructionsHash: SAME_PROMPT, cwd: "/elsewhere" })] } },
        { fn: "findReusableThread", args: [query(1, "/work/shop-1")], answers: { listRunsForItem: () => [run(1, { instructionsHash: SAME_PROMPT, cwd: null })] } },
        { fn: "findReusableThread", args: [query(1, "/work/shop-1")], answers: { listRunsForItem: () => [run(1, { instructionsHash: SAME_PROMPT, cwd: "/work/shop-1" })] } },
        { fn: "findReusableThread", args: [query(1, "/work/shop-1")], answers: { toolSurfaceVerdict: () => "changed", listRunsForItem: () => [run(1, { instructionsHash: SAME_PROMPT, cwd: "/work/shop-1" })] } },
        { fn: "findReusableThread", args: [query(1, "/work/shop-1")], answers: { toolSurfaceVerdict: () => "changed-unsplit", listRunsForItem: () => [run(1, { instructionsHash: SAME_PROMPT, cwd: "/work/shop-1" })] } },
        {
          fn: "findReusableThread",
          args: [query(4, "/work/shop-4")],
          answers: {
            listRunsForItem: () => [
              run(1, { itemId: ITEM(4), instructionsHash: SAME_PROMPT, cwd: "/work/shop-4", itemFilesHash: FILES_OF_4 }),
              run(2, { itemId: ITEM(4), instructionsHash: SAME_PROMPT, cwd: "/work/shop-4" }),
            ],
          },
        },
        {
          fn: "findReusableThread",
          args: [query(4, "/work/shop-4")],
          answers: {
            listRunsForItem: () => [
              run(1, { itemId: ITEM(4), instructionsHash: SAME_PROMPT, cwd: "/work/shop-4", itemFilesHash: FILES_OF_4 }),
              run(2, { itemId: ITEM(4), threadId: "gone", threadLost: true }),
            ],
          },
        },
        { fn: "toolsChangedRefusal", args: [AGENT_VIEW, "changed"] },
        { fn: "toolsChangedRefusal", args: [AGENT_VIEW, "changed-unsplit"] },
        { fn: "staleAttachmentsRefusal", args: [AGENT_VIEW] },
      ];
    })(),
  },
  {
    what: "what an agent has not seen since its last run, attributed",
    arrange: (r) => {
      board(r);
      r.run(50, 4, { status: "succeeded", started_at: 1000, ended_at: 1010 });
      r.comment(100, 4, { created_at: 1005, body: "while it ran" });
      r.comment(101, 4, { created_at: 1006, body: "steered in" });
      r.comment(102, 4, { created_at: 1010, body: "same millisecond", id: id(0x4fff0) });
      r.comment(103, 4, { created_at: 1011, author_type: "agent", author_id: IMPL, body: "mine" });
      r.comment(104, 4, { created_at: 1012, author_type: "agent", author_id: REV, body: "the reviewer's", attachments: JSON.stringify([{ id: FILE(2), name: "a.png", mimeType: "image/png", size: 5 }, { name: "no id" }]) });
      r.comment(105, 4, { created_at: 1013, author_type: "engine", body: "a note" });
      r.comment(106, 4, { created_at: 1014, author_type: "module", body: "a check" });
      r.comment(107, 4, { created_at: 1015, author_type: "agent", author_id: MISSING, body: "a stranger" });
      r.comment(108, 4, { created_at: 990, body: "before", parent_id: COMMENT(100) });
      r.insert("run_events", { run_id: RUN(50), seq: 1, ts: 1005, type: "human_message", payload: JSON.stringify({ commentId: COMMENT(100), delivered: false }) });
      r.insert("run_events", { run_id: RUN(50), seq: 2, ts: 1006, type: "human_message", payload: JSON.stringify({ commentId: COMMENT(101), delivered: true }) });
      r.insert("run_events", { run_id: RUN(50), seq: 3, ts: 1007, type: "stdout", payload: JSON.stringify({ text: "hi" }) });
    },
    calls: [
      { fn: "followUpComments", args: [ITEM(4), IMPL, { id: RUN(50), endedAt: 1010 }] },
      { fn: "followUpComments", args: [ITEM(4), REV, { id: RUN(50), endedAt: null }] },
      { fn: "followUpComments", args: [ITEM(4), IMPL, { id: MISSING, endedAt: 2000 }] },
    ],
  },
];

// ── The recording ───────────────────────────────────────────────────

type Fn = (db: Db, args: unknown[]) => unknown;

/** Every function the port holds, called as the recording calls it. */
const FUNCTIONS: Record<string, Fn> = {
  buildEligibilityInput: (db, [o]) => eligibility(db, o as TickOptions),
  buildTickInput: (db, [o]) => tickInput(db, o as TickOptions),
  tickOf: (db, [o]) => tick(tickInput(db, o as TickOptions)),
  dispatchBlockerOf: (db, [o, itemId]) => archivedProjectBlocker(db, itemId as Uuid) ?? namedBlocker(db, dispatchBlocker(eligibility(db, o as TickOptions), itemId as string)),
  dispatchedPlaces: (db, [ids, capacity]) => dispatchedPlaces(db, itemsOf(db, ids), scheduling({ capacity: capacity as boolean }).capacityKeyOf),
  freezeLegacyDispatches: (db, [capacity]) => freezeLegacyDispatches(db, scheduling({ capacity: capacity as boolean }).capacityKeyOf),
  touchesHoldsOf: (db, [ids, capacity]) => touchesHoldsOf(db, itemsOf(db, ids), scheduling({ capacity: capacity as boolean }).capacityKeyOf),
  retryBackoffFor: (_db, [attempt]) => retryBackoffFor(attempt as number),
  archivedProjectBlocker: (db, [itemId]) => archivedProjectBlocker(db, itemId as Uuid),
  namedBlocker: (db, [blocker]) => namedBlocker(db, blocker as never),
  routeOverruns: (db, [ids]) => routeOverruns(db, itemsOf(db, ids)),
  routeOverrunFor: (db, [itemId]) => routeOverrunFor(db, subject(db, itemId)),
  routeLimitComment: (_db, [stepArg, overrun, lines]) => routeLimitComment(stepArg as never, overrun as never, lines as string[]),
  routeResult: (db, [current, steps, result, itemId]) => routeResult(db, current as never, steps as never, result as string | null, subject(db, itemId)),
  handOffRefusal: (db, [itemId, destination]) => handOffRefusal(db, subject(db, itemId), destination as never),
  reportedResultKey: (_db, [parsed]) => reportedResultKey(parsed),
  resolveAndValidateMentions: (db, [tokens]) => resolveAndValidateMentions(db, tokens as string[]),
  computeMentionDepth: (db, [itemId]) => computeMentionDepth(db, itemId as Uuid),
  agentMentionChain: (db, [itemId, through]) => agentMentionChain(db, itemId as Uuid, through as Uuid),
  writeAgentComment: (db, [turn, args]) => writeAgentComment(db, turn as never, args),
  stepsOf: (_db, [item, moves, runs, comments]) => {
    const attribution = createStepAttribution(item as never, moves as never, runs as never);
    return (comments as never[]).map((one) => attribution.stepOf(one));
  },
  latestCommentPerStep: (_db, [comments, item, moves, runs]) => latestCommentPerStep(comments as never, createStepAttribution(item as never, moves as never, runs as never)),
  humanCommentsSince: (_db, [comments, prior]) => humanCommentsSince(comments as never, (prior ?? undefined) as never),
  lastRunOf: (_db, [runs, agentId]) => lastRunOf(runs as never, agentId as Uuid),
  recordStop: (db, [itemId, initiation]) => recordStop(db, itemId as Uuid, initiation as string),
  stopStands: (db, [itemId, initiation]) => stopStands(db, itemId as Uuid, initiation as string),
  clearStop: (db, [itemId]) => clearStop(db, itemId as Uuid),
  attemptLimitStop: (_db, [prior, action, limit]) => attemptLimitStop(prior as number, action as string, limit as number),
  isAttemptLimitStop: (_db, [body]) => isAttemptLimitStop(body as string),
  missingCriteriaRefusal: (_db, [item, shape]) => missingCriteriaRefusal(item as never, shape as never),
  parkedForMissingCriteria: (db, [itemId]) => parkedForMissingCriteria(db, itemId as Uuid),
  isMissingCriteriaAsk: (_db, [text]) => isMissingCriteriaAsk(text as string),
  declaresNoCriteria: (_db, [item, shape]) => declaresNoCriteria(item as never, shape as never),
  noteDependencyRegression: (db, [moved]) => noteDependencyRegression(db, moved as never),
  conversationActionFor: (_db, [stepId]) => conversationActionFor(stepId as string | null),
  rerunContract: (db, [itemId, agentId, stepId]) => rerunContract(db, itemId as Uuid, agentId as Uuid, stepId as string),
  findPendingResponses: (db, [ids]) => findPendingResponses(db, ids as Uuid[]),
  newestParkedRun: (db, [itemId]) => newestParkedRun(db, itemId as Uuid),
  findPendingInterpretations: (db, [ids, enabled]) => findPendingInterpretations(db, ids as Uuid[], enabled as boolean),
  workspaceFor: (db, [item]) => workspaceFor(db, subject(db, item)),
  stepPickedWorkspace: (db, [item]) => stepPickedWorkspace(db, subject(db, item)),
  skillRunScope: (db, [item]) => skillRunScope(db, subject(db, item)),
  resolveItemWorkspace: (db, [item]) => resolveItemWorkspace(db, subject(db, item)),
  worksOnABranch: (db, [item]) => worksOnABranch(db, subject(db, item)),
  projectWorkspaceKind: (db, [projectId]) => projectWorkspaceKind(db, projectId as Uuid | null),
  stepWorkspaceKind: (db, [stepArg, inherited]) => stepWorkspaceKind(db, stepArg as never, inherited as never),
  findReusableThread: (db, [query]) => findReusableThread(db, query as never),
  itemFilesHash: (db, [itemId]) => itemFilesHash(db, itemId as Uuid),
  emptyItemFilesHash: () => EMPTY_ITEM_FILES_HASH,
  toolsChangedRefusal: (_db, [agent, verdict]) => toolsChangedRefusal(agent as never, verdict as never),
  staleAttachmentsRefusal: (_db, [agent]) => staleAttachmentsRefusal(agent as never),
  followUpComments: (db, [itemId, agentId, prior]) => followUpComments(db, itemId as Uuid, agentId as Uuid, prior as never),
  gateRefusalLine: (_db, [refusal]) => gateRefusalLine(refusal as never),
  touchesHoldLine: (_db, [blocker]) => touchesHoldLine(blocker as never),
  gateWords: (_db, [blocker]) => gateWords(blocker as never),
  blockerWords: (_db, [blocker]) => blockerWords(blocker as never),
  unrunnableStepNote: (_db, [name, blocker]) => unrunnableStepNote(name as string, blocker as never),
  rerunRefusal: (_db, [stepArg, blocker]) => rerunRefusal(stepArg as never, blocker as never),
  pullRequestHoldNote: (_db, [name, blocker]) => pullRequestHoldNote(name as string, blocker as never),
  touchesHoldNote: (_db, [name, blocker]) => touchesHoldNote(name as string, blocker as never),
  archivedAgentRefusal: (_db, [blocker, did]) => archivedAgentRefusal(blocker as never, did as string),
  outOfProjectMentionRefusal: (_db, [words]) => outOfProjectMentionRefusal(words as never),
  outOfProjectDispatchRefusal: (_db, [words]) => outOfProjectDispatchRefusal(words as never),
  outOfProjectRecoveryNote: (_db, [words, what, role]) => outOfProjectRecoveryNote(words as never, what as string, role as string),
  mentionDepthRefusal: (_db, [blocker]) => mentionDepthRefusal(blocker as never),
  resumeOutlook: (_db, [name, blocker]) => resumeOutlook(name as string, blocker as never),
  stoppedByHandNote: (_db, [name, rerunWith]) => stoppedByHandNote(name as string, rerunWith as string | null),
};

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  asked: Asked[];
  fired: unknown[];
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

function snapshot(db: Db, tables: readonly string[]): Record<string, unknown[]> {
  return Object.fromEntries(tables.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

function record(db: Db, recordedCase: Case): unknown {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db, TABLES);
  const fired: unknown[] = [];
  const keep = (entry: unknown) => (inUnported() ? undefined : fired.push(entry));
  const heard = [
    onCommentPosted(db, (posted, context) => keep({ bus: "commentPosted", comment: posted, context: { staysHere: context.staysHere, endsRun: context.endsRun === true } })),
    onCommentPinned(db, (pinned) => keep({ bus: "commentPinned", pinned })),
    onCommentsRemoved(db, (itemId) => keep({ bus: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => keep({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (moved) => keep({ bus: "transitionApplied", transition: moved })),
  ];
  const restore = recordTransactions(db);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = FUNCTIONS[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      fired.length = 0;
      const recorded: Recorded = { fn: call.fn, args: json(args) as unknown[], now, asked: [], fired: [] };
      beginRecording(db, { ...recordedCase.answers, ...call.answers });
      try {
        const returned = fn(db, structuredClone(args));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      } finally {
        recorded.asked = endRecording();
      }
      recorded.fired = JSON.parse(JSON.stringify(fired)) as unknown[];
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    restore();
    for (const stop of heard) stop();
  }
  // A callback handed to a function asked of the table is written as JSON writes a function: null.
  const steady = steadied(JSON.parse(JSON.stringify(calls)) as Recorded[], tables, snapshot(db, WRITTEN));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what each of the supervisor's helpers (part 1) does, as apps/shell's core/supervisor must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function the port holds is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual(Object.keys(FUNCTIONS).sort());
  holdTo("ported-supervisor-parts.json", { functions: Object.keys(FUNCTIONS), tables: TABLES, written: WRITTEN, cases });
});
