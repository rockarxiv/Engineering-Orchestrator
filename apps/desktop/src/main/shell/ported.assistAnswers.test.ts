import { LOCAL_PERSON_ID, ModuleManifestSchema, type CustomModule, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { changeBaseOf } from "../roles/moduleChange.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 LA-3 (rust/W8.md, C8b's rest): the buttons on a chat's cards, recorded for
 * `rust/eo-core/src/core/channels/assist_answers.rs` — `assist:answer` and `scenario:answer`,
 * `assist:approve`, `assist:applyChange` and `scenario:apply`, and `assist:proposal`.
 *
 * The real backend: `registerAllHandlers` on a migrated database, each request through
 * `dispatchIpc` (the contract's parse of the payload and of the answer), the clock stopped at the
 * case's `now`. Only the supervisor is a stand-in, every question asked of it recorded. The module
 * test runner is the real one with no module host, as a test build has none, so a module saved
 * schedules nothing; the Rust asks the core's runner, which the replay has none of either.
 *
 * apps/shell's `tests/ported/assist_answers.rs` replays every case through the Rust.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const FEATURE = id(0x70);
const STORY_TYPE = id(0x71);
const CHAT_TYPE = id(0x72);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_DONE = id(0x62);
const WORKSPACE = id(0xa2);
const SYSTEM = id(0xe1);
const MODULE = id(0x7001);
const MISSING = id(0xfff);

/** Every table the presses read or write. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "workspaces",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "modules",
  "module_versions",
  "module_tests",
  "module_test_results",
  "module_change_proposals",
  "key_counters",
  "items",
  "item_deps",
  "item_extensions",
  "transitions",
  "comments",
  "comment_mentions",
  "runs",
  "jobs",
  "job_occurrences",
  "outbox",
] as const;

/** The presses this slice ports natively. */
const CHANNELS: IpcChannel[] = ["assist:answer", "assist:approve", "assist:applyChange", "assist:proposal", "scenario:answer", "scenario:apply"];

interface Call {
  channel: IpcChannel;
  /** Absent: no payload at all. */
  payload?: unknown;
  now?: number;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: (ids: Ids) => Call[];
}

interface Ids {
  item: (n: number) => string;
  comment: (n: number) => string;
  run: (n: number) => string;
}

function idsOf(base: number): Ids {
  return {
    item: (n) => id(0x10000 + base * 0x100 + n),
    comment: (n) => id(0x20000 + base * 0x100 + n),
    run: (n) => id(0x40000 + base * 0x100 + n),
  };
}

// ---------------------------------------------------------------------------------------------
// What a turn returned.

const CODE = 'export default async function run(ctx) {\n  return { ok: true, result: "green" };\n}\n';
const OTHER_CODE = 'export default async function run(ctx) {\n  return { ok: true, result: "red" };\n}\n';
const MANIFEST = ModuleManifestSchema.parse({
  name: "Checks",
  description: "Reads a pull request's checks",
  results: ["green", "red"],
  needs: { network: true, bin: ["gh"], env: ["GH_TOKEN"] },
  inputs: { pr: { type: "number", description: "The pull request" } },
});
/** What a change card on the module was drawn against, as the rows hold it. */
const BASE = (): Record<string, unknown> => changeBaseOf({ id: MODULE, code: CODE, manifest: MANIFEST } as unknown as CustomModule) as unknown as Record<string, unknown>;

const QUESTION = (qid: string, question: string) => ({ id: qid, question, why: "Two would do.", options: ["Delivery", "Ops"] });
const STORY = (title: string, fields: Record<string, unknown> = {}) => ({
  action: "new_story",
  title,
  body: "Do it.",
  understanding: "Because.",
  acceptance_criteria: ["It works"],
  ...fields,
});
const reply = (fields: Record<string, unknown> = {}) => ({ message: "Here is what I found.", ...fields });

type Rows = ReturnType<typeof rows>;

function rows(db: Db, ids: Ids) {
  const json = (value: unknown): string | null => (value === null ? null : JSON.stringify(value));
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    /** One project with a folder, its board and item types, the person, the module, and the System agent unless said. */
    board(system = true): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      for (const [typeId, project, slug, label, plural, container] of [
        [FEATURE, PROJECT, "feature", "Feature", "Features", 1],
        [STORY_TYPE, PROJECT, "story", "Story", "Stories", 0],
        [CHAT_TYPE, null, "conversation", "Conversation", "Conversations", 0],
      ] as const) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${project}, ${slug === "conversation" ? "eo" : "developer"}, ${slug}, ${label}, ${plural}, ${container}, '[]', '{}', 1)`,
        );
      }
      if (system) {
        db.run(
          sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
              VALUES (${SYSTEM}, 'System', 'system', 'claude', 'm', 'x', '{"effort":"high"}', 1, 0)`,
        );
      }
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
            VALUES (${WORKSPACE}, ${PROJECT}, 'folder', '{"path":"/tmp"}', 0, 1, 1)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_TODO}, ${PIPE}, 0, 'To do', 'user', 0)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_DONE}, ${PIPE}, 1, 'Done', 'user', 1)`);
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at)
            VALUES (${MODULE}, 'checks', 'Checks', 'Reads checks', ${CODE}, ${json(MANIFEST)}, NULL, 'user', 10, 1, 1, NULL)`,
      );
      db.run(
        sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at)
            VALUES (${id(0x7101)}, ${MODULE}, 'green when the checks pass', 'export default async (h) => h.expect(1)', 5, 5)`,
      );
      this.setting("ui.activeProjectId", PROJECT);
    },
    /** The board's entry rules (EO-610, EO-736). */
    entryRules(rules: unknown[]): void {
      db.run(sql`UPDATE pipelines SET entry_rules = ${JSON.stringify(rules)} WHERE id = ${PIPE}`);
    },
    /** An assistant chat (`step` "assist") or a module's scenario thread ("scenario"), with its spec. */
    chat(n: number, fields: { step?: string; archivedAt?: number | null; spec?: unknown } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${ids.item(n)}, ${`ASK-${n}`}, ${CHAT_TYPE}, ${`Chat ${n}`}, ${null}, ${PROJECT}, ${json(fields.spec ?? {})},
                    'discussions', ${fields.step ?? "assist"}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    /** A finished turn on a chat, returning `parsed`. */
    run(n: number, itemN: number, parsed: unknown, action = "assist"): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, result, started_at, ended_at, synced_seq, updated_at)
            VALUES (${ids.run(n)}, ${ids.item(itemN)}, ${SYSTEM}, ${action}, ${action}, 'succeeded', ${null},
                    ${JSON.stringify({ parsed })}, ${40 + n}, ${41 + n}, -1, 50)`,
      );
    },
    /** A comment by `who`, under a run and a parent where given. */
    comment(n: number, itemN: number, who: "human" | "agent", fields: { runN?: number; parentN?: number; body?: string; kind?: string } = {}): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${ids.comment(n)}, ${ids.item(itemN)}, ${who}, ${who === "agent" ? SYSTEM : LOCAL_PERSON_ID},
                    ${fields.runN === undefined ? null : ids.run(fields.runN)}, ${fields.parentN === undefined ? null : ids.comment(fields.parentN)},
                    ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "note"}, ${null}, '[]', 0, ${null}, ${30 + n})`,
      );
    },
    /** A turn: its run, then what it posted, the message first and each card after it. */
    turn(runN: number, itemN: number, parsed: unknown, posted: { n: number; kind?: string; body?: string }[], action = "assist"): void {
      this.run(runN, itemN, parsed, action);
      for (const said of posted) this.comment(said.n, itemN, "agent", { runN, kind: said.kind ?? "decision", body: said.body ?? `Said ${said.n}` });
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in supervisor.

let asked: { fn: string; args: unknown[] }[] = [];

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in supervisor was asked ${fn}`);
};

const copied = (args: unknown[]): unknown[] => JSON.parse(JSON.stringify(args)) as unknown[];

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  cancelRun: unexpected("cancelRun"),
  steerRun: unexpected("steerRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  notifyStateChange: (...args: unknown[]) => void asked.push({ fn: "notifyStateChange", args: copied(args) }),
  itemLock: {
    isHeld: unexpected("itemLock.isHeld"),
    tryClaim: unexpected("itemLock.tryClaim"),
    release: unexpected("itemLock.release"),
  } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
  prewarmConversation: unexpected("prewarmConversation"),
  suggestedReplyMade: unexpected("suggestedReplyMade"),
};

// ---------------------------------------------------------------------------------------------
// The cases.

const CASES: Case[] = [
  {
    what: "assist:answer and scenario:answer: the newest batch answered in the order asked, the last one starting the turn; then nothing left",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2, { step: "scenario", spec: { scenario: { moduleId: MODULE } } });
      r.chat(3, { archivedAt: 25 });
      r.comment(1, 1, "human", { body: "Help me plan." });
      r.turn(1, 1, reply({ questions: [QUESTION("q1", "Which board?"), QUESTION("q2", "How soon?")] }), [
        { n: 2, kind: "note", body: "Here is what I found." },
        { n: 3, kind: "question", body: "Which board?" },
        { n: 4, kind: "question", body: "How soon?" },
      ]);
      r.comment(5, 2, "human", { body: "Test it." });
      r.turn(2, 2, { message: "Which is wrong?", questions: [QUESTION("q1", "The test or the module?")] }, [
        { n: 6, kind: "note", body: "Which is wrong?" },
        { n: 7, kind: "question", body: "The test or the module?" },
      ], "scenario");
    },
    calls: (ids) => [
      { channel: "assist:answer" },
      { channel: "assist:answer", payload: { conversationId: ids.item(1), answers: [] } },
      { channel: "assist:answer", payload: { conversationId: ids.item(1), answers: Array.from({ length: 7 }, () => ({ questionId: "q", answer: "a" })) } },
      { channel: "assist:answer", payload: { conversationId: 1, answers: [{ questionId: 2 }, "no"] } },
      { channel: "assist:answer", payload: { conversationId: MISSING, answers: [{ questionId: ids.comment(3), answer: "Delivery" }] } },
      { channel: "assist:answer", payload: { conversationId: ids.item(2), answers: [{ questionId: ids.comment(7), answer: "The test" }] } },
      { channel: "assist:answer", payload: { conversationId: ids.item(3), answers: [{ questionId: ids.comment(3), answer: "Delivery" }] } },
      { channel: "scenario:answer", payload: { conversationId: ids.item(1), answers: [{ questionId: ids.comment(3), answer: "Delivery" }] } },
      {
        channel: "assist:answer",
        payload: {
          conversationId: ids.item(1),
          answers: [
            { questionId: ids.comment(4), answer: "  Soon.  ", extra: true },
            { questionId: MISSING, answer: "Nothing" },
            { questionId: ids.comment(3), answer: null },
          ],
        },
      },
      { channel: "assist:answer", payload: { conversationId: ids.item(1), answers: [{ questionId: ids.comment(3), answer: "Delivery" }] }, now: NOW + 1000 },
      { channel: "scenario:answer", payload: { conversationId: ids.item(2), answers: [{ questionId: ids.comment(7), answer: "   " }] } },
    ],
  },
  {
    what: "assist:answer with no system agent to answer",
    arrange: (r) => {
      r.board(false);
      r.chat(1);
    },
    calls: (ids) => [{ channel: "assist:answer", payload: { conversationId: ids.item(1), answers: [{ questionId: ids.comment(1), answer: "x" }] } }],
  },
  {
    what: "assist:approve: refusals, a proposal created with its job, then superseded; one refused by the placement",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2);
      r.chat(3, { step: "scenario", spec: { scenario: { moduleId: MODULE } } });
      r.comment(1, 1, "human", { body: "Plan it." });
      r.turn(1, 1, reply({ proposals: [STORY("Add QA")] }), [{ n: 2, kind: "note", body: "Here is what I found." }, { n: 3 }]);
      r.comment(4, 2, "human", { body: "Plan it elsewhere." });
      r.turn(2, 2, reply({ proposals: [STORY("Somewhere else", { pipeline: "Nowhere" })] }), [{ n: 5, kind: "note", body: "Here is what I found." }, { n: 6 }]);
    },
    calls: (ids) => [
      { channel: "assist:approve" },
      { channel: "assist:approve", payload: { conversationId: ids.item(1), messageId: ids.comment(3), addedFields: [{ row: -1, values: {} }, { row: 1.5, values: { "": 1 } }, { row: "0", values: 3 }, 4] } },
      { channel: "assist:approve", payload: { conversationId: MISSING, messageId: ids.comment(3) } },
      { channel: "assist:approve", payload: { conversationId: ids.item(3), messageId: ids.comment(3) } },
      { channel: "assist:approve", payload: { conversationId: ids.item(1), messageId: ids.comment(2) } },
      { channel: "assist:approve", payload: { conversationId: ids.item(1), messageId: MISSING } },
      { channel: "assist:approve", payload: { conversationId: ids.item(1), messageId: ids.comment(3) } },
      { channel: "assist:approve", payload: { conversationId: ids.item(1), messageId: ids.comment(3) }, now: NOW + 1000 },
      { channel: "assist:approve", payload: { conversationId: ids.item(2), messageId: ids.comment(6), addedFields: [] } },
    ],
  },
  {
    what: "assist:approve: a proposal filing into a pipeline whose entry rules run a module, judged at the creation door with no module host (W8 LB-3)",
    arrange: (r) => {
      r.board();
      r.entryRules([{ kind: "module", module: MODULE }]);
      r.chat(1);
      r.comment(1, 1, "human", { body: "Plan it." });
      r.turn(1, 1, reply({ proposals: [STORY("Add QA")] }), [{ n: 2, kind: "note", body: "Here is what I found." }, { n: 3 }]);
    },
    calls: (ids) => [{ channel: "assist:approve", payload: { conversationId: ids.item(1), messageId: ids.comment(3) } }],
  },
  {
    what: "assist:proposal: a work card at full length, before and after it is approved; anything else is no proposal",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2, { step: "scenario", spec: { scenario: { moduleId: MODULE } } });
      r.comment(1, 1, "human", { body: "Plan it." });
      r.turn(1, 1, reply({ proposals: [STORY("Add QA"), STORY("Add docs")] }), [{ n: 2, kind: "note", body: "Here is what I found." }, { n: 3 }, { n: 4 }]);
      r.comment(5, 2, "agent", { body: "In a scenario thread.", kind: "decision" });
    },
    calls: (ids) => [
      { channel: "assist:proposal", payload: { messageId: ids.comment(3) } },
      { channel: "assist:proposal", payload: { messageId: ids.comment(4) } },
      { channel: "assist:proposal", payload: { messageId: ids.comment(2) } },
      { channel: "assist:proposal", payload: { messageId: ids.comment(1) } },
      { channel: "assist:proposal", payload: { messageId: ids.comment(5) } },
      { channel: "assist:proposal", payload: { messageId: MISSING } },
      { channel: "assist:proposal", payload: {} },
      { channel: "assist:approve", payload: { conversationId: ids.item(1), messageId: ids.comment(4) } },
      { channel: "assist:proposal", payload: { messageId: ids.comment(3) } },
      { channel: "assist:proposal", payload: { messageId: ids.comment(4) } },
    ],
  },
  {
    what: "assist:applyChange and scenario:apply: the module saved and the note filed under the card, then refused as already applied",
    arrange: (r) => {
      r.board();
      r.chat(1, { spec: { assist: { moduleChanges: { [idsOf(5).comment(3)]: { moduleId: MODULE, ...BASE() } } } } });
      r.chat(2, { step: "scenario", spec: { scenario: { moduleId: MODULE, changes: { [idsOf(5).comment(6)]: BASE() } } } });
      r.comment(1, 1, "human", { body: "Make it red." });
      r.turn(1, 1, reply({ change: { summary: "Answer red.", code: OTHER_CODE, manifest: null, moduleId: MODULE } }), [{ n: 2, kind: "note", body: "Here is what I found." }, { n: 3 }]);
      r.comment(4, 2, "human", { body: "Fix it." });
      r.turn(2, 2, { message: "Here is a fix.", change: { summary: "Answer green again.", code: CODE, manifest: null } }, [{ n: 5, kind: "note", body: "Here is a fix." }, { n: 6 }], "scenario");
    },
    calls: (ids) => [
      { channel: "assist:applyChange" },
      { channel: "scenario:apply", payload: { conversationId: ids.item(2) } },
      { channel: "assist:applyChange", payload: { conversationId: ids.item(2), messageId: ids.comment(6) } },
      { channel: "scenario:apply", payload: { conversationId: ids.item(1), messageId: ids.comment(3) } },
      { channel: "assist:applyChange", payload: { conversationId: ids.item(1), messageId: ids.comment(2) } },
      { channel: "scenario:apply", payload: { conversationId: ids.item(2), messageId: ids.comment(6) } },
      { channel: "assist:applyChange", payload: { conversationId: ids.item(1), messageId: ids.comment(3) }, now: NOW + 1000 },
      { channel: "assist:applyChange", payload: { conversationId: ids.item(1), messageId: ids.comment(3) }, now: NOW + 2000 },
      { channel: "scenario:apply", payload: { conversationId: ids.item(2), messageId: ids.comment(6) }, now: NOW + 3000 },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let scratch: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  scratch = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** What the recording wrote itself: the fixed ids, and the person's. */
const authored = (value: string): boolean => value.startsWith("01900000-0000-7000-8000-") || value === LOCAL_PERSON_ID;

/** The ids a write minted renamed in order of first appearance, whole or inside a longer string, as `ported.assistPresses.test.ts` renames them. */
function steadied<T>(recorded: T): T {
  const names = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      return value.replace(UUIDS, (inside) => {
        if (authored(inside)) return inside;
        const name = names.get(inside) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
        names.set(inside, name);
        return name;
      });
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return rename(recorded) as T;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case, base: number): Promise<unknown> {
  const ids = idsOf(base);
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db, ids));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  let pushes: unknown[] = [];
  const bridge = bridgePushChannels({ send: (wireChannel, payload) => pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) });
  const calls: Record<string, unknown>[] = [];
  try {
    for (const call of recordedCase.calls(ids)) {
      const now = call.now ?? NOW;
      asked = [];
      pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc(call.channel, call.payload === undefined ? undefined : structuredClone(call.payload));
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        channel: call.channel,
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now,
        result: JSON.parse(JSON.stringify(result)) as unknown,
        supervisor: asked,
        pushes: JSON.parse(JSON.stringify(pushes)) as unknown,
      });
    }
  } finally {
    bridge();
  }
  return { what: recordedCase.what, tables, calls, after: snapshot(db) };
}

it("records what the buttons on a chat's cards answer, write, push and ask, as the Rust must", async () => {
  const cases: unknown[] = [];
  let base = 1;
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase, base++));
  const called = new Set(CASES.flatMap((recordedCase, index) => recordedCase.calls(idsOf(index + 1)).map((call) => call.channel)));
  if ([...called].sort().join() !== [...CHANNELS].sort().join()) throw new Error("every press this slice ports must be recorded, and only those");
  holdTo("ported-assist-answers.json", steadied({ channels: CHANNELS, tables: TABLES, cases }));
});
