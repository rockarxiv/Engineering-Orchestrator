import { LOCAL_PERSON_ID, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { getItem } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { onPush } from "../ipc/push.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { addEdge, applyNewFeature, applyNewItem, containerFiledAlone, proposedPipelineProblem, resolveDependsOn, resolvePlacement } from "../roles/discussion.js";
import {
  applyDependencyChange,
  changeDependenciesOf,
  changeItemDependencies,
  circularRefusal,
  dependencyChangeHeader,
  freedSentence,
  gateWarnings,
  judgeDependencyChange,
  postGateWarnings,
  summariseDependencyChange,
  warningLine,
  type DependencyChangePlan,
} from "../roles/itemDependencies.js";
import { applyApprovedProposal } from "../roles/refine.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W7c, roles (rust/CORE.md, "W7 is developed in four dark sub-steps"): the writing half of
 * `roles/` — what an item waits for changed (`itemDependencies.ts`), an approved plan's stories
 * created (`refine.ts`'s `applyApprovedProposal`), and a conversation's new work placed and filed
 * (`discussion.ts`'s `resolvePlacement`, `proposedPipelineProblem`, `applyNewItem`,
 * `applyNewFeature`) — recorded function by function for rust/eo-core/src/core/roles, as
 * `ported.roles.test.ts` records the reading half.
 *
 * Each case arranges rows in an in-memory database with fixed ids and times, calls one function
 * after another with the clock stopped, and records for each call its arguments, what it
 * returned or threw, what it announced on the write buses and what it pushed; and, once the case
 * is over, every row of every table the functions read or touch. apps/shell's
 * `tests/ported/roles_apply.rs` replays each case through the Rust and must arrive at the same,
 * byte for byte in every stored column.
 *
 * The developer pack's `reachedGateWarning` (EO-780) is asked by every door that writes an edge.
 * It is the pack's judgement, so it is not ported here: each call records every question asked of
 * it — the item's key, the dependency's key, the step — with its answer, in the order asked, and
 * the replay answers from that table and must ask the same questions in the same order (as W7b's
 * recordings hold a callback's questions and answers).
 *
 * A call names items by id; the harness reads them with `getItem` just before the call, as the
 * replay does. Ids the functions mint are renamed in order of first appearance, inside strings
 * too.
 *
 * One recorded difference is marked rather than matched: a refusal `applyNewFeature` can only
 * make once its feature has been written rolls the feature and its pinned comments back, but the
 * TypeScript has already announced those comments on the bus. Such a call is recorded with
 * `rolledBackAnnouncements`, and the replay holds the Rust to announcing nothing for it.
 */

/** What the developer pack's `reachedGateWarning` was asked during the call under record. */
interface GateQuestion {
  item: string;
  dependency: string;
  stepId: string;
  returned: string | null;
}

const asked: { questions: GateQuestion[] } = { questions: [] };

vi.mock("../packs/developer/workspace/stackGateWarning.js", async (importOriginal) => {
  const original = await importOriginal<{ reachedGateWarning: (db: Db, item: Item, dependency: Item, stepId: string) => string | null }>();
  return {
    ...original,
    reachedGateWarning: (db: Db, item: Item, dependency: Item, stepId: string): string | null => {
      const returned = original.reachedGateWarning(db, item, dependency, stepId);
      asked.questions.push({ item: item.key, dependency: dependency.key, stepId, returned });
      return returned;
    },
  };
});

const NOW = 1_760_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const EMPTY_PROJECT = id(0x93);
const WORKSPACE = id(0x81);
const WORKSPACE_API = id(0x82);
const WORKSPACE_FOLDER = id(0x83);
const T_STORY = id(0x71);
const T_BUG = id(0x72);
const T_BUG_SUPPORT = id(0x73);
const T_FEATURE = id(0x74);
const T_TASK = id(0x75);
const T_CASE = id(0x76);
const T_OTHER_STORY = id(0x77);
const PIPE = id(0x51);
const PIPE_FIX = id(0x52);
const PIPE_DRAFT = id(0x53);
const PIPE_HIDDEN = id(0x54);
const PIPE_OTHER = id(0x55);
const V1 = id(0x5a);
const V_FIX = id(0x5b);
const S_TODO = id(0x61);
const S_REVIEW = id(0x62);
const S_SIGN = id(0x63);
const S_DONE = id(0x64);
const S_FIX = id(0x65);
const S_SHIPPED = id(0x66);
const S_DRAFT = id(0x67);
const S_HIDDEN = id(0x68);
const S_OTHER = id(0x69);
const ITEM = (n: number): string => id(0x1000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MISSING = id(0xfff);

/** Every table the functions read or write, the store's writes among them. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "key_counters",
  "items",
  "item_extensions",
  "item_deps",
  "transitions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "outbox",
  "runs",
  "run_events",
];

interface Call {
  fn: string;
  args?: unknown[];
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  gateWarnings: GateQuestion[];
  rolledBackAnnouncements?: true;
  fired: unknown[];
  effects: unknown[];
  pushes: unknown[];
}

type Rows = ReturnType<typeof rows>;

/** A story: criteria, and the paths it touches. */
const STORY_SHAPE = {
  type: "object",
  properties: {
    acceptance_criteria: { type: "array", items: { type: "string" }, "x-eo-criteria": true },
  },
  required: [],
};

/** A task: notes it must have, a size, a flag with a default, and a tier from a list. */
const TASK_SHAPE = {
  type: "object",
  properties: {
    notes: { type: "string" },
    points: { type: "number" },
    urgent: { type: "boolean", default: false },
    tier: { type: "string", enum: ["gold", "silver"] },
  },
  required: ["notes", "points"],
};

/** A case: one required field, which says why it is wanted. */
const CASE_SHAPE = {
  type: "object",
  properties: {
    customer: { type: "string", title: "Customer", description: "the person who reported it" },
  },
  required: ["customer"],
};

function rows(db: Db) {
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', NULL, 1, 1)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${OTHER_PROJECT}, 'Other', 'OTH', NULL, 2, 2)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${EMPTY_PROJECT}, 'Empty', 'EMP', NULL, 3, 3)`);
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`,
      );
      // The counter past every key a case writes by hand.
      db.run(sql`INSERT INTO key_counters (prefix, next_value) VALUES ('SHOP', 50)`);
      for (const [typeId, project, slug, shape, container, pack, createdAt] of [
        [T_STORY, PROJECT, "story", STORY_SHAPE, 0, "developer", 1],
        [T_BUG, PROJECT, "bug", { type: "object", properties: {}, required: [] }, 0, "developer", 2],
        [T_BUG_SUPPORT, PROJECT, "bug", { type: "object", properties: {}, required: [] }, 0, "support", 3],
        [T_FEATURE, PROJECT, "feature", {}, 1, "developer", 4],
        [T_TASK, PROJECT, "task", TASK_SHAPE, 0, "developer", 5],
        [T_CASE, PROJECT, "case", CASE_SHAPE, 0, "support", 6],
        [T_OTHER_STORY, OTHER_PROJECT, "story", STORY_SHAPE, 0, "developer", 1],
      ] as const) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${project}, ${pack}, ${slug}, ${slug.charAt(0).toUpperCase() + slug.slice(1)}, ${`${slug}s`}, ${container}, ${JSON.stringify(shape)}, '{}', ${createdAt})`,
        );
      }
    },
    /** A second repository on the shop, and a folder. */
    repositories(): void {
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE_API}, ${PROJECT}, 'git-worktree', '{"name":"api","repoPath":"/repos/api"}', 1, 11, 11)`,
      );
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE_FOLDER}, ${PROJECT}, 'folder', '{"path":"/notes"}', 2, 12, 12)`,
      );
    },
    step(stepId: string, pipelineId: string, position: number, name: string, type: string, entryAction: string | null, fields: { terminal?: boolean; offBoard?: boolean; mode?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal, off_board, workspace_mode)
            VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${type}, ${entryAction}, ${fields.terminal === true ? 1 : 0}, ${fields.offBoard === true ? 1 : 0}, ${fields.mode ?? "isolated"})`,
      );
    },
    route(n: number, pipelineId: string, from: string, to: string): void {
      db.run(sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, target, position) VALUES (${id(0x3000 + n)}, ${pipelineId}, ${from}, 'done', 'Done', ${to}, 0)`);
    },
    /** Delivery: To do (implements) → Review → Sign off → Done. */
    pipeline(entryRules: unknown[] = []): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at, current_version_id, entry_rules)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 0, 1, 1, ${V1}, ${JSON.stringify(entryRules)})`,
      );
      this.step(S_TODO, PIPE, 0, "To do", "agent", "implement");
      this.step(S_REVIEW, PIPE, 1, "Review", "agent", "review");
      this.step(S_SIGN, PIPE, 2, "Sign off", "user", null);
      this.step(S_DONE, PIPE, 3, "Done", "user", null, { terminal: true });
      this.route(1, PIPE, S_TODO, S_REVIEW);
      this.route(2, PIPE, S_REVIEW, S_SIGN);
      this.route(3, PIPE, S_SIGN, S_DONE);
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules) VALUES (${V1}, ${PIPE}, 1, '[]', '[]', NULL, 1, '[]')`);
    },
    /** Hotfix, whose entry step only reads its repository; Draft, which says nowhere work enters; Hidden, off the board. */
    morePipelines(): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at, current_version_id)
            VALUES (${PIPE_FIX}, ${PROJECT}, 'Hotfix', ${S_FIX}, 1, 1, 1, ${V_FIX})`,
      );
      this.step(S_FIX, PIPE_FIX, 0, "Fix", "agent", "implement", { mode: "read" });
      this.step(S_SHIPPED, PIPE_FIX, 1, "Shipped", "user", null, { terminal: true });
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules) VALUES (${V_FIX}, ${PIPE_FIX}, 1, '[]', '[]', NULL, 1, '[]')`);
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at) VALUES (${PIPE_DRAFT}, ${PROJECT}, 'Draft', NULL, 2, 1, 1)`);
      this.step(S_DRAFT, PIPE_DRAFT, 0, "Sketch", "user", null);
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at) VALUES (${PIPE_HIDDEN}, ${PROJECT}, 'Hidden', ${S_HIDDEN}, 3, 1, 1)`);
      this.step(S_HIDDEN, PIPE_HIDDEN, 0, "Behind", "user", null, { offBoard: true });
    },
    /** The other project's own pipeline. */
    otherPipeline(): void {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at) VALUES (${PIPE_OTHER}, ${OTHER_PROJECT}, 'Theirs', ${S_OTHER}, 0, 1, 1)`);
      this.step(S_OTHER, PIPE_OTHER, 0, "Start", "agent", "implement");
    },
    item(
      n: number,
      fields: {
        stepId?: string | null;
        pipelineId?: string | null;
        typeId?: string;
        projectId?: string;
        workspaceId?: string | null;
        archivedAt?: number | null;
        parentId?: string | null;
        key?: string;
      } = {},
    ): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, workspace_id, spec, pipeline_id, step_id, pipeline_version_id, parent_id, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${fields.key ?? `SHOP-${n}`}, ${fields.typeId ?? T_STORY}, ${`Item ${n}`}, 'Body', ${fields.projectId ?? PROJECT},
                    ${fields.workspaceId === undefined ? WORKSPACE : fields.workspaceId}, '{}',
                    ${fields.pipelineId === undefined ? (fields.stepId === null ? null : PIPE) : fields.pipelineId}, ${fields.stepId === undefined ? S_TODO : fields.stepId},
                    ${fields.stepId === null ? null : V1}, ${fields.parentId ?? null}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    /** A feature: a container on no step. */
    feature(n: number, fields: { workspaceId?: string | null; projectId?: string; key?: string } = {}): void {
      this.item(n, { typeId: T_FEATURE, stepId: null, pipelineId: null, workspaceId: fields.workspaceId ?? null, ...(fields.projectId === undefined ? {} : { projectId: fields.projectId }), ...(fields.key === undefined ? {} : { key: fields.key }) });
    },
    dep(itemN: number, onN: number, wait = "finished", stepId: string | null = null): void {
      db.run(sql`INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES (${ITEM(itemN)}, ${ITEM(onN)}, ${wait}, ${stepId})`);
    },
    transition(n: number, itemN: number, from: string | null, to: string): void {
      db.run(sql`INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, ts) VALUES (${id(0x5000 + n)}, ${ITEM(itemN)}, ${from}, ${to}, 'human', 30)`);
    },
    jira(n: number, key: string, sync = true): void {
      db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, 'jira', ${JSON.stringify({ key, id: null, sync, pullPending: false })}, 20)`);
    },
    running(n: number, itemN: number): void {
      db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, synced_seq, updated_at) VALUES (${RUN(n)}, ${ITEM(itemN)}, NULL, 'implement', ${S_TODO}, 'running', -1, 50)`);
    },
    standard(): void {
      this.base();
      this.pipeline();
    },
  };
}

const story = (title: string, fields: Record<string, unknown> = {}) => ({ title, body: `${title}, in full.`, acceptance_criteria: [`${title} works`], touches: [], depends_on: [], ...fields });
const child = (title: string, fields: Record<string, unknown> = {}) => ({ type: null, title, body: `${title}, in full.`, depends_on: [], touches: [], spec: {}, ...fields });
const handed = (title: string, fields: Record<string, unknown> = {}) => ({ type: "story", title, body: `${title}, in full.`, spec: { acceptance_criteria: ["It works"] }, depends_on: [], ...fields });
const feature = (title: string, stories: unknown[], fields: Record<string, unknown> = {}) => ({
  action: "new_feature",
  title,
  understanding: `What ${title} is for.`,
  decisions: [{ topic: "Scope", decision: "Small first" }],
  stories,
  ...fields,
});
const PLACEMENT = { pipelineId: PIPE, entryStepId: S_TODO };

const CASES: Case[] = [
  // ── itemDependencies: judging a change ─────────────────────────────
  {
    what: "a change is judged whole before anything is written: every refusal, and a plan that names what it would do",
    arrange: (r) => {
      r.standard();
      r.repositories();
      for (const n of [1, 2, 3, 4, 5, 6]) r.item(n);
      r.item(7, { projectId: OTHER_PROJECT, key: "OTH-7", typeId: T_OTHER_STORY, stepId: null, pipelineId: null });
      r.item(8, { archivedAt: 5 });
      r.dep(1, 2);
      r.dep(1, 3, "reached", S_REVIEW);
      r.dep(4, 1);
    },
    calls: [
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(8), { add: ["SHOP-2"], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: ["SHOP-99"], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [" shop-1 "], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: ["OTH-7"], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: ["SHOP-5"], remove: ["shop-5"] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [], remove: ["SHOP-5"] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: ["SHOP-2"], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [], remove: [], update: [{ item: "SHOP-5", wait: "none" }] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [{ item: "SHOP-5", wait: "none" }, { item: "SHOP-5", wait: "finished" }], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [], remove: ["SHOP-2"], update: [{ item: "SHOP-2", wait: "none" }] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: ["SHOP-5"], remove: [], update: [{ item: "SHOP-5", wait: "none" }] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [{ item: "SHOP-5", wait: "reached", step: "Done" }], remove: [] }] },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: ["SHOP-6", "SHOP-4"], remove: [] }] },
      {
        fn: "judgeDependencyChange",
        args: [
          ITEM(1),
          {
            add: [ITEM(5), { item: "SHOP-6", wait: "reached", step: "review" }, "SHOP-6"],
            remove: ["SHOP-2"],
            update: [{ item: "SHOP-3", wait: "reached", step: "Review" }],
          },
        ],
      },
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: [{ item: "SHOP-5", wait: "reached", step: "Review" }, { item: "SHOP-5", wait: "reached", step: S_REVIEW }], remove: [], update: [{ item: "SHOP-3", wait: "none" }] }] },
    ],
  },
  {
    what: "an item being worked on refuses a change to what it waits for, and one with nothing asked is not refused",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.item(2);
      r.running(1, 1);
    },
    calls: [
      { fn: "judgeDependencyChange", args: [ITEM(1), { add: ["SHOP-2"], remove: [] }] },
      { fn: "changeItemDependencies", args: [ITEM(1), { add: [], remove: [], update: [] }, "Nothing at all."] },
    ],
  },

  // ── itemDependencies: writing a change ─────────────────────────────
  {
    what: "a change writes every edge, touches the item and says on its thread what it now waits for, by each rule",
    arrange: (r) => {
      r.standard();
      for (const n of [1, 2, 3, 4, 5, 6]) r.item(n);
      r.dep(1, 2);
      r.dep(1, 3);
    },
    calls: [
      {
        fn: "changeItemDependencies",
        args: [
          ITEM(1),
          { add: ["SHOP-4", { item: "SHOP-5", wait: "none" }, { item: "SHOP-6", wait: "reached", step: "Review" }], remove: ["SHOP-2"], update: [{ item: "SHOP-3", wait: "reached", step: "Sign off" }] },
          dependencyChangeHeader("SHOP-1", "You"),
        ],
      },
      { fn: "changeItemDependencies", args: [ITEM(1), { add: ["SHOP-1"], remove: [] }, "Refused."] },
    ],
  },
  {
    what: "a change that leaves the item waiting for nothing open frees it, and a rule met or finished work does not hold it",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.item(2);
      r.item(3, { stepId: S_DONE });
      r.item(4, { stepId: S_SIGN });
      r.item(5);
      r.dep(1, 2);
      r.dep(1, 3);
      r.dep(1, 4, "reached", S_REVIEW);
      r.transition(1, 4, S_REVIEW, S_SIGN);
      r.dep(5, 2);
    },
    calls: [
      { fn: "changeItemDependencies", args: [ITEM(1), { add: [], remove: ["SHOP-2"] }, dependencyChangeHeader("SHOP-1", "You", "it can start now")] },
      { fn: "changeItemDependencies", args: [ITEM(5), { add: [], remove: [], update: [{ item: "SHOP-2", wait: "none" }] }, dependencyChangeHeader("SHOP-5", "You")] },
      { fn: "changeDependenciesOf", args: [ITEM(5), { add: ["SHOP-2"], remove: [] }, "You", "back in line"] },
      { fn: "changeDependenciesOf", args: [MISSING, { add: ["SHOP-2"], remove: [] }, "You"] },
    ],
  },
  {
    what: "a reached rule on a step its dependency arrives at before implementing is written despite the pack's warning, which the comment says",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.item(2);
      r.item(3, { workspaceId: null });
      r.item(4);
    },
    calls: [
      {
        fn: "changeItemDependencies",
        args: [ITEM(1), { add: [{ item: "SHOP-2", wait: "reached", step: "To do" }, { item: "SHOP-4", wait: "reached", step: "Sign off" }, "SHOP-3"], remove: [] }, dependencyChangeHeader("SHOP-1", "You")],
      },
      { fn: "changeItemDependencies", args: [ITEM(3), { add: [{ item: "SHOP-2", wait: "reached", step: "To do" }], remove: [] }, dependencyChangeHeader("SHOP-3", "You")] },
      { fn: "gateWarnings", args: [ITEM(4), [{ item: ITEM(2), gate: { wait: "reached", stepId: S_TODO } }, { item: ITEM(3), gate: { wait: "finished" } }, { item: ITEM(1), gate: { wait: "reached", stepId: S_REVIEW } }]] },
      { fn: "postGateWarnings", args: [ITEM(4), []] },
      { fn: "postGateWarnings", args: [ITEM(4), ["SHOP-2 can reach the start.", "And another."]] },
    ],
  },
  {
    what: "a plan applied as it was judged, and one that would close a loop throws and writes nothing",
    arrange: (r) => {
      r.standard();
      for (const n of [1, 2, 3]) r.item(n);
      r.dep(2, 1);
      r.dep(1, 3);
    },
    calls: [
      {
        fn: "applyDependencyChange",
        args: [{ item: ITEM(3), add: [{ item: ITEM(2), gate: { wait: "none" } }], remove: [], update: [] }, "Direct."],
      },
      {
        fn: "applyDependencyChange",
        args: [{ item: ITEM(1), add: [], remove: [ITEM(3)], update: [{ item: ITEM(2), gate: { wait: "finished" }, before: { wait: "none" } }] }, "Direct, with a rule that is not there."],
      },
    ],
  },
  {
    what: "what a change is said in: its header, the freed sentence, a loop's refusal and its summary",
    arrange: (r) => {
      r.base();
    },
    calls: [
      { fn: "dependencyChangeHeader", args: ["SHOP-1", "Sam"] },
      { fn: "dependencyChangeHeader", args: ["SHOP-1", "Sam", "it blocks the release"] },
      { fn: "freedSentence", args: ["SHOP-1"] },
      { fn: "circularRefusal", args: ["SHOP-1", "SHOP-2", "SHOP-1 → SHOP-2 → SHOP-1"] },
      { fn: "warningLine", args: ["Mind the branch."] },
      {
        fn: "summariseDependencyChange",
        args: [{ item: { key: "SHOP-1" }, added: [{ item: { key: "SHOP-2" } }], removed: [{ key: "SHOP-3" }], updated: [], open: [{ key: "SHOP-2" }], freed: false, warnings: [] }],
      },
      {
        fn: "summariseDependencyChange",
        args: [{ item: { key: "SHOP-1" }, added: [], removed: [], updated: [{ item: { key: "SHOP-4" } }], open: [], freed: true, warnings: ["Careful."] }],
      },
    ],
  },

  // ── refine: an approved plan ─────────────────────────────────────
  {
    what: "an approved plan creates its stories under the feature, each typed, specced and placed, with the plan's edges and the warnings they were written despite",
    arrange: (r) => {
      r.standard();
      r.feature(1, { workspaceId: WORKSPACE });
      r.jira(1, "KAN-1", false);
    },
    calls: [
      {
        fn: "applyApprovedProposal",
        args: [
          ITEM(1),
          [
            child("Cart", { touches: ["src/cart.ts"], spec: { acceptance_criteria: ["Adds"], stray: 1 } }),
            child("Totals", {
              type: "task",
              touches: ["src/cart.ts"],
              depends_on: [{ story: 0, wait: "reached", step: "To do" }],
              spec: { notes: "Sum it", points: 3 },
              priority: 2,
            }),
            child("Crash", { type: { packSlug: "developer", slug: "bug" }, depends_on: [{ story: 1, wait: "none" }, 0], existingBranch: "fix/crash", baseBranch: "release" }),
          ],
          PLACEMENT,
          [{ key: "KAN-10" }, { key: null, sync: true }],
        ],
      },
    ],
  },
  {
    what: "a plan is refused whole, before any row, for whichever of its stories cannot be placed, typed, specced, branched, gated or let in",
    arrange: (r) => {
      r.standard();
      r.repositories();
      r.morePipelines();
      r.feature(1);
    },
    calls: [
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "API" }), child("B")], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "web" })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "api", type: "bug" })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "api", type: "epic" })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "api", type: "task", spec: { notes: "x" } })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "api", type: "task", spec: { notes: "x", points: 1, tier: "bronze" } })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "shop", baseBranch: "release" })], { pipelineId: PIPE_FIX, entryStepId: S_FIX }, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "notes", existingBranch: "fix/a" })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "shop", baseBranch: "bad name" })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "shop" }), child("B", { repository: "shop", depends_on: [{ story: 0, wait: "reached", step: "Done" }] })], PLACEMENT, []] },
      {
        fn: "applyApprovedProposal",
        args: [ITEM(1), [child("A", { repository: "shop" }), child("B", { repository: "shop", depends_on: [0, { story: 0, wait: "none" }] })], PLACEMENT, []],
      },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { repository: "shop", depends_on: [{ story: 0, wait: "none", step: "Review" }] })], PLACEMENT, []] },
    ],
  },
  {
    what: "a pipeline's entry rules refuse a plan by the story that fails them",
    arrange: (r) => {
      r.base();
      r.pipeline([{ kind: "description" }, { kind: "field", field: "notes", types: ["developer:task"] }]);
      r.feature(1, { workspaceId: WORKSPACE });
    },
    calls: [
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("Fine"), child("Empty", { body: "" })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("Fine"), child("Noted", { type: "task", spec: { notes: "", points: 1 } })], PLACEMENT, []] },
      { fn: "applyApprovedProposal", args: [ITEM(1), [child("Fine"), child("Noted", { type: "task", spec: { notes: "Yes", points: 1 } })], PLACEMENT, []] },
    ],
  },
  {
    what: "a plan whose merged edges close a loop throws at the edge and rolls every story back",
    arrange: (r) => {
      r.standard();
      r.feature(1, { workspaceId: WORKSPACE });
    },
    calls: [{ fn: "applyApprovedProposal", args: [ITEM(1), [child("A", { depends_on: [1] }), child("B", { depends_on: [0] })], PLACEMENT, []] }],
  },

  // ── discussion: where work lands ──────────────────────────────────
  {
    what: "a placement is what was chosen, else what was proposed by name or id, else the only pipeline there is",
    arrange: (r) => {
      r.standard();
      r.morePipelines();
      r.otherPipeline();
    },
    calls: [
      { fn: "resolvePlacement", args: [PROJECT, PIPE_FIX] },
      { fn: "resolvePlacement", args: [PROJECT, PIPE_HIDDEN, " delivery "] },
      { fn: "resolvePlacement", args: [PROJECT, null, " HOTFIX "] },
      { fn: "resolvePlacement", args: [PROJECT, null, PIPE] },
      { fn: "resolvePlacement", args: [PROJECT, null, "Nowhere "] },
      { fn: "resolvePlacement", args: [PROJECT, null] },
      { fn: "resolvePlacement", args: [PROJECT, null, "Draft"] },
      { fn: "resolvePlacement", args: [PROJECT, null, "Hidden"] },
      { fn: "resolvePlacement", args: [OTHER_PROJECT, null] },
      { fn: "resolvePlacement", args: [EMPTY_PROJECT, null, "Delivery"] },
      { fn: "resolvePlacement", args: [null, null] },
    ],
  },
  {
    what: "a turn's proposals are sent back when one names no pipeline here, or names none where there are several",
    arrange: (r) => {
      r.standard();
      r.morePipelines();
      r.otherPipeline();
    },
    calls: [
      { fn: "proposedPipelineProblem", args: [PROJECT, null] },
      { fn: "proposedPipelineProblem", args: [PROJECT, { proposals: "nope" }] },
      { fn: "proposedPipelineProblem", args: [PROJECT, { message: "Hi" }] },
      {
        fn: "proposedPipelineProblem",
        args: [
          PROJECT,
          {
            proposals: [
              { action: "amend", item: "SHOP-1" },
              { action: "new_story", title: "Named", pipeline: "hotfix" },
              { action: "new_bug", title: "Unknown", pipeline: "Nowhere" },
              { action: "new_feature", pipeline: 7 },
              null,
              { action: "new_story", title: "Draft", pipeline: "Draft" },
            ],
          },
        ],
      },
      { fn: "proposedPipelineProblem", args: [PROJECT, { proposals: [{ action: "new_story", title: "Fine", pipeline: PIPE_FIX }] }] },
      { fn: "proposedPipelineProblem", args: [OTHER_PROJECT, { proposals: [{ action: "new_story", title: "Lands", pipeline: "Elsewhere" }, { action: "new_bug", title: "Silent" }] }] },
      { fn: "proposedPipelineProblem", args: [EMPTY_PROJECT, { proposals: [{ action: "new_story", title: "Homeless" }] }] },
    ],
  },

  // ── discussion: one item handed over ──────────────────────────────
  {
    what: "an item handed over is filed on its pipeline's entry, waiting for what it names, with the warnings and Jira notes it arrives with",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.item(2, { stepId: S_REVIEW });
      r.feature(3, { workspaceId: WORKSPACE });
      r.jira(3, "KAN-3", false);
      r.item(4);
      r.jira(4, "KAN-4");
    },
    calls: [
      {
        fn: "applyNewItem",
        args: [
          PROJECT,
          handed("Checkout", {
            depends_on: [{ item: "SHOP-1", wait: "reached", step: "To do" }, " SHOP-2", "SHOP-2"],
            spec: { acceptance_criteria: ["Pays"], touches: ["src/pay.ts"] },
            parent: "SHOP-3",
            baseBranch: "release",
            reference: "  PROJ-9 ",
            reviewers: [" alice ", "", "bob", "alice"],
            priority: 3,
            createdBy: null,
          }),
          null,
          { key: " kan-77 " },
        ],
      },
      { fn: "applyNewItem", args: [PROJECT, handed("Quiet", { type: { packSlug: "support", slug: "bug" }, spec: {}, existingBranch: "fix/quiet" }), PIPE, { sync: false }] },
      { fn: "applyNewItem", args: [PROJECT, handed("Linked", { reviewers: [] }), null, { key: "KAN-88", sync: true }] },
    ],
  },
  {
    what: "an item handed over is refused, with nothing created, for each guard it fails",
    arrange: (r) => {
      r.standard();
      r.repositories();
      r.morePipelines();
      r.item(1);
      r.jira(1, "KAN-1");
      r.feature(2, { projectId: OTHER_PROJECT, key: "OTH-2" });
      r.item(3, { projectId: OTHER_PROJECT, key: "OTH-3", typeId: T_OTHER_STORY, stepId: null, pipelineId: null });
    },
    calls: [
      { fn: "applyNewItem", args: [PROJECT, handed("A", { reference: "bad ref" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { reviewers: ["al ice"] }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { parent: "SHOP-404" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { parent: "SHOP-1" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { parent: "OTH-2" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { depends_on: ["SHOP-404"] }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { depends_on: ["OTH-3"] }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { depends_on: [{ item: "SHOP-1", wait: "reached", step: "Done" }] }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { depends_on: ["SHOP-1", { item: "SHOP-1", wait: "none" }] }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { type: "bug" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { type: "epic" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { type: "feature" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { type: "case", spec: {} }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { type: "task", spec: {} }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { type: "task", spec: { notes: "n", points: 1, tier: "bronze" } }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A"), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "web" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "api" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "api", pipeline: "Nowhere" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "api", pipeline: "Draft" }), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "api", baseBranch: "main" }), PIPE_FIX] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "api", existingBranch: "a..b" }), PIPE] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "api" }), PIPE, { key: "not a key" }] },
      { fn: "applyNewItem", args: [PROJECT, handed("A", { repository: "api" }), PIPE, { key: "kan-1" }] },
      { fn: "applyNewItem", args: [OTHER_PROJECT, handed("A"), null] },
      { fn: "applyNewItem", args: [PROJECT, handed("Folded", { fallbackWorkspaceId: WORKSPACE_FOLDER }), PIPE] },
      { fn: "containerFiledAlone", args: [{ label: "Epic" }] },
    ],
  },
  {
    what: "what a new item waits for, resolved by key, and an edge added or refused for a loop",
    arrange: (r) => {
      r.standard();
      for (const n of [1, 2, 3]) r.item(n);
      r.item(4, { stepId: null, pipelineId: null });
      r.dep(2, 1);
    },
    calls: [
      { fn: "resolveDependsOn", args: [PROJECT, [" SHOP-1 ", { item: "SHOP-2", wait: "none" }, "SHOP-1"]] },
      { fn: "resolveDependsOn", args: [PROJECT, [{ item: "SHOP-4", wait: "reached", step: "Review" }]] },
      { fn: "resolveDependsOn", args: [OTHER_PROJECT, ["SHOP-1"]] },
      { fn: "addEdge", args: [ITEM(3), ITEM(1)] },
      { fn: "addEdge", args: [ITEM(1), ITEM(3), { wait: "reached", stepId: S_REVIEW }] },
      { fn: "addEdge", args: [ITEM(1), ITEM(2), { wait: "none" }] },
    ],
  },

  // ── discussion: a plan with its feature ───────────────────────────
  {
    what: "a plan files its feature, pins what was understood and decided, and creates its stories under it with their Jira",
    arrange: (r) => {
      r.standard();
      r.item(1);
    },
    calls: [
      {
        fn: "applyNewFeature",
        args: [
          PROJECT,
          feature(
            "Checkout",
            [
              story("Cart", { touches: ["src/cart.ts"] }),
              story("Pay", { touches: ["src/cart.ts"], depends_on: [{ story: 0, wait: "reached", step: "To do" }], base_branch: " release ", priority: 1 }),
              story("Receipt", { existing_branch: " ", spec: { extra: true } }),
            ],
            { reference: "PROJ-1", reviewers: ["carol"], priority: 4, decisions: [{ topic: "Scope", decision: "Small first" }, { topic: "Money", decision: "Cents" }] },
          ),
          null,
          { key: "kan-20", sync: false, stories: [{ key: "KAN-21" }, {}, { sync: true }] },
        ],
      },
      { fn: "applyNewFeature", args: [PROJECT, feature("Plain", [story("Only")], { decisions: [] }), PIPE] },
      { fn: "applyNewFeature", args: [PROJECT, feature("Mirrored", [story("One"), story("Two")]), PIPE, { key: "KAN-30", stories: [{ key: "KAN-31", sync: false }, { key: "KAN-32" }] }] },
    ],
  },
  {
    what: "a plan is refused before anything is written for its reference, reviewers, loops, placement and Jira keys",
    arrange: (r) => {
      r.standard();
      r.morePipelines();
      r.item(1);
      r.jira(1, "KAN-1");
    },
    calls: [
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A")], { reference: "a b" }), PIPE] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A")], { reviewers: ["a,b"] }), PIPE] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A", { depends_on: [1] }), story("B", { depends_on: [0] })]), PIPE] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A", { base_branch: "x y" })]), PIPE] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A")]), null] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A")], { pipeline: "Nowhere" }), null] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A")]), PIPE, { key: "nope" }] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A")]), PIPE, { key: "KAN-1" }] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A"), story("B")]), PIPE, { key: "KAN-5", stories: [{}, { key: "kan-5" }] }] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A"), story("B")]), PIPE, { stories: [{ key: "KAN-6" }, { key: "KAN-6" }] }] },
      { fn: "applyNewFeature", args: [OTHER_PROJECT, feature("F", [story("A")]), PIPE] },
    ],
  },
  {
    what: "a plan refused only once its feature is written leaves nothing behind",
    arrange: (r) => {
      r.standard();
      r.repositories();
      r.morePipelines();
    },
    calls: [
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A", { repository: "api" }), story("B")]), PIPE] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A", { repository: "api", base_branch: "main" })]), PIPE_FIX] },
      { fn: "applyNewFeature", args: [PROJECT, feature("F", [story("A", { repository: "api" }), story("B", { repository: "api", depends_on: [{ story: 0, wait: "none", step: "Review" }] })], { decisions: [] }), PIPE] },
    ],
  },
];

/** Every function this recording holds the Rust to, each of which some case calls. */
const ROLE_FUNCTIONS = [
  "judgeDependencyChange",
  "applyDependencyChange",
  "changeItemDependencies",
  "changeDependenciesOf",
  "summariseDependencyChange",
  "dependencyChangeHeader",
  "freedSentence",
  "circularRefusal",
  "gateWarnings",
  "warningLine",
  "postGateWarnings",
  "applyApprovedProposal",
  "resolvePlacement",
  "proposedPipelineProblem",
  "applyNewItem",
  "applyNewFeature",
  "resolveDependsOn",
  "addEdge",
  "containerFiledAlone",
];

interface PlanArgs {
  item: string;
  add: { item: string; gate: unknown }[];
  remove: string[];
  update: { item: string; gate: unknown; before: unknown }[];
}

function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  const item = (itemId: string): Item => {
    const found = getItem(db, itemId as Uuid);
    if (found === undefined) throw new Error(`no item ${itemId}`);
    return found;
  };
  return {
    judgeDependencyChange: (itemId: string, request: Parameters<typeof judgeDependencyChange>[2]) => judgeDependencyChange(db, item(itemId), request),
    applyDependencyChange: (plan: PlanArgs, header: string) =>
      applyDependencyChange(
        db,
        {
          item: item(plan.item),
          add: plan.add.map((edge) => ({ item: item(edge.item), gate: edge.gate })),
          remove: plan.remove.map(item),
          update: plan.update.map((edge) => ({ item: item(edge.item), gate: edge.gate, before: edge.before })),
        } as DependencyChangePlan,
        header,
      ),
    changeItemDependencies: (itemId: string, request: Parameters<typeof changeItemDependencies>[2], header: string) => changeItemDependencies(db, item(itemId), request, header),
    changeDependenciesOf: (itemId: string, request: Parameters<typeof changeDependenciesOf>[2], by: string, why?: string) => changeDependenciesOf(db, itemId as Uuid, request, by, why),
    summariseDependencyChange: (applied: Parameters<typeof summariseDependencyChange>[0]) => summariseDependencyChange(applied),
    dependencyChangeHeader: (itemKey: string, by: string, why?: string) => dependencyChangeHeader(itemKey, by, why),
    freedSentence: (itemKey: string) => freedSentence(itemKey),
    circularRefusal: (waiting: string, waitedFor: string, path: string) => circularRefusal(waiting, waitedFor, path),
    gateWarnings: (itemId: string, edges: { item: string; gate: never }[]) => gateWarnings(db, item(itemId), edges.map((edge) => ({ item: item(edge.item), gate: edge.gate }))),
    warningLine: (warning: string) => warningLine(warning),
    postGateWarnings: (itemId: string, warnings: string[]) => postGateWarnings(db, item(itemId), warnings),
    applyApprovedProposal: (featureId: string, children: never, placement: never, jira: never) => applyApprovedProposal(db, item(featureId), children, placement, jira),
    resolvePlacement: (projectId: Uuid | null, chosenId: string | null, proposed?: string) => resolvePlacement(db, projectId, chosenId, proposed),
    proposedPipelineProblem: (projectId: Uuid | null, reply: unknown) => proposedPipelineProblem(db, projectId, reply),
    applyNewItem: (projectId: Uuid | null, handedOver: never, pipelineId: string | null, jira?: never) => applyNewItem(db, projectId, handedOver, pipelineId, jira),
    applyNewFeature: (projectId: Uuid | null, proposal: never, pipelineId: string | null, jira?: never) => applyNewFeature(db, projectId, proposal, pipelineId, jira),
    resolveDependsOn: (projectId: Uuid | null, entries: never) => resolveDependsOn(db, projectId, entries),
    addEdge: (itemId: string, dependsOnId: string, gate?: never) => addEdge(db, item(itemId), item(dependsOnId), gate),
    containerFiledAlone: (type: { label: string }) => containerFiledAlone(type),
  };
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;

/**
 * The ids a case's calls minted renamed, in the order they first appear, to fixed ids of the same
 * shape, inside strings too, so the recording is the same on every run (`ported.roles.test.ts`).
 */
function steadied(calls: Recorded[], tables: Record<string, unknown[]>, after: Record<string, unknown[]>): { calls: Recorded[]; after: Record<string, unknown[]> } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(tables);
  for (const call of calls) collect(call.args);
  for (const text of [...known]) for (const inside of text.match(UUIDS) ?? []) known.add(inside);
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (known.has(value)) return value;
      if (UUID.test(value)) return name(value);
      return value.replace(UUIDS, (inside) => (known.has(inside) ? inside : name(inside)));
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    calls: calls.map((call) => ({ ...call, ...(rename({ returned: call.returned, threw: call.threw, fired: call.fired, effects: call.effects, pushes: call.pushes }) as object) }) as Recorded),
    after: rename(after) as Record<string, unknown[]>,
  };
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

/** Every row of each table, raw, in rowid order. */
function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

function record(db: Db, recordedCase: Case): unknown {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const stops = [
    onCommentPosted(db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(db, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    onPush("messages:changed", (payload) => heard.pushes.push({ channel: "messages:changed", payload })),
    onPush("config:changed", (payload) => heard.pushes.push({ channel: "config:changed", payload })),
  ];

  const table = functions(db);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      vi.setSystemTime(NOW);
      const args = call.args ?? [];
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      asked.questions = [];
      const before = JSON.stringify(snapshot(db));
      const recorded: Recorded = { fn: call.fn, args, now: NOW, gateWarnings: [], fired: [], effects: [], pushes: [] };
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      recorded.gateWarnings = asked.questions;
      // A refusal whose transaction rolled back what it had announced: nothing it wrote is left.
      const refused = (recorded.returned as { ok?: unknown } | undefined)?.ok === false;
      if (refused && heard.fired.length > 0 && JSON.stringify(snapshot(db)) === before) recorded.rolledBackAnnouncements = true;
      recorded.fired = heard.fired;
      recorded.effects = heard.effects;
      recorded.pushes = heard.pushes;
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    for (const stop of stops) stop();
  }
  const steady = steadied(calls, tables, snapshot(db));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what the roles' writing functions do, as apps/shell's roles must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function this recording ports is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...ROLE_FUNCTIONS].sort());
  holdTo("ported-roles-apply.json", { functions: ROLE_FUNCTIONS, tables: TABLES, cases });
});
