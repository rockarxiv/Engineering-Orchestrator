import { LOCAL_PERSON_ID, type DiscussionView } from "@eo/core";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPosted, onMentionSettled } from "../db/commentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { assistDeltaSeq, nextAssistDelta, watchAssistDeltas, watchesAssistDeltas, ASSIST_DELTA_SNAPSHOTS } from "../ipc/assistDeltas.js";
import { emitPush, onPush } from "../ipc/push.js";
import { openBriefedChat } from "../roles/briefedChat.js";
import { loadRolePrompt, PLACEHOLDER_PREFIX, promptFiles, promptHash, syncRolePrompts } from "../roles/prompts.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";
import { steadied } from "../testing/unportedRecorder.js";

/**
 * W7d S11, the assistant (rust/W7D.md): the synchronous parts of the assistant that are not the
 * supervisor's, recorded function by function for apps/shell's core — `roles/prompts.ts`'s files
 * (`loadRolePrompt`, `syncRolePrompts`, into `core/roles/prompts.rs`), `roles/briefedChat.ts`
 * (`core/roles/briefed_chat.rs`) and `ipc/assistDeltas.ts`'s numbering (`core/roles/assist_deltas.rs`).
 * `tests/ported/assistant.rs` replays it.
 *
 * Each case starts from the rows a migrated database is born with that hold no moment of their
 * own (the `discussions` pipeline and the key counters), adds its own with fixed ids and times,
 * and calls one function after another with the clock stopped where the call says. Recorded per
 * call: its arguments, what it returned or threw, what it announced, what it pushed; and every row
 * afterwards.
 *
 * The prompts directory is the case's own (`prompts`, written to a fresh directory on both sides,
 * and named `<prompts>` in the arguments). The deltas are kept per database there; each case here
 * starts with none, as the replay does. A view is handed over whole: what `conversationView` would
 * draw is the channels' (S13b), not this recording's.
 */

const NOW = 1_770_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const P1 = id(0x91);
const PIPE = id(0x51);
const SYSTEM = id(0xe2);
const AGENT = (n: number): string => id(0xa00 + n);
const CHAT = (n: number): string => id(0x1000 + n);
const MESSAGE = (n: number): string => id(0x2000 + n);

const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "key_counters",
  "items",
  "comments",
  "comment_mentions",
];

const FUNCTIONS = ["loadRolePrompt", "syncRolePrompts", "openBriefedChat", "assistDeltaSeq", "nextAssistDelta", "watchesAssistDeltas", "itemsChanged"] as const;

interface Call {
  fn: (typeof FUNCTIONS)[number];
  args?: unknown[];
  at?: number;
}

interface Case {
  what: string;
  /** The prompt files, by name, in the case's prompts directory. */
  prompts?: Record<string, string>;
  arrange: (db: Db) => void;
  calls: Call[];
}

function base(db: Db): void {
  db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
  db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at, archived_at) VALUES (${P1}, 'Shop', 'SHOP', NULL, 1, 1, NULL)`);
  for (const [typeId, project] of [
    [id(0x70), null],
    [id(0x71), P1],
  ] as const) {
    db.run(
      sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
          VALUES (${typeId}, ${project}, 'developer', 'feature', 'Feature', 'Features', 1, '{}', '{}', 1)`,
    );
  }
  db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${P1}, 'Delivery', NULL, 1, 1)`);
  db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${SYSTEM}, 'System', 'system', 'test', 'm', 'x', '{}', 1, 0)`);
}

function agent(db: Db, n: number, role: string, instructions: string, fields: { promptHash?: string | null; deletedAt?: number | null } = {}): void {
  db.run(
    sql`INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, enabled, updated_at, deleted_at, revision)
        VALUES (${AGENT(n)}, ${`Agent ${n}`}, ${role}, 'test', 'm', ${instructions}, ${fields.promptHash ?? null}, '{}', 1, 0, ${fields.deletedAt ?? null}, 3)`,
  );
}

/** The role prompts each role's file is named by in the registry in force. */
const FILES = promptFiles();
const file = (role: string): string => {
  const name = FILES[role];
  if (name === undefined) throw new Error(`no prompt file for ${role}`);
  return name;
};

const IMPLEMENTER = "You implement the work.\n\nReport what you did.";
const REVIEWER = "You review the work.";
const SYSTEM_PROMPT = "You are the assistant.";

/** A message as `conversationView` draws one, in `DiscussionMessage`'s order. */
function message(n: number, fields: Partial<Record<string, unknown>> = {}): Record<string, unknown> {
  return {
    id: MESSAGE(n),
    authorType: "human",
    authorName: "You",
    body: `Said ${n}`,
    attachments: [],
    kind: "note",
    parentId: null,
    runId: null,
    options: null,
    canAnswer: false,
    createdAt: NOW + n,
    canApprove: false,
    approves: null,
    moduleSlug: null,
    moduleReplaced: null,
    moduleChange: null,
    cards: null,
    approvalWithdrawn: null,
    proposedType: null,
    proposal: null,
    status: null,
    turn: null,
    ...fields,
  };
}

const SETTINGS = { agentId: SYSTEM, agentName: "System", provider: "claude", model: null };

/** A view of chat `n` carrying these messages. */
function view(n: number, messages: Record<string, unknown>[], fields: Partial<Record<string, unknown>> = {}): DiscussionView {
  return {
    id: CHAT(n),
    key: `ASK-${n}`,
    startedAt: NOW,
    closedAt: null,
    thinking: false,
    thinkingSince: null,
    liveOutput: "",
    liveActivity: [],
    liveTurn: null,
    activeRunId: null,
    earlier: 0,
    settings: SETTINGS,
    messages,
    ...fields,
  } as unknown as DiscussionView;
}

const CASES: Case[] = [
  // ── prompts.ts's files ──────────────────────────────────────────
  {
    what: "each role's prompt is its file read whole and trimmed; a role no pack ships one for has none",
    prompts: { [file("implementer")]: `  ${IMPLEMENTER}\n`, [file("reviewer")]: REVIEWER, [file("system")]: `${SYSTEM_PROMPT}\n\n` },
    arrange: base,
    calls: [{ fn: "loadRolePrompt", args: ["implementer"] }, { fn: "loadRolePrompt", args: ["reviewer"] }, { fn: "loadRolePrompt", args: ["system"] }, { fn: "loadRolePrompt", args: ["qa"] }],
  },
  {
    what: "an unedited prompt is brought up to the shipped one, a current one is given its provenance, an edited one is reported, and a deleted agent or a role with no prompt is left alone",
    prompts: { [file("implementer")]: `${IMPLEMENTER}\n`, [file("reviewer")]: REVIEWER, [file("system")]: SYSTEM_PROMPT },
    arrange: (db) => {
      base(db);
      // The seed's placeholder.
      agent(db, 1, "implementer", `${PLACEHOLDER_PREFIX} for the implementer`);
      // Already the shipped text, with no provenance yet.
      agent(db, 2, "reviewer", REVIEWER);
      // Already the shipped text, its provenance recorded.
      agent(db, 3, "reviewer", REVIEWER, { promptHash: promptHash(REVIEWER) });
      // An older text EO wrote, still as it wrote it.
      agent(db, 4, "implementer", "The old implementer prompt.", { promptHash: promptHash("  The old implementer prompt.\n") });
      // Somebody's edit of what EO wrote.
      agent(db, 5, "implementer", "My own implementer prompt.", { promptHash: promptHash("The old implementer prompt.") });
      // No provenance, and not a text EO shipped.
      agent(db, 6, "system", "Somebody's afternoon.");
      // Deleted (EO-350): its instructions were cleared on purpose.
      agent(db, 7, "implementer", "", { deletedAt: 9 });
      // A role nobody ships a prompt for.
      agent(db, 8, "qa", "Check it.");
    },
    calls: [
      { fn: "syncRolePrompts", at: 5 },
      { fn: "syncRolePrompts", at: 10 },
    ],
  },
  {
    what: "a prompt file holding only whitespace is no prompt",
    prompts: { [file("implementer")]: "  \n\n", [file("reviewer")]: REVIEWER, [file("system")]: SYSTEM_PROMPT },
    arrange: (db) => {
      base(db);
      agent(db, 1, "implementer", `${PLACEHOLDER_PREFIX} for the implementer`);
    },
    calls: [{ fn: "loadRolePrompt", args: ["implementer"] }, { fn: "syncRolePrompts" }],
  },

  // ── briefedChat.ts ──────────────────────────────────────────────
  {
    what: "a briefed chat is a new chat with the pipeline pinned to EO's brief, which asks the assistant where one is named and nobody otherwise",
    arrange: base,
    calls: [
      { fn: "openBriefedChat", args: [{ projectId: P1, pipelineId: PIPE, brief: "Resolve the held update.\n\nRead the details first.", asking: SYSTEM }] },
      { fn: "openBriefedChat", args: [{ projectId: P1, pipelineId: PIPE, brief: "Nobody is asked @System.", asking: null }], at: 7 },
      { fn: "openBriefedChat", args: [{ projectId: null, pipelineId: PIPE, brief: "On no project.", asking: SYSTEM }], at: 9 },
      { fn: "openBriefedChat", args: [{ projectId: P1, pipelineId: id(0x5f), brief: "A pipeline that is not there.", asking: SYSTEM }], at: 11 },
    ],
  },

  // ── assistDeltas.ts ─────────────────────────────────────────────
  {
    what: "the first view served starts a chat's deltas at 0; each change is the next number with what is new or reads differently; nothing changed spends no number",
    arrange: base,
    calls: [
      { fn: "watchesAssistDeltas", args: [CHAT(1)] },
      { fn: "nextAssistDelta", args: [view(1, [message(1)])] },
      { fn: "assistDeltaSeq", args: [view(1, [message(1, { status: "queued" })])] },
      { fn: "watchesAssistDeltas", args: [CHAT(1)] },
      { fn: "nextAssistDelta", args: [view(1, [message(1, { status: "queued" })])] },
      { fn: "nextAssistDelta", args: [view(1, [message(1, { status: "processing" })])] },
      { fn: "nextAssistDelta", args: [view(1, [message(1), message(2, { authorType: "agent", authorName: "System", parentId: MESSAGE(1), body: "Nothing is waiting on you: To Do is empty." })])] },
      // One gone, one reordered, and the stretch moved past an older message.
      { fn: "nextAssistDelta", args: [view(1, [message(2, { authorType: "agent", authorName: "System" }), message(1)])] },
      { fn: "nextAssistDelta", args: [view(1, [message(2, { authorType: "agent", authorName: "System" }), message(1)], { earlier: 1 })] },
      { fn: "nextAssistDelta", args: [view(1, [message(1)], { earlier: 1 })] },
      // Unicode and quotes digest as JSON writes them.
      { fn: "nextAssistDelta", args: [view(1, [message(1, { body: "Ça marche — \"done\" ✓   é" })], { earlier: 1 })] },
    ],
  },
  {
    what: "a change to the chat's key, start, close or settings is a resync; a view served behind the last delta publishes the boundary first and carries its number",
    arrange: base,
    calls: [
      { fn: "assistDeltaSeq", args: [view(2, [message(1)])] },
      { fn: "nextAssistDelta", args: [view(2, [message(1)], { closedAt: NOW + 50 })] },
      { fn: "nextAssistDelta", args: [view(2, [message(1)], { closedAt: NOW + 50, settings: { ...SETTINGS, model: "m" } })] },
      { fn: "nextAssistDelta", args: [view(2, [message(1)], { closedAt: NOW + 50, settings: { ...SETTINGS, model: "m" } })] },
      { fn: "assistDeltaSeq", args: [view(2, [message(1), message(3)], { closedAt: NOW + 50, settings: { ...SETTINGS, model: "m" } })] },
      { fn: "assistDeltaSeq", args: [view(2, [message(1), message(3)], { closedAt: NOW + 50, settings: { ...SETTINGS, model: "m" } })] },
      { fn: "nextAssistDelta", args: [view(2, [message(1), message(3)], { key: "ASK-99", closedAt: NOW + 50, settings: { ...SETTINGS, model: "m" } })] },
    ],
  },
  {
    what: "the watcher sends a delta for a watched chat only, nothing for one that is no assistant chat any more, and a resync when its view cannot be worked out",
    arrange: base,
    calls: [
      { fn: "itemsChanged", args: [CHAT(3), view(3, [message(1)])] },
      { fn: "assistDeltaSeq", args: [view(3, [message(1)])] },
      { fn: "itemsChanged", args: [CHAT(3), view(3, [message(1), message(2)])] },
      { fn: "itemsChanged", args: [CHAT(3), view(3, [message(1), message(2)])] },
      { fn: "itemsChanged", args: [CHAT(3), null] },
      { fn: "itemsChanged", args: [CHAT(3), { throws: "the view could not be read" }] },
      // Its snapshot let go: the next change is a resync, and it is held again from there.
      { fn: "itemsChanged", args: [CHAT(3), view(3, [message(1), message(2)])] },
      { fn: "itemsChanged", args: [CHAT(3), view(3, [message(1), message(2, { body: "Edited" })])] },
    ],
  },
  {
    what: `only ${ASSIST_DELTA_SNAPSHOTS} chats' snapshots are held: the least recently used is let go, and its next change is a resync`,
    arrange: base,
    calls: [
      ...Array.from({ length: ASSIST_DELTA_SNAPSHOTS + 1 }, (_, n): Call => ({ fn: "assistDeltaSeq", args: [view(100 + n, [message(1)])] })),
      { fn: "nextAssistDelta", args: [view(100, [message(1)])] },
      { fn: "nextAssistDelta", args: [view(101, [message(1)])] },
      { fn: "nextAssistDelta", args: [view(101 + ASSIST_DELTA_SNAPSHOTS, [message(1), message(2)])] },
    ],
  },
];

let handle: DbHandle;
let born: Record<string, unknown[]>;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const seeded = snapshot(handle.db, TABLES);
  const discussions = (row: unknown): boolean => {
    const fields = row as Record<string, unknown>;
    return fields["id"] === "discussions" || fields["pipeline_id"] === "discussions";
  };
  born = {
    pipelines: (seeded["pipelines"] ?? []).filter(discussions),
    pipeline_steps: (seeded["pipeline_steps"] ?? []).filter(discussions),
    step_routes: (seeded["step_routes"] ?? []).filter(discussions),
    key_counters: seeded["key_counters"] ?? [],
  };
});

afterAll(() => {
  handle.close();
});

function insertRows(target: Db, table: string, tableRows: unknown[]): void {
  for (const row of tableRows as Record<string, unknown>[]) {
    const columns = Object.keys(row);
    target.run(
      sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
        columns.map((column) => sql.identifier(column)),
        sql`, `,
      )}) VALUES (${sql.join(
        columns.map((column) => sql`${row[column]}`),
        sql`, `,
      )})`,
    );
  }
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  fired: unknown[];
  pushes: unknown[];
}

function record(target: Db, recordedCase: Case): unknown {
  target.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) target.run(sql.raw(`DELETE FROM "${table}"`));
  for (const table of TABLES) insertRows(target, table, born[table] ?? []);
  recordedCase.arrange(target);
  target.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(target, TABLES);

  const dir = mkdtempSync(join(tmpdir(), "eo-prompts-"));
  for (const [name, text] of Object.entries(recordedCase.prompts ?? {})) writeFileSync(join(dir, name), text);
  // The deltas are kept per database: a key of the case's own starts it with none.
  const deltas = {} as Db;
  let viewOf: (conversationId: string) => DiscussionView | null = () => null;
  const stopWatching = watchAssistDeltas(deltas, (conversationId) => viewOf(conversationId));

  const heard: { fired: unknown[]; pushes: unknown[] } = { fired: [], pushes: [] };
  const stops = [
    onCommentPosted(target, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onMentionSettled(target, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onPush("assist:delta", (payload) => heard.pushes.push({ channel: "assist:delta", payload })),
  ];
  const table: Record<(typeof FUNCTIONS)[number], (...args: never[]) => unknown> = {
    loadRolePrompt: (role: string) => loadRolePrompt(role, dir),
    syncRolePrompts: () => syncRolePrompts(target, dir),
    openBriefedChat: (input: Parameters<typeof openBriefedChat>[1]) => openBriefedChat(target, input),
    assistDeltaSeq: (shown: DiscussionView) => assistDeltaSeq(deltas, shown),
    nextAssistDelta: (shown: DiscussionView) => nextAssistDelta(deltas, shown),
    watchesAssistDeltas: (conversationId: string) => watchesAssistDeltas(deltas, conversationId),
    itemsChanged: (itemId: string, now: DiscussionView | { throws: string } | null) => {
      viewOf = () => {
        if (now !== null && "throws" in now) throw new Error(now.throws);
        return now;
      };
      emitPush("items:changed", { itemId });
    },
  };

  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = NOW + (call.at ?? 0);
      vi.setSystemTime(now);
      const args = call.args ?? [];
      heard.fired = [];
      heard.pushes = [];
      const recorded: Recorded = { fn: call.fn, args, now, fired: [], pushes: [] };
      try {
        const returned = (table[call.fn] as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      recorded.fired = heard.fired;
      recorded.pushes = heard.pushes;
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    for (const stop of stops) stop();
    stopWatching();
    rmSync(dir, { recursive: true, force: true });
  }
  const steady = steadied(calls, tables, snapshot(target, TABLES));
  return { what: recordedCase.what, prompts: recordedCase.prompts ?? {}, tables, calls: steady.calls, after: steady.after };
}

it("records what the assistant's parts outside the supervisor do, as apps/shell's core must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...FUNCTIONS].sort());
  holdTo("ported-assistant.json", { functions: FUNCTIONS, tables: TABLES, cases });
});
