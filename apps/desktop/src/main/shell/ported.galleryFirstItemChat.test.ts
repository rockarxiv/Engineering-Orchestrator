import { LOCAL_PERSON_ID } from "@eo/core";
import { sql } from "drizzle-orm";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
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
 * W8 LC-1 (rust/W8.md): `gallery:openFirstItemChat`, the needs check's way on for a template with
 * no job, recorded for `rust/eo-core/src/core/channels/gallery/mod.rs`' `open_first_item_chat` and
 * `assist_publish::open_briefed_assist`, which the core answers where it holds the assistant's
 * room.
 *
 * The real backend: `registerAllHandlers` on a migrated database, the bundled templates this build
 * ships, an index that never answers, each call through `dispatchIpc` with the clock stopped. The
 * engine is a stand-in that keeps every nudge it is given. Each case starts from the migrated
 * database's own rows, with each id the migration minted renamed so the start is the same on every
 * run, and what the case arranges over them; each call records its answer, the engine's nudges and
 * the pushes, and each case its rows before and after. Ids the backend minted are renamed in order
 * of first appearance. apps/shell's `tests/ported/gallery_first_item_chat.rs` replays them.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

vi.mock("../ipc/runtimeCommands.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../ipc/runtimeCommands.js")>()),
  signedInBackends: async () => ["claude"],
}));

const NOW = 1_750_000_000_000;
const PREFIX = "01900000-0000-7000-8000-";
const id = (n: number): string => `${PREFIX}${n.toString(16).padStart(12, "0")}`;
const GALLERY = resolve(dirname(fileURLToPath(import.meta.url)), "../../../resources/gallery");

const PROJECT = id(0x91);
const BARE = id(0x92);
const OTHER = id(0x93);
const REPORTS = id(0x51);
const LATER = id(0x52);
const ELSEWHERE = id(0x53);

/** Every table the chat is written into, or read from. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "key_counters",
  "items",
  "transitions",
  "comments",
  "comment_mentions",
  "runs",
] as const;

interface Call {
  payload: unknown;
}

interface Case {
  what: string;
  /** Whether the migration's system agent is left enabled. */
  assistant: boolean;
  calls: Call[];
}

const opened = (fields: Record<string, unknown> = {}) => ({ projectId: PROJECT, slug: "weekly-report", pipelineId: null, ...fields });

const CASES: Case[] = [
  {
    what: "opened: on the board Use this answered with, on the project's own when none is named or the named one is another project's, from a token's template",
    assistant: true,
    calls: [{ payload: opened({ pipelineId: LATER }) }, { payload: opened() }, { payload: opened({ pipelineId: ELSEWHERE, slug: "inbox-triage" }) }, { payload: opened({ pipelineId: id(0x5f) }) }],
  },
  {
    what: "refused: no such template, one republished since, no such project, a malformed payload; a project with no pipeline of its own opened on a shared one",
    assistant: true,
    calls: [
      { payload: opened({ slug: "nowhere" }) },
      { payload: opened({ token: "0123456789abcdef0123456789abcdef" }) },
      { payload: opened({ projectId: id(0x9f) }) },
      { payload: opened({ projectId: BARE }) },
      { payload: { projectId: 5, slug: "", pipelineId: 7 } },
      { payload: undefined },
    ],
  },
  {
    what: "no system agent to talk to",
    assistant: false,
    calls: [{ payload: opened() }],
  },
];

function arrange(db: Db, recordedCase: Case): void {
  db.run(sql`INSERT OR REPLACE INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
  for (const [projectId, name, prefix] of [
    [PROJECT, "Shop", "SHOP"],
    [BARE, "Bare", "BARE"],
    [OTHER, "Other", "OTH"],
  ] as const) {
    db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${projectId}, ${name}, ${prefix}, 1, 1)`);
    // A chat is a feature (`openAssistConversation`).
    db.run(
      sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
          VALUES (${id(0x7000 + projectId.length + Number.parseInt(projectId.slice(-2), 16))}, ${projectId}, 'developer', 'feature', 'Feature', 'Features', 1, '[]', '{}', 1)`,
    );
  }
  for (const [pipelineId, projectId, name, position] of [
    [REPORTS, PROJECT, "Reports", 0],
    [LATER, PROJECT, "Later", 1],
    [ELSEWHERE, OTHER, "Elsewhere", 2],
  ] as const) {
    db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at) VALUES (${pipelineId}, ${projectId}, ${name}, ${null}, ${position}, 1, 1)`);
  }
  // The migration's own System agent answers, or nothing does.
  if (!recordedCase.assistant) db.run(sql`UPDATE agents SET enabled = 0 WHERE role = 'system'`);
  db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', ${JSON.stringify(OTHER)}, 0)`);
}

// ---------------------------------------------------------------------------------------------
// The stand-in engine.

let nudged: unknown[] = [];

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in engine was asked ${fn}`);
};

const engine = {
  resumeItem: unexpected("resumeItem"),
  cancelRun: unexpected("cancelRun"),
  steerRun: unexpected("steerRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  notifyStateChange: (...args: unknown[]) => void nudged.push({ fn: "notifyStateChange", args: JSON.parse(JSON.stringify(args)) as unknown }),
  offerWork: unexpected("offerWork"),
  prewarmConversation: unexpected("prewarmConversation"),
  suggestedReplyMade: unexpected("suggestedReplyMade"),
} as unknown as EngineHandle;

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let userData: string;
let seeded: Record<string, Record<string, unknown>[]>;

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  // The index is unreachable: the bundled set is the whole gallery.
  vi.stubGlobal("fetch", () => Promise.reject(new Error("offline")));
  handle = openMigratedTestDb();
  // The ids the migrations write themselves are the same in any database; one they mint is not.
  const twin = openMigratedTestDb();
  const elsewhere = new Set(JSON.stringify(snapshot(twin.db)).match(UUIDS) ?? []);
  twin.close();
  const migrated = new Set((JSON.stringify(snapshot(handle.db)).match(UUIDS) ?? []).filter((found) => elsewhere.has(found)));
  seeded = startSteadied(snapshot(handle.db), migrated) as Record<string, Record<string, unknown>[]>;
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform, galleryDirectory: GALLERY });
});

afterAll(() => {
  vi.unstubAllGlobals();
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

/** Every id the backend minted renamed in order of first appearance: the case's own (`01900000-…`), the local person and the start's keep theirs. */
function steadied<T>(recorded: T, kept: Set<string>): T {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (minted.startsWith(PREFIX) || minted === LOCAL_PERSON_ID || kept.has(minted)) return minted;
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, name);
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, rename(entry)]));
    return value;
  };
  return rename(recorded) as T;
}

/** The migrated rows, the same on every run: a time after `NOW` pinned to 1, each id the migration minted named in order. */
function startSteadied(rows: Record<string, unknown[]>, migrated: Set<string>): Record<string, unknown[]> {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (migrated.has(minted) || minted === LOCAL_PERSON_ID) return minted;
    const named = names.get(minted) ?? `0000eeee-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const steady = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, name);
    if (typeof value === "number") return value > NOW ? 1 : value;
    if (Array.isArray(value)) return value.map(steady);
    if (typeof value === "object" && value !== null && !(value instanceof Uint8Array)) return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, steady(entry)]));
    return value;
  };
  return steady(rows) as Record<string, unknown[]>;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/** A value as an SQL literal. */
function literal(value: unknown): string {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "number" || typeof value === "bigint") return String(value);
  if (typeof value === "string") return `'${value.split("'").join("''")}'`;
  throw new Error(`A seeded value EO cannot write back: ${JSON.stringify(value)}`);
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  for (const table of TABLES) {
    for (const row of seeded[table] ?? []) {
      const columns = Object.keys(row);
      db.run(sql.raw(`INSERT INTO "${table}" (${columns.map((column) => `"${column}"`).join(", ")}) VALUES (${columns.map((column) => literal(row[column])).join(", ")})`));
    }
  }
  arrange(db, recordedCase);
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  let pushes: unknown[] = [];
  const bridge = bridgePushChannels({ send: (wireChannel, payload) => pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) });
  const calls: unknown[] = [];
  try {
    for (const call of recordedCase.calls) {
      nudged = [];
      pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now: NOW });
      let result: unknown;
      try {
        result = await dispatchIpc("gallery:openFirstItemChat", call.payload === undefined ? undefined : structuredClone(call.payload));
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now: NOW,
        result: JSON.parse(JSON.stringify(result ?? null)) as unknown,
        engine: JSON.parse(JSON.stringify(nudged)) as unknown,
        pushes: JSON.parse(JSON.stringify(pushes)) as unknown,
      });
    }
  } finally {
    bridge();
  }
  return steadied({ what: recordedCase.what, tables, calls, after: snapshot(db) }, new Set(JSON.stringify(seeded).match(UUIDS) ?? []));
}

it("records what the first item's chat answers, writes, pushes and nudges, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-gallery-first-item-chat.json", { tables: TABLES, gallery: "apps/desktop/resources/gallery", cases });
});
