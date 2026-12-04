import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { assistDeltaView } from "../ipc/assistCommands.js";
import { watchAssistDeltas } from "../ipc/assistDeltas.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels, emitPush } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C8a (rust/W8.md): the assistant's view, recorded for `rust/eo-core/src/core/roles/
 * conversation_view.rs` and `rust/eo-core/src/core/channels/assist_view.rs`.
 *
 * Where no backend is spawned the core renders a conversation, numbers it and watches it, and
 * answers the rooms' doors S13b's channels ask (`AssistDoors`, `ScenarioDoors`) itself. So here
 * everything is the real backend: `registerAllHandlers` on a migrated database with the real
 * doors, `watchAssistDeltas` listening as `startMain` has it, each request through `dispatchIpc`
 * (the contract's parse of the payload and of the answer), the clock stopped at the case's `now`.
 * The pseudo-channel `itemsChanged` is a push a writer made (`emitPush("items:changed", {
 * itemId })`), which the watcher hears. Only the supervisor is a stand-in, every question asked
 * of it recorded; a running turn has no drafts (`liveDrafts` holds none).
 *
 * Each case's rows use ids of their own, since a process numbers a chat's deltas once, for its
 * life: the replay holds one view across the cases, as this holds one process.
 *
 * apps/shell's `tests/ported/assist_view.rs` replays every case through the Rust.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const CHAT_TYPE = id(0x72);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const ASSISTANT = id(0xe1);
const BUILDER = id(0xe2);
const MISSING = id(0xfff);
const BOARD_PAGE = { route: "/", params: {} };

/** Every table the channels read or write. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "modules",
  "items",
  "comments",
  "comment_mentions",
  "attachments",
  "runs",
  "run_events",
] as const;

/** The channels this slice ports natively, and the S13b channels whose doors it answers. */
const CHANNELS: IpcChannel[] = [
  "assist:open",
  "assist:new",
  "assist:resume",
  "assist:reorder",
  "assist:settings",
  "assist:earlier",
  "assist:withdraw",
  "assist:fork",
  "scenario:open",
  "runs:steps",
  "runs:live",
];
const DOORS: IpcChannel[] = ["assist:send", "assist:stop", "assist:clear", "assist:remove", "scenario:send", "scenario:clear"];
const ITEMS_CHANGED = "itemsChanged";

interface Call {
  channel: IpcChannel | typeof ITEMS_CHANGED;
  /** Absent: no payload at all. */
  payload?: unknown;
  now?: number;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: (ids: Ids) => Call[];
}

/** A case's own ids: its items, comments, runs and modules, numbered from its base. */
interface Ids {
  item: (n: number) => string;
  comment: (n: number) => string;
  run: (n: number) => string;
  module: (n: number) => string;
}

function idsOf(base: number): Ids {
  return {
    item: (n) => id(0x10000 + base * 0x100 + n),
    comment: (n) => id(0x20000 + base * 0x100 + n),
    run: (n) => id(0x40000 + base * 0x100 + n),
    module: (n) => id(0xa0000 + base * 0x100 + n),
  };
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db, ids: Ids) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    /** One project, its board and item types, the person, the System agent and a builder. */
    board(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${CHAT_TYPE}, ${null}, 'eo', 'conversation', 'Conversation', 'Conversations', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${ASSISTANT}, 'System', 'system', 'claude', 'm', 'x', '{"effort":"high"}', 1, 0)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${BUILDER}, 'Builder', 'implementer', 'claude', 'm', 'x', '{}', 1, 0)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_TODO}, ${PIPE}, 0, 'To do', 'user', 0)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, is_terminal) VALUES (${S_BUILD}, ${PIPE}, 1, 'Build', 'agent', ${BUILDER}, 0)`);
      this.setting("ui.activeProjectId", PROJECT);
    },
    /** An assistant chat (`step` "assist") or a module's scenario thread ("scenario"). */
    chat(n: number, fields: { step?: string; archivedAt?: number | null; spec?: unknown } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${ids.item(n)}, ${`ASK-${n}`}, ${CHAT_TYPE}, ${`Chat ${n}`}, ${null}, ${PROJECT}, ${JSON.stringify(fields.spec ?? {})},
                    'discussions', ${fields.step ?? "assist"}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    /** A run on an item: `initiation` the comment that started it. */
    run(n: number, itemN: number, status: string, initiation: number | null = null, endedAt: number | null = null): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, started_at, ended_at, synced_seq, updated_at)
            VALUES (${ids.run(n)}, ${ids.item(itemN)}, ${ASSISTANT}, 'assist', ${null}, ${status}, ${initiation === null ? null : ids.comment(initiation)}, 40, ${endedAt}, -1, 50)`,
      );
    },
    /** One stored event of a run. */
    event(runN: number, seq: number, type: string, payload: unknown): void {
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${ids.run(runN)}, ${seq}, ${41 + seq}, ${type}, ${JSON.stringify(payload)})`);
    },
    /** A comment by `who`, under a run and a parent where given. */
    comment(
      n: number,
      itemN: number,
      who: "human" | "agent" | "engine",
      fields: { runN?: number; parentN?: number; body?: string; kind?: string; options?: string[] } = {},
    ): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${ids.comment(n)}, ${ids.item(itemN)}, ${who}, ${who === "agent" ? ASSISTANT : who === "human" ? LOCAL_PERSON_ID : null},
                    ${fields.runN === undefined ? null : ids.run(fields.runN)}, ${fields.parentN === undefined ? null : ids.comment(fields.parentN)},
                    ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "note"}, ${fields.options === undefined ? null : JSON.stringify(fields.options)}, '[]', 0, ${null}, ${30 + n})`,
      );
    },
    /** A request of the assistant on a comment, open unless said. */
    mention(commentN: number, status = "open"): void {
      db.run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${ids.comment(commentN)}, 'agent', ${ASSISTANT}, ${status})`);
    },
    /** A file on a comment. */
    file(itemN: number, commentN: number): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${id(0x71000 + itemN * 16 + commentN)}, ${ids.item(itemN)}, ${ids.comment(commentN)}, '/nonexistent/eo-ported/a.png', 'a.png', 'image/png', 3, 1, 45)`,
      );
    },
    /** A custom module. */
    module(n: number): void {
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, created_at, updated_at, archived_at, forked_from_module_id)
            VALUES (${ids.module(n)}, ${`module-${n}`}, ${`Module ${n}`}, 'Does a thing.', 'export default 1', '{}', 1, 1, ${null}, ${null})`,
      );
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in supervisor.

let asked: { fn: string; args: unknown[] }[] = [];

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in supervisor was asked ${fn}`);
};

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  cancelRun: (...args: unknown[]) => void asked.push({ fn: "cancelRun", args: JSON.parse(JSON.stringify(args)) as unknown[] }),
  steerRun: unexpected("steerRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  notifyStateChange: (...args: unknown[]) => void asked.push({ fn: "notifyStateChange", args: JSON.parse(JSON.stringify(args)) as unknown[] }),
  itemLock: {
    isHeld: unexpected("itemLock.isHeld"),
    tryClaim: unexpected("itemLock.tryClaim"),
    release: unexpected("itemLock.release"),
  } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
};

// ---------------------------------------------------------------------------------------------
// The cases.

/** A chat with a finished turn, a question batch, EO's offer, a waiting message and a file. */
function talkedIn(r: Rows): void {
  r.board();
  r.chat(1);
  r.chat(2);
  r.comment(1, 1, "human", { body: "Plan the release." });
  r.mention(1, "addressed");
  r.file(1, 1);
  r.run(1, 1, "succeeded", 1, 90);
  r.event(1, 0, "reasoning", { text: "Thinking." });
  r.event(1, 1, "tool_call", { name: "Read", args: { path: "a.ts" } });
  r.event(1, 2, "file_edit", { path: "a.ts" });
  r.event(1, 3, "tool_call", { name: "StructuredOutput", args: {} });
  r.comment(2, 1, "agent", { runN: 1, body: "Here is the plan." });
  r.comment(3, 1, "agent", { runN: 1, kind: "question", body: "Which day?", options: ["Monday", "Friday"] });
  r.comment(4, 1, "engine", { body: "Keep going?", options: ["Yes", "No"] });
  r.comment(5, 1, "human", { body: "And the notes." });
  r.mention(5);
  r.comment(6, 2, "human", { body: "Older chat." });
}

const CASES: Case[] = [
  {
    what: "assist:open on an empty board starts a chat; opening again changes nothing; a send is numbered and watched",
    arrange: (r) => r.board(),
    calls: () => [
      { channel: "assist:open" },
      { channel: "assist:open" },
      { channel: "assist:open", payload: { extra: true } },
      { channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "  Hello there.  " } },
      { channel: "assist:send", payload: { page: { route: "/chat", params: {} }, conversationId: null, body: "And again.", interrupt: true } },
      { channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "   " } },
      { channel: "assist:new" },
      { channel: "assist:open" },
    ],
  },
  {
    what: "a chat with a finished turn: the view, its pages, its steps, a withdrawal, a fork and the watcher",
    arrange: talkedIn,
    calls: (ids) => [
      { channel: "assist:resume", payload: { conversationId: ids.item(1) } },
      { channel: "assist:earlier", payload: { conversationId: ids.item(1), before: ids.comment(4), limit: 2 } },
      { channel: "assist:earlier", payload: { conversationId: ids.item(1), before: ids.comment(4) } },
      { channel: "assist:earlier", payload: { conversationId: MISSING, before: ids.comment(4) } },
      { channel: "assist:earlier", payload: { conversationId: ids.item(1), before: ids.comment(4), limit: 0 } },
      { channel: "runs:steps", payload: { runId: ids.run(1) } },
      { channel: "runs:live", payload: { runId: ids.run(1) } },
      { channel: "runs:live", payload: { runId: MISSING } },
      { channel: ITEMS_CHANGED, payload: { itemId: ids.item(1) } },
      { channel: "assist:withdraw", payload: { conversationId: ids.item(1), messageId: ids.comment(2) } },
      { channel: "assist:withdraw", payload: { conversationId: ids.item(1), messageId: ids.comment(5) } },
      { channel: ITEMS_CHANGED, payload: { itemId: ids.item(1) } },
      { channel: "assist:fork", payload: { conversationId: ids.item(1), messageId: MISSING } },
      { channel: "assist:fork", payload: { conversationId: ids.item(1), messageId: ids.comment(3) } },
      { channel: "assist:reorder", payload: { conversationId: ids.item(1), index: 0 } },
      { channel: "assist:reorder", payload: { conversationId: MISSING, index: 0 } },
      { channel: "assist:reorder", payload: { conversationId: ids.item(1), index: -1 } },
    ],
  },
  {
    what: "a chat's settings: kept, refused, and said as a resync",
    arrange: talkedIn,
    calls: (ids) => [
      { channel: "assist:resume", payload: { conversationId: ids.item(1) } },
      { channel: "assist:settings", payload: { conversationId: ids.item(1), model: "  other  ", reasoningEffort: "max", showReasoning: false } },
      { channel: "assist:settings", payload: { conversationId: ids.item(1), model: "   ", suggestReplies: false } },
      { channel: "assist:settings", payload: { conversationId: ids.item(1), reasoningEffort: "extreme" } },
      { channel: "assist:settings", payload: { conversationId: ids.item(1), model: 3 } },
      { channel: "assist:settings", payload: { conversationId: MISSING } },
      { channel: "assist:resume", payload: { conversationId: ids.item(2) } },
      { channel: "assist:resume", payload: { conversationId: MISSING } },
    ],
  },
  {
    what: "a turn running: its words so far, the live run, a message queued behind it, stopped and cleared",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.comment(1, 1, "human", { body: "Write it." });
      r.mention(1, "addressed");
      r.run(1, 1, "running", 1);
      r.event(1, 0, "output", { text: '{"message":"Half a sen' });
      r.event(1, 1, "tool_call", { name: "Grep", args: { pattern: "x" } });
      r.event(1, 3, "output", { text: "tence" });
      r.comment(2, 1, "human", { body: "Also this." });
      r.mention(2);
    },
    calls: (ids) => [
      { channel: "assist:open" },
      { channel: "runs:live", payload: { runId: ids.run(1) } },
      { channel: "runs:steps", payload: { runId: ids.run(1) } },
      { channel: ITEMS_CHANGED, payload: { itemId: ids.item(1) } },
      { channel: "assist:stop", payload: { conversationId: ids.item(1) } },
      { channel: ITEMS_CHANGED, payload: { itemId: ids.item(1) } },
      { channel: "assist:clear" },
      { channel: "assist:remove", payload: { conversationId: ids.item(1) } },
    ],
  },
  {
    what: "a module's scenario chat: opened, sent to, refused, and cleared",
    arrange: (r) => {
      r.board();
      r.module(1);
      r.module(2);
    },
    calls: (ids) => [
      { channel: "scenario:open", payload: { moduleId: ids.module(1) } },
      { channel: "scenario:open", payload: { moduleId: MISSING } },
      { channel: "scenario:send", payload: { moduleId: ids.module(1), conversationId: null, body: " Try the empty case. " } },
      { channel: "scenario:send", payload: { moduleId: ids.module(2), conversationId: null, body: "" } },
      { channel: "scenario:clear", payload: { moduleId: ids.module(1) } },
      { channel: "scenario:open", payload: { moduleId: ids.module(1) } },
    ],
  },
  {
    what: "no system agent: the view says so, and a send is refused",
    arrange: (r) => {
      r.board();
      r.setting("noop", 1);
    },
    calls: () => [
      { channel: "assist:open" },
      { channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: null, body: "Hello." } },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let scratch: string;
let stopWatching: () => void = () => {};

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  scratch = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
  stopWatching = watchAssistDeltas(handle.db, (conversationId) => assistDeltaView(handle.db, conversationId));
});

afterAll(() => {
  stopWatching();
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
});

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** The ids a case minted renamed in order of first appearance; what the rows or payloads held kept. */
function steadied(recorded: { tables: unknown; calls: Record<string, unknown>[]; after: unknown }): { calls: unknown[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const call of recorded.calls) collect(call.payload);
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
    calls: recorded.calls.map(({ channel, payload, now, ...made }) => ({ channel, ...(payload === undefined ? {} : { payload }), now, ...(rename(made) as object) })),
    after: rename(recorded.after),
  };
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function answer(call: Call): Promise<unknown> {
  const payload = call.payload === undefined ? undefined : structuredClone(call.payload);
  if (call.channel !== ITEMS_CHANGED) return dispatchIpc(call.channel, payload);
  emitPush("items:changed", payload as { itemId: string });
  return null;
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
  const planned = recordedCase.calls(ids);
  try {
    for (const call of planned) {
      const now = call.now ?? NOW;
      asked = [];
      pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await answer(call);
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
  return { what: recordedCase.what, tables, ...steadied({ tables, calls, after: snapshot(db) }) };
}

it("records what the assistant's view answers, writes, pushes and asks, as the Rust must", async () => {
  const cases: unknown[] = [];
  let base = 1;
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase, base++));
  const called = new Set(CASES.flatMap((recordedCase, index) => recordedCase.calls(idsOf(index + 1)).map((call) => call.channel)));
  const expected = [...CHANNELS, ...DOORS, ITEMS_CHANGED].sort().join();
  if ([...called].sort().join() !== expected) throw new Error("every channel this slice ports must be recorded, and only those");
  holdTo("ported-assist-view.json", { channels: CHANNELS, doors: DOORS, tables: TABLES, cases });
});
