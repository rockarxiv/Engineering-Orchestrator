import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C8b (rust/W8.md): the assistant's presses, recorded for `rust/eo-core/src/core/channels/
 * assist_presses.rs` and what it reaches (`core::trials::{design, making, save}`).
 *
 * The real backend: `registerAllHandlers` on a migrated database, each request through
 * `dispatchIpc` (the contract's parse of the payload and of the answer), the clock stopped at the
 * case's `now`. Only the supervisor is a stand-in, every question asked of it recorded with what
 * it answered: a warm backend is always started, and a suggested reply was passed on after every
 * run but the one numbered `UNMADE`.
 *
 * apps/shell's `tests/ported/assist_presses.rs` replays every case through the Rust.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const CHAT_TYPE = id(0x72);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const WORKSPACE = id(0xa2);
const ASSISTANT = id(0xe1);
const MISSING = id(0xfff);
const UNMADE = 9;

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
  "modules",
  "module_versions",
  "module_trial_grants",
  "key_counters",
  "items",
  "item_deps",
  "transitions",
  "comments",
  "comment_mentions",
  "runs",
  "trial_rounds",
  "trial_outcomes",
  "trial_stops",
  "suggested_reply_uses",
] as const;

/** The presses this slice ports natively. */
const CHANNELS: IpcChannel[] = ["assist:prewarm", "assist:suggestionUsed", "assist:approveDesign"];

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
// A design the assistant returned: a person's Check, then Done or Dropped, and one test item
// expected to wait there.

const step = (stepId: string, position: number, name: string, isTerminal = false) => ({
  id: stepId,
  position,
  name,
  type: "user",
  agent: null,
  entryAction: null,
  instructionsSummary: null,
  isTerminal,
  planMode: false,
});

const DRAFT = {
  rationale: "A person checks it.",
  entryStepId: "check",
  target: { newPipeline: "Hotfix" },
  steps: [step("check", 0, "Check"), step("done", 1, "Done", true), step("dropped", 2, "Dropped", true)],
  routes: [
    { fromStepId: "check", resultKey: "approve", label: "Approve", tone: "success", target: "done", position: 0 },
    { fromStepId: "check", resultKey: "reject", label: "Reject", tone: "danger", target: "dropped", position: 1 },
  ],
};

const planTo = (stepId: string) => ({
  items: [{ key: "login", title: "Fix the login", body: "The login form rejects valid passwords.", type: "story", workspaceId: null, expected: { stepId, criteria: "it reaches a person" } }],
  steps: [],
});

const outcome = (trial: unknown) => ({ message: "Here is a Hotfix pipeline.", questions: [], proposals: [], draft: DRAFT, ...(trial === undefined ? {} : { trial }) });

type Rows = ReturnType<typeof rows>;

function rows(db: Db, ids: Ids) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    /** One project with a folder, its board and item types, the person, and the System agent unless said. */
    board(system = true): void {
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
      if (system) {
        db.run(
          sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
              VALUES (${ASSISTANT}, 'System', 'system', 'claude', 'm', 'x', '{"effort":"high"}', 1, 0)`,
        );
      }
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
            VALUES (${WORKSPACE}, ${PROJECT}, 'folder', '{"path":"/tmp"}', 0, 1, 1)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_TODO}, ${PIPE}, 0, 'To do', 'user', 0)`);
      this.setting("ui.activeProjectId", PROJECT);
    },
    /** An assistant chat (`step` "assist") or a module's scenario thread ("scenario"). */
    chat(n: number, fields: { step?: string; archivedAt?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${ids.item(n)}, ${`ASK-${n}`}, ${CHAT_TYPE}, ${`Chat ${n}`}, ${null}, ${PROJECT}, '{}',
                    'discussions', ${fields.step ?? "assist"}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    /** A finished assistant turn on a chat, returning `parsed`. */
    run(n: number, itemN: number, parsed: unknown = null): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, result, started_at, ended_at, synced_seq, updated_at)
            VALUES (${ids.run(n)}, ${ids.item(itemN)}, ${ASSISTANT}, 'assist', 'assist', 'succeeded', ${null},
                    ${parsed === null ? null : JSON.stringify({ parsed })}, ${40 + n}, ${41 + n}, -1, 50)`,
      );
    },
    /** A comment by `who`, under a run and a parent where given. */
    comment(n: number, itemN: number, who: "human" | "agent", fields: { runN?: number; parentN?: number; body?: string; kind?: string } = {}): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${ids.comment(n)}, ${ids.item(itemN)}, ${who}, ${who === "agent" ? ASSISTANT : LOCAL_PERSON_ID},
                    ${fields.runN === undefined ? null : ids.run(fields.runN)}, ${fields.parentN === undefined ? null : ids.comment(fields.parentN)},
                    ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "note"}, ${null}, '[]', 0, ${null}, ${30 + n})`,
      );
    },
    /** A turn that answered with a draft card: its message, then the card. */
    designed(runN: number, itemN: number, messageN: number, trial: unknown): void {
      this.run(runN, itemN, outcome(trial));
      this.comment(messageN, itemN, "agent", { runN, parentN: 1, body: "Here is a Hotfix pipeline." });
      this.comment(messageN + 1, itemN, "agent", { runN, parentN: 1, body: "A person checks it.", kind: "decision" });
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in supervisor.

let asked: { fn: string; args: unknown[]; returned?: unknown }[] = [];
let unmadeRun = "";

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
  prewarmConversation: (...args: unknown[]) => {
    asked.push({ fn: "prewarmConversation", args: copied(args), returned: true });
    return Promise.resolve(true);
  },
  suggestedReplyMade: (...args: unknown[]) => {
    const made = args[1] !== unmadeRun;
    asked.push({ fn: "suggestedReplyMade", args: copied(args), returned: made });
    return made;
  },
};

// ---------------------------------------------------------------------------------------------
// The cases.

const CASES: Case[] = [
  {
    what: "assist:prewarm: a live assistant chat is warmed; an archived one, a scenario thread or a missing one is not",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2, { archivedAt: 25 });
      r.chat(3, { step: "scenario" });
    },
    calls: (ids) => [
      { channel: "assist:prewarm", payload: { conversationId: ids.item(1) } },
      { channel: "assist:prewarm", payload: { conversationId: ids.item(2) } },
      { channel: "assist:prewarm", payload: { conversationId: ids.item(3) } },
      { channel: "assist:prewarm", payload: { conversationId: MISSING } },
      { channel: "assist:prewarm", payload: { conversationId: 3 } },
      { channel: "assist:prewarm" },
    ],
  },
  {
    what: "assist:prewarm with no system agent warms nothing",
    arrange: (r) => {
      r.board(false);
      r.chat(1);
    },
    calls: (ids) => [{ channel: "assist:prewarm", payload: { conversationId: ids.item(1) } }],
  },
  {
    what: "assist:suggestionUsed: each action once and in order, for a run of this chat that made one",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2);
      r.run(1, 1);
      r.run(2, 1);
      r.run(3, 2);
      r.run(UNMADE, 1);
    },
    calls: (ids) => [
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "accepted" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "shown", extra: 1 } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "shown" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "sent", edited: false } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "accepted" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "dismissed", by: "left" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "sent", edited: true } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(1), action: "sent", edited: true } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(2), action: "shown" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(2), action: "dismissed", by: "typed_over" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(2), action: "accepted" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(3), action: "shown" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(UNMADE), action: "shown" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: MISSING, action: "shown" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(2), action: "kept" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(2), action: "sent" } },
      { channel: "assist:suggestionUsed", payload: { conversationId: ids.item(1), runId: ids.run(2), action: "dismissed", by: "never" } },
    ],
  },
  {
    what: "assist:approveDesign: refused for what is not a design card (a turn whose plan does not fit its draft posts none), then approved once",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2, { step: "scenario" });
      r.comment(1, 1, "human", { body: "Make me a Hotfix pipeline, tested first." });
      r.designed(1, 1, 2, undefined);
      r.designed(2, 1, 4, planTo("nowhere"));
      r.designed(3, 1, 6, planTo("check"));
    },
    calls: (ids) => [
      { channel: "assist:approveDesign", payload: { conversationId: MISSING, messageId: ids.comment(7) } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(2), messageId: ids.comment(7) } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: MISSING } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: ids.comment(1) } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: ids.comment(2) } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: ids.comment(3) } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: ids.comment(5) } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: ids.comment(7) } },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: ids.comment(7) }, now: NOW + 1000 },
      { channel: "assist:approveDesign", payload: { conversationId: ids.item(1) } },
    ],
  },
  {
    what: "assist:approveDesign: a superseded design card is refused, and nothing is made",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.comment(1, 1, "human", { body: "Make me a Hotfix pipeline, tested first." });
      r.designed(1, 1, 2, planTo("check"));
      r.designed(2, 1, 4, planTo("check"));
    },
    calls: (ids) => [{ channel: "assist:approveDesign", payload: { conversationId: ids.item(1), messageId: ids.comment(3) } }],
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

/**
 * The ids a write minted renamed in order of first appearance, as `steadyIds` renames them, but
 * inside a longer string (a trial's design, a round's plan) as well as whole, with one name each
 * wherever it appears, so the file is the same on every run; the replay's `minted` names them the
 * same way.
 */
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
  unmadeRun = ids.run(UNMADE);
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

it("records what the assistant's presses answer, write, push and ask, as the Rust must", async () => {
  const cases: unknown[] = [];
  let base = 1;
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase, base++));
  const called = new Set(CASES.flatMap((recordedCase, index) => recordedCase.calls(idsOf(index + 1)).map((call) => call.channel)));
  if ([...called].sort().join() !== [...CHANNELS].sort().join()) throw new Error("every press this slice ports must be recorded, and only those");
  holdTo("ported-assist-presses.json", steadied({ channels: CHANNELS, tables: TABLES, cases }));
});
