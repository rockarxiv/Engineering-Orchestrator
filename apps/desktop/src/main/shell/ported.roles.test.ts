import { LOCAL_PERSON_ID, specIssues, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { markReplica } from "../db/recordRole.js";
import { getComment, getItem, getRun } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { onPush } from "../ipc/push.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { answersInThread, answersSinceLastAsk, answerToLastAsk, newestAnswerToLastAsk } from "../roles/answers.js";
import { postClarificationNote } from "../roles/clarification.js";
import { postClarificationQuestions, unansweredQuestions } from "../roles/clarificationQuestions.js";
import { conversationTurnOptions } from "../roles/conversationSteps.js";
import { postImplementHandoff } from "../roles/handoff.js";
import { awaitsTheStep, interpretationsOn, pendingInterpretation, postInterpretation, type PendingInterpretation } from "../roles/interpretation.js";
import { refuseIfUntouchable, type ItemChange } from "../roles/itemGuards.js";
import { postMentionReply } from "../roles/mentionReply.js";
import { promptHash } from "../roles/prompts.js";
import { featureIsDone, featureProgress } from "../roles/featureLifecycle.js";
import { postIntakeSummary } from "../roles/intake.js";
import { asksForDependencyChange, gateStepName, judgeGate, waitableSteps } from "../roles/itemDependencies.js";
import { adminToolOf, pipelineReadToolOf } from "../roles/pipelineRead.js";
import { isProposal, latestProposal, postRefineProposal } from "../roles/proposal.js";
import { packMeaningInForce } from "../registry.js";
import { postReviewFeedback } from "../roles/reviewVerdict.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W7c, roles (rust/CORE.md, "W7 is developed in four dark sub-steps"): the synchronous functions
 * of `roles/` the supervisor and the core call, recorded function by function, for
 * rust/eo-core/src/core/roles.
 *
 * Recorded as W7a's store is (`ported.store.test.ts`): each case arranges rows in an in-memory
 * database with fixed ids and times, calls one function after another with the clock stopped,
 * and records for each call its arguments, what it returned or threw, what it announced on the
 * write buses (whole, and as `observeShellEffects` spells the link's effect for it) and what it
 * pushed; and, once the case is over, every row of every table the functions read or touch.
 * apps/shell's `tests/ported/roles.rs` replays each case through the Rust roles and must arrive
 * at the same, byte for byte in every stored column.
 *
 * The functions take an `Item` or a `Run` the caller read; a call here names the item (and the
 * run) by id, and both sides read it with `getItem` (`getRun`) just before the call. A state of
 * sets (`interpretationsOn`) is written as arrays in the order each set was added to.
 *
 * Ids the functions mint are renamed in order of first appearance, inside strings too.
 */

const NOW = 1_760_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const WORKSPACE = id(0x81);
const TYPE = id(0x71);
const TYPE_CRITERIA = id(0x72);
const TYPE_BROKEN = id(0x73);
const TYPE_FEATURE = id(0x74);
const TYPE_EPIC = id(0x75);
const TYPE_BUG = id(0x76);
const TYPE_BUG_TOO = id(0x77);
const TYPE_TASK = id(0x78);
const PIPE = id(0x51);
const V1 = id(0x5a);
const V2 = id(0x5b);
const S_TODO = id(0x61);
const S_CHECK = id(0x62);
const S_MODULE = id(0x63);
const S_REVIEW = id(0x64);
const S_DONE = id(0x65);
const S_HUMAN = id(0x66);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const BUILDER = id(0xe1);
const SYSTEM = id(0xe2);
const SYSTEM_OFF = id(0xe3);
const REVIEWER = id(0xe4);
const ADMIN_HELPER = id(0xe5);
const MISSING = id(0xfff);

/** Every table the roles read or write, the store's writes among them. */
const TABLES = [
  "app_settings",
  "people",
  "groups",
  "group_members",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "items",
  "item_extensions",
  "transitions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "jira_attachment_links",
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
  /** `isReplica` answers yes for every item (organisation mode, EO-324). */
  replica?: boolean;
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
  fired: unknown[];
  effects: unknown[];
  pushes: unknown[];
}

type Rows = ReturnType<typeof rows>;

/** A criteria field on a type's spec shape (`x-eo-criteria`), under a name of its own. */
const CRITERIA_SHAPE = {
  type: "object",
  properties: {
    done_when: { type: "array", items: { type: "string" }, title: "Done when", "x-eo-criteria": true },
    notes: { type: "string" },
  },
  required: [],
};

/** A container's shape: a goal it must have, a tier from a list, and sizes. */
const FEATURE_SHAPE = {
  type: "object",
  properties: {
    goal: { type: "string", title: "Goal" },
    tier: { type: "string", enum: ["gold", "silver"] },
    sizes: { type: "array", items: { type: "number" } },
  },
  required: ["goal"],
};

/** A leaf's shape with one field of each kind. */
const LEAF_SHAPE = {
  type: "object",
  properties: {
    done_when: { type: "array", items: { type: "string" }, "x-eo-criteria": true },
    notes: { type: "string" },
    points: { type: "number" },
    urgent: { type: "boolean", default: false },
    touches: { type: "array", items: { type: "string" } },
  },
  required: ["notes"],
};

function rows(db: Db) {
  const json = (value: unknown): string | null => (value === null ? null : JSON.stringify(value));
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', NULL, 1, 1)`);
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`,
      );
      for (const [typeId, slug, shape, container, pack, createdAt] of [
        [TYPE, "story", [], 0, "developer", 1],
        [TYPE_CRITERIA, "case", CRITERIA_SHAPE, 0, "developer", 2],
        [TYPE_BROKEN, "odd", { type: "object", properties: "nope" }, 0, "developer", 2],
        [TYPE_FEATURE, "feature", FEATURE_SHAPE, 1, "developer", 3],
        [TYPE_EPIC, "epic", {}, 1, "developer", 0],
        [TYPE_BUG, "bug", [], 0, "developer", 4],
        [TYPE_BUG_TOO, "bug", [], 0, "support", 4],
      ] as const) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${PROJECT}, ${pack}, ${slug}, ${slug}, ${`${slug}s`}, ${container}, ${JSON.stringify(shape)}, '{}', ${createdAt})`,
        );
      }
    },
    /** A leaf type with one field of each kind. */
    leafType(): void {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE_TASK}, ${PROJECT}, 'developer', 'task', 'Task', 'Tasks', 0, ${JSON.stringify(LEAF_SHAPE)}, '{}', 5)`,
      );
    },
    /** A step the pipeline has removed but still holds a row for. */
    retiredStep(): void {
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, retired_version) VALUES (${id(0x6f)}, ${PIPE}, 9, 'Retired', 'agent', 1)`);
    },
    allTerminal(): void {
      db.run(sql`UPDATE pipeline_steps SET is_terminal = 1`);
    },
    parent(children: number[], parentN: number): void {
      for (const n of children) db.run(sql`UPDATE items SET parent_id = ${ITEM(parentN)} WHERE id = ${ITEM(n)}`);
    },
    agent(agentId: string, name: string, role: string, fields: { enabled?: boolean; archivedAt?: number | null; config?: unknown } = {}): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${agentId}, ${name}, ${role}, 'test', 'm', 'x', ${JSON.stringify(fields.config ?? {})}, ${fields.enabled === false ? 0 : 1}, 0, ${fields.archivedAt ?? null})`,
      );
    },
    /** The agents most cases have: a builder, two system agents (one off) and a reviewer. */
    agents(): void {
      this.agent(BUILDER, "Builder", "implementer");
      this.agent(SYSTEM_OFF, "Old system", "system", { enabled: false });
      this.agent(SYSTEM, "System", "system", { config: { allowedTools: ["mcp__eo_admin"] } });
      this.agent(REVIEWER, "Reviewer", "reviewer");
      this.agent(ADMIN_HELPER, "Helper", "helper", { config: { allowedTools: ["eo_admin__pipeline_save", 3] } });
    },
    /** One pipeline, a builtin step and a module step among its steps, and an older version where the check was a module. */
    pipeline(): void {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, current_version_id) VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1, ${V2})`);
      const step = (stepId: string, position: number, name: string, type: string, entryAction: string | null, terminal = false): void => {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${entryAction}, ${terminal ? 1 : 0})`,
        );
      };
      step(S_TODO, 0, "To do", "agent", "implement");
      step(S_CHECK, 1, "Check branch", "builtin", "check-branch");
      step(S_MODULE, 2, "Ask a person", "module", "mod-ask");
      step(S_REVIEW, 3, "Review", "agent", "review");
      step(S_HUMAN, 4, "Sign off", "user", null);
      step(S_DONE, 5, "Done", "user", null, true);
      const snapshot = (stepId: string, position: number, name: string, type: string, entryAction: string | null, terminal = false) => ({
        id: stepId,
        pipelineId: PIPE,
        position,
        name,
        type,
        agentId: null,
        entryAction,
        instructionsSummary: null,
        planMode: false,
        isTerminal: terminal,
        ownerPersonId: null,
        ownerGroupId: null,
      });
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
            VALUES (${V1}, ${PIPE}, 1, ${JSON.stringify([
              snapshot(S_TODO, 0, "To do", "agent", "implement"),
              snapshot(S_CHECK, 1, "Old check", "module", "check-branch"),
              snapshot(S_REVIEW, 3, "Old review", "builtin", "review"),
              snapshot(S_HUMAN, 4, "Old sign off", "user", null, true),
            ])}, '[]', NULL, 1, '[]')`,
      );
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules) VALUES (${V2}, ${PIPE}, 2, '[]', '[]', NULL, 2, '[]')`);
    },
    item(
      n: number,
      fields: { stepId?: string | null; versionId?: string | null; typeId?: string; spec?: unknown; archivedAt?: number | null; trialAt?: number | null; workspaceId?: string | null } = {},
    ): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, workspace_id, spec, pipeline_id, step_id, pipeline_version_id, archived_at, trial_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${fields.typeId ?? TYPE}, ${`Item ${n}`}, 'Body', ${PROJECT}, ${fields.workspaceId ?? null},
                    ${json(fields.spec === undefined ? {} : fields.spec)}, ${PIPE}, ${fields.stepId === undefined ? S_TODO : fields.stepId}, ${fields.versionId === undefined ? V2 : fields.versionId},
                    ${fields.archivedAt ?? null}, ${fields.trialAt ?? null}, 20, 20)`,
      );
    },
    /** An item Jira mirrors: a key, sync on, and a workspace. */
    jira(n: number): void {
      db.run(sql`UPDATE items SET workspace_id = ${WORKSPACE} WHERE id = ${ITEM(n)}`);
      db.run(
        sql`INSERT INTO item_extensions (item_id, extension, data, updated_at)
            VALUES (${ITEM(n)}, 'jira', ${JSON.stringify({ key: `SHOP-${n}`, id: "10001", sync: true, pullPending: false })}, 20)`,
      );
    },
    comment(
      n: number,
      itemN: number,
      fields: { kind?: string; authorType?: string; authorId?: string | null; parentId?: string | null; body?: string; runId?: string | null; options?: unknown; createdAt?: number } = {},
    ): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${fields.authorType ?? "human"}, ${fields.authorId === undefined ? (fields.authorType === undefined || fields.authorType === "human" ? LOCAL_PERSON_ID : null) : fields.authorId},
                    ${fields.runId ?? null}, ${fields.parentId ?? null}, ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "note"},
                    ${fields.options === undefined ? null : json(fields.options)}, '[]', 0, NULL, ${fields.createdAt ?? 100 + n})`,
      );
    },
    /** EO asking, as a guard does when it parks an item. */
    ask(n: number, itemN: number, options?: unknown): void {
      this.comment(n, itemN, { authorType: "engine", authorId: null, kind: "escalation", body: "Which way?", ...(options === undefined ? {} : { options }) });
    },
    mention(commentN: number, targetType: string, targetId: string | null): void {
      db.run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by, settled_at) VALUES (${COMMENT(commentN)}, ${targetType}, ${targetId}, 'open', NULL, NULL)`);
    },
    jiraLink(commentN: number): void {
      db.run(sql`INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (${COMMENT(commentN)}, '10042')`);
    },
    run(
      n: number,
      itemN: number,
      fields: { action?: string; agentId?: string | null; status?: string; result?: unknown; initiationId?: string | null; stepId?: string | null } = {},
    ): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, initiation_id, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${fields.agentId === undefined ? BUILDER : fields.agentId}, ${fields.action ?? "implement"}, ${fields.stepId === undefined ? S_TODO : fields.stepId},
                    ${fields.status ?? "succeeded"}, ${fields.result === undefined ? null : json(fields.result)}, ${fields.initiationId ?? null}, -1, 50)`,
      );
    },
    verdict(runN: number, seq: number, payload: unknown, ts = 200): void {
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, ${seq}, ${ts}, 'review_verdict', ${JSON.stringify(payload)})`);
    },
    /** The rows almost every case starts from. */
    standard(): void {
      this.base();
      this.agents();
      this.pipeline();
    },
  };
}

/** A person replying under nothing, a while after the ask. */
const reply = (body: string) => ({ body });
const answered = (answer: string, note?: string) => ({ status: "answered", answer, ...(note === undefined ? {} : { note }) });
const handoff = { branch: "eo/shop-1", summary: "Did it", files_changed: ["a.ts"], tests_run: true, handoff: "Changed the cart. Ask @Reviewer about totals." };
const STAND_IN_NOTE = "_On your behalf, trial: the assistant answered this in your place while testing a draft pipeline. You were not asked._";

const CASES: Case[] = [
  // ── answers ───────────────────────────────────────────────────────
  {
    what: "a thread where EO has asked nothing has no answers since its last ask, and its replies are answers in the thread",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.comment(1, 1, reply("Hello"));
      r.comment(2, 1, { authorType: "agent", authorId: SYSTEM, parentId: COMMENT(1), body: "Read as hello" });
      r.comment(3, 1, { authorType: "agent", authorId: BUILDER, parentId: COMMENT(1), body: "Not the system agent" });
    },
    calls: [
      { fn: "answersSinceLastAsk", args: [ITEM(1)] },
      { fn: "newestAnswerToLastAsk", args: [ITEM(1)] },
      { fn: "answerToLastAsk", args: [ITEM(1)] },
      { fn: "answersInThread", args: [ITEM(1)] },
    ],
  },
  {
    what: "a reply after the last ask matches an option once unwrapped and lowered, and what came before the ask or from Jira does not count",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.comment(1, 1, reply("Keep it"));
      r.ask(2, 1, ["Old question"]);
      r.comment(3, 1, reply("too early"));
      r.ask(4, 1, ["Send it back", "Keep it", { label: "Open", action: "open" }]);
      r.comment(5, 1, reply("  `send it back`. "));
      r.comment(6, 1, reply("From Jira"));
      r.jiraLink(6);
    },
    calls: [
      { fn: "answersSinceLastAsk", args: [ITEM(1)] },
      { fn: "newestAnswerToLastAsk", args: [ITEM(1)] },
      { fn: "answerToLastAsk", args: [ITEM(1)] },
      { fn: "answersInThread", args: [ITEM(1)] },
    ],
  },
  {
    what: "a reply matching no option is returned as said, and the system agent's reading filed under it is the newest answer",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.ask(1, 1, ["Yes", "No"]);
      r.comment(2, 1, reply("Only on Tuesdays"));
      r.comment(3, 1, { authorType: "agent", authorId: SYSTEM, parentId: COMMENT(2), kind: "decision", body: "yes" });
      r.comment(4, 1, { authorType: "agent", authorId: SYSTEM, parentId: COMMENT(1), body: "Under the ask, not a reply" });
      r.comment(5, 1, { authorType: "agent", authorId: SYSTEM_OFF, parentId: COMMENT(2), body: "A second system agent's reading" });
    },
    calls: [
      { fn: "answersSinceLastAsk", args: [ITEM(1)] },
      { fn: "newestAnswerToLastAsk", args: [ITEM(1)] },
      { fn: "answerToLastAsk", args: [ITEM(1)] },
    ],
  },
  {
    what: "an ask nobody has answered, and an ask with no options",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.comment(1, 1, reply("Before"));
      r.ask(2, 1);
      r.item(2);
      r.ask(3, 2);
      r.comment(4, 2, reply("whatever"));
    },
    calls: [
      { fn: "newestAnswerToLastAsk", args: [ITEM(1)] },
      { fn: "answersSinceLastAsk", args: [ITEM(1)] },
      { fn: "newestAnswerToLastAsk", args: [ITEM(2)] },
      { fn: "answerToLastAsk", args: [MISSING] },
    ],
  },
  {
    what: "on a trial item a stand-in's reply answers as the person's would, its note cut off; on another item it does not",
    arrange: (r) => {
      r.standard();
      r.item(1, { trialAt: 5 });
      r.ask(1, 1, ["Approve", "Reject"]);
      r.comment(2, 1, { authorType: "agent", authorId: SYSTEM, body: `Approve.\n\n${STAND_IN_NOTE}` });
      r.comment(3, 1, { authorType: "agent", authorId: ADMIN_HELPER, runId: null, kind: "output", body: `Reject\n\n${STAND_IN_NOTE}` });
      r.item(2);
      r.ask(4, 2, ["Approve", "Reject"]);
      r.comment(5, 2, { authorType: "agent", authorId: SYSTEM, body: `Approve.\n\n${STAND_IN_NOTE}` });
    },
    calls: [
      { fn: "answersSinceLastAsk", args: [ITEM(1)] },
      { fn: "newestAnswerToLastAsk", args: [ITEM(1)] },
      { fn: "answersInThread", args: [ITEM(1)] },
      { fn: "newestAnswerToLastAsk", args: [ITEM(2)] },
    ],
  },
  {
    what: "a stand-in's reply made by a run, or without EO's note, is not one",
    arrange: (r) => {
      r.standard();
      r.item(1, { trialAt: 5 });
      r.run(1, 1, { agentId: SYSTEM, action: "assist" });
      r.ask(1, 1, ["Approve"]);
      r.comment(2, 1, { authorType: "agent", authorId: SYSTEM, runId: RUN(1), body: `Approve\n\n${STAND_IN_NOTE}` });
      r.comment(3, 1, { authorType: "agent", authorId: ADMIN_HELPER, body: "Approve" });
      r.comment(4, 1, { authorType: "agent", authorId: ADMIN_HELPER, body: `approve!\n\n${STAND_IN_NOTE}` });
    },
    calls: [
      { fn: "answersSinceLastAsk", args: [ITEM(1)] },
      { fn: "newestAnswerToLastAsk", args: [ITEM(1)] },
    ],
  },

  // ── the posters ───────────────────────────────────────────────────
  {
    what: "the implementer's handoff is a note, its body's mentions resolved; an unreadable answer posts nothing",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.run(1, 1, { status: "running" });
    },
    calls: [
      { fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), handoff] },
      { fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), { ...handoff, handoff: "" }] },
      { fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), { branch: "b", summary: "s", handoff: "Minimal" }] },
      { fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), { ...handoff, tests_run: "yes" }] },
      { fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), { ...handoff, replies: [{ comment_id: "c1", reply: "Fixed" }], memoryUsed: ["m1"] }] },
      { fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), { ...handoff, memoryUsed: null }] },
      { fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), null] },
    ],
  },
  {
    what: "a handoff on an item Jira mirrors queues the comment, and on a replica it does not",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.jira(1);
      r.run(1, 1);
    },
    calls: [{ fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), handoff] }],
  },
  {
    what: "on a replica a handoff queues nothing for Jira",
    replica: true,
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.jira(1);
      r.run(1, 1);
    },
    calls: [{ fn: "postImplementHandoff", args: [ITEM(1), BUILDER, RUN(1), handoff] }],
  },
  {
    what: "the clarify note says the work is ready as written; anything but ready: true posts nothing",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.run(1, 1, { action: "clarify" });
    },
    calls: [
      { fn: "postClarificationNote", args: [ITEM(1), BUILDER, RUN(1), { ready: true, understanding: "A cart that keeps its total." }] },
      { fn: "postClarificationNote", args: [ITEM(1), BUILDER, RUN(1), { ready: false, understanding: "x" }] },
      { fn: "postClarificationNote", args: [ITEM(1), BUILDER, RUN(1), { ready: true, understanding: "" }] },
      { fn: "postClarificationNote", args: [ITEM(1), BUILDER, RUN(1), ["ready"]] },
    ],
  },
  {
    what: "a reply to a mention closes the mentions of that agent, and an unreadable one still posts",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.comment(1, 1, reply("@Builder can you rebase?"));
      r.mention(1, "agent", BUILDER);
      r.comment(2, 1, reply("@Reviewer and you?"));
      r.mention(2, "agent", REVIEWER);
      r.run(1, 1, { action: "respond", initiationId: COMMENT(1) });
    },
    calls: [
      { fn: "postMentionReply", args: [ITEM(1), BUILDER, RUN(1), { message: "Rebased. @Reviewer will see it." }] },
      { fn: "postMentionReply", args: [ITEM(1), REVIEWER, RUN(1), { message: "" }] },
      { fn: "postMentionReply", args: [ITEM(1), REVIEWER, RUN(1), "just text"] },
    ],
  },
  {
    what: "an agent's questions are one question comment each, mentioning the person, with their options where they have any",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.run(1, 1, { status: "running" });
    },
    calls: [
      {
        fn: "postClarificationQuestions",
        args: [
          ITEM(1),
          BUILDER,
          RUN(1),
          {
            status: "clarification_required",
            questions: [
              { question: "Which currency?", why: "The total depends on it.", options: ["EUR", "USD"] },
              { question: "Round half up?", why: "Banks differ.", options: [] },
            ],
          },
        ],
      },
      { fn: "unansweredQuestions", args: [ITEM(1)] },
    ],
  },
  {
    what: "a question is answered by a person's reply under it, or a stand-in's on a trial, and by nothing else",
    arrange: (r) => {
      r.standard();
      r.item(1, { trialAt: 9 });
      r.comment(1, 1, { authorType: "agent", authorId: BUILDER, kind: "question", body: "One?" });
      r.comment(2, 1, { authorType: "agent", authorId: BUILDER, kind: "question", body: "Two?" });
      r.comment(3, 1, { authorType: "agent", authorId: BUILDER, kind: "question", body: "Three?" });
      r.comment(4, 1, { authorType: "agent", authorId: BUILDER, kind: "question", body: "Four?" });
      r.comment(5, 1, { authorType: "engine", authorId: null, kind: "question", body: "EO's own" });
      r.comment(6, 1, { parentId: COMMENT(1), body: "Yes" });
      r.comment(7, 1, { authorType: "agent", authorId: REVIEWER, parentId: COMMENT(2), body: "An agent's" });
      r.comment(8, 1, { authorType: "agent", authorId: SYSTEM, parentId: COMMENT(3), body: `Yes\n\n${STAND_IN_NOTE}` });
      r.comment(9, 1, reply("Not under any"));
      r.item(2);
      r.comment(10, 2, { authorType: "agent", authorId: BUILDER, kind: "question", body: "Five?" });
      r.comment(11, 2, { authorType: "agent", authorId: SYSTEM, parentId: COMMENT(10), body: `Yes\n\n${STAND_IN_NOTE}` });
    },
    calls: [
      { fn: "unansweredQuestions", args: [ITEM(1)] },
      { fn: "unansweredQuestions", args: [ITEM(2)] },
      { fn: "unansweredQuestions", args: [MISSING] },
    ],
  },

  // ── interpretation ────────────────────────────────────────────────
  {
    what: "a person's free-text reply to a parked builtin step is due a reading by the first dispatchable system agent",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_CHECK });
      r.run(1, 1, { agentId: null, action: "check-branch", stepId: S_CHECK, status: "succeeded" });
      r.run(2, 1, { agentId: BUILDER, action: "check-branch", stepId: S_CHECK });
      r.run(3, 1, { agentId: null, action: "other", stepId: S_CHECK });
      r.ask(1, 1, ["Retry", "Skip"]);
      r.comment(2, 1, reply("Use main instead"));
    },
    calls: [
      { fn: "pendingInterpretation", args: [ITEM(1), RUN(1), true] },
      { fn: "pendingInterpretation", args: [ITEM(1), RUN(1), false] },
      { fn: "pendingInterpretation", args: [ITEM(1), RUN(2), true] },
      { fn: "pendingInterpretation", args: [ITEM(1), RUN(3), true] },
    ],
  },
  {
    what: "no reading is due for a matched reply, an agent's newest answer, a reply already read, or an agent step",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_MODULE });
      r.run(1, 1, { agentId: null, action: "mod-ask", stepId: S_MODULE });
      r.ask(1, 1, ["Retry", "Skip"]);
      r.comment(2, 1, reply("skip."));
      r.item(2, { stepId: S_MODULE });
      r.run(2, 2, { agentId: null, action: "mod-ask", stepId: S_MODULE });
      r.ask(3, 2, ["Retry"]);
      r.comment(4, 2, reply("Later"));
      r.run(3, 2, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(4), status: "running" });
      r.item(3, { stepId: S_TODO });
      r.run(4, 3, { agentId: null, action: "implement" });
      r.ask(5, 3);
      r.comment(6, 3, reply("Hm"));
      r.item(4, { stepId: S_MODULE, trialAt: 3 });
      r.run(5, 4, { agentId: null, action: "mod-ask", stepId: S_MODULE });
      r.ask(7, 4, ["Retry"]);
      r.comment(8, 4, { authorType: "agent", authorId: SYSTEM, body: `Not now\n\n${STAND_IN_NOTE}` });
      r.item(5, { stepId: null });
      r.run(6, 5, { agentId: null, action: "mod-ask", stepId: null });
    },
    calls: [
      { fn: "pendingInterpretation", args: [ITEM(1), RUN(1), true] },
      { fn: "pendingInterpretation", args: [ITEM(2), RUN(2), true] },
      { fn: "pendingInterpretation", args: [ITEM(3), RUN(4), true] },
      { fn: "pendingInterpretation", args: [ITEM(4), RUN(5), true] },
      { fn: "pendingInterpretation", args: [ITEM(5), RUN(6), true] },
    ],
  },
  {
    what: "an item on an older version reads its step as that version defines it",
    arrange: (r) => {
      r.standard();
      // Review is an agent's step now; the item's own v1 made it a builtin, which a reading wakes.
      r.item(1, { stepId: S_REVIEW, versionId: V1 });
      r.run(1, 1, { agentId: null, action: "review", stepId: S_REVIEW });
      r.ask(1, 1, ["Retry"]);
      r.comment(2, 1, reply("Do something else"));
      r.item(2, { stepId: S_REVIEW });
      r.run(2, 2, { agentId: null, action: "review", stepId: S_REVIEW });
      r.ask(3, 2, ["Retry"]);
      r.comment(4, 2, reply("Do something else"));
      // Sign off was the end of v1; it is not the end now. A step v1 lacks is the live row's.
      r.item(3, { stepId: S_HUMAN, versionId: V1 });
      r.item(4, { stepId: S_MODULE, versionId: V1 });
      r.item(5, { stepId: S_HUMAN, versionId: MISSING });
    },
    calls: [
      { fn: "pendingInterpretation", args: [ITEM(1), RUN(1), true] },
      { fn: "pendingInterpretation", args: [ITEM(2), RUN(2), true] },
      { fn: "refuseIfUntouchable", args: [ITEM(1), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(3), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(4), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(5), "content"] },
    ],
  },
  {
    what: "with no dispatchable system agent no reading is due",
    arrange: (r) => {
      r.base();
      r.agent(BUILDER, "Builder", "implementer");
      r.agent(SYSTEM_OFF, "Old system", "system", { archivedAt: 4 });
      r.agent(SYSTEM, "System", "system", { enabled: false });
      r.pipeline();
      r.item(1, { stepId: S_CHECK });
      r.run(1, 1, { agentId: null, action: "check-branch", stepId: S_CHECK });
      r.ask(1, 1, ["Retry"]);
      r.comment(2, 1, reply("Do something else"));
    },
    calls: [{ fn: "pendingInterpretation", args: [ITEM(1), RUN(1), true] }],
  },
  {
    what: "the readings on an item: which replies were read, which runs resume the step, and the stand-ins",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_CHECK, trialAt: 7 });
      r.run(1, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(1), result: answered("Retry") });
      r.run(2, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(2), result: { parsed: { status: "acted", summary: "Did it", retry: false } } });
      r.run(3, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(3), result: { status: "acted", summary: "Did it", retry: true } });
      r.run(4, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(4), result: { status: "unusable", problem: "No" } });
      r.run(5, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(5), status: "failed", result: answered("x") });
      r.run(6, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(6), result: { status: "answered" } });
      r.run(7, 1, { agentId: SYSTEM, action: "interpret", initiationId: null, result: answered("y") });
      r.run(8, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(1), result: answered("again") });
      r.run(9, 1, { agentId: BUILDER, action: "implement", result: answered("not an interpret run") });
      r.run(10, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(9), result: [answered("an array")] });
      r.item(2);
    },
    calls: [
      { fn: "interpretationsOn", args: [ITEM(1)] },
      { fn: "interpretationsOn", args: [ITEM(2)] },
    ],
  },
  {
    what: "a reading whose stored result is not an object throws as `in` does",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.run(1, 1, { agentId: SYSTEM, action: "interpret", result: "plain text" });
    },
    calls: [{ fn: "interpretationsOn", args: [ITEM(1)] }],
  },
  {
    what: "which comments wake a parked step",
    arrange: (r) => {
      r.standard();
    },
    calls: [
      { fn: "awaitsTheStep", args: [{ id: COMMENT(1), kind: "note", authorType: "human", authorId: LOCAL_PERSON_ID, runId: null, body: "x" }, { read: [], resuming: [] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(1), kind: "note", authorType: "human", authorId: LOCAL_PERSON_ID, runId: null, body: "x" }, { read: [COMMENT(1)], resuming: [] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(1), kind: "note", authorType: "human", authorId: LOCAL_PERSON_ID, runId: null, body: "x" }, { read: [], resuming: [] }, { commentId: COMMENT(1), agentId: SYSTEM }] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(1), kind: "output", authorType: "human", authorId: LOCAL_PERSON_ID, runId: null, body: "x" }, { read: [], resuming: [] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(2), kind: "decision", authorType: "agent", authorId: SYSTEM, runId: RUN(1), body: "x" }, { read: [], resuming: [RUN(1)] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(2), kind: "decision", authorType: "agent", authorId: SYSTEM, runId: RUN(2), body: "x" }, { read: [], resuming: [RUN(1)] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(2), kind: "note", authorType: "agent", authorId: SYSTEM, runId: null, body: "x" }, { read: [], resuming: [] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(3), kind: "note", authorType: "agent", authorId: SYSTEM, runId: null, body: `ok\n\n${STAND_IN_NOTE}` }, { read: [], resuming: [], standIns: [SYSTEM] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(3), kind: "note", authorType: "agent", authorId: SYSTEM, runId: null, body: `ok\n\n${STAND_IN_NOTE}` }, { read: [], resuming: [] }, null] },
      { fn: "awaitsTheStep", args: [{ id: COMMENT(4), kind: "note", authorType: "engine", authorId: null, runId: null, body: "x" }, { read: [], resuming: [] }, null] },
    ],
  },
  {
    what: "a reading that answered is filed under the reply it read, with its note under that; an empty note is not posted",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_CHECK });
      r.ask(1, 1, ["Retry", "Skip"]);
      r.comment(2, 1, reply("Go again but on main"));
      r.run(1, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(2), status: "running" });
      r.run(2, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(1), status: "running" });
      r.run(3, 1, { agentId: SYSTEM, action: "interpret", initiationId: null, status: "running" });
    },
    calls: [
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(1), answered("Retry", "I took 'on main' as the base branch. @Builder")] },
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(2), answered("Skip", "   ")] },
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(3), answered("Retry")] },
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, MISSING, answered("Retry")] },
    ],
  },
  {
    what: "a reading with no person's reply to file under is filed at the top",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_CHECK });
      r.ask(1, 1, ["Retry"]);
      r.comment(2, 1, { authorType: "agent", authorId: BUILDER, body: "An agent spoke" });
      r.comment(3, 2, reply("On another item"));
      r.item(2);
      r.run(1, 1, { agentId: SYSTEM, action: "interpret", initiationId: COMMENT(3), status: "running" });
    },
    calls: [{ fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(1), answered("Retry")] }],
  },
  {
    what: "a reading that acted says whether the step runs again, by the step's name; an unusable or unreadable one escalates",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_CHECK });
      r.item(2, { stepId: null });
      r.run(1, 1, { agentId: SYSTEM, action: "interpret", status: "running" });
      r.run(2, 2, { agentId: SYSTEM, action: "interpret", status: "running" });
    },
    calls: [
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(1), { status: "acted", summary: "Rebased onto main.", retry: true }] },
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(1), { status: "acted", summary: "Closed the PR.", retry: false }] },
      { fn: "postInterpretation", args: [ITEM(2), SYSTEM, RUN(2), { status: "acted", summary: "Nothing to run.", retry: true }] },
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(1), { status: "unusable", problem: "It names no branch. @Builder" }] },
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(1), { status: "answered", answer: "x", note: null }] },
      { fn: "postInterpretation", args: [ITEM(1), SYSTEM, RUN(1), { status: "acted", summary: "s" }] },
    ],
  },

  // ── the review verdict ────────────────────────────────────────────
  {
    what: "an approval posts its feedback, records its verdict, and reports a census with no rejection yet",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_REVIEW });
      r.run(1, 1, { agentId: REVIEWER, action: "review", stepId: S_REVIEW, status: "running" });
    },
    calls: [{ fn: "postReviewFeedback", args: [ITEM(1), REVIEWER, RUN(1), { verdict: "approve", feedback: "Looks right." }] }],
  },
  {
    what: "a rejection lists its blocking issues and how much of the declared criteria it examined, then a later approval reports the census",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_REVIEW, typeId: TYPE_CRITERIA, spec: { done_when: ["Totals add up", "  ", "Refunds work", 7, "Tax shown"], acceptance_criteria: ["ignored"] } });
      r.item(2, { stepId: S_REVIEW });
      r.run(1, 1, { agentId: REVIEWER, action: "review", stepId: S_REVIEW, status: "running" });
      r.run(2, 1, { agentId: REVIEWER, action: "review", stepId: S_REVIEW, status: "running" });
      r.run(3, 2, { agentId: REVIEWER, action: "review", stepId: S_REVIEW });
      // An earlier census on another item: eight rejections' worth, one of them unreadable.
      r.verdict(3, 1, { verdict: "reject", blockingIssues: 1, declaredCriteria: 2, met: 1, notMet: 1, notAssessed: 0, notReported: 0, unexamined: 0 }, 100);
      r.verdict(3, 2, { verdict: "reject", blockingIssues: 2, declaredCriteria: 0 }, 101);
      r.verdict(3, 3, { verdict: "maybe" }, 102);
      r.verdict(3, 4, ["reject"], 103);
      r.verdict(3, 5, { verdict: "reject", blockingIssues: "3", declaredCriteria: 4, unexamined: 2 }, 104);
    },
    calls: [
      {
        fn: "postReviewFeedback",
        args: [
          ITEM(1),
          REVIEWER,
          RUN(1),
          {
            verdict: "reject",
            feedback: "Two problems.",
            criteria_coverage: [
              { criterion: "Totals add up", result: "met" },
              { criterion: "refunds work", result: "not_met", note: "Refund of a refund double-counts." },
              { criterion: "Speed", result: "not_assessed", note: "Out of scope here." },
            ],
            blocking_issues: ["Refund double-counts", "No test for tax"],
          },
        ],
      },
      { fn: "postReviewFeedback", args: [ITEM(1), REVIEWER, RUN(2), { verdict: "approve", feedback: "Fixed.", pull_request_body: "PR" }] },
    ],
  },
  {
    what: "a rejection on an item declaring no criteria reports what it covered anyway, and one needing input is a rejection without coverage",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_REVIEW, spec: { acceptance_criteria: [] } });
      r.item(2, { stepId: S_REVIEW, typeId: TYPE_BROKEN, spec: { acceptance_criteria: ["Works"] } });
      r.item(3, { stepId: S_REVIEW, typeId: MISSING, spec: { acceptance_criteria: ["Works"] } });
      r.run(1, 1, { agentId: REVIEWER, action: "review", status: "running" });
      r.run(2, 2, { agentId: REVIEWER, action: "review", status: "running" });
      r.run(3, 3, { agentId: REVIEWER, action: "review", status: "running" });
    },
    calls: [
      { fn: "postReviewFeedback", args: [ITEM(1), REVIEWER, RUN(1), { verdict: "reject", feedback: "", criteria_coverage: [{ criterion: "Fast", result: "met" }], blocking_issues: ["Slow path"] }] },
      { fn: "postReviewFeedback", args: [ITEM(2), REVIEWER, RUN(2), { verdict: "needs_user_input", feedback: "Which tax rules?" }] },
      { fn: "postReviewFeedback", args: [ITEM(2), REVIEWER, RUN(2), { verdict: "reject", feedback: "No.", criteria_coverage: [], blocking_issues: ["Broken"] }] },
      { fn: "postReviewFeedback", args: [ITEM(1), REVIEWER, RUN(1), { verdict: "approve", feedback: "Fine now." }] },
    ],
  },
  {
    what: "a census over several items, where every criterion was examined on some rejections",
    arrange: (r) => {
      r.standard();
      for (const n of [1, 2, 3]) r.item(n, { stepId: S_REVIEW, spec: { acceptance_criteria: ["A", "B"] } });
      r.run(1, 1, { agentId: REVIEWER, action: "review" });
      r.run(2, 2, { agentId: REVIEWER, action: "review" });
      r.run(3, 3, { agentId: REVIEWER, action: "review", status: "running" });
      r.verdict(1, 1, { verdict: "reject", blockingIssues: 1, declaredCriteria: 2, met: 2, unexamined: 0 }, 100);
      r.verdict(2, 1, { verdict: "reject", blockingIssues: 1, declaredCriteria: 2, met: 1, notReported: 1, unexamined: 1 }, 101);
      r.verdict(1, 2, { verdict: "reject", blockingIssues: 3, declaredCriteria: 2, met: 2, unexamined: 0 }, 102);
      r.verdict(1, 3, { verdict: "approve", blockingIssues: 0, declaredCriteria: 2 }, 103);
      r.verdict(2, 2, { verdict: "needs_user_input" }, 104);
      r.verdict(3, 1, { verdict: "reject", blockingIssues: 1, declaredCriteria: 2, met: 2, unexamined: 0 }, 105);
      r.verdict(3, 2, { verdict: "reject", blockingIssues: 1, declaredCriteria: 2, met: 2, unexamined: 0 }, 106);
      r.verdict(3, 3, { verdict: "reject", blockingIssues: 1, declaredCriteria: 2, met: 2, unexamined: 0 }, 107);
      r.verdict(3, 4, { verdict: "reject", blockingIssues: 1, declaredCriteria: 0, unexamined: 0 }, 108);
    },
    calls: [{ fn: "postReviewFeedback", args: [ITEM(3), REVIEWER, RUN(3), { verdict: "approve", feedback: "Done." }] }],
  },
  {
    what: "a verdict on a run that does not exist fails its event, after posting its feedback",
    arrange: (r) => {
      r.standard();
      r.item(1, { stepId: S_REVIEW });
    },
    calls: [{ fn: "postReviewFeedback", args: [ITEM(1), REVIEWER, MISSING, { verdict: "needs_user_input", feedback: "?" }] }],
  },

  // ── the guards ────────────────────────────────────────────────────
  {
    what: "what an item's content change is refused for, and when a priority change is not",
    arrange: (r) => {
      r.standard();
      r.item(1, { archivedAt: 30 });
      r.item(2, { stepId: S_DONE });
      r.item(3);
      r.run(1, 3, { status: "running" });
      r.item(4, { stepId: S_REVIEW });
      r.item(5, { stepId: S_HUMAN });
      r.item(6, { stepId: null });
      r.item(7, { stepId: MISSING });
      r.item(8);
      r.run(2, 8, { status: "queued" });
      r.run(3, 8, { status: "failed" });
    },
    calls: [
      { fn: "refuseIfUntouchable", args: [ITEM(1), "priority"] },
      { fn: "refuseIfUntouchable", args: [ITEM(2), "missing-criteria"] },
      { fn: "refuseIfUntouchable", args: [ITEM(3), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(3), "priority"] },
      { fn: "refuseIfUntouchable", args: [ITEM(4), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(4), "missing-criteria"] },
      { fn: "refuseIfUntouchable", args: [ITEM(5), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(6), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(7), "content"] },
      { fn: "refuseIfUntouchable", args: [ITEM(8), "content"] },
    ],
  },

  // ── intake ────────────────────────────────────────────────────────
  {
    what: "intake on a container pins its understanding and decisions, and writes the spec its answer settles",
    arrange: (r) => {
      r.standard();
      r.item(1, { spec: { kept: "yes", goal: "old" } });
      r.run(1, 1, { action: "intake", status: "running" });
      r.item(2, { spec: null });
      r.run(2, 2, { action: "intake", status: "running" });
    },
    calls: [
      {
        fn: "postIntakeSummary",
        args: [ITEM(1), BUILDER, RUN(1), { type: "feature", ready: true, understanding: "A cart.", decisions: [{ topic: "Currency", decision: "EUR only" }, { topic: "Tax", decision: "Shown @Reviewer" }], goal: "Ship it", tier: "gold", extra: 1 }],
      },
      { fn: "postIntakeSummary", args: [ITEM(2), BUILDER, RUN(2), { type: "epic", ready: true, understanding: "Big.", goal: "not on an epic" }] },
    ],
  },
  {
    what: "intake whose answer does not fit what the project's type is, or names no type here, leaves the item alone and says so",
    arrange: (r) => {
      r.standard();
      r.item(1);
      r.run(1, 1, { action: "intake", status: "running" });
    },
    calls: [
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "feature", ready: true, title: "One item", body: "b" }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "feature", ready: true, understanding: "U", decisions: [{ topic: "", decision: "d" }] }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "story", ready: true, understanding: "U" }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "saga", ready: true, title: "t", body: "b" }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "bug", ready: true, title: "t", body: "b" }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "story", ready: false, title: "t", body: "b" }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "", ready: true }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), "story"] },
    ],
  },
  {
    what: "intake on a container whose settled spec its type refuses writes nothing and lists Ajv's issues",
    arrange: (r) => {
      r.standard();
      r.item(1, { spec: { tier: "bronze", sizes: [1, "two", 3] } });
      r.run(1, 1, { action: "intake", status: "running" });
    },
    calls: [{ fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "feature", ready: true, understanding: "U" }] }],
  },
  {
    what: "intake classifying a leaf writes its type and spec and proposes it, field by field",
    arrange: (r) => {
      r.standard();
      r.leafType();
      r.item(1, { spec: { touches: ["src/a.ts"], previous: true } });
      r.run(1, 1, { action: "intake", status: "running" });
      r.item(2, { spec: { touches: ["x"] } });
      r.run(2, 2, { action: "intake", status: "running" });
    },
    calls: [
      {
        fn: "postIntakeSummary",
        args: [ITEM(1), BUILDER, RUN(1), { type: "task", ready: true, title: "Fix the total", body: "It is wrong.", done_when: ["Adds up", " ", 4, "Rounds"], notes: "Mind the tax", points: 3, urgent: true }],
      },
      { fn: "postIntakeSummary", args: [ITEM(2), BUILDER, RUN(2), { type: "task", ready: true, title: "Only notes", body: "", notes: "  ", points: 0, done_when: [] }] },
    ],
  },
  {
    what: "intake classifying a leaf its type refuses leaves the classification alone",
    arrange: (r) => {
      r.standard();
      r.leafType();
      r.item(1);
      r.run(1, 1, { action: "intake", status: "running" });
    },
    calls: [
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "task", ready: true, title: "T", body: "B", done_when: ["ok", 2], points: "three" }] },
      { fn: "postIntakeSummary", args: [ITEM(1), BUILDER, RUN(1), { type: "task", ready: true, title: "", body: "B", notes: "n" }] },
    ],
  },
  {
    what: "a spec shape's issues, in Ajv's order and words",
    arrange: (r) => {
      r.base();
    },
    calls: [
      { fn: "specIssues", args: [FEATURE_SHAPE, { goal: 3, tier: 7, sizes: "many" }] },
      { fn: "specIssues", args: [FEATURE_SHAPE, { goal: "g", tier: "gold", sizes: [1, 2.5] }] },
      { fn: "specIssues", args: [FEATURE_SHAPE, null] },
      { fn: "specIssues", args: [LEAF_SHAPE, { notes: null, urgent: "yes", touches: [1], done_when: [["a"]] }] },
      { fn: "specIssues", args: [{ type: "object", properties: { n: { type: "integer" }, x: { type: "null" }, o: { type: "object", properties: { a: { type: "string" } }, required: ["b"] } }, required: [] }, { n: 1.5, x: 0, o: { a: 1 } }] },
      { fn: "specIssues", args: [{ type: "object", properties: {}, required: [] }, { touches: [1] }] },
      { fn: "specIssues", args: [{ type: "object", properties: { touches: { type: "string" } }, required: ["touches"] }, { touches: [1] }] },
    ],
  },

  // ── refine proposals ──────────────────────────────────────────────
  {
    what: "a plan becomes a proposal item by item, with its dependencies, the ones its touches imply, and each item's fields",
    arrange: (r) => {
      r.standard();
      r.leafType();
      r.item(1, { typeId: TYPE_FEATURE });
      r.run(1, 1, { action: "refine", status: "running" });
    },
    calls: [
      {
        fn: "postRefineProposal",
        args: [
          ITEM(1),
          BUILDER,
          RUN(1),
          {
            children: [
              { title: "Model", body: "The schema.", touches: ["src/db/"] },
              { type: "task", title: "API", body: "Endpoints.", depends_on: [0], touches: ["src/db/schema.ts"], notes: "  REST  ", points: 5, urgent: false, done_when: ["Lists", "", 3] },
              { title: "UI", depends_on: [{ story: 1, wait: "reached", step: "Review" }, { story: 0, wait: "none" }, { story: 1, wait: "reached" }] },
              { type: "story", title: "Docs", body: "Words.", depends_on: [{ story: 2, wait: "finished" }], repository: "shop" },
            ],
          },
        ],
      },
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), { stories: [{ title: "Only one", body: "" }] }] },
    ],
  },
  {
    what: "a plan EO cannot read, partly or at all, or whose dependencies loop, is a rejection saying why",
    arrange: (r) => {
      r.standard();
      r.item(1, { typeId: TYPE_FEATURE });
      r.run(1, 1, { action: "refine", status: "running" });
    },
    calls: [
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), { children: [{ title: "Fine" }, { body: "no title" }, { title: "Bad deps", depends_on: [-1] }] }] },
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), { children: [] }] },
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), { plan: "prose" }] },
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), null] },
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), { children: [{ title: "A", depends_on: [1] }, { title: "B", depends_on: [2] }, { title: "C", depends_on: [0] }] }] },
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), { children: [{ title: "A", touches: ["x.ts"], depends_on: [1] }, { title: "B", touches: ["x.ts"] }] }] },
      { fn: "postRefineProposal", args: [ITEM(1), BUILDER, RUN(1), { children: [{ title: "Self", depends_on: [0] }, { title: "Out of range", depends_on: [7] }] }] },
    ],
  },
  {
    what: "which comments are a refine proposal, and the newest of them",
    arrange: (r) => {
      r.standard();
      r.item(1, { typeId: TYPE_FEATURE });
      r.run(1, 1, { action: "refine" });
      r.run(2, 1, { action: "refine", agentId: MISSING });
      r.run(3, 1, { action: "implement" });
      r.run(4, 1, { action: "refine", agentId: null });
      r.comment(1, 1, { authorType: "agent", authorId: BUILDER, kind: "decision", runId: RUN(1), body: "Plan A", createdAt: 300 });
      r.comment(2, 1, { authorType: "agent", authorId: BUILDER, kind: "decision", runId: RUN(2), body: "Plan B", createdAt: 300 });
      r.comment(3, 1, { authorType: "agent", authorId: BUILDER, kind: "decision", runId: RUN(3), body: "Not refine", createdAt: 400 });
      r.comment(4, 1, { authorType: "agent", authorId: BUILDER, kind: "note", runId: RUN(1), body: "A note", createdAt: 500 });
      r.comment(5, 1, { authorType: "agent", authorId: BUILDER, kind: "decision", runId: null, body: "No run", createdAt: 500 });
      r.comment(6, 1, { authorType: "agent", authorId: BUILDER, kind: "decision", runId: MISSING, body: "Gone run", createdAt: 500 });
      r.comment(7, 1, { authorType: "agent", authorId: BUILDER, kind: "decision", runId: RUN(4), body: "Builtin", createdAt: 200 });
      r.item(2, { typeId: TYPE_FEATURE });
    },
    calls: [
      { fn: "isProposal", args: [COMMENT(1)] },
      { fn: "isProposal", args: [COMMENT(2)] },
      { fn: "isProposal", args: [COMMENT(3)] },
      { fn: "isProposal", args: [COMMENT(4)] },
      { fn: "isProposal", args: [COMMENT(5)] },
      { fn: "isProposal", args: [COMMENT(6)] },
      { fn: "isProposal", args: [COMMENT(7)] },
      { fn: "latestProposal", args: [ITEM(1)] },
      { fn: "latestProposal", args: [ITEM(2)] },
    ],
  },

  // ── a feature's progress ──────────────────────────────────────────
  {
    what: "a feature's progress counts its live children on a finishing step, each by its own version",
    arrange: (r) => {
      r.standard();
      r.item(1, { typeId: TYPE_FEATURE });
      r.item(2, { stepId: S_DONE });
      r.item(3, { stepId: S_HUMAN, versionId: V1 });
      r.item(4, { stepId: S_TODO });
      r.item(5, { stepId: S_DONE, archivedAt: 9 });
      r.item(6, { stepId: null });
      r.item(7, { stepId: S_DONE, versionId: V1 });
      r.item(8, { stepId: S_DONE, typeId: MISSING });
      r.item(9, { typeId: TYPE_FEATURE });
      r.item(10, { typeId: TYPE_FEATURE });
      r.item(11, { stepId: S_DONE });
      r.parent([2, 3, 4, 5, 6, 7, 8], 1);
      r.parent([11], 10);
    },
    calls: [
      { fn: "featureProgress", args: [ITEM(1)] },
      { fn: "featureProgress", args: [ITEM(9)] },
      { fn: "featureProgress", args: [ITEM(10)] },
      { fn: "featureIsDone", args: [{ done: 3, total: 3 }] },
      { fn: "featureIsDone", args: [{ done: 0, total: 0 }] },
      { fn: "featureIsDone", args: [{ done: 1, total: 3 }] },
      { fn: "pipelineReadToolOf", args: ["mcp__eo_admin__pipeline_get"] },
      { fn: "pipelineReadToolOf", args: ["eo_admin/view_current"] },
      { fn: "pipelineReadToolOf", args: ["Read"] },
      { fn: "adminToolOf", args: ["mcp__eo_admin__pipeline_save"] },
      { fn: "adminToolOf", args: ["mcp__eo__ticket_get"] },
    ],
  },

  // ── dependency gates ──────────────────────────────────────────────
  {
    what: "a gate is held to the dependency's pipeline: a step it can reach by id or name, never where it finishes",
    arrange: (r) => {
      r.standard();
      r.retiredStep();
    },
    calls: [
      { fn: "asksForDependencyChange", args: [{ add: [], remove: [] }] },
      { fn: "asksForDependencyChange", args: [{ add: [], remove: ["SHOP-1"] }] },
      { fn: "asksForDependencyChange", args: [{ update: ["SHOP-2"] }] },
      { fn: "asksForDependencyChange", args: [{}] },
      { fn: "gateStepName", args: [{ wait: "reached", waitStepId: S_REVIEW }] },
      { fn: "gateStepName", args: [{ wait: "reached", waitStepId: MISSING }] },
      { fn: "gateStepName", args: [{ wait: "reached", waitStepId: null }] },
      { fn: "gateStepName", args: [{ wait: "finished", waitStepId: S_REVIEW }] },
      { fn: "waitableSteps", args: [PIPE] },
      { fn: "waitableSteps", args: [null] },
      { fn: "waitableSteps", args: [MISSING] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "finished", step: null }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "none", step: null }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "none", step: "Review" }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "reached", step: "  review " }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "reached", step: S_MODULE }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "reached", step: "Sign off" }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "reached", step: "Done" }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "reached", step: "Nowhere" }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "reached", step: null }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: PIPE }, { wait: "reached", step: "Retired" }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: null }, { wait: "reached", step: "Review" }] },
      { fn: "judgeGate", args: [{ label: "SHOP-2", pipelineId: MISSING }, { wait: "reached", step: "Review" }] },
    ],
  },
  {
    what: "a pipeline whose every step is where it finishes has nothing to reach",
    arrange: (r) => {
      r.base();
      r.pipeline();
      r.allTerminal();
    },
    calls: [
      { fn: "judgeGate", args: [{ label: "SHOP-9", pipelineId: PIPE }, { wait: "reached", step: "" }] },
      { fn: "waitableSteps", args: [PIPE] },
    ],
  },

  // ── prompts and conversation steps ───────────────────────────────
  {
    what: "a prompt's hash is of its trimmed text, and a chat's turn options come from its step's settings",
    arrange: (r) => {
      r.base();
    },
    calls: [
      { fn: "promptHash", args: ["You are the reviewer."] },
      { fn: "promptHash", args: ["\n  You are the reviewer.\t "] },
      { fn: "promptHash", args: [""] },
      { fn: "promptHash", args: ["Ünïcode — ✓ 🚀"] },
      { fn: "conversationTurnOptions", args: [{ stepId: "assist", spec: { assist: { model: "m", reasoningEffort: "high", showReasoning: false, suggestReplies: true } } }] },
      { fn: "conversationTurnOptions", args: [{ stepId: "assist", spec: { assist: { model: "", suggestReplies: false } } }] },
      { fn: "conversationTurnOptions", args: [{ stepId: "scenario", spec: { scenario: ["not", "an", "object"] } }] },
      { fn: "conversationTurnOptions", args: [{ stepId: "scenario", spec: null }] },
      { fn: "conversationTurnOptions", args: [{ stepId: "implement", spec: { assist: { model: "m" } } }] },
      { fn: "conversationTurnOptions", args: [{ stepId: null }] },
    ],
  },
];

/** Every function the roles port, each of which some case calls. */
const ROLE_FUNCTIONS = [
  "answersSinceLastAsk",
  "answersInThread",
  "newestAnswerToLastAsk",
  "answerToLastAsk",
  "postImplementHandoff",
  "postClarificationNote",
  "postMentionReply",
  "postClarificationQuestions",
  "unansweredQuestions",
  "pendingInterpretation",
  "interpretationsOn",
  "awaitsTheStep",
  "postInterpretation",
  "postReviewFeedback",
  "refuseIfUntouchable",
  "promptHash",
  "conversationTurnOptions",
  "postIntakeSummary",
  "specIssues",
  "postRefineProposal",
  "isProposal",
  "latestProposal",
  "featureProgress",
  "featureIsDone",
  "pipelineReadToolOf",
  "adminToolOf",
  "asksForDependencyChange",
  "gateStepName",
  "waitableSteps",
  "judgeGate",
];

/** The functions that ask the folded registry whether the pack's meaning holds (`packMeaningInForce`). */
const ASKS_THE_REGISTRY = new Set(["isProposal", "latestProposal"]);

/**
 * `packMeaningInForce(db, item, role, "refine")` for every item an agent ran on, as the registry
 * answers it: the table the replay answers the same question from, appended to the call's
 * arguments (as W7b's recordings materialise a callback's answers).
 */
function meanings(db: Db): [string, string, string, boolean][] {
  const table: [string, string, string, boolean][] = [];
  const pairs = db.all<{ item_id: string; role: string }>(
    sql`SELECT DISTINCT runs.item_id, agents.role FROM runs INNER JOIN agents ON agents.id = runs.agent_id ORDER BY runs.item_id, agents.role`,
  );
  for (const pair of pairs) {
    const item = getItem(db, pair.item_id as Uuid);
    if (item === undefined) continue;
    table.push([item.id, pair.role, "refine", packMeaningInForce(db, item, pair.role, "refine")]);
  }
  return table;
}

interface StateArgs {
  read: string[];
  resuming: string[];
  standIns?: string[];
}

function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  const item = (itemId: string): Item => {
    const found = getItem(db, itemId as Uuid);
    if (found === undefined) throw new Error(`no item ${itemId}`);
    return found;
  };
  type Poster = (db: Db, item: Item, agentId: Uuid, runId: Uuid, parsed: never) => void;
  const poster =
    (post: Poster) =>
    (itemId: string, agentId: string, runId: string, parsed: never): void =>
      post(db, item(itemId), agentId as Uuid, runId as Uuid, parsed);
  return {
    answersSinceLastAsk: (itemId: string) => answersSinceLastAsk(db, itemId as Uuid),
    answersInThread: (itemId: string) => answersInThread(db, itemId as Uuid),
    newestAnswerToLastAsk: (itemId: string) => newestAnswerToLastAsk(db, itemId as Uuid),
    answerToLastAsk: (itemId: string) => answerToLastAsk(db, itemId as Uuid),
    postImplementHandoff: poster(postImplementHandoff),
    postClarificationNote: poster(postClarificationNote),
    postMentionReply: poster(postMentionReply),
    postClarificationQuestions: poster(postClarificationQuestions),
    unansweredQuestions: (itemId: string) => unansweredQuestions(db, itemId as Uuid),
    pendingInterpretation: (itemId: string, runId: string, enabled: boolean) => {
      const run = getRun(db, runId as Uuid);
      if (run === undefined) throw new Error(`no run ${runId}`);
      return pendingInterpretation(db, item(itemId), run, enabled);
    },
    interpretationsOn: (itemId: string) => {
      const state = interpretationsOn(db, itemId as Uuid);
      return { read: [...state.read], resuming: [...state.resuming], ...(state.standIns === undefined ? {} : { standIns: [...state.standIns] }) };
    },
    awaitsTheStep: (comment: Parameters<typeof awaitsTheStep>[0], state: StateArgs, pending: PendingInterpretation | null) =>
      awaitsTheStep(comment, { read: new Set(state.read), resuming: new Set(state.resuming), ...(state.standIns === undefined ? {} : { standIns: new Set(state.standIns) }) }, pending),
    postInterpretation: poster(postInterpretation),
    postReviewFeedback: poster(postReviewFeedback),
    refuseIfUntouchable: (itemId: string, change: ItemChange) => refuseIfUntouchable(db, item(itemId), change),
    postIntakeSummary: poster(postIntakeSummary),
    specIssues: (shape: Parameters<typeof specIssues>[0], spec: Parameters<typeof specIssues>[1]) => specIssues(shape, spec),
    postRefineProposal: poster(postRefineProposal),
    isProposal: (commentId: string) => {
      const comment = getComment(db, commentId as Uuid);
      if (comment === undefined) throw new Error(`no comment ${commentId}`);
      return isProposal(db, comment);
    },
    latestProposal: (itemId: string) => latestProposal(db, itemId as Uuid) ?? null,
    featureProgress: (itemId: string) => featureProgress(db, itemId as Uuid),
    featureIsDone: (progress: Parameters<typeof featureIsDone>[0]) => featureIsDone(progress),
    pipelineReadToolOf: (name: string) => pipelineReadToolOf(name),
    adminToolOf: (name: string) => adminToolOf(name),
    asksForDependencyChange: (request: Parameters<typeof asksForDependencyChange>[0]) => asksForDependencyChange(request),
    gateStepName: (gate: Parameters<typeof gateStepName>[1]) => gateStepName(db, gate),
    waitableSteps: (pipelineId: string | null) => waitableSteps(db, pipelineId),
    judgeGate: (dependency: Parameters<typeof judgeGate>[1], request: Parameters<typeof judgeGate>[2]) => judgeGate(db, dependency, request),
    promptHash: (instructions: string) => promptHash(instructions),
    conversationTurnOptions: (argument: Parameters<typeof conversationTurnOptions>[0]) => conversationTurnOptions(argument),
  };
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;

/**
 * The ids a case's calls minted renamed, in the order they first appear, to fixed ids of the same
 * shape, inside strings too, so the recording is the same on every run (`ported.store.test.ts`).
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
    calls: calls.map((call) => ({ ...call, ...(rename({ returned: call.returned, fired: call.fired, effects: call.effects, pushes: call.pushes }) as object) }) as Recorded),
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
    ...(recordedCase.replica === true ? [markReplica(db, () => true)] : []),
  ];

  const table = functions(db);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      vi.setSystemTime(NOW);
      const args = ASKS_THE_REGISTRY.has(call.fn) ? [...(call.args ?? []), meanings(db)] : (call.args ?? []);
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      const recorded: Recorded = { fn: call.fn, args, now: NOW, fired: [], effects: [], pushes: [] };
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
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
  const steady = steadied(calls, tables, snapshot(db));
  return {
    what: recordedCase.what,
    ...(recordedCase.replica === true ? { replica: true } : {}),
    tables,
    calls: steady.calls,
    after: steady.after,
  };
}

it("records what each of the roles' synchronous functions does, as apps/shell's roles must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function the roles port is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...ROLE_FUNCTIONS].sort());
  holdTo("ported-roles.json", { functions: ROLE_FUNCTIONS, tables: TABLES, cases });
});
