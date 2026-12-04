import { LOCAL_PERSON_ID, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { markReplica } from "../db/recordRole.js";
import { getItem } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { onPush } from "../ipc/push.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import {
  applyDiscussionProposal,
  describeProposal,
  handedOver,
  postDiscussionQuestions,
  proposalOfComment,
  reorderOnTheRecord,
  renderProposal,
  summariseProposal,
} from "../roles/discussion.js";
import {
  isItemTypeCard,
  itemTypeCardBody,
  itemTypeCardDetail,
  itemTypeCardRefusal,
  itemTypeShape,
  itemTypeUpdatePayload,
} from "../roles/itemTypeCards.js";
import {
  createdJobSaid,
  filedItemSaid,
  isJobCard,
  jobCardBody,
  jobCardDetail,
  jobCardRefusal,
  jobUpdatePayload,
  keptJob,
  triggerOfCard,
  type JobCard,
} from "../roles/jobCards.js";
import { createItemTypeProblem, deleteItemTypeProblem, fieldsAsWritten, updateItemTypeProblem } from "../ipc/itemTypeCommands.js";
import { runsOnOf } from "../jobs/placement.js";
import { getItemType, getJob } from "../db/repos/index.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, steadied, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7c, roles — the rest of `roles/discussion.ts` (rust/CORE.md, "W7 is developed in four dark
 * sub-steps"): which of its run's proposals a card is (`proposalOfComment`), a card a person
 * approved applied whole (`applyDiscussionProposal`, through its amend and reorder paths and the
 * fields a project added), a reorder on an item the organisation's record holds
 * (`reorderOnTheRecord`), a proposal as a hand-over (`handedOver`), the card's body, rows and
 * length (`renderProposal`, `summariseProposal`, `describeProposal`), and a turn's questions
 * (`postDiscussionQuestions`); the assistant's item-type cards (`roles/itemTypeCards.ts`) with
 * the command judgements they ask (`ipc/itemTypeCommands.ts`'s `createItemTypeProblem`,
 * `updateItemTypeProblem`, `deleteItemTypeProblem`, `fieldsAsWritten`); and its job cards
 * (`roles/jobCards.ts`) with where a job runs (`jobs/placement.ts`'s `runsOnOf`) — recorded
 * function by function for rust/eo-core/src/core/roles (`discussion_proposals.rs`,
 * `discussion_cards.rs`, `item_type_commands.rs`, `item_type_cards.rs`, `job_cards.rs`), a
 * recording of its own as `ported.rolesBuild.test.ts` is.
 *
 * Each case arranges rows with fixed ids and times and calls one function after another with the
 * clock stopped. Each call's arguments, what it returned or threw, what it announced on the write
 * buses, what it pushed, and every question it asked of what is not ported here are recorded
 * (`testing/unportedRecorder.ts`), and every row of every table afterwards.
 * `tests/ported/roles_discussion.rs` replays it.
 *
 * What is asked rather than ported: `applyDiscussionProposal`'s own transaction (two questions, as
 * `applyModuleChange`'s are in `ported.rolesBuild.test.ts`; the transactions the doors it calls
 * open are theirs), and the developer pack's `reachedGateWarning` (EO-780), the pack's judgement,
 * as `ported.rolesApply.test.ts` asks it.
 *
 * A conversation is given by id and read with `getItem` just before the call, as the replay reads
 * it; an item type by id, read with `getItemType`, and a job by id, read with `getJob`. A case may mark some items as the organisation's record's copies (`replicaItems`).
 */

vi.mock("../packs/developer/workspace/stackGateWarning.js", async (importOriginal) => {
  const original = await importOriginal<{ reachedGateWarning: (db: Db, item: Item, dependency: Item, stepId: string) => string | null }>();
  const recorder = await import("../testing/unportedRecorder.js");
  return {
    ...original,
    reachedGateWarning: (db: Db, item: Item, dependency: Item, stepId: string): string | null =>
      recorder.askedOf("reachedGateWarning", (_item: string, _dependency: string, _step: string) => original.reachedGateWarning(db, item, dependency, stepId))(item.key, dependency.key, stepId),
  };
});

const NOW = 1_780_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const WORKSPACE = id(0x81);
const T_STORY = id(0x71);
const T_BUG = id(0x72);
const T_FEATURE = id(0x74);
const T_CASE = id(0x76);
const T_CHAT = id(0x78);
const T_OTHER_STORY = id(0x77);
const PIPE = id(0x51);
const PIPE_FIX = id(0x52);
const V1 = id(0x5a);
const V_FIX = id(0x5b);
const S_TODO = id(0x61);
const S_REVIEW = id(0x62);
const S_DONE = id(0x64);
const S_FIX = id(0x65);
const S_SHIPPED = id(0x66);
const SYSTEM = id(0xe2);
const ITEM = (n: number): string => id(0x1000 + n);
const CHAT = (n: number): string => id(0x1800 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MISSING = id(0xfff);
const ARCHIVED_PROJECT = id(0x93);
const T_TASK = id(0x79);
const T_LOCAL = id(0x7a);
const T_LOCAL_EMPTY = id(0x7b);
const PIPE_OLD = id(0x53);
const JOB = (n: number): string => id(0x6000 + n);
const MODULE = (n: number): string => id(0x7000 + n);
const OCCURRENCE = (n: number): string => id(0x6100 + n);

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
  "modules",
  "jobs",
  "job_occurrences",
];

/** A story: criteria, and a field the project added (EO-735). */
const STORY_SHAPE = {
  type: "object",
  properties: {
    acceptance_criteria: { type: "array", items: { type: "string" }, "x-eo-criteria": true },
    tier: { type: "string", title: "Customer tier", "x-eo-added": true },
  },
  required: [],
};

/** A bug: no fields of its own, and one the project added. */
const BUG_SHAPE = {
  type: "object",
  properties: {
    seen_in: { type: "string", "x-eo-added": true },
  },
  required: [],
};

/** A case: one required field. */
const CASE_SHAPE = {
  type: "object",
  properties: {
    customer: { type: "string", title: "Customer", description: "the person who reported it" },
  },
  required: ["customer"],
};

interface Call {
  fn: string;
  args?: unknown[];
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  /** Items the organisation's record holds: `isReplica` answers true for these. */
  replicaItems?: string[];
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  asked: Asked[];
  fired: unknown[];
  effects: unknown[];
  pushes: unknown[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  const json = (value: unknown): string | null => (value === null ? null : JSON.stringify(value));
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', NULL, 1, 1)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${OTHER_PROJECT}, 'Other', 'OTH', NULL, 2, 2)`);
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`,
      );
      db.run(sql`INSERT INTO key_counters (prefix, next_value) VALUES ('SHOP', 50)`);
      for (const [typeId, project, slug, shape, container, pack, createdAt] of [
        [T_STORY, PROJECT, "story", STORY_SHAPE, 0, "developer", 1],
        [T_BUG, PROJECT, "bug", BUG_SHAPE, 0, "developer", 2],
        [T_FEATURE, PROJECT, "feature", {}, 1, "developer", 4],
        [T_CASE, PROJECT, "case", CASE_SHAPE, 0, "support", 6],
        [T_OTHER_STORY, OTHER_PROJECT, "story", STORY_SHAPE, 0, "developer", 1],
        [T_CHAT, null, "conversation", {}, 0, "local", 7],
      ] as const) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${project}, ${pack}, ${slug}, ${slug.charAt(0).toUpperCase() + slug.slice(1)}, ${`${slug}s`}, ${container}, ${JSON.stringify(shape)}, '{}', ${createdAt})`,
        );
      }
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${SYSTEM}, 'System', 'system', 'test', 'm', 'x', '{}', 1, 0)`);
      this.pipeline();
    },
    step(stepId: string, pipelineId: string, position: number, name: string, type: string, entryAction: string | null, terminal = false): void {
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal, off_board, workspace_mode)
            VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${type}, ${entryAction}, ${terminal ? 1 : 0}, 0, 'isolated')`,
      );
    },
    /** Delivery: To do (implements) → Review → Done. */
    pipeline(): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at, current_version_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 0, 1, 1, ${V1})`,
      );
      this.step(S_TODO, PIPE, 0, "To do", "agent", "implement");
      this.step(S_REVIEW, PIPE, 1, "Review", "agent", "review");
      this.step(S_DONE, PIPE, 2, "Done", "user", null, true);
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules) VALUES (${V1}, ${PIPE}, 1, '[]', '[]', NULL, 1, '[]')`);
    },
    /** Hotfix beside Delivery, so a proposal that names no pipeline has to be asked which. */
    hotfix(): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at, current_version_id)
            VALUES (${PIPE_FIX}, ${PROJECT}, 'Hotfix', ${S_FIX}, 1, 1, 1, ${V_FIX})`,
      );
      this.step(S_FIX, PIPE_FIX, 0, "Fix", "agent", "implement");
      this.step(S_SHIPPED, PIPE_FIX, 1, "Shipped", "user", null, true);
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules) VALUES (${V_FIX}, ${PIPE_FIX}, 1, '[]', '[]', NULL, 1, '[]')`);
    },
    item(
      n: number,
      fields: { stepId?: string | null; typeId?: string; projectId?: string; archivedAt?: number | null; key?: string; spec?: unknown; body?: string | null; priority?: number } = {},
    ): void {
      const stepId = fields.stepId === undefined ? S_TODO : fields.stepId;
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, workspace_id, spec, pipeline_id, step_id, pipeline_version_id, priority, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${fields.key ?? `SHOP-${n}`}, ${fields.typeId ?? T_STORY}, ${`Item ${n}`}, ${fields.body === undefined ? "Body" : fields.body}, ${fields.projectId ?? PROJECT},
                    ${WORKSPACE}, ${json(fields.spec ?? { acceptance_criteria: ["It works"] })},
                    ${stepId === null ? null : PIPE}, ${stepId}, ${stepId === null ? null : V1}, ${fields.priority ?? 0}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    feature(n: number): void {
      this.item(n, { typeId: T_FEATURE, stepId: null, spec: {} });
    },
    dep(itemN: number, onN: number): void {
      db.run(sql`INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES (${ITEM(itemN)}, ${ITEM(onN)}, 'finished', NULL)`);
    },
    /** A conversation: the assistant's room, on no pipeline. */
    chat(n: number, projectId: string | null = PROJECT): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, created_at, updated_at)
            VALUES (${CHAT(n)}, ${`CHAT-${n}`}, ${T_CHAT}, 'Chat', NULL, ${projectId}, '{}', NULL, NULL, 20, 20)`,
      );
    },
    run(n: number, chatN: number, result: unknown, action = "assist"): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${CHAT(chatN)}, ${SYSTEM}, ${action}, NULL, 'succeeded', ${json(result)}, -1, 50)`,
      );
    },
    /** A comment on a conversation: the agent's on a run, or a person's. */
    say(n: number, chatN: number, fields: { runN?: number | null; kind?: string; human?: boolean; parentN?: number; at?: number } = {}): void {
      const human = fields.human === true;
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${CHAT(chatN)}, ${human ? "human" : "agent"}, ${human ? LOCAL_PERSON_ID : SYSTEM},
                    ${fields.runN === undefined || fields.runN === null ? null : RUN(fields.runN)}, ${fields.parentN === undefined ? null : COMMENT(fields.parentN)},
                    ${`Said ${n}`}, ${fields.kind ?? "decision"}, NULL, '[]', 0, NULL, ${fields.at ?? 30 + n})`,
      );
    },
    /** A task the developer pack ships with a field of its own spelled its way, and one the project added; a type made here; and one nothing is filed under. */
    types(): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at, archived_at) VALUES (${ARCHIVED_PROJECT}, 'Old', 'OLD', NULL, 3, 3, 9)`);
      for (const [typeId, slug, label, shape, pack, createdAt] of [
        [
          T_TASK,
          "task",
          "Task",
          { type: "object", properties: { "due-date": { type: "string" }, points: { type: "number" }, tier: { type: "string", "x-eo-added": true } }, required: ["points"] },
          "developer",
          8,
        ],
        [T_LOCAL, "request", "Request", { type: "object", properties: { customer: { type: "string", minLength: 1 }, notes: { type: "string" } }, required: ["customer"] }, "local", 9],
        [T_LOCAL_EMPTY, "note", "Note", { type: "object", properties: {}, required: [] }, "local", 10],
      ] as const) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${PROJECT}, ${pack}, ${slug}, ${label}, ${`${label}s`}, 0, ${JSON.stringify(shape)}, '{}', ${createdAt})`,
        );
      }
      this.item(20, { typeId: T_TASK, spec: { points: 3, tier: "gold" } });
      this.item(21, { typeId: T_TASK, spec: { points: 1, tier: "" } });
      this.item(22, { typeId: T_TASK, spec: { points: 2, tier: "silver" }, archivedAt: 5 });
      this.item(23, { typeId: T_LOCAL, spec: { customer: "Ann" } });
    },
    module(n: number, fields: { approvedAt?: number | null; archivedAt?: number | null; watch?: boolean } = {}): void {
      const manifest = { name: `Module ${n}`, description: "Looks", results: ["found"], ...(fields.watch === false ? {} : { watch: true }) };
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
            VALUES (${MODULE(n)}, ${`mod-${n}`}, ${`Module ${n}`}, 'Looks', 'export default 1', ${JSON.stringify(manifest)}, NULL, 'user',
                    ${fields.approvedAt === undefined ? 10 : fields.approvedAt}, 1, 1, ${fields.archivedAt ?? null})`,
      );
    },
    job(
      n: number,
      trigger: unknown,
      fields: { pipelineId?: string | null; template?: unknown; budget?: number | null; cap?: number | null; runsOn?: string; workspaceId?: string | null; deletedAt?: number | null; projectId?: string } = {},
    ): void {
      db.run(
        sql`INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, paused_at, paused_reason, budget_per_occurrence_cents, max_items_per_hour, runs_on, workspace_id, deleted_at, created_at, updated_at)
            VALUES (${JOB(n)}, ${fields.projectId ?? PROJECT}, ${`Job ${n}`}, ${JSON.stringify(trigger)}, ${fields.pipelineId === undefined ? PIPE : fields.pipelineId},
                    ${fields.template === undefined ? null : JSON.stringify(fields.template)}, ${LOCAL_PERSON_ID}, NULL, NULL, ${fields.budget ?? null}, ${fields.cap ?? null},
                    ${fields.runsOn ?? "device"}, ${fields.workspaceId ?? null}, ${fields.deletedAt ?? null}, ${40 + n}, ${40 + n})`,
      );
    },
    occurrence(n: number, jobN: number, itemId: string | null, status = "fired"): void {
      db.run(sql`INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, item_id) VALUES (${OCCURRENCE(n)}, ${JOB(jobN)}, ${100 + n}, ${100 + n}, ${status}, ${itemId})`);
    },
    jobs(): void {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at, archived_at) VALUES (${PIPE_OLD}, ${PROJECT}, 'Retired', NULL, 2, 1, 1, 7)`);
      this.module(1);
      this.module(2, { approvedAt: null });
      this.module(3, { archivedAt: 8 });
      this.module(4, { watch: false });
      this.job(1, { kind: "manual" }, { template: { type: "developer:story", title: "Weekly", body: null }, budget: 250, cap: 3, runsOn: "server", workspaceId: WORKSPACE });
      this.job(2, { kind: "schedule", schedule: { kind: "weekly", weekday: 1, hour: 9, minute: 30 }, timeZone: "Europe/Berlin", catchUpWithinMinutes: 30 }, { template: { type: "developer:bug", title: "Sweep", body: "Look" } });
      this.job(3, { kind: "webhook", path: "inbound-hook", secret: "s".repeat(40), mapping: { title: "/title", body: null, eventKey: "/id", spec: { customer: "/who" } } });
      this.job(4, { kind: "watch", moduleId: MODULE(1), inputs: { repo: "shop", limit: 3 }, everyMinutes: 15, waitWhileOpen: true }, { pipelineId: null });
      this.job(5, { kind: "manual" }, { deletedAt: 9 });
      this.job(6, { kind: "from-discussion", conversationId: CHAT(1) });
      this.job(7, { kind: "manual" }, { pipelineId: PIPE_OLD, workspaceId: MISSING, cap: 1, budget: 5 });
      this.item(1);
      this.item(2, { archivedAt: 5 });
      this.item(3);
      this.occurrence(1, 1, ITEM(1));
      this.occurrence(2, 1, ITEM(1));
      this.occurrence(3, 1, ITEM(2));
      this.occurrence(4, 1, ITEM(3), "skipped");
      this.occurrence(5, 1, ITEM(4));
      this.occurrence(6, 1, null);
    },
    running(n: number, itemN: number): void {
      db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, synced_seq, updated_at) VALUES (${RUN(n)}, ${ITEM(itemN)}, NULL, 'implement', ${S_TODO}, 'running', -1, 50)`);
    },
  };
}

// ── Proposals as an assistant's turn returns them ───────────────────

const story = (title: string, fields: Record<string, unknown> = {}) => ({
  action: "new_story",
  title,
  body: `${title}, in full.`,
  acceptance_criteria: [`${title} works`],
  ...fields,
});
const bug = (title: string, fields: Record<string, unknown> = {}) => ({
  action: "new_bug",
  title,
  body: `${title}, in full.`,
  steps_to_reproduce: "Open it",
  expected: "It opens",
  actual: "It does not",
  environment: "Linux",
  ...fields,
});
const planned = (title: string, fields: Record<string, unknown> = {}) => ({ title, body: `${title}, in full.`, acceptance_criteria: [`${title} works`], ...fields });
const feature = (title: string, stories: unknown[], fields: Record<string, unknown> = {}) => ({
  action: "new_feature",
  title,
  understanding: `What ${title} is for.`,
  decisions: [{ topic: "Scope", decision: "Small first" }],
  stories,
  ...fields,
});
const amend = (item: string, fields: Record<string, unknown>) => ({ action: "amend", item, why: "The person asked", ...fields });
const reorder = (item: string, fields: Record<string, unknown>) => ({ action: "reorder", item, why: "It has to wait", ...fields });
const turn = (proposals: unknown[]) => ({ message: "Here is what I would file.", proposals });

/** As the schema leaves them: what the cards' renderers are handed. */
const parsed = {
  story: (title: string, fields: Record<string, unknown> = {}) => ({ depends_on: [], touches: [], ...story(title, fields) }),
  bug: (title: string, fields: Record<string, unknown> = {}) => ({ acceptance_criteria: [], ...bug(title, fields) }),
  feature: (title: string, stories: unknown[], fields: Record<string, unknown> = {}) =>
    feature(
      title,
      stories.map((entry) => ({ depends_on: [], touches: [], ...(entry as object) })),
      fields,
    ),
  reorder: (item: string, fields: Record<string, unknown>) => ({ add_depends_on: [], remove_depends_on: [], ...reorder(item, fields) }),
};

const CASES: Case[] = [
  {
    what: "a card is the proposal at its place among its run's cards and rejections, and nothing else is a proposal",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1, { parsed: turn([amend("SHOP-1", { title: "Renamed" }), story("Refused one"), bug("Crash"), story("Behind")]) });
      r.say(1, 1, { runN: 1, kind: "note" });
      r.say(2, 1, { runN: 1 });
      r.say(3, 1, { runN: 1, kind: "rejection" });
      r.say(4, 1, { human: true, parentN: 2, kind: "note" });
      r.say(5, 1, { runN: 1 });
      r.say(6, 1, { runN: 1, at: 36 });
      // The draft a turn posts last: its slot is one past the end of the proposals.
      r.say(7, 1, { runN: 1, at: 40 });
      r.say(8, 1, { runN: 1, at: 41 });
      r.run(2, 1, turn([story("Discussed")]), "discuss");
      r.say(9, 1, { runN: 2 });
      r.run(3, 1, { message: "Both", questions: [{ question: "Which?", why: "Two ways", options: ["A", "B"] }], proposals: [story("Too soon")] });
      r.say(10, 1, { runN: 3 });
      r.say(11, 1, { runN: null });
      r.run(4, 1, "not an answer");
      r.say(12, 1, { runN: 4 });
    },
    calls: [
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(2)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(3)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(5)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(6)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(7)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(8)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(1)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(4)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(9)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(10)] },
      { fn: "proposalOfComment", args: [CHAT(1), COMMENT(11)] },
      { fn: "proposalOfComment", args: [CHAT(1), MISSING] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), MISSING] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(9)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(10)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(8)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(12)] },
      { fn: "reorderOnTheRecord", args: [CHAT(1), COMMENT(2)] },
    ],
  },
  {
    what: "a story and a bug approved are filed on the pipeline's entry step, as proposed or as the type chosen, with the added fields a person set",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.feature(2);
      r.chat(1);
      r.run(1, 1, {
        message: "Three things.",
        proposals: [
          story("Cart", { parent: "SHOP-2", depends_on: ["SHOP-1"], touches: ["src/cart.ts"], priority: 1, reviewers: [" alice ", "bob", "alice"], reference: " PROJ-7 " }),
          bug("Crash", { acceptance_criteria: ["It opens"] }),
          story("Typed", { base_branch: " release ", existing_branch: "  " }),
          story("Later"),
        ],
      });
      for (const n of [1, 2, 3, 4]) r.say(n, 1, { runN: 1 });
    },
    calls: [
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1), null, null, [{ row: 0, values: { tier: "gold", stray: 1 } }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1), null, null, [{ row: 0, values: { tier: "gold" } }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2), null, null, [{ row: 0, values: { seen_in: "1.2", tier: "gold" } }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2), null, null, [{ row: 1, values: { seen_in: "1.2" } }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2), null, null, [{ row: 0, values: { seen_in: "1.3" } }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(3), null, "case"] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(3), null, { packSlug: "developer", slug: "feature" }] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(4), null, { packSlug: "developer", slug: "bug" }, [{ row: 0, values: { seen_in: null } }]] },
    ],
  },
  {
    what: "a proposal that names no pipeline on a project with two is refused until one is chosen, and the refusal no longer says so",
    arrange: (r) => {
      r.base();
      r.hotfix();
      r.chat(1);
      r.chat(2, null);
      r.run(1, 1, turn([story("Anywhere"), story("Hot", { pipeline: "hotfix" }), story("Nowhere", { pipeline: "Nowhere" })]));
      for (const n of [1, 2, 3]) r.say(n, 1, { runN: 1 });
      r.run(2, 2, turn([story("Unhomed")]));
      r.say(4, 2, { runN: 2 });
    },
    calls: [
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1), PIPE_FIX] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(3)] },
      { fn: "applyDiscussionProposal", args: [CHAT(2), COMMENT(4), PIPE] },
    ],
  },
  {
    what: "a plan approved files its feature and stories, with the fields a person set on each row and the warning a reached rule is written despite",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1, {
        message: "A plan.",
        proposals: [
          feature("Checkout", [planned("Basket", { touches: ["src/basket.ts"] }), planned("Pay", { depends_on: [{ story: 0, wait: "reached", step: "To do" }], priority: 2 })], { reference: "CHK", reviewers: ["carol"] }),
          feature("Again", [planned("One"), planned("Two")]),
        ],
      });
      r.say(1, 1, { runN: 1 });
      r.say(2, 1, { runN: 1 });
    },
    calls: [
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1), null, null, [{ row: 1, values: { tier: "silver" } }, { row: 0, values: {} }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2), null, null, [{ row: 2, values: { tier: "silver" } }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2), null, null, [{ row: 1, values: { points: 3 } }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2)] },
    ],
  },
  {
    what: "an amendment changes the item and says what changed on its own thread, unless the item cannot be touched",
    arrange: (r) => {
      r.base();
      r.item(1, { body: null, spec: { acceptance_criteria: ["Old"], other: 1 } });
      r.item(2, { stepId: S_REVIEW });
      r.item(3, { stepId: S_DONE });
      r.item(4);
      r.running(9, 4);
      r.chat(1);
      r.run(1, 1, {
        message: "Changes.",
        proposals: [
          amend("SHOP-1", { title: "Renamed", body: "Now with a body", acceptance_criteria: ["New", "Newer"], priority: 2 }),
          amend("SHOP-2", { priority: 1 }),
          amend("SHOP-2", { title: "In review" }),
          amend("SHOP-3", { priority: 1 }),
          amend("SHOP-4", { body: "Mid-run" }),
          amend("SHOP-99", { title: "Nobody" }),
          amend("SHOP-1", { body: "" }),
        ],
      });
      for (const n of [1, 2, 3, 4, 5, 6, 7]) r.say(n, 1, { runN: 1 });
    },
    calls: [
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1), null, null, [{ row: 0, values: {} }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(3)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(4)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(5)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(6)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(7)] },
    ],
  },
  {
    what: "a reorder changes what an item waits for, judged whole, and one on the record's copy is the record's to make",
    arrange: (r) => {
      r.base();
      for (const n of [1, 2, 3, 4, 5]) r.item(n);
      r.dep(1, 2);
      r.chat(1);
      r.run(1, 1, {
        message: "Order.",
        proposals: [
          reorder("SHOP-1", { add_depends_on: ["SHOP-3"], remove_depends_on: ["SHOP-2"] }),
          reorder("SHOP-3", { add_depends_on: ["SHOP-1"] }),
          reorder("SHOP-5", { add_depends_on: ["SHOP-4"] }),
          reorder("SHOP-98", { remove_depends_on: ["SHOP-1"] }),
          story("Not a reorder"),
        ],
      });
      for (const n of [1, 2, 3, 4, 5]) r.say(n, 1, { runN: 1 });
    },
    replicaItems: [ITEM(5)],
    calls: [
      { fn: "reorderOnTheRecord", args: [CHAT(1), COMMENT(1)] },
      { fn: "reorderOnTheRecord", args: [CHAT(1), COMMENT(3)] },
      { fn: "reorderOnTheRecord", args: [CHAT(1), COMMENT(4)] },
      { fn: "reorderOnTheRecord", args: [CHAT(1), COMMENT(5)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1), null, null, [{ row: 0, values: {} }]] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(1)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(2)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(3)] },
      { fn: "applyDiscussionProposal", args: [CHAT(1), COMMENT(4)] },
    ],
  },
  {
    what: "a card's body says what approving it files, or why there is no card",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2, { stepId: S_REVIEW, priority: 1 });
      r.item(3, { stepId: S_DONE });
      r.item(4, { archivedAt: 5 });
      r.item(5, { projectId: OTHER_PROJECT, key: "OTH-5", typeId: T_OTHER_STORY });
      r.feature(6);
      r.chat(1);
      r.chat(2, null);
    },
    calls: [
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Cart", { parent: "SHOP-6", depends_on: ["SHOP-1", "SHOP-2"], priority: 2, reference: " PROJ-7 ", reviewers: ["alice", " "], base_branch: "release", existing_branch: "feat/cart" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Plain", { priority: 0, reviewers: [] })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Lost", { depends_on: ["SHOP-404"] })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Abroad", { parent: "OTH-5" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Under work", { parent: "SHOP-1" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Bad base", { base_branch: "a..b" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Bad existing", { existing_branch: "-x" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Bad reference", { reference: "has space" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.story("Bad reviewer", { reviewers: ["two people"] })] },
      { fn: "renderProposal", args: [CHAT(2), parsed.story("From an unhomed chat", { parent: "SHOP-6" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.bug("Crash", { parent: "SHOP-6", acceptance_criteria: ["Opens"], priority: 5, reviewers: ["dan"] })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.bug("Quiet")] },
      { fn: "renderProposal", args: [CHAT(1), parsed.bug("Bad", { reference: "x~y" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.bug("Orphan", { parent: "SHOP-77" })] },
      {
        fn: "renderProposal",
        args: [
          CHAT(1),
          parsed.feature("Checkout", [planned("Basket", { touches: ["src/a.ts"] }), planned("Pay", { touches: ["src/a.ts"], depends_on: [0], priority: 1 })], {
            priority: 1,
            reference: "CHK-1",
            reviewers: ["erin"],
          }),
        ],
      },
      { fn: "renderProposal", args: [CHAT(1), parsed.feature("Loop", [planned("A", { depends_on: [1] }), planned("B", { depends_on: [0] })])] },
      { fn: "renderProposal", args: [CHAT(1), parsed.feature("Labelled", [planned("A")], { reference: "a b" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.feature("Reviewed", [planned("A")], { reviewers: ["x,y"] })] },
      { fn: "renderProposal", args: [CHAT(1), amend("SHOP-1", { title: "Renamed", body: "New body", acceptance_criteria: ["A", "B"], priority: 2 })] },
      { fn: "renderProposal", args: [CHAT(1), amend("SHOP-2", { priority: 0 })] },
      { fn: "renderProposal", args: [CHAT(1), amend("SHOP-2", { body: "In review" })] },
      { fn: "renderProposal", args: [CHAT(1), amend("SHOP-3", { priority: 2 })] },
      { fn: "renderProposal", args: [CHAT(1), amend("SHOP-404", { title: "x" })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.reorder("SHOP-1", { add_depends_on: ["SHOP-2"], remove_depends_on: ["SHOP-3"] })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.reorder("SHOP-1", { remove_depends_on: ["SHOP-3"] })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.reorder("SHOP-4", { add_depends_on: ["SHOP-1"] })] },
      { fn: "renderProposal", args: [CHAT(1), parsed.reorder("SHOP-404", { add_depends_on: ["SHOP-1"] })] },
    ],
  },
  {
    what: "a card's rows and its length: what approving it would file or change, the fields its project added, and where it would land",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.feature(6);
      r.chat(1);
      r.chat(2, OTHER_PROJECT);
    },
    calls: [
      {
        fn: "summariseProposal",
        args: [
          CHAT(1),
          parsed.feature("Checkout", [planned("Basket", { touches: ["src/a.ts"] }), planned("Pay", { touches: ["src/a.ts"], depends_on: [0, { story: 7 }], priority: 1 })], {
            priority: 2,
            reference: " CHK ",
            reviewers: ["erin", "erin", "two words"],
          }),
        ],
      },
      { fn: "summariseProposal", args: [CHAT(1), parsed.feature("Plain", [planned("Only")], { reference: "  " })] },
      { fn: "summariseProposal", args: [CHAT(1), parsed.story("Cart", { parent: "SHOP-6", depends_on: ["SHOP-1", "SHOP-404"], priority: 1, reference: "R-1", reviewers: [" ann "] })] },
      { fn: "summariseProposal", args: [CHAT(1), parsed.story("Gone parent", { parent: "SHOP-405", reviewers: ["a b"] })] },
      { fn: "summariseProposal", args: [CHAT(1), parsed.bug("Crash", { acceptance_criteria: ["Opens"] })] },
      { fn: "summariseProposal", args: [CHAT(2), parsed.bug("Elsewhere")] },
      { fn: "summariseProposal", args: [CHAT(1), amend("SHOP-1", { title: "Renamed, again", body: "B", acceptance_criteria: ["A", "B"], priority: 1 })] },
      { fn: "summariseProposal", args: [CHAT(1), amend("SHOP-1", { body: "B" })] },
      { fn: "summariseProposal", args: [CHAT(1), amend("SHOP-404", { title: "T", priority: 0 })] },
      { fn: "summariseProposal", args: [CHAT(1), parsed.reorder("SHOP-1", { add_depends_on: ["SHOP-2", "SHOP-3"], remove_depends_on: ["SHOP-4"] })] },
      { fn: "summariseProposal", args: [CHAT(1), parsed.reorder("SHOP-404", { add_depends_on: ["SHOP-2"] })] },
      { fn: "describeProposal", args: [CHAT(1), parsed.feature("Checkout", [planned("Basket"), planned("Pay")])] },
      { fn: "describeProposal", args: [CHAT(1), parsed.story("Cart")] },
      { fn: "describeProposal", args: [CHAT(1), parsed.bug("Crash", { pipeline: "Nowhere" })] },
      { fn: "describeProposal", args: [CHAT(2), parsed.story("Elsewhere")] },
      { fn: "describeProposal", args: [CHAT(1), amend("SHOP-1", { title: "T" })] },
      { fn: "describeProposal", args: [CHAT(1), parsed.reorder("SHOP-1", { add_depends_on: ["SHOP-2"] })] },
      { fn: "handedOver", args: [parsed.story("Cart", { parent: "SHOP-6", pipeline: "Delivery", repository: "shop", base_branch: " main ", existing_branch: "feat/x", reference: "  ", reviewers: [], priority: 1 })] },
      { fn: "handedOver", args: [parsed.bug("Crash", { reference: " R ", depends_on: ["SHOP-1"] })] },
    ],
  },
  {
    what: "a turn's questions are posted one comment each, top level, with why on its own line",
    arrange: (r) => {
      r.base();
      r.chat(1);
      r.run(1, 1, null);
    },
    calls: [
      {
        fn: "postDiscussionQuestions",
        args: [
          CHAT(1),
          SYSTEM,
          RUN(1),
          [
            { id: "q1", question: "Which pipeline?", why: "There are two.", options: ["Delivery", "Hotfix"] },
            { id: "q2", question: "Anything else?", why: "In case.", options: [] },
          ],
        ],
      },
      { fn: "postDiscussionQuestions", args: [CHAT(1), SYSTEM, RUN(1), []] },
    ],
  },
  {
    what: "an item type's commands judge a draft, a change and a removal as the cards ask them",
    arrange: (r) => {
      r.base();
      r.types();
    },
    calls: [
      { fn: "fieldsAsWritten", args: [null, [{ name: "Customer name", kind: "string", required: true }, { name: "due-date", kind: "string", required: false }]] },
      { fn: "fieldsAsWritten", args: [T_TASK, [{ name: "due-date", kind: "string", required: false }, { name: "Tier Level", kind: "number", required: false }]] },
      { fn: "createItemTypeProblem", args: [PROJECT, { label: " Request ", plural: "Requests", fields: [] }] },
      { fn: "createItemTypeProblem", args: [PROJECT, { label: "Incident", plural: "Incidents", fields: [{ name: "Severity Level", kind: "number", required: false }] }] },
      { fn: "createItemTypeProblem", args: [PROJECT, { label: "!!", plural: "x", fields: [] }] },
      { fn: "createItemTypeProblem", args: [PROJECT, { label: "Incident", plural: " ", fields: [] }] },
      { fn: "createItemTypeProblem", args: [PROJECT, { label: "Incident", plural: "Incidents", fields: [{ name: "A b", kind: "string", required: false }, { name: "a_b", kind: "number", required: false }] }] },
      { fn: "createItemTypeProblem", args: [PROJECT, { label: "Incident", plural: "Incidents", fields: [{ name: "constructor", kind: "string", required: false }] }] },
      { fn: "createItemTypeProblem", args: [null, { label: "Request", plural: "Requests", fields: [] }] },
      { fn: "updateItemTypeProblem", args: [T_TASK, { id: T_TASK, container: true }] },
      { fn: "updateItemTypeProblem", args: [T_TASK, { id: T_TASK, actionOverrides: {} }] },
      { fn: "updateItemTypeProblem", args: [T_TASK, { id: T_TASK, fields: [{ name: "due-date", kind: "string", required: false }, { name: "tier", kind: "string", required: false }] }] },
      {
        fn: "updateItemTypeProblem",
        args: [
          T_TASK,
          {
            id: T_TASK,
            label: "Chore",
            fields: [
              { name: "due-date", kind: "string", required: false },
              { name: "points", kind: "number", required: true },
              { name: "tier", kind: "number", required: false },
            ],
          },
        ],
      },
      {
        fn: "updateItemTypeProblem",
        args: [
          T_TASK,
          {
            id: T_TASK,
            fields: [
              { name: "due-date", kind: "string", required: false },
              { name: "points", kind: "number", required: true },
              { name: "Severity", kind: "string", required: false },
            ],
          },
        ],
      },
      { fn: "updateItemTypeProblem", args: [T_TASK, { id: T_TASK, label: "  " }] },
      { fn: "updateItemTypeProblem", args: [T_LOCAL, { id: T_LOCAL, fields: [{ name: "customer", kind: "number", required: true }] }] },
      { fn: "updateItemTypeProblem", args: [T_LOCAL, { id: T_LOCAL, fields: [{ name: "Customer", kind: "string", required: true }, { name: "notes", kind: "number", required: false }], container: true }] },
      { fn: "deleteItemTypeProblem", args: [T_TASK] },
      { fn: "deleteItemTypeProblem", args: [T_FEATURE] },
      { fn: "deleteItemTypeProblem", args: [T_LOCAL] },
      { fn: "deleteItemTypeProblem", args: [T_LOCAL_EMPTY] },
    ],
  },
  {
    what: "an item-type card is refused when it is about nothing, and otherwise shows the type before and after with what the press would meet",
    arrange: (r) => {
      r.base();
      r.types();
    },
    calls: [
      { fn: "isItemTypeCard", args: [{ kind: "itemTypeDelete", itemTypeId: T_TASK }] },
      { fn: "isItemTypeCard", args: [{ kind: "jobDelete", jobId: JOB(1) }] },
      { fn: "itemTypeShape", args: [T_TASK] },
      { fn: "itemTypeShape", args: [T_LOCAL] },
      { fn: "itemTypeUpdatePayload", args: [T_TASK, { kind: "itemTypeUpdate", itemTypeId: T_TASK, label: " Task ", plural: "Chores", container: false, fields: null }] },
      {
        fn: "itemTypeUpdatePayload",
        args: [
          T_TASK,
          {
            kind: "itemTypeUpdate",
            itemTypeId: T_TASK,
            label: null,
            plural: null,
            container: true,
            fields: [
              { name: "due-date", kind: "string", required: false },
              { name: "points", kind: "number", required: true },
              { name: "Tier", kind: "string", required: false },
            ],
          },
        ],
      },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeCreate", projectId: MISSING, label: "Incident", plural: "Incidents", container: false, fields: [] }] },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeCreate", projectId: ARCHIVED_PROJECT, label: "Incident", plural: "Incidents", container: false, fields: [] }] },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeCreate", projectId: PROJECT, label: "Request", plural: "Requests", container: false, fields: [] }] },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeUpdate", itemTypeId: MISSING, label: "X", plural: null, container: null, fields: null }] },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeUpdate", itemTypeId: T_TASK, label: "Task", plural: "Tasks", container: false, fields: null }] },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeUpdate", itemTypeId: T_TASK, label: "Chore", plural: null, container: null, fields: null }] },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeDelete", itemTypeId: MISSING }] },
      { fn: "itemTypeCardRefusal", args: [{ kind: "itemTypeDelete", itemTypeId: T_TASK }] },
      { fn: "itemTypeCardDetail", args: [{ kind: "itemTypeCreate", projectId: MISSING, label: "Incident", plural: "Incidents", container: false, fields: [] }] },
      {
        fn: "itemTypeCardDetail",
        args: [{ kind: "itemTypeCreate", projectId: PROJECT, label: " Request ", plural: " Requests ", container: true, fields: [{ name: "Customer name", kind: "string", required: true }] }],
      },
      {
        fn: "itemTypeCardDetail",
        args: [
          {
            kind: "itemTypeUpdate",
            itemTypeId: T_TASK,
            label: " Chore ",
            plural: "Chores",
            container: null,
            fields: [
              { name: "due-date", kind: "string", required: false },
              { name: "points", kind: "number", required: true },
              { name: "tier", kind: "number", required: false },
            ],
          },
        ],
      },
      { fn: "itemTypeCardDetail", args: [{ kind: "itemTypeUpdate", itemTypeId: T_LOCAL, label: "Request", plural: null, container: null, fields: null }] },
      { fn: "itemTypeCardDetail", args: [{ kind: "itemTypeDelete", itemTypeId: T_LOCAL_EMPTY }] },
      { fn: "itemTypeCardDetail", args: [{ kind: "itemTypeDelete", itemTypeId: MISSING }] },
      { fn: "itemTypeCardBody", args: [{ kind: "itemTypeCreate", projectId: PROJECT, label: "Incident", plural: "Incidents", container: false, fields: [{ name: "Tags", kind: "string list", required: true }] }] },
      { fn: "itemTypeCardBody", args: [{ kind: "itemTypeCreate", projectId: PROJECT, label: "Request", plural: "Requests", container: false, fields: [] }] },
      { fn: "itemTypeCardBody", args: [{ kind: "itemTypeUpdate", itemTypeId: T_TASK, label: "Chore", plural: null, container: true, fields: null }] },
      { fn: "itemTypeCardBody", args: [{ kind: "itemTypeUpdate", itemTypeId: T_LOCAL, label: null, plural: null, container: true, fields: null }] },
      { fn: "itemTypeCardBody", args: [{ kind: "itemTypeDelete", itemTypeId: T_TASK }] },
      { fn: "itemTypeCardBody", args: [{ kind: "itemTypeDelete", itemTypeId: T_LOCAL_EMPTY }] },
      { fn: "itemTypeCardBody", args: [{ kind: "itemTypeDelete", itemTypeId: MISSING }] },
    ],
  },
  {
    what: "a job card's change is only what it would change, and a card about nothing is refused",
    arrange: (r) => {
      r.base();
      r.types();
      r.chat(1);
      r.jobs();
    },
    calls: [
      { fn: "isJobCard", args: [{ kind: "jobWebhook", jobId: JOB(3), action: "testEvent" }] },
      { fn: "isJobCard", args: [{ kind: "itemTypeDelete", itemTypeId: T_STORY }] },
      { fn: "keptJob", args: [JOB(1)] },
      { fn: "keptJob", args: [JOB(5)] },
      { fn: "keptJob", args: [JOB(6)] },
      { fn: "keptJob", args: [MISSING] },
      { fn: "runsOnOf", args: [{ runsOn: "server" }] },
      { fn: "runsOnOf", args: [{}] },
      { fn: "triggerOfCard", args: [{ kind: "manual" }] },
      { fn: "triggerOfCard", args: [{ kind: "schedule", schedule: { kind: "daily", hour: 8, minute: 0 }, timeZone: "UTC", catchUpWithinMinutes: null }] },
      { fn: "triggerOfCard", args: [{ kind: "schedule", schedule: { kind: "daily", hour: 8, minute: 0 }, timeZone: "UTC", catchUpWithinMinutes: null }, { kind: "schedule", schedule: { kind: "cron", expression: "0 * * * *" }, timeZone: "UTC", catchUpWithinMinutes: 30 }] },
      { fn: "triggerOfCard", args: [{ kind: "schedule", schedule: { kind: "daily", hour: 8, minute: 0 }, timeZone: "UTC", catchUpWithinMinutes: 0 }, { kind: "manual" }] },
      { fn: "triggerOfCard", args: [{ kind: "watch", moduleId: MODULE(1), inputs: { a: 1 }, everyMinutes: 5, waitWhileOpen: false }] },
      {
        fn: "jobUpdatePayload",
        args: [
          JOB(1),
          {
            kind: "jobUpdate",
            jobId: JOB(1),
            name: " Job 1 ",
            trigger: { kind: "manual" },
            pipelineId: PIPE,
            template: { body: null, title: "Weekly", type: "developer:story" },
            budgetPerOccurrenceCents: 250,
            maxItemsPerHour: 3,
            runsOn: "server",
            workspaceId: WORKSPACE,
          },
        ],
      },
      {
        fn: "jobUpdatePayload",
        args: [
          JOB(1),
          {
            kind: "jobUpdate",
            jobId: JOB(1),
            name: "Renamed",
            trigger: null,
            pipelineId: PIPE_FIX,
            template: { type: "developer:bug", title: "Weekly", body: "Now" },
            budgetPerOccurrenceCents: "none",
            maxItemsPerHour: "none",
            runsOn: "device",
            workspaceId: "none",
          },
        ],
      },
      { fn: "jobUpdatePayload", args: [JOB(1), { kind: "jobUpdate", jobId: JOB(1), name: null, trigger: { kind: "webhook", mapping: { title: null, body: null, eventKey: null, spec: {} } }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobUpdatePayload", args: [JOB(3), { kind: "jobUpdate", jobId: JOB(3), name: null, trigger: { kind: "manual" }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobUpdatePayload", args: [JOB(3), { kind: "jobUpdate", jobId: JOB(3), name: null, trigger: { kind: "webhook", mapping: { title: "/subject", body: null, eventKey: "/id", spec: {} } }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobUpdatePayload", args: [JOB(3), { kind: "jobUpdate", jobId: JOB(3), name: null, trigger: { kind: "webhook", mapping: { spec: { customer: "/who" }, eventKey: "/id", body: null, title: "/title" } }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobUpdatePayload", args: [JOB(2), { kind: "jobUpdate", jobId: JOB(2), name: null, trigger: { kind: "schedule", schedule: { kind: "weekly", weekday: 1, hour: 9, minute: 30 }, timeZone: "Europe/Berlin", catchUpWithinMinutes: null }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobCreate", projectId: MISSING, name: "New", trigger: { kind: "manual" }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobCreate", projectId: ARCHIVED_PROJECT, name: "New", trigger: { kind: "manual" }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobCreate", projectId: PROJECT, name: "New", trigger: { kind: "manual" }, pipelineId: MISSING, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobCreate", projectId: PROJECT, name: "New", trigger: { kind: "manual" }, pipelineId: PIPE_OLD, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobCreate", projectId: PROJECT, name: "New", trigger: { kind: "watch", moduleId: MODULE(2), inputs: {}, everyMinutes: 5, waitWhileOpen: false }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobCreate", projectId: PROJECT, name: "New", trigger: { kind: "watch", moduleId: MODULE(1), inputs: {}, everyMinutes: 5, waitWhileOpen: false }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobDelete", jobId: JOB(5) }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobDelete", jobId: JOB(6) }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobDelete", jobId: JOB(1) }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobWebhook", jobId: JOB(1), action: "regenerateSecret" }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobWebhook", jobId: JOB(3), action: "regenerateSecret" }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobUpdate", jobId: JOB(1), name: null, trigger: null, pipelineId: MISSING, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobUpdate", jobId: JOB(4), name: null, trigger: { kind: "watch", moduleId: MODULE(3), inputs: {}, everyMinutes: 5, waitWhileOpen: false }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobUpdate", jobId: JOB(4), name: null, trigger: { kind: "watch", moduleId: MODULE(4), inputs: {}, everyMinutes: 5, waitWhileOpen: false }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobUpdate", jobId: JOB(3), name: null, trigger: { kind: "manual" }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobUpdate", jobId: JOB(1), name: "Job 1", trigger: null, pipelineId: null, template: null, budgetPerOccurrenceCents: 250, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
      { fn: "jobCardRefusal", args: [{ kind: "jobUpdate", jobId: JOB(1), name: null, trigger: null, pipelineId: null, template: null, budgetPerOccurrenceCents: 300, maxItemsPerHour: null, runsOn: null, workspaceId: null }] },
    ],
  },
  {
    what: "a job card shows the job in words, line by line, and what pressing it made, and says it in prose",
    arrange: (r) => {
      r.base();
      r.types();
      r.chat(1);
      r.jobs();
    },
    calls: [
      { fn: "createdJobSaid", args: [{ id: JOB(1), name: "Job 1" }, null] },
      { fn: "createdJobSaid", args: [{ id: JOB(1), name: "Job 1" }, "It is paused until you resume it."] },
      { fn: "createdJobSaid", args: [{ id: JOB(1), name: "Job 1" }, ""] },
      { fn: "filedItemSaid", args: [{ id: ITEM(1), key: "SHOP-1" }] },
      { fn: "jobCardDetail", args: [{ kind: "jobCreate", projectId: MISSING, name: "New", trigger: { kind: "manual" }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }, null] },
      {
        fn: "jobCardDetail",
        args: [
          { kind: "jobCreate", projectId: PROJECT, name: " New ", trigger: { kind: "watch", moduleId: MODULE(1), inputs: { repo: "shop", deep: { a: [1, "x"] } }, everyMinutes: 1, waitWhileOpen: true }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: "B" }, budgetPerOccurrenceCents: 1234, maxItemsPerHour: 2, runsOn: null, workspaceId: WORKSPACE },
          { done: true, said: `Created the job “Job 1” (job ${JOB(1)}). It is paused.` },
        ],
      },
      { fn: "jobCardDetail", args: [{ kind: "jobCreate", projectId: PROJECT, name: "New", trigger: { kind: "watch", moduleId: MISSING, inputs: {}, everyMinutes: 5, waitWhileOpen: false }, pipelineId: MISSING, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: "server", workspaceId: MISSING }, { done: true, said: `Created the job (job ${JOB(5)}).` }] },
      { fn: "jobCardDetail", args: [{ kind: "jobCreate", projectId: PROJECT, name: "New", trigger: { kind: "schedule", schedule: { kind: "daily", hour: 6, minute: 5 }, timeZone: "UTC", catchUpWithinMinutes: 1 }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: 0, maxItemsPerHour: null, runsOn: null, workspaceId: null }, { done: false, said: `Created the job (job ${JOB(1)}).` }] },
      { fn: "jobCardDetail", args: [{ kind: "jobDelete", jobId: JOB(1) }, null] },
      { fn: "jobCardDetail", args: [{ kind: "jobDelete", jobId: JOB(3) }, null] },
      { fn: "jobCardDetail", args: [{ kind: "jobDelete", jobId: JOB(7) }, null] },
      { fn: "jobCardDetail", args: [{ kind: "jobDelete", jobId: JOB(5) }, null] },
      { fn: "jobCardDetail", args: [{ kind: "jobWebhook", jobId: JOB(3), action: "regenerateSecret" }, { done: true, said: `It filed SHOP-1 (item ${ITEM(1)}).` }] },
      { fn: "jobCardDetail", args: [{ kind: "jobWebhook", jobId: JOB(3), action: "testEvent" }, { done: true, said: `It filed SHOP-1 (item ${ITEM(1)}).` }] },
      { fn: "jobCardDetail", args: [{ kind: "jobWebhook", jobId: JOB(3), action: "testEvent" }, { done: true, said: `It filed nothing (item ${MISSING}).` }] },
      { fn: "jobCardDetail", args: [{ kind: "jobWebhook", jobId: JOB(1), action: "testEvent" }, null] },
      {
        fn: "jobCardDetail",
        args: [
          { kind: "jobUpdate", jobId: JOB(2), name: "Sweeper", trigger: { kind: "schedule", schedule: { kind: "daily", hour: 7, minute: 0 }, timeZone: "UTC", catchUpWithinMinutes: null }, pipelineId: PIPE_OLD, template: null, budgetPerOccurrenceCents: 99, maxItemsPerHour: 4, runsOn: "server", workspaceId: WORKSPACE },
          null,
        ],
      },
      { fn: "jobCardDetail", args: [{ kind: "jobUpdate", jobId: JOB(4), name: null, trigger: { kind: "watch", moduleId: MODULE(1), inputs: {}, everyMinutes: 1, waitWhileOpen: false }, pipelineId: PIPE, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }, null] },
      { fn: "jobCardDetail", args: [{ kind: "jobUpdate", jobId: JOB(3), name: null, trigger: { kind: "webhook", mapping: { title: null, body: "/text", eventKey: null, spec: { a: "/a", b: "/b" } } }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }, null] },
      { fn: "jobCardDetail", args: [{ kind: "jobUpdate", jobId: JOB(3), name: null, trigger: { kind: "manual" }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }, null] },
      { fn: "jobCardDetail", args: [{ kind: "jobUpdate", jobId: JOB(1), name: "Job 1", trigger: null, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null, workspaceId: null }, null] },
      { fn: "jobCardBody", args: [{ kind: "jobCreate", projectId: PROJECT, name: "New", trigger: { kind: "manual" }, pipelineId: PIPE, template: { type: "developer:story", title: "T", body: null }, budgetPerOccurrenceCents: 50, maxItemsPerHour: null, runsOn: "server", workspaceId: null }] },
      { fn: "jobCardBody", args: [{ kind: "jobUpdate", jobId: JOB(1), name: "Renamed", trigger: null, pipelineId: null, template: null, budgetPerOccurrenceCents: "none", maxItemsPerHour: null, runsOn: null, workspaceId: "none" }] },
      { fn: "jobCardBody", args: [{ kind: "jobDelete", jobId: JOB(1) }] },
      { fn: "jobCardBody", args: [{ kind: "jobDelete", jobId: JOB(4) }] },
      { fn: "jobCardBody", args: [{ kind: "jobWebhook", jobId: JOB(3), action: "regenerateSecret" }] },
      { fn: "jobCardBody", args: [{ kind: "jobWebhook", jobId: JOB(3), action: "testEvent" }] },
      { fn: "jobCardBody", args: [{ kind: "jobDelete", jobId: MISSING }] },
    ],
  },
];

const DISCUSSION_FUNCTIONS = [
  "proposalOfComment",
  "applyDiscussionProposal",
  "reorderOnTheRecord",
  "handedOver",
  "renderProposal",
  "summariseProposal",
  "describeProposal",
  "postDiscussionQuestions",
  "isItemTypeCard",
  "itemTypeShape",
  "itemTypeUpdatePayload",
  "itemTypeCardRefusal",
  "itemTypeCardDetail",
  "itemTypeCardBody",
  "createItemTypeProblem",
  "updateItemTypeProblem",
  "deleteItemTypeProblem",
  "fieldsAsWritten",
  "isJobCard",
  "keptJob",
  "runsOnOf",
  "triggerOfCard",
  "jobUpdatePayload",
  "jobCardRefusal",
  "jobCardDetail",
  "jobCardBody",
  "createdJobSaid",
  "filedItemSaid",
];

function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  const item = (itemId: string): Item => {
    const found = getItem(db, itemId as Uuid);
    if (found === undefined) throw new Error(`no item ${itemId}`);
    return found;
  };
  const itemType = (typeId: string) => {
    const found = getItemType(db, typeId as Uuid);
    if (found === undefined) throw new Error(`no item type ${typeId}`);
    return found;
  };
  return {
    proposalOfComment: (chatId: string, commentId: string) => proposalOfComment(db, item(chatId), commentId as Uuid),
    applyDiscussionProposal: (chatId: string, commentId: string, pipelineId?: string | null, chosenType?: never, addedValues?: never) =>
      applyDiscussionProposal(db, item(chatId), commentId as Uuid, pipelineId ?? null, chosenType ?? undefined, addedValues ?? []),
    reorderOnTheRecord: (chatId: string, commentId: string) => reorderOnTheRecord(db, item(chatId), commentId as Uuid),
    handedOver: (proposal: never) => handedOver(proposal),
    renderProposal: (chatId: string, proposal: never) => renderProposal(db, item(chatId), proposal),
    summariseProposal: (chatId: string, proposal: never) => summariseProposal(db, item(chatId), proposal),
    describeProposal: (chatId: string, proposal: never) => describeProposal(db, item(chatId), proposal),
    postDiscussionQuestions: (chatId: string, agentId: string, runId: string, questions: never) => postDiscussionQuestions(db, item(chatId), agentId as Uuid, runId as Uuid, questions),
    isItemTypeCard: (card: never) => isItemTypeCard(card),
    itemTypeShape: (typeId: string) => itemTypeShape(itemType(typeId)),
    itemTypeUpdatePayload: (typeId: string, card: never) => itemTypeUpdatePayload(itemType(typeId), card),
    itemTypeCardRefusal: (card: never) => itemTypeCardRefusal(db, card),
    itemTypeCardDetail: (card: never) => itemTypeCardDetail(db, card),
    itemTypeCardBody: (card: never) => itemTypeCardBody(db, card),
    createItemTypeProblem: (scope: Uuid | null, draft: never) => createItemTypeProblem(db, scope, draft),
    updateItemTypeProblem: (typeId: string, input: never) => updateItemTypeProblem(db, itemType(typeId), input),
    deleteItemTypeProblem: (typeId: string) => deleteItemTypeProblem(db, itemType(typeId)),
    fieldsAsWritten: (typeId: string | null, fields: never) => fieldsAsWritten(typeId === null ? null : itemType(typeId), fields),
    isJobCard: (card: never) => isJobCard(card),
    keptJob: (jobId: string) => keptJob(db, jobId),
    runsOnOf: (job: never) => runsOnOf(job),
    triggerOfCard: (trigger: never, standing?: never) => triggerOfCard(trigger, standing ?? null),
    jobUpdatePayload: (jobId: string, card: never) => {
      const job = getJob(db, jobId as Uuid);
      if (job === undefined) throw new Error(`no job ${jobId}`);
      return jobUpdatePayload(job, card);
    },
    jobCardRefusal: (card: JobCard) => jobCardRefusal(db, card),
    jobCardDetail: (card: JobCard, outcome: never) => jobCardDetail(db, card, outcome),
    jobCardBody: (card: JobCard) => jobCardBody(db, card),
    createdJobSaid: (job: { id: string; name: string }, notice: string | null) => createdJobSaid(job, notice),
    filedItemSaid: (filed: { id: string; key: string }) => filedItemSaid(filed),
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

/**
 * `applyDiscussionProposal`'s own transaction, written down as two questions — that one only: the
 * transactions the doors it calls open (`createItem`, `postComment`, `applyNewFeature`'s, a
 * dependency change's) are theirs. Told apart by the frame that opened it.
 */
function recordApplyTransaction(target: Db, recording: () => boolean): () => void {
  const original = target.transaction.bind(target);
  const begin = askedOf("transaction", () => undefined);
  const end = askedOf("transaction.end", (_how: string) => undefined);
  const replaced = ((work: Parameters<Db["transaction"]>[0], config?: Parameters<Db["transaction"]>[1]) => {
    const opener = new Error().stack?.split("\n")[2] ?? "";
    if (!recording() || !/\bapplyDiscussionProposal\b/.test(opener)) return original(work, config);
    begin();
    try {
      const done = original(work, config);
      end("committed");
      return done;
    } catch (error) {
      end("rolledBack");
      throw error;
    }
  }) as Db["transaction"];
  (target as { transaction: Db["transaction"] }).transaction = replaced;
  return () => {
    (target as { transaction: Db["transaction"] }).transaction = original;
  };
}

function record(target: Db, recordedCase: Case): unknown {
  target.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) target.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(target));
  target.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(target, TABLES);
  const replicas = new Set(recordedCase.replicaItems ?? []);

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  let recording = false;
  const stops = [
    onCommentPosted(target, (posted, context) => heard.fired.push({ bus: "commentPosted", comment: posted, context })),
    onCommentPinned(target, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(target, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(target, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(target, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(target, new Set(), (effect) => heard.effects.push(effect)),
    onPush("messages:changed", (payload) => heard.pushes.push({ channel: "messages:changed", payload })),
    onPush("config:changed", (payload) => heard.pushes.push({ channel: "config:changed", payload })),
    recordApplyTransaction(target, () => recording),
    ...(replicas.size > 0 ? [markReplica(target, (itemId?: Uuid) => itemId !== undefined && replicas.has(itemId))] : []),
  ];

  const table = functions(target);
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
      const recorded: Recorded = { fn: call.fn, args, now: NOW, asked: [], fired: [], effects: [], pushes: [] };
      beginRecording(target, {});
      recording = true;
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      } finally {
        recording = false;
        recorded.asked = endRecording();
      }
      recorded.fired = heard.fired;
      recorded.effects = heard.effects;
      recorded.pushes = heard.pushes;
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    for (const stop of stops) stop();
  }
  const steady = steadied(calls, tables, snapshot(target, TABLES));
  return {
    what: recordedCase.what,
    ...(replicas.size > 0 ? { replicaItems: [...replicas] } : {}),
    tables,
    calls: steady.calls,
    after: steady.after,
  };
}

it("records what the rest of discussion.ts does, as apps/shell's roles must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function this recording ports is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...DISCUSSION_FUNCTIONS].sort());
  expect(Object.keys(functions(handle.db)).sort()).toEqual([...DISCUSSION_FUNCTIONS].sort());
  holdTo("ported-roles-discussion.json", { functions: DISCUSSION_FUNCTIONS, tables: TABLES, cases });
});
