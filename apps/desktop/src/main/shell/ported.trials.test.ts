import { LOCAL_PERSON_ID, type Comment, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPosted } from "../db/commentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { attemptLimitStop } from "../supervisor/attemptLimit.js";
import { agentStopAnswerRefusal, answerTrialStop, installTrialLoop, startTrialRound, wakeOnFiling } from "../trials/loop.js";
import { actingAgentFor, onYourBehalfNote, standInBody, withOnYourBehalfNote, type StandInAct } from "../trials/onBehalf.js";
import { stepScopeFor, trialStepMode } from "../trials/stepModes.js";
import { moduleCodeDigest, moduleShownFor, trialModuleFor, type TrialModuleChoice } from "../trials/trialModules.js";
import { holdTo } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, inUnported, json, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7c, the trials (rust/CORE.md, "W7 is developed in four dark sub-steps"): the synchronous
 * functions of `trials/` the core calls, recorded function by function for
 * rust/eo-core/src/core/trials, as `ported.memory.test.ts` records memory's.
 *
 * Each case arranges rows with fixed ids and times, then calls one function after another with
 * the clock stopped, and records for each call its arguments, what it returned or threw, the
 * comments it posted as their bus's listeners are handed them, and every question it asked of a
 * function that is not ported yet, with the answer (`testing/unportedRecorder.ts`) — the engine's
 * nudge among them, as `engine.notifyStateChange`. Once the case is over, the comment rows it
 * leaves are recorded too. A case answers the trial repositories itself, which is how it reaches
 * each branch.
 *
 * The loop's two listeners are called as the buses call them (`onTransitionApplied`,
 * `onCommentPosted`), taken from `installTrialLoop` as it registers them, so a throw is seen
 * rather than logged.
 *
 * Not recorded, and left for W7d and after: `discardTrial` (asynchronous: files, worktrees, the
 * record), and the design and publish cards (`design.ts`, `designCard.ts`, `publishCard.ts`,
 * `trials.ts`), which make trials through `savePipeline` and the assistant's drafts.
 * `standInAgentIds`, `isStandInReply` and `withoutOnYourBehalfNote` are recorded with the roles.
 */

vi.mock("../db/repos/itemsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/commentsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/runsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/agentsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/trialsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/trialLoopsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/modulesRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/moduleTrialGrantsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/pipelineVersionsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/pipelineStepsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../roles/assist.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
// The loop's listeners, kept as `installTrialLoop` registers them.
vi.mock("../db/transitionEvents.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../db/transitionEvents.js")>();
  return {
    ...original,
    onTransitionApplied: (db: Parameters<typeof original.onTransitionApplied>[0], listener: Parameters<typeof original.onTransitionApplied>[1]) => {
      (globalThis as Record<symbol, unknown>)[Symbol.for("eo.trialLoop.move")] = listener;
      return original.onTransitionApplied(db, listener);
    },
  };
});
vi.mock("../db/commentEvents.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../db/commentEvents.js")>();
  return {
    ...original,
    onCommentPosted: (db: Parameters<typeof original.onCommentPosted>[0], listener: Parameters<typeof original.onCommentPosted>[1]) => {
      (globalThis as Record<symbol, unknown>)[Symbol.for("eo.trialLoop.comment")] = listener;
      return original.onCommentPosted(db, listener);
    },
  };
});

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const CONVERSATIONS = id(0x50);
const TRIAL = id(0x51);
const TRIAL_CLOSED = id(0x52);
const TRIAL_GONE = id(0x53);
const LIVE = id(0x54);
const S_FIX = id(0x61);
const S_CHECK = id(0x62);
const S_DONE = id(0x63);
const S_DROPPED = id(0x64);
const S_SOURCE = id(0x65);
const AGENT = id(0xe1);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const ROUND = (n: number): string => id(0x5000 + n);
const OUTCOME = (n: number): string => id(0x6000 + n);
const STOP = (n: number): string => id(0x7000 + n);
const MODULE = (n: number): string => id(0x8000 + n);
const CHAT = ITEM(100);
const CLOSED = ITEM(101);
const MISSING = id(0xfff);

/** Every table the functions, and what they post through, read and write. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "items",
  "item_extensions",
  "comments",
  "comment_mentions",
  "attachments",
  "jira_comment_links",
  "outbox",
  "runs",
];

/** What the functions write through the store, held to the TypeScript's rows. */
const WRITTEN = ["comments", "comment_mentions", "attachments", "outbox"];

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at) VALUES (${CONVERSATIONS}, ${PROJECT}, 'Conversations', 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type) VALUES ('assist', ${CONVERSATIONS}, 0, 'Assist', 'agent')`);
      for (const [pipelineId, name] of [
        [TRIAL, "Hotfix"],
        [TRIAL_CLOSED, "Closed draft"],
        [TRIAL_GONE, "Gone draft"],
        [LIVE, "Delivery"],
      ] as const) {
        db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at) VALUES (${pipelineId}, ${PROJECT}, ${name}, 1, 1)`);
      }
      for (const [stepId, position, name, type, terminal] of [
        [S_FIX, 0, "Fix", "agent", 0],
        [S_CHECK, 1, "Check", "user", 0],
        [S_DONE, 2, "Done", "user", 1],
        [S_DROPPED, 3, "Dropped", "user", 1],
      ] as const) {
        db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${stepId}, ${TRIAL}, ${position}, ${name}, ${type}, ${terminal})`);
      }
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${AGENT}, 'Assistant', 'system', 'test', 'm', 'x', '{}', 1, 0)`,
      );
      this.item(100, { pipelineId: CONVERSATIONS, stepId: "assist", trialAt: null, title: "Test the hotfix" });
      this.item(101, { pipelineId: CONVERSATIONS, stepId: "assist", trialAt: null, archivedAt: 5, title: "An old chat" });
    },
    item(n: number, fields: { pipelineId?: string | null; stepId?: string | null; trialAt?: number | null; archivedAt?: number | null; title?: string } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, trial_at, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${fields.title ?? `Fix the login ${n}`}, 'Body', ${PROJECT}, '{}',
                    ${fields.pipelineId === undefined ? TRIAL : fields.pipelineId}, ${fields.stepId === undefined ? S_CHECK : fields.stepId},
                    ${fields.trialAt === undefined ? 100 : fields.trialAt}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    comment(n: number, itemN: number, fields: { authorType?: string; kind?: string; body?: string; runId?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, body, kind, attachments, pinned, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${fields.authorType ?? "agent"}, ${fields.authorType === "engine" ? null : AGENT}, ${fields.runId ?? null},
                    ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "question"}, '[]', 0, ${30 + n})`,
      );
    },
    mention(commentN: number, targetType: string): void {
      db.run(
        sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${COMMENT(commentN)}, ${targetType}, ${targetType === "agent" ? AGENT : null}, 'open')`,
      );
    },
    run(n: number, itemN: number, result: unknown): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, started_at, ended_at, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${AGENT}, 'implement', ${S_FIX}, 'succeeded', ${result === null ? null : JSON.stringify(result)}, 40, 60, 60)`,
      );
    },
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
  };
}

// ── What the trial repositories answer ──────────────────────────────

const step = (stepId: string, name: string, type: string, isTerminal = false, pipelineId = TRIAL) => ({
  id: stepId,
  pipelineId,
  position: 0,
  name,
  type,
  agentId: null,
  entryAction: null,
  isTerminal,
});
const STEPS: Record<string, unknown> = {
  [S_FIX]: step(S_FIX, "Fix", "agent"),
  [S_CHECK]: step(S_CHECK, "Check", "user"),
  [S_DONE]: step(S_DONE, "Done", "user", true),
  [S_DROPPED]: step(S_DROPPED, "Dropped", "user", true),
};
const route = (fromStepId: string, resultKey: string, label: string, target: string) => ({ id: id(0x9000 + resultKey.length), pipelineId: TRIAL, fromStepId, resultKey, label, tone: "neutral", target, position: 0 });
const ROUTES = [
  route(S_FIX, "done", "Done", S_CHECK),
  route(S_FIX, "again", "Again", S_CHECK),
  route(S_CHECK, "approve", "Approve", S_DONE),
  route(S_CHECK, "reject", "Reject", S_DROPPED),
  route(S_CHECK, "finish", "Finish", "terminal"),
];
const trialOf = (pipelineId: string) =>
  ({
    [TRIAL]: { id: TRIAL, trialAt: 100, conversationId: CHAT, targetPipelineId: LIVE },
    [TRIAL_CLOSED]: { id: TRIAL_CLOSED, trialAt: 100, conversationId: CLOSED, targetPipelineId: null },
    [TRIAL_GONE]: { id: TRIAL_GONE, trialAt: 100, conversationId: MISSING, targetPipelineId: null },
  })[pipelineId];
const PLAN = {
  steps: [
    { stepId: S_FIX, mode: "mocked", mocks: [{ itemId: ITEM(1), resultKey: "done" }] },
    { stepId: S_CHECK, mode: "real", mocks: [] },
    { stepId: S_DONE, mode: "redirected", mocks: [] },
  ],
  expected: [
    { itemId: ITEM(1), stepId: S_DONE, criteria: "the login works" },
    { itemId: ITEM(2), stepId: MISSING, criteria: "" },
    { itemId: ITEM(3), stepId: S_CHECK },
  ],
};
const round = (n: number) => ({ id: ROUND(n), trialPipelineId: TRIAL, number: n, startedAt: 100 + n, startedBy: "human" });
const outcome = (n: number, roundN: number, itemN: number, failed: boolean, stepId = S_DROPPED, result = "reject") => ({
  id: OUTCOME(n),
  trialPipelineId: TRIAL,
  roundId: ROUND(roundN),
  itemId: ITEM(itemN),
  event: "terminal",
  stepId,
  result,
  failed,
  runId: null,
  commentId: null,
  createdAt: 200 + n,
});
const stop = (n: number, fields: Record<string, unknown> = {}) => ({
  id: STOP(n),
  trialPipelineId: TRIAL,
  guard: "rounds",
  commentId: COMMENT(n),
  createdAt: 300,
  choice: null,
  answeredAt: null,
  answeredAfterRound: null,
  ...fields,
});
const ASSISTANT = { id: AGENT, name: "Assistant", role: "system", config: { allowedTools: ["mcp__eo_admin"] }, enabled: true };

/** The trial repositories as a case answers them: one trial, its plan, its graph and its last round. */
const TRIAL_ANSWERS: Record<string, Answer> = {
  getTrialPipeline: (pipelineId: string) => trialOf(pipelineId),
  readTrialPlan: () => PLAN,
  boundGraphForItem: (item: Item) => (item.id === ITEM(2) ? { steps: [step(S_CHECK, "Check (as approved)", "user"), step(S_FIX, "Fix (as approved)", "agent")], routes: [route(S_FIX, "done", "Done", S_CHECK)] } : undefined),
  getStep: (stepId: string) => STEPS[stepId],
  listRoutesForPipeline: () => ROUTES,
  newestTrialRound: () => round(2),
  assistAgent: () => ASSISTANT,
  recordTrialOutcome: (input: Record<string, unknown>) => ({ ...input, id: OUTCOME(99), createdAt: NOW }),
  trialOutcomeForRun: (_itemId: string, runId: string) => runId === RUN(2),
};

const transition = (fields: Record<string, unknown>) => ({
  id: id(0xa000),
  itemId: ITEM(1),
  fromStepId: S_CHECK,
  toStepId: S_DONE,
  reason: null,
  runId: null,
  actor: "engine",
  createdAt: 50,
  toPipelineId: TRIAL,
  ...fields,
});

const comment = (n: number, itemN: number, fields: Record<string, unknown> = {}): Comment =>
  ({
    id: COMMENT(n),
    itemId: ITEM(itemN),
    authorType: "agent",
    authorId: AGENT,
    runId: null,
    parentId: null,
    body: `Comment ${n}`,
    kind: "question",
    options: null,
    attachments: [],
    pinned: false,
    pinnedAt: null,
    createdAt: 30 + n,
    ...fields,
  }) as unknown as Comment;

const GUARDS = { trialRoundsPerDraft: 3, trialBudgetCentsPerDraft: null, trialStopOnRepeatedFailure: true };
const LONG = `${"First line of a long question.\n".repeat(30)}${"ü".repeat(10)}`;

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

const CASES: Case[] = [
  {
    what: "how a step runs for a trial item, and whose values it reads",
    arrange: (r) => r.base(),
    answers: { readTrialPlan: (pipelineId: string) => (pipelineId === TRIAL ? PLAN : undefined), readTrialStepSources: () => ({ [S_FIX]: S_SOURCE }) },
    calls: [
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, S_FIX] },
      { fn: "trialStepMode", args: [{ id: ITEM(2), trialAt: 100, pipelineId: TRIAL }, S_FIX] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, S_CHECK] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, S_DONE] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, S_DROPPED] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: LIVE }, S_FIX] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: null, pipelineId: TRIAL }, S_FIX] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: null }, S_FIX] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, null] },
      { fn: "trialStepMode", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }] },
      { fn: "stepScopeFor", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, null] },
      { fn: "stepScopeFor", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, S_FIX] },
      { fn: "stepScopeFor", args: [{ id: ITEM(1), trialAt: 100, pipelineId: TRIAL }, S_DONE] },
      { fn: "stepScopeFor", args: [{ id: ITEM(1), trialAt: null, pipelineId: LIVE }, S_CHECK] },
      { fn: "stepScopeFor", args: [{ id: ITEM(1), trialAt: null, pipelineId: null }, S_CHECK] },
    ],
  },
  {
    what: "what the assistant did in the person's place, and the agent a stand-in acts as",
    arrange: (r) => r.base(),
    calls: [
      { fn: "onYourBehalfNote", args: ["decided"] },
      { fn: "onYourBehalfNote", args: ["answered"] },
      { fn: "onYourBehalfNote", args: ["wrote"] },
      { fn: "withOnYourBehalfNote", args: ["", "wrote"] },
      { fn: "withOnYourBehalfNote", args: ["Approved.", "decided"] },
      { fn: "standInBody", args: [{ trialAt: null }, "Yes.", "answered"] },
      { fn: "standInBody", args: [{ trialAt: 100 }, "Yes.", "answered"] },
      { fn: "actingAgentFor", args: [] },
      { fn: "actingAgentFor", args: [AGENT] },
      { fn: "actingAgentFor", args: [MISSING] },
    ],
  },
  {
    what: "which module a trial runs, and its code's digest",
    arrange: (r) => r.base(),
    answers: {
      getModule: (moduleId: string) =>
        ({
          [MODULE(1)]: { id: MODULE(1), code: "export default async function run() { return { ok: true }; }", archivedAt: null },
          [MODULE(2)]: { id: MODULE(2), code: "copy — ünïcode", archivedAt: null },
          [MODULE(3)]: { id: MODULE(3), code: "archived", archivedAt: 9 },
          [MODULE(4)]: { id: MODULE(4), code: "", archivedAt: null },
        })[moduleId],
      moduleForkedFrom: (moduleId: string) => (moduleId === MODULE(2) || moduleId === MODULE(3) ? MODULE(1) : moduleId === MODULE(4) ? MODULE(9) : null),
      moduleInLiveUse: (moduleId: string) => moduleId === MODULE(1) || moduleId === MODULE(5),
    },
    calls: [
      { fn: "trialModuleFor", args: [MODULE(1), { [MODULE(1)]: MODULE(2) }] },
      { fn: "trialModuleFor", args: [MODULE(1), { [MODULE(1)]: MODULE(3) }] },
      { fn: "trialModuleFor", args: [MODULE(1), { [MODULE(1)]: MODULE(4) }] },
      { fn: "trialModuleFor", args: [MODULE(1), { [MODULE(1)]: MISSING }] },
      { fn: "trialModuleFor", args: [MODULE(1), {}] },
      { fn: "trialModuleFor", args: [MODULE(6), {}] },
      { fn: "trialModuleFor", args: [MODULE(1), { [MODULE(1)]: MODULE(2) }], answers: { moduleInLiveUse: () => true } },
      { fn: "moduleShownFor", args: [{ kind: "fork", contentsOf: MODULE(1) }] },
      { fn: "moduleShownFor", args: [{ kind: "carried", moduleId: MODULE(2) }] },
      { fn: "moduleShownFor", args: [{ kind: "itself", moduleId: MODULE(6) }] },
      { fn: "moduleCodeDigest", args: [MODULE(1)] },
      { fn: "moduleCodeDigest", args: [MODULE(2)] },
      { fn: "moduleCodeDigest", args: [MODULE(4)] },
      { fn: "moduleCodeDigest", args: [MISSING] },
    ],
  },
  {
    what: "a trial item's moves wake the assistant, each result read its way",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2, { stepId: S_FIX });
      r.item(3, { trialAt: null, pipelineId: LIVE });
      r.item(4, { pipelineId: TRIAL_GONE });
      r.item(5, { pipelineId: LIVE });
      r.run(1, 1, { raw: "{}", parsed: { result: "again" } });
      r.run(2, 1, { raw: "{}", parsed: ["again"] });
    },
    answers: TRIAL_ANSWERS,
    calls: [
      { fn: "onTransitionApplied", args: [transition({ resultKey: "approve" })] },
      { fn: "onTransitionApplied", args: [transition({ fromStepId: null, reason: "filed" })] },
      { fn: "onTransitionApplied", args: [transition({ fromStepId: null, toStepId: S_CHECK })] },
      { fn: "onTransitionApplied", args: [transition({})] },
      { fn: "onTransitionApplied", args: [transition({ fromStepId: S_FIX, toStepId: S_CHECK, runId: RUN(1) })] },
      { fn: "onTransitionApplied", args: [transition({ fromStepId: S_FIX, toStepId: S_CHECK, runId: RUN(2), reason: 'decided "Done" for the person' })] },
      { fn: "onTransitionApplied", args: [transition({ fromStepId: S_FIX, toStepId: S_CHECK, runId: MISSING, reason: 'decided "Do\nne"' })] },
      { fn: "onTransitionApplied", args: [transition({ toStepId: S_DROPPED })] },
      { fn: "onTransitionApplied", args: [transition({ fromStepId: S_DONE, toStepId: S_DROPPED, reason: null })] },
      { fn: "onTransitionApplied", args: [transition({ fromStepId: S_DONE, toStepId: S_DROPPED, reason: "by hand" })] },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(2), fromStepId: S_FIX, toStepId: S_CHECK })] },
      { fn: "onTransitionApplied", args: [transition({ toStepId: S_FIX })] },
      { fn: "onTransitionApplied", args: [transition({ toStepId: MISSING })] },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(3) })] },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(4) })] },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(5) })] },
      { fn: "onTransitionApplied", args: [transition({ itemId: MISSING })] },
      { fn: "onTransitionApplied", args: [transition({ resultKey: "approve" })], answers: { recordTrialOutcome: () => { throw new Error("the trial is gone"); } } },
    ],
  },
  {
    what: "the conversation a wake reaches: no system agent, closed, gone, and no round",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(6, { pipelineId: TRIAL_CLOSED });
      r.item(7, { pipelineId: TRIAL_GONE });
      r.item(3);
    },
    answers: TRIAL_ANSWERS,
    calls: [
      { fn: "onTransitionApplied", args: [transition({ resultKey: "approve" })], answers: { assistAgent: () => undefined } },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(6), resultKey: "approve" })] },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(7), resultKey: "approve" })] },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(3), toStepId: S_CHECK, resultKey: "done" })], answers: { newestTrialRound: () => undefined, readTrialPlan: () => undefined } },
      { fn: "onTransitionApplied", args: [transition({ itemId: ITEM(3), toStepId: S_CHECK, resultKey: "done" })] },
    ],
  },
  {
    what: "a trial item that parks wakes the assistant once",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2, { stepId: null });
      r.item(3, { trialAt: null, pipelineId: LIVE });
      r.comment(1, 1);
      r.comment(2, 1, { runId: RUN(2) });
      r.mention(2, "human");
      r.comment(3, 1, { runId: RUN(3), body: LONG });
      r.mention(3, "human");
      r.mention(3, "agent");
      r.comment(4, 1, { authorType: "engine", kind: "escalation", body: attemptLimitStop(3, "implement", 3) });
      r.mention(4, "human");
      r.comment(5, 1, { kind: "output", body: "  " });
      r.mention(5, "human");
      r.comment(6, 1, { kind: "escalation", body: "I need a key." });
      r.mention(6, "human");
      r.comment(7, 2, { kind: "escalation" });
      r.mention(7, "human");
      r.comment(8, 1, { authorType: "engine", kind: "escalation", body: "Stopped: the budget." });
      r.mention(8, "human");
    },
    answers: TRIAL_ANSWERS,
    calls: [
      { fn: "onCommentPosted", args: [comment(1, 1), { staysHere: true }] },
      { fn: "onCommentPosted", args: [comment(1, 1, { authorType: "human", authorId: null }), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(1, 1, { kind: "note" }), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(1, 1, { kind: "note" }), { staysHere: false, endsRun: false }] },
      { fn: "onCommentPosted", args: [comment(1, 3), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(1, 1), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(2, 1, { runId: RUN(2) }), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(3, 1, { runId: RUN(3), body: LONG }), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(4, 1, { authorType: "engine", authorId: null, kind: "escalation", body: attemptLimitStop(3, "implement", 3) }), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(5, 1, { kind: "output", body: "  " }), { staysHere: false, endsRun: true }] },
      { fn: "onCommentPosted", args: [comment(6, 1, { kind: "escalation", body: "I need a key." }), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(7, 2, { kind: "escalation" }), { staysHere: false }] },
      { fn: "onCommentPosted", args: [comment(8, 1, { authorType: "engine", authorId: null, kind: "escalation", body: "Stopped: the budget." }), { staysHere: false }] },
    ],
  },
  {
    what: "a test item filed on a person's step as its trial's first",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2, { stepId: S_FIX });
      r.item(3, { stepId: null });
      r.item(4, { trialAt: null, pipelineId: LIVE });
      r.item(5, { stepId: S_DROPPED });
    },
    answers: TRIAL_ANSWERS,
    calls: [
      { fn: "wakeOnFiling", args: [ITEM(1)] },
      { fn: "wakeOnFiling", args: [ITEM(2)] },
      { fn: "wakeOnFiling", args: [ITEM(3)] },
      { fn: "wakeOnFiling", args: [ITEM(4)] },
      { fn: "wakeOnFiling", args: [MISSING] },
      { fn: "wakeOnFiling", args: [ITEM(5)] },
    ],
  },
  {
    what: "a round starts, or a guardrail stops the loop and asks the person",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2);
    },
    answers: {
      ...TRIAL_ANSWERS,
      openTrialStop: () => undefined,
      trialKeptGoing: () => ({ afterRound: 0, at: 0 }),
      listTrialRounds: () => [round(1), round(2)],
      trialSpendCentsSince: () => 0,
      listTrialOutcomes: () => [],
      getPipeline: (pipelineId: string) => (pipelineId === TRIAL ? { id: TRIAL, name: "Hotfix" } : undefined),
      recordTrialRound: (input: Record<string, unknown>) => ({ id: ROUND(3), trialPipelineId: input["trialPipelineId"], number: 3, startedAt: NOW, startedBy: input["startedBy"] }),
      recordTrialStop: (input: Record<string, unknown>) => ({ ...stop(9), guard: input["guard"] }),
    },
    calls: [
      { fn: "startTrialRound", args: [{ trialPipelineId: LIVE }, GUARDS] },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, GUARDS], answers: { openTrialStop: () => stop(1) } },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, GUARDS] },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL, startedBy: "assistant" }, GUARDS] },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }] },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialRoundsPerDraft: 2 }] },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialRoundsPerDraft: 1 }], answers: { listTrialRounds: () => [round(1)], getPipeline: () => undefined } },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialRoundsPerDraft: 2 }], answers: { trialKeptGoing: () => ({ afterRound: 1, at: 150 }) } },
      {
        fn: "startTrialRound",
        args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialRoundsPerDraft: 2 }],
        answers: { listTrialOutcomes: () => [outcome(1, 1, 1, true), outcome(2, 2, 1, false, S_DONE, "approve")] },
      },
      {
        fn: "startTrialRound",
        args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialRoundsPerDraft: 2 }],
        answers: {
          listTrialOutcomes: () => [outcome(1, 1, 1, true), outcome(2, 2, 1, false, S_DONE, "approve"), outcome(3, 2, 2, true), outcome(4, 2, 2, true, MISSING, "timeout"), outcome(5, 2, 9, true, S_FIX, "failed")],
        },
      },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialBudgetCentsPerDraft: 500 }], answers: { trialSpendCentsSince: () => 499.99 } },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialBudgetCentsPerDraft: 500 }], answers: { trialSpendCentsSince: () => 512.5 } },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialBudgetCentsPerDraft: 0.5 }], answers: { trialSpendCentsSince: () => 1234567.891 } },
      {
        fn: "startTrialRound",
        args: [{ trialPipelineId: TRIAL }, GUARDS],
        answers: { listTrialOutcomes: () => [outcome(1, 1, 1, true), outcome(2, 1, 2, true, S_FIX, "failed"), outcome(3, 2, 1, true), outcome(4, 2, 2, false)] },
      },
      {
        fn: "startTrialRound",
        args: [{ trialPipelineId: TRIAL }, GUARDS],
        answers: { listTrialOutcomes: () => [outcome(1, 1, 1, true, MISSING, "x"), outcome(3, 2, 1, true, MISSING, "x")] },
      },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, { ...GUARDS, trialStopOnRepeatedFailure: false }], answers: { listTrialOutcomes: () => [outcome(1, 1, 1, true), outcome(3, 2, 1, true)] } },
      { fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }, GUARDS], answers: { listTrialRounds: () => [round(1)] } },
    ],
  },
  {
    what: "the guardrails as the settings hold them",
    arrange: (r) => {
      r.base();
      r.setting("engine.guards", { trialRoundsPerDraft: 3, trialBudgetCentsPerDraft: 250, memoryScopeMaxEntries: 9 });
    },
    answers: {
      ...TRIAL_ANSWERS,
      openTrialStop: () => undefined,
      trialKeptGoing: () => ({ afterRound: 0, at: 0 }),
      listTrialRounds: () => [],
      trialSpendCentsSince: () => 251,
      listTrialOutcomes: () => [],
      getPipeline: () => ({ id: TRIAL, name: "Hotfix" }),
      recordTrialStop: (input: Record<string, unknown>) => ({ ...stop(9), guard: input["guard"] }),
    },
    calls: [{ fn: "startTrialRound", args: [{ trialPipelineId: TRIAL }] }],
  },
  {
    what: "only the person answers a stop, and each answer",
    arrange: (r) => {
      r.base();
      r.comment(1, 100, { authorType: "engine", kind: "escalation", body: "Testing has stopped." });
      r.comment(2, 100, { authorType: "engine", kind: "escalation", body: "Testing has stopped again." });
    },
    answers: {
      ...TRIAL_ANSWERS,
      trialStopByComment: (commentId: string) => (commentId === COMMENT(1) ? stop(1) : commentId === COMMENT(2) ? stop(2, { choice: "Keep going", answeredAt: 400 }) : commentId === COMMENT(3) ? stop(3, { trialPipelineId: LIVE }) : undefined),
      answerTrialStops: () => undefined,
      getPipeline: () => ({ id: TRIAL, name: "Hotfix" }),
    },
    calls: [
      { fn: "agentStopAnswerRefusal", args: [null] },
      { fn: "agentStopAnswerRefusal", args: [] },
      { fn: "agentStopAnswerRefusal", args: [MISSING] },
      { fn: "agentStopAnswerRefusal", args: [COMMENT(1)] },
      { fn: "answerTrialStop", args: [{ parentId: null, body: "Keep going" }] },
      { fn: "answerTrialStop", args: [{ parentId: MISSING, body: "Keep going" }] },
      { fn: "answerTrialStop", args: [{ parentId: COMMENT(3), body: "Keep going" }] },
      { fn: "answerTrialStop", args: [{ parentId: COMMENT(2), body: "Discard" }] },
      { fn: "answerTrialStop", args: [{ parentId: COMMENT(1), body: "maybe later" }] },
      { fn: "answerTrialStop", args: [{ parentId: COMMENT(1), body: "  keep   GOING!! " }] },
      { fn: "answerTrialStop", args: [{ parentId: COMMENT(1), body: "Publish anyway." }], answers: { getPipeline: () => undefined, assistAgent: () => undefined } },
      { fn: "answerTrialStop", args: [{ parentId: COMMENT(1), body: "discard" }] },
    ],
  },
];

// ── The recording ───────────────────────────────────────────────────

type Fn = (db: Db, args: unknown[]) => unknown;

/** The loop's listener a bus calls, as `installTrialLoop` registered it. */
function listener<T>(name: string): T {
  const found = (globalThis as Record<symbol, unknown>)[Symbol.for(name)];
  if (typeof found !== "function") throw new Error(`no ${name} listener`);
  return found as T;
}

const ENGINE = { notifyStateChange: askedOf("engine.notifyStateChange", () => undefined) };

/** Every function the trials port holds, called as the recording calls it. */
const FUNCTIONS: Record<string, Fn> = {
  trialStepMode: (db, args) => trialStepMode(db, args[0] as Item, args[1] as string | null | undefined),
  stepScopeFor: (db, args) => stepScopeFor(db, args[0] as Item, args[1] as string | null | undefined),
  onYourBehalfNote: (_db, [act]) => onYourBehalfNote(act as StandInAct),
  withOnYourBehalfNote: (_db, [body, act]) => withOnYourBehalfNote(body as string, act as StandInAct),
  standInBody: (_db, [item, body, act]) => standInBody(item as Item, body as string, act as StandInAct),
  actingAgentFor: (db, args) => actingAgentFor(db, args[0] as string | undefined),
  trialModuleFor: (db, [moduleId, carried]) => trialModuleFor(db, moduleId as string, carried as Record<string, string>),
  moduleShownFor: (_db, [choice]) => moduleShownFor(choice as TrialModuleChoice),
  moduleCodeDigest: (db, [moduleId]) => moduleCodeDigest(db, moduleId as string),
  onTransitionApplied: (_db, [moved]) => listener<(transition: unknown) => void>("eo.trialLoop.move")(moved),
  onCommentPosted: (_db, [posted, context]) => listener<(comment: unknown, context: unknown) => void>("eo.trialLoop.comment")(posted, context),
  wakeOnFiling: (db, [itemId]) => wakeOnFiling(db, { engine: ENGINE }, itemId as Uuid),
  startTrialRound: (db, args) =>
    args.length > 1 ? startTrialRound(db, args[0] as Parameters<typeof startTrialRound>[1], args[1] as Parameters<typeof startTrialRound>[2]) : startTrialRound(db, args[0] as Parameters<typeof startTrialRound>[1]),
  agentStopAnswerRefusal: (db, args) => agentStopAnswerRefusal(db, args[0] as string | null | undefined),
  answerTrialStop: (db, [reply]) => answerTrialStop(db, { engine: ENGINE as never }, reply as Pick<Comment, "parentId" | "body">),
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
  const heard = onCommentPosted(db, (posted, context) => (inUnported() ? undefined : fired.push({ bus: "commentPosted", comment: posted, context: { staysHere: context.staysHere, endsRun: context.endsRun === true } })));
  // Installed last, so the listeners kept are the loop's.
  const uninstall = installTrialLoop(db, { engine: ENGINE as never });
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
    uninstall();
    heard();
  }
  const steady = steadied(calls, tables, snapshot(db, WRITTEN));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what each of the trials' synchronous functions does, as apps/shell's core/trials must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function the port holds is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual(Object.keys(FUNCTIONS).sort());
  holdTo("ported-trials.json", { functions: Object.keys(FUNCTIONS), tables: TABLES, written: WRITTEN, cases });
});
