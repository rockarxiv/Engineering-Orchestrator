import { LOCAL_PERSON_ID, type CustomModule, type IpcChannel, type Item, type ModuleCreation, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onMentionSettled } from "../db/commentEvents.js";
import { onItemAttachmentsChanged } from "../db/itemAttachmentEvents.js";
import { getItem } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { recordFor } from "../record/localRecord.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 LA-1 (rust/W8.md): work filed by an agent or an outside client, recorded channel by channel
 * for `rust/eo-core/src/core/channels/making/` and replayed by `apps/shell/tests/ported/making.rs`.
 *
 * `work:submitItem` and `work:submitPlan` (`ipc/itemCommands.ts`, `ipc/planCommands.ts`): the
 * payload as zod holds it, the project and the type, the flat fields read as the type's spec and
 * the note on what it has nowhere to put, the files named by path where a host stamped the
 * grant, the dependencies, the plan's feature and its stories, and the creation door's module
 * entry rules (`withModuleEntryChecks(db, "creation", …)`) with no module host to run them on,
 * which is what an installation without one answers. Everything is the real backend, through
 * `registerAllHandlers` and `dispatchIpc`, with the clock stopped at the call's `now`; the engine
 * is a stand-in that notes each nudge.
 *
 * And a module's `ctx.create` (`modules.create`, the core's `StepWrites::create`): the local
 * record's `createItemFromModule`, which is `postModuleCreation` through the same door
 * (`modules/moduleCreations.ts`), recorded as the pseudo-channel `modules.create` with the request
 * as its payload and the answer as its result: a repeat, the waits each way, the cap, the
 * generation, a trial item, and each refusal before and after the item is written.
 *
 * A plan refused once its feature is written (a story the door refuses) has the TypeScript
 * announce the feature's comments before it rolls them back, which the Rust does not
 * (`roles/discussion_apply.rs`): the replay leaves out an announced comment no row holds after.
 * A story depending on a story the plan does not have is not recorded: the TypeScript throws
 * there (an internal error) rather than refusing.
 *
 * Every table is emptied before a case and arranged by it; an id a handler mints is renamed by
 * order of first appearance. Each call records its answer, the engine's nudges, what it announced
 * on the write buses, its pushes and the files under `<userData>/attachments`; each case its rows
 * before and after, every table.
 */

/** `2025-06-15T15:26:40Z`. */
const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const STORY = id(0x71);
const BUG = id(0x72);
const FEATURE = id(0x73);
const TASK = id(0x74);
const PIPE = id(0x51);
const GATED = id(0x52);
const S_TODO = "la1-todo";
const S_REVIEW = "la1-review";
const S_DONE = "la1-done";
const G_TODO = "la1-gated-todo";
const AGENT = id(0xe1);
const ADA = id(0xa5);
const DEVICE = "desktop-ada";
const MISSING_MODULE = id(0xd1);
const ITEM = (n: number): string => id(0x1000 + n);

/** Where the platform's data directory stands in payloads and recordings. */
const USER_DATA = "<userData>";

/** The channels this slice ports, and a module's creation, recorded as if it were one. */
const MODULE_CREATE = "modules.create";
const CHANNELS: (IpcChannel | typeof MODULE_CREATE)[] = ["work:submitItem", "work:submitPlan", MODULE_CREATE];
const MODULE = { id: id(0xc1), name: "Splitter" };
const RUN = id(0xb1);

interface Call {
  channel: IpcChannel | typeof MODULE_CREATE;
  /** Absent: no payload at all. */
  payload?: unknown;
  now?: number;
  /** Files written under `<userData>` before the call, by path relative to it. */
  files?: Record<string, string>;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

const STORY_SHAPE = {
  type: "object",
  properties: {
    acceptance_criteria: {
      minItems: 1,
      type: "array",
      items: { type: "string", minLength: 1 },
      title: "at least one acceptance criterion",
      description: "it is what EO checks the implementer's claim against",
      "x-eo-criteria": true,
    },
  },
  required: ["acceptance_criteria"],
};

const BUG_SHAPE = {
  type: "object",
  properties: {
    steps_to_reproduce: { type: "string", minLength: 1 },
    expected: { type: "string", minLength: 1, "x-eo-criteria-offer": true },
    actual: { type: "string", minLength: 1 },
    environment: { type: "string", minLength: 1 },
    acceptance_criteria: { default: [], type: "array", items: { type: "string", minLength: 1 }, "x-eo-criteria": true },
  },
  required: ["steps_to_reproduce", "expected", "actual", "environment"],
};

const EMPTY_SHAPE = { type: "object", properties: {}, required: [] };

function rows(db: Db) {
  return {
    /** The local person, and Ada with her desktop. */
    people(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 1)`);
      db.run(sql`INSERT INTO people (id, name, email, created_at, is_admin, accepted_at) VALUES (${ADA}, 'Ada', 'ada@example.com', 2, 1, 2)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE}, ${ADA}, 'ada-laptop', 'hash-a', 2)`);
    },
    /** The project on Delivery (To Do, the Implementer's; Review; Done), with its four types. */
    board(): void {
      this.people();
      db.run(sql`INSERT INTO projects (id, name, key_prefix, owner_id, created_at, updated_at) VALUES (${PROJECT}, 'Scenarios', 'SC', ${LOCAL_PERSON_ID}, 10, 10)`);
      const type = (typeId: string, slug: string, label: string, plural: string, container: boolean, shape: unknown): void => {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at)
              VALUES (${typeId}, ${PROJECT}, 'developer', ${slug}, ${label}, ${plural}, ${container ? 1 : 0}, ${JSON.stringify(shape)}, '{}', 11, 11)`,
        );
      };
      type(STORY, "story", "Story", "Stories", false, STORY_SHAPE);
      type(BUG, "bug", "Bug", "Bugs", false, BUG_SHAPE);
      type(FEATURE, "feature", "Feature", "Features", true, EMPTY_SHAPE);
      type(TASK, "task", "Task", "Tasks", false, EMPTY_SHAPE);
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${AGENT}, 'Implementer', 'implementer', 'claude', 'm', 'Build it.', '{}', 1, 12, ${null})`,
      );
      this.pipeline(PIPE, "Delivery", S_TODO, []);
      const step = (pipelineId: string, stepId: string, position: number, name: string, type: string, fields: { agent?: string; terminal?: boolean } = {}): void => {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal, results)
              VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${type}, ${fields.agent ?? null}, ${fields.agent === undefined ? null : "implement"},
                      ${fields.terminal === true ? 1 : 0}, '[]')`,
        );
      };
      step(PIPE, S_TODO, 0, "To Do", "agent", { agent: AGENT });
      step(PIPE, S_REVIEW, 1, "Review", "user");
      step(PIPE, S_DONE, 2, "Done", "user", { terminal: true });
      db.run(
        sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
            VALUES ('la1-route-0', ${PIPE}, ${S_TODO}, 'done', 'Implemented', 'info', ${S_REVIEW}, 0)`,
      );
      db.run(sql`INSERT INTO key_counters (prefix, next_value) VALUES ('SC', 50)`);
    },
    pipeline(pipelineId: string, name: string, entry: string, entryRules: unknown[]): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, entry_rules, created_at, updated_at, current_version_id)
            VALUES (${pipelineId}, ${PROJECT}, ${name}, ${entry}, ${JSON.stringify(entryRules)}, 14, 14, ${null})`,
      );
    },
    /** A second pipeline whose entry runs a module this installation does not have. */
    gated(): void {
      this.pipeline(GATED, "Gated", G_TODO, [{ kind: "module", module: MISSING_MODULE }]);
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal, results)
            VALUES (${G_TODO}, ${GATED}, 0, 'To Do', 'user', ${null}, ${null}, 0, '[]')`,
      );
    },
    /** A module step's run on an item. */
    run(runId: string, n: number): void {
      db.run(sql`INSERT INTO runs (id, item_id, action, step_id, status, started_at) VALUES (${runId}, ${ITEM(n)}, 'module', ${S_TODO}, 'running', 30)`);
    },
    /** What made an item: a module's run on another, at a generation. */
    origin(n: number, from: number, fields: { run?: string; key?: string; generation?: number } = {}): void {
      db.run(
        sql`INSERT INTO item_origins (item_id, origin_item_id, run_id, module_id, idempotency_key, generation, created_at)
            VALUES (${ITEM(n)}, ${ITEM(from)}, ${fields.run ?? null}, ${MODULE.id}, ${fields.key ?? `made-${String(n)}`}, ${fields.generation ?? 1}, 31)`,
      );
    },
    /** Item `n` waiting for item `on` to finish. */
    dependency(n: number, on: number): void {
      db.run(sql`INSERT INTO item_deps (item_id, depends_on_id, wait) VALUES (${ITEM(n)}, ${ITEM(on)}, 'finished')`);
    },
    trial(n: number): void {
      db.run(sql`UPDATE items SET trial_at = 40 WHERE id = ${ITEM(n)}`);
    },
    item(n: number, fields: { type?: string; step?: string | null; key?: string; parent?: number } = {}): void {
      const container = fields.type === FEATURE;
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, parent_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${fields.key ?? `SC-${String(n)}`}, ${fields.type ?? STORY}, ${`Item ${String(n)}`}, 'Scenario work.', ${PROJECT},
                    ${container ? "{}" : '{"acceptance_criteria":["It is done."]}'}, ${PIPE}, ${container ? null : (fields.step ?? S_TODO)},
                    ${fields.parent === undefined ? null : ITEM(fields.parent)}, ${20 + n}, ${20 + n})`,
      );
    },
  };
}

const story = (more: Record<string, unknown> = {}): Record<string, unknown> => ({
  type: "story",
  title: "Rate limiting",
  body: "Limit the public API.",
  acceptanceCriteria: ["A burst over the limit gets a 429."],
  ...more,
});

const planStory = (title: string, more: Record<string, unknown> = {}): Record<string, unknown> => ({
  title,
  body: `${title}, as agreed.`,
  acceptance_criteria: [`${title} works.`],
  ...more,
});

const plan = (more: Record<string, unknown> = {}): Record<string, unknown> => ({
  title: "Public API",
  understanding: "The API is opened to partners, limited and documented.",
  decisions: [{ topic: "Limits", decision: "A token bucket per key." }],
  stories: [planStory("Rate limiting"), planStory("Docs", { depends_on: [0], touches: ["docs/api.md"] })],
  ...more,
});

/** A module's creation from its run on item `n`, as `StepWrites::create` asks it. */
const create = (n: number, creation: Record<string, unknown>, more: { runId?: string | null; atCap?: boolean; key?: string } = {}): Call => ({
  channel: MODULE_CREATE,
  payload: {
    module: MODULE,
    item: { id: ITEM(n), key: more.key ?? `SC-${String(n)}` },
    runId: more.runId === undefined ? RUN : more.runId,
    creation: { idempotencyKey: "split-1", type: "task", title: "Split part", body: "A part of it.", ...creation },
    atCap: more.atCap ?? false,
  },
});

const CASES: Case[] = [
  {
    what: "payloads zod refuses, in its words and order",
    arrange: (r) => r.board(),
    calls: [
      { channel: "work:submitItem" },
      { channel: "work:submitItem", payload: { type: "story" } },
      { channel: "work:submitItem", payload: story({ priority: -1, jiraKey: "nope", touches: [""], dependsOn: [{ item: "SC-1", wait: "soon" }] }) },
      { channel: "work:submitItem", payload: story({ title: "", paths: ["/a", "/b", "/c", "/d", "/e", "/f", "/g", "/h", "/i"] }) },
      { channel: "work:submitItem", payload: story({ pathsFrom: { kind: "nowhere" }, actingDeviceId: 7 }) },
      { channel: "work:submitPlan", payload: plan({ stories: [] }) },
      { channel: "work:submitPlan", payload: plan({ stories: [planStory("Spaces", { touches: ["a b"], depends_on: [-1], acceptance_criteria: [] })] }) },
      { channel: "work:submitPlan", payload: plan({ decisions: [{ topic: "" }], understanding: "" }) },
    ],
  },
  {
    what: "one item handed over: a story, a bug, a type with nowhere to put what was sent, and the refusals",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2, { step: S_REVIEW });
      r.item(3, { type: FEATURE });
    },
    calls: [
      /* 0 */ { channel: "work:submitItem", payload: story({ touches: ["src/limits.ts"], priority: 1, reference: " ABC-1 ", reviewers: [] }) },
      /* 1 */ {
        channel: "work:submitItem",
        payload: { type: "bug", title: "Login fails", body: "It fails.", stepsToReproduce: " Open it. ", expected: "It opens.", actual: "It fails.", environment: "Linux", acceptanceCriteria: ["It opens."] },
      },
      /* 2 */ { channel: "work:submitItem", payload: { type: "task", title: "Tidy", body: "", stepsToReproduce: "Look.", expected: "  ", acceptanceCriteria: ["Tidy.", "Neat."] } },
      /* 3 */ { channel: "work:submitItem", payload: story({ acceptanceCriteria: [] }) },
      /* 4 */ { channel: "work:submitItem", payload: story({ type: "epic" }) },
      /* 5 */ { channel: "work:submitItem", payload: story({ type: "feature" }) },
      /* 6 */ { channel: "work:submitItem", payload: story({ parent: "SC-3", title: "Under the feature" }) },
      /* 7 */ { channel: "work:submitItem", payload: story({ parent: "SC-1" }) },
      /* 8 */ { channel: "work:submitItem", payload: story({ parent: "SC-404" }) },
      /* 9 */ { channel: "work:submitItem", payload: story({ title: "Waits", dependsOn: ["SC-1", { item: "SC-2", wait: "none" }] }) },
      /* 10 */ { channel: "work:submitItem", payload: story({ dependsOn: ["SC-404"] }) },
      /* 11 */ { channel: "work:submitItem", payload: story({ pipeline: "Nope" }) },
      /* 12 */ { channel: "work:submitItem", payload: story({ title: "By Ada", actingDeviceId: DEVICE, spec: { acceptance_criteria: ["Said outright."], extra: 1 } }) },
      /* 13 */ { channel: "work:submitItem", payload: story({ title: "Branchless", reference: "has space" }) },
      /* 14 */ { channel: "work:submitItem", payload: story({ title: "Linked", jiraKey: " kan-12 ", jiraSync: false }) },
      /* 15 */ { channel: "work:submitItem", payload: story({ title: "Linked again", jiraKey: "KAN-12" }) },
      /* 16 */ { channel: "work:submitItem", payload: story({ projectId: null, title: "Active project" }) },
    ],
  },
  {
    what: "a plan: a feature and its stories, and the plans refused whole",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      /* 0 */ { channel: "work:submitPlan", payload: plan({ priority: 2, reference: "PARTNERS", reviewers: ["ada"] }) },
      /* 1 */ { channel: "work:submitPlan", payload: plan({ title: "Cycle", stories: [planStory("A", { depends_on: [1] }), planStory("B", { depends_on: [0] })] }) },
      /* 2 */ { channel: "work:submitPlan", payload: plan({ title: "Linked", jiraKey: "KAN-40", stories: [planStory("A", { jira_key: "kan-41", jira_sync: false }), planStory("B")] }) },
      /* 3 */ { channel: "work:submitPlan", payload: plan({ pipeline: "Nope" }) },
      /* 4 */ { channel: "work:submitPlan", payload: plan({ title: "Specified", stories: [planStory("A", { spec: { acceptance_criteria: ["From the spec."] } })] }) },
    ],
  },
  {
    what: "files named by path: no grant, too many, a bad path, and stored with the item",
    arrange: (r) => r.board(),
    calls: [
      /* 0 */ { channel: "work:submitItem", payload: story({ paths: [`${USER_DATA}/outside/report.txt`] }), files: { "outside/report.txt": "a report" } },
      /* 1 */ { channel: "work:submitItem", payload: story({ paths: ["relative.txt", `${USER_DATA}/outside/missing.txt`, `${USER_DATA}/outside`], pathsFrom: { kind: "anywhere" } }) },
      /* 2 */ { channel: "work:submitItem", payload: story({ paths: ["a.txt"], pathsFrom: { kind: "directory", directory: null } }) },
      /* 3 */ { channel: "work:submitItem", payload: story({ title: "With the report", paths: [`${USER_DATA}/outside/report.txt`], pathsFrom: { kind: "anywhere" } }) },
      /* 4 */ { channel: "work:submitItem", payload: story({ type: "epic", paths: [`${USER_DATA}/outside/report.txt`], pathsFrom: { kind: "anywhere" } }) },
      /* 5 */ {
        channel: "work:submitPlan",
        payload: plan({
          paths: [`${USER_DATA}/outside/report.txt`],
          pathsFrom: { kind: "anywhere" },
          stories: [planStory("A", { paths: ["/1", "/2", "/3", "/4"] }), planStory("B", { paths: ["/5", "/6", "/7", "/8"] })],
        }),
      },
      /* 6 */ {
        channel: "work:submitPlan",
        payload: plan({ title: "With files", paths: [`${USER_DATA}/outside/report.txt`], pathsFrom: { kind: "anywhere" }, stories: [planStory("A"), planStory("B", { paths: [`${USER_DATA}/outside/data.json`] })] }),
        files: { "outside/data.json": "{}" },
      },
      /* 7 */ { channel: "work:submitPlan", payload: plan({ paths: ["/nowhere/at/all.txt"] }) },
    ],
  },
  {
    what: "the creation door: a module entry rule with no module host to run it on refuses the item, and the plan",
    arrange: (r) => {
      r.board();
      r.gated();
    },
    calls: [
      /* 0 */ { channel: "work:submitItem", payload: story({ pipeline: "Gated" }) },
      /* 1 */ { channel: "work:submitItem", payload: story({ pipeline: "Delivery", title: "Ungated" }) },
      /* 2 */ { channel: "work:submitPlan", payload: plan({ pipeline: "Gated" }) },
    ],
  },
  {
    what: "a module's creation: made, repeated, and waited for each way",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2, { step: S_REVIEW });
      r.item(3, { type: FEATURE });
      r.item(4);
      r.run(RUN, 1);
    },
    calls: [
      /* 0 */ create(1, {}),
      /* 1 */ create(1, { title: "Another title" }),
      /* 2 */ create(1, { wait: "this_waits" }, { atCap: true }),
      /* 3 */ create(1, { idempotencyKey: "split-2", wait: "created_waits", dependsOn: ["SC-2", " SC-4 ", "SC-4"], parent: "SC-3" }),
      /* 4 */ create(1, { idempotencyKey: "split-2", dependsOn: ["SC-4", { item: "SC-2", wait: "none" }] }),
      /* 5 */ create(1, { idempotencyKey: "split-2", dependsOn: ["SC-4"], wait: "created_waits" }),
      /* 6 */ create(1, { idempotencyKey: "split-3", type: "story", spec: { acceptance_criteria: ["It splits."] }, wait: "this_waits" }),
      /* 7 */ create(1, { idempotencyKey: "split-4", dependsOn: [{ item: "SC-2", wait: "reached", step: "Review" }] }, { runId: null }),
      /* 8 */ create(4, { idempotencyKey: "split-1", pipeline: "Delivery", title: "From four" }),
      /* 9 */ create(2, { idempotencyKey: "split-1", wait: "created_waits" }),
    ],
  },
  {
    what: "a module's creation refused, or made where several pipelines are",
    arrange: (r) => {
      r.board();
      r.gated();
      r.item(1);
      r.item(2, { step: S_REVIEW });
      r.item(3, { type: FEATURE });
      r.item(5);
      r.item(6);
      r.trial(6);
      r.item(7);
      r.item(8);
      r.origin(8, 7, { generation: 3 });
      r.item(9);
      r.origin(9, 1, { key: "made-9", run: RUN });
      r.dependency(1, 9);
      r.run(RUN, 1);
    },
    calls: [
      /* 0 */ create(1, { wait: "later" }),
      /* 1 */ create(1, { wait: null }),
      /* 2 */ create(1, {}, { atCap: true }),
      /* 3 */ create(404, {}),
      /* 4 */ create(6, {}),
      /* 5 */ create(8, {}),
      /* 6 */ create(1, { type: "epic" }),
      /* 7 */ create(1, { type: "feature" }),
      /* 8 */ create(1, { type: "story" }),
      /* 9 */ create(1, { dependsOn: ["SC-404"] }),
      /* 10 */ create(1, { wait: "created_waits", dependsOn: [{ item: "SC-1", wait: "none" }] }),
      /* 11 */ create(1, { wait: "this_waits", dependsOn: ["SC-1"] }),
      /* 12 */ create(9, { wait: "this_waits", pipeline: "Delivery" }),
      /* 13 */ create(1, { pipeline: "Nope" }),
      /* 14 */ create(1, { pipeline: "Gated" }),
      /* 15 */ create(1, { parent: "SC-2" }),
      /* 16 */ create(1, { dependsOn: [{ item: "SC-2", wait: "reached", step: "Nowhere" }] }),
      /* 17 */ create(1, { idempotencyKey: "made-9", wait: "created_waits" }),
      /* 18 */ create(5, { idempotencyKey: "split-5", dependsOn: ["SC-1"], wait: "created_waits", pipeline: "Delivery" }),
      /* 19 */ create(1, { idempotencyKey: "made-9", wait: "this_waits" }),
      /* 20 */ create(1, { idempotencyKey: "split-6", wait: "created_waits", dependsOn: ["SC-9"], pipeline: "Delivery" }),
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// The backend, and the recording.

let nudges: unknown[] = [];

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in engine was asked ${fn}`);
};

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  steerRun: unexpected("steerRun"),
  notifyStateChange: (...args: unknown[]) => void nudges.push({ fn: "notifyStateChange", args }),
  cancelRun: unexpected("cancelRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  itemLock: { isHeld: unexpected("itemLock.isHeld"), acquire: unexpected("itemLock.acquire") } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
};

let handle: DbHandle;
let userData = "";
/** Every table of the schema, in the order a case's rows are loaded. */
let TABLES: string[] = [];

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
  TABLES = handle.db
    .all<{ name: string }>(sql`SELECT name FROM sqlite_master WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name`)
    .map((row) => row.name)
    .filter((name) => !name.startsWith("sqlite_") && !name.startsWith("__drizzle") && !name.startsWith("memories_fts"));
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

/** `<userData>` made the real directory, everywhere in a payload. */
function placed(value: unknown): unknown {
  if (typeof value === "string") return value.split(USER_DATA).join(userData);
  if (Array.isArray(value)) return value.map(placed);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, placed(item)]));
  return value;
}

/** The real directory made `<userData>` again, everywhere in what was recorded. */
function unplaced(value: unknown): unknown {
  if (typeof value === "string") return value.split(userData).join(USER_DATA);
  if (Array.isArray(value)) return value.map(unplaced);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, unplaced(item)]));
  return value;
}

/** Every file under `<userData>/attachments`, relative to it, in order. */
function attachmentFiles(): string[] {
  const root = join(userData, "attachments");
  const found: string[] = [];
  const walk = (directory: string): void => {
    let entries;
    try {
      entries = readdirSync(directory, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) walk(path);
      else found.push(relative(root, path).split("\\").join("/"));
    }
  };
  walk(root);
  return found.sort();
}

function write(files: Record<string, string>): void {
  for (const [path, text] of Object.entries(files)) {
    const target = join(userData, path);
    mkdirSync(join(target, ".."), { recursive: true });
    writeFileSync(target, text);
  }
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** The ids a case minted renamed in order of first appearance, so the recording is the same on every run. */
function steadied(recorded: { tables: unknown; calls: Record<string, unknown>[]; after: unknown }): { calls: unknown[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const each of recorded.calls) collect(each.payload);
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
    calls: recorded.calls.map(({ channel, payload, now, files, ...made }) => ({
      channel,
      ...(payload === undefined ? {} : { payload }),
      now,
      ...(files === undefined ? {} : { files }),
      ...(rename(made) as object),
    })),
    after: rename(recorded.after),
  };
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/** `StepWrites::create`'s ask as `coreModuleSteps.ts` answered it: the record's, with the item read again. */
async function created(db: Db, payload: unknown): Promise<unknown> {
  const request = structuredClone(payload) as { module: CustomModule; item: Item; runId: Uuid | null; creation: ModuleCreation; atCap: boolean };
  return recordFor(db).createItemFromModule({ ...request, item: getItem(db, request.item.id as Uuid) ?? request.item });
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of TABLES) db.run(sql.raw(`DELETE FROM "${table}"`));
  removeScratch(join(userData, "attachments"));
  removeScratch(join(userData, "outside"));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { fired: unknown[]; pushes: unknown[] } = { fired: [], pushes: [] };
  const listening = [
    onCommentPosted(db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onMentionSettled(db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    onItemAttachmentsChanged(db, {
      added: (itemId, attachments) => heard.fired.push({ bus: "itemAttachmentsAdded", itemId, attachments }),
      removed: (attachment) => heard.fired.push({ bus: "itemAttachmentRemoved", attachment }),
    }),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: Record<string, unknown>[] = [];
  try {
    for (const each of recordedCase.calls) {
      const now = each.now ?? NOW;
      if (each.files !== undefined) write(each.files);
      heard.fired = [];
      heard.pushes = [];
      nudges = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = each.channel === MODULE_CREATE ? await created(db, each.payload) : await dispatchIpc(each.channel, each.payload === undefined ? undefined : placed(structuredClone(each.payload)));
        await new Promise((resolve) => setImmediate(resolve));
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        channel: each.channel,
        ...(each.payload === undefined ? {} : { payload: each.payload }),
        now,
        ...(each.files === undefined ? {} : { files: each.files }),
        result: unplaced(JSON.parse(JSON.stringify(result))),
        engine: JSON.parse(JSON.stringify(nudges)) as unknown,
        fired: unplaced(JSON.parse(JSON.stringify(heard.fired))),
        pushes: unplaced(JSON.parse(JSON.stringify(heard.pushes))),
        attachmentFiles: attachmentFiles(),
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  return { what: recordedCase.what, tables, ...steadied({ tables, calls, after: unplaced(snapshot(db)) }) };
}

it("records what filing work answers, writes, announces, pushes and stores, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((each) => each.channel)));
  if ([...called].sort().join() !== [...CHANNELS].sort().join()) throw new Error("every channel this slice ports must be recorded, and only those");
  holdTo("ported-making.json", { channels: CHANNELS, tables: TABLES, cases });
});
