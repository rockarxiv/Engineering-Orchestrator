import { copyFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import { migrateCarriedSchemas } from "../actionDefinitionAdoption.js";
import { openDb, type Db, type DbHandle } from "../db/client.js";
import { runMigrations } from "../db/migrate.js";
import { ensureCurrentVersion } from "../db/repos/index.js";
import { compareTemplateVersions, loadTemplateHistory, type TemplateHistory, type TemplateVersion } from "../gallery/history.js";
import { backfillPipelineOrigins } from "../gallery/origins.js";
import { splitSharedPipelinesOrHold } from "../gallery/sharedPipelines.js";
import { applyTemplateUpdates } from "../gallery/templateUpdates.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform, sourceTreeResources } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";
import { deliveryProject, ITEM, PROJECT, SECOND_ITEM, story } from "../testing/scenarios/seed.js";

/**
 * W8 LA-2 (rust/W8.md): a pipeline's held template update, its template status, moving a step's
 * work off it, and what a role's action is handed, as the core answers them
 * (`rust/eo-core/src/core/channels/pipelines/{held,step_items}.rs`).
 *
 * Each case starts from a database the backend's migrations built with their clock and dice
 * stopped (as `ported.templates.test.ts` stops them), arranges the scenarios' Delivery on it —
 * through the template passes `startMain` runs, so a held update is held as it is in life — and
 * then makes calls in turn through the real handlers (`registerAllHandlers`, `dispatchIpc`) with
 * the clock stopped, or runs a statement between calls. Each call records its answer, pushes,
 * shell effects and what it asked of the engine; each case its rows before (every table that has
 * any) and the tables a call changed, after.
 *
 * Ids come from one counter (`00000000-0000-7000-8000-<n>`), restarted for each case, so the
 * file is the same on every run. The replay is `apps/shell/tests/ported/held_updates.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const ids = vi.hoisted(() => ({ next: 0 }));
vi.mock("@eo/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@eo/core")>()),
  uuidv7: () => `00000000-0000-7000-8000-${(++ids.next).toString(16).padStart(12, "0")}`,
}));

/** 2026-11-03 09:00 UTC: the day after the scenarios' seed. */
const NOW = Date.UTC(2026, 10, 3, 9, 0, 0);
const DAY = 86_400_000;
/** A moment for the migrations' `strftime('%s', 'now')`, as the migrations' recorder stops it. */
const NOW_SECONDS = 1_767_225_600;
const DELIVERY = "software-feature-to-merge";
const PIPE = "default";

const PREFIX = "01900000-0000-7000-8000-";
const id = (n: number): string => `${PREFIX}${n.toString(16).padStart(12, "0")}`;
const ARI = id(0xa1a);
const ADMIN_DEVICE = id(0xd0a);
const ARI_DEVICE = id(0xd0b);
const CHAT = id(0xc4a);
const THIRD_ITEM = id(0xc3);
const FOURTH_ITEM = id(0xc4);
const RUN = id(0xf1);
const NEW_PIPE = id(0x5a);

const CHANNELS: IpcChannel[] = [
  "pipeline:updateConflict",
  "pipeline:templateStatus",
  "pipeline:keepOwnVersion",
  "record:updateConflict",
  "record:templateStatus",
  "record:resolveUpdateConflict",
  "pipeline:moveStepItems",
  "roleActions:inspect",
];

type Call = { channel: IpcChannel; payload?: unknown; now?: number } | { sql: string };
type Graph = { steps: Record<string, unknown>[]; routes: Record<string, unknown>[]; entryStepId: string | null };

interface Arranged {
  /** The graph of the version Delivery is on, as `pipeline:versions` hands it to Restore. */
  graph: Graph;
}

interface Case {
  what: string;
  arrange: (db: Db, history: TemplateHistory) => Promise<void> | void;
  calls: (arranged: Arranged) => Call[];
}

const seeded = (): string[] => {
  const delivery = deliveryProject("claude");
  const rows = delivery.seed.flatMap(({ table, rows }) =>
    rows.map((row) => {
      const columns = Object.keys(row);
      const values = Object.values(row).map((value) => (typeof value === "string" ? `'${value.replaceAll("'", "''")}'` : String(value)));
      return `INSERT INTO "${table}" (${columns.map((column) => `"${column}"`).join(", ")}) VALUES (${values.join(", ")})`;
    }),
  );
  return [
    ...rows,
    ...(delivery.sql ?? []),
    story(ITEM, "SC-1", "First"),
    `INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '"${PROJECT}"', 1)`,
    `UPDATE people SET is_admin = 1 WHERE id = '${LOCAL_PERSON_ID}'`,
    `INSERT INTO people (id, name, created_at, is_admin) VALUES ('${ARI}', 'Ari', 2, 0)`,
    `INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES ('${ADMIN_DEVICE}', '${LOCAL_PERSON_ID}', 'desk', 'h1', 3), ('${ARI_DEVICE}', '${ARI}', 'laptop', 'h2', 4)`,
  ];
};

/** A channel's answer during an arrangement, or a throw: nothing recorded. */
async function arrangedAnswer<T>(channel: IpcChannel, payload: unknown): Promise<T> {
  const answer = (await dispatchIpc(channel, payload)) as { ok: boolean; data?: unknown; error?: { message: string } };
  if (!answer.ok) throw new Error(`${channel}: ${answer.error?.message ?? "refused"}`);
  return answer.data as T;
}

/** The graph of the version `PIPE` is on, off-board steps and all, as a save takes it back. */
function versionGraph(db: Db): Graph | null {
  const [row] = db.all<{ steps: string; routes: string; entry_step_id: string | null }>(
    sql.raw(`SELECT steps, routes, entry_step_id FROM pipeline_versions WHERE id = (SELECT current_version_id FROM pipelines WHERE id = '${PIPE}')`),
  );
  return row === undefined ? null : { steps: JSON.parse(row.steps) as Graph["steps"], routes: JSON.parse(row.routes) as Graph["routes"], entryStepId: row.entry_step_id };
}

const run = (db: Db, statements: string[]): void => {
  for (const statement of statements) db.run(sql.raw(statement));
};

/** The history as an older build shipped it: each template's versions up to `last`. */
function through(history: TemplateHistory, last: Record<string, string>): TemplateHistory {
  const kept = new Map<string, readonly TemplateVersion[]>();
  for (const [slug, versions] of history) {
    const limit = last[slug];
    const older = versions.filter((version) => limit === undefined || compareTemplateVersions(version.version, limit) <= 0);
    if (older.length > 0) kept.set(slug, older);
  }
  return kept;
}

/** `startMain`'s template passes, from `migrateCarriedSchemas` to the updates. */
function atStart(db: Db, history: TemplateHistory): void {
  migrateCarriedSchemas(db);
  backfillPipelineOrigins(db, history);
  splitSharedPipelinesOrHold(db, { isTheRecord: false });
  applyTemplateUpdates(db, history, { isTheRecord: false });
}

/** Delivery on the template's 1.1, the person's own label on Done, then this build's history: held. */
function held(db: Db, history: TemplateHistory): void {
  run(db, seeded());
  atStart(db, through(history, { [DELIVERY]: "1.1" }));
  run(db, [`UPDATE pipeline_steps SET results = json_set(results, '$[0].label', 'Ship it') WHERE id = 'ready_to_merge'`]);
  atStart(db, history);
  const [open] = db.all<{ id: string }>(sql.raw(`SELECT id FROM pipeline_update_conflicts WHERE resolved_at IS NULL`));
  if (open === undefined) throw new Error("no update was held");
}

const refusals = (channel: IpcChannel, payloads: unknown[]): Call[] => payloads.map((payload) => ({ channel, payload }));

const renamed = (graph: Graph, stepId: string, name: string): Graph => ({
  ...graph,
  steps: graph.steps.map((step) => (step.id === stepId ? { ...step, name } : step)),
});

const CASES: Case[] = [
  {
    what: "a held update, read on both halves, refused to a person who is not an admin, then kept",
    arrange: held,
    calls: () => [
      { channel: "pipeline:templateStatus", payload: { pipelineId: PIPE } },
      { channel: "pipeline:updateConflict", payload: { pipelineId: PIPE } },
      { channel: "record:templateStatus", payload: { pipelineId: PIPE } },
      { channel: "record:updateConflict", payload: { pipelineId: PIPE } },
      { channel: "record:resolveUpdateConflict", payload: { deviceId: ARI_DEVICE, pipelineId: PIPE, resolution: "kept" } },
      { channel: "record:resolveUpdateConflict", payload: { deviceId: id(0xdead), pipelineId: PIPE, resolution: "kept" } },
      { channel: "pipeline:keepOwnVersion", payload: { pipelineId: PIPE } },
      { channel: "pipeline:templateStatus", payload: { pipelineId: PIPE } },
      { channel: "pipeline:templateStatus", payload: { pipelineId: PIPE }, now: NOW + 10 * DAY },
      { channel: "pipeline:updateConflict", payload: { pipelineId: PIPE } },
      { channel: "pipeline:keepOwnVersion", payload: { pipelineId: PIPE } },
      { channel: "record:resolveUpdateConflict", payload: { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "kept" } },
    ],
  },
  {
    what: "a held update an admin keeps through the record",
    arrange: held,
    calls: () => [
      { channel: "record:resolveUpdateConflict", payload: { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "kept", templateStepIds: { todo: "todo" } } },
      { channel: "record:templateStatus", payload: { pipelineId: PIPE } },
    ],
  },
  {
    what: "a held update resolved by a draft published from its chat, after the drafts it refuses",
    arrange: (db, history) => {
      held(db, history);
      run(db, [`UPDATE pipeline_update_conflicts SET chat_id = '${CHAT}' WHERE resolved_at IS NULL`]);
      ensureCurrentVersion(db, PIPE);
    },
    calls: ({ graph }) => {
      const draft = renamed(graph, "ready_to_merge", "Shipped");
      const publish = (fields: Record<string, unknown>): Call => ({
        channel: "record:resolveUpdateConflict",
        payload: { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "published", ...fields },
      });
      return [
        publish({ chatId: null, graph: draft }),
        publish({ chatId: id(0xc4b), graph: draft }),
        publish({ chatId: CHAT }),
        publish({ chatId: CHAT, graph: draft, templateStepIds: { nope: "todo" } }),
        publish({ chatId: CHAT, graph: draft, templateStepIds: { todo: "zzz" } }),
        publish({ chatId: CHAT, graph: draft, templateStepIds: { todo: "review" } }),
        publish({ chatId: CHAT, graph: draft, templateStepIds: { todo: "todo", review: "todo" } }),
        publish({ chatId: CHAT, graph: { ...draft, entryStepId: "nowhere" } }),
        publish({ chatId: CHAT, graph: draft, templateStepIds: { ready_to_merge: "ready_to_merge" } }),
        { channel: "pipeline:templateStatus", payload: { pipelineId: PIPE } },
        { channel: "pipeline:updateConflict", payload: { pipelineId: PIPE } },
        publish({ chatId: CHAT, graph: draft }),
      ];
    },
  },
  {
    what: "an update applied without a conflict, a pipeline from no template and one that is not there",
    arrange: (db, history) => {
      run(db, seeded());
      atStart(db, through(history, { [DELIVERY]: "1.1" }));
      atStart(db, history);
      run(db, [`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at) VALUES ('${NEW_PIPE}', '${PROJECT}', 'Own', 5, 1, 1)`]);
    },
    calls: () => [
      { channel: "pipeline:templateStatus", payload: { pipelineId: PIPE } },
      { channel: "pipeline:templateStatus", payload: { pipelineId: PIPE }, now: NOW + 30 * DAY },
      { channel: "record:templateStatus", payload: { pipelineId: PIPE } },
      { channel: "pipeline:updateConflict", payload: { pipelineId: PIPE } },
      { channel: "pipeline:keepOwnVersion", payload: { pipelineId: PIPE } },
      { channel: "pipeline:templateStatus", payload: { pipelineId: NEW_PIPE } },
      { channel: "pipeline:updateConflict", payload: { pipelineId: NEW_PIPE } },
      { channel: "pipeline:keepOwnVersion", payload: { pipelineId: NEW_PIPE } },
      { channel: "record:updateConflict", payload: { pipelineId: NEW_PIPE } },
      { channel: "pipeline:templateStatus", payload: { pipelineId: id(0x5f) } },
      { channel: "pipeline:updateConflict", payload: { pipelineId: id(0x5f) } },
      { channel: "pipeline:keepOwnVersion", payload: { pipelineId: id(0x5f) } },
      { channel: "record:resolveUpdateConflict", payload: { deviceId: ADMIN_DEVICE, pipelineId: id(0x5f), resolution: "kept" } },
      { channel: "record:resolveUpdateConflict", payload: { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "published", chatId: CHAT, graph: null } },
    ],
  },
  {
    what: "work moved off a step that is going, around what is archived, running or on an older version",
    arrange: async (db, history) => {
      run(db, seeded());
      atStart(db, history);
      ensureCurrentVersion(db, PIPE);
      run(db, [
        story(SECOND_ITEM, "SC-2", "Second", "review"),
        story(THIRD_ITEM, "SC-3", "Third", "review"),
        story(FOURTH_ITEM, "SC-4", "Fourth", "review"),
        `UPDATE items SET step_id = 'review' WHERE id = '${ITEM}'`,
        `UPDATE items SET pipeline_version_id = (SELECT current_version_id FROM pipelines WHERE id = '${PIPE}')`,
        `UPDATE items SET archived_at = ${NOW - DAY} WHERE id = '${SECOND_ITEM}'`,
        `INSERT INTO runs (id, item_id, action, step_id, status) VALUES ('${RUN}', '${THIRD_ITEM}', 'review', 'review', 'running')`,
      ]);
      // Version 2 adds a QA step; the fourth item is on it, the rest are still on version 1.
      const drawn = versionGraph(db);
      if (drawn === null) throw new Error("no version 1 to draw from");
      const qa = { ...drawn.steps.find((step) => step.id === "ready_to_merge"), id: "qa", name: "QA", position: 40, results: [] };
      const saved = await arrangedAnswer<{ saved: boolean }>("pipeline:save", { pipelineId: PIPE, ...drawn, steps: [...drawn.steps, qa] });
      if (!saved.saved) throw new Error(`version 2 was not saved: ${JSON.stringify(saved)}`);
      run(db, [`UPDATE items SET pipeline_version_id = (SELECT current_version_id FROM pipelines WHERE id = '${PIPE}') WHERE id = '${FOURTH_ITEM}'`]);
    },
    calls: () => [
      { channel: "pipeline:moveStepItems", payload: { fromStepId: "review", toStepId: "qa" } },
      { channel: "pipeline:moveStepItems", payload: { fromStepId: "review", toStepId: "todo" } },
      { channel: "pipeline:moveStepItems", payload: { fromStepId: "review", toStepId: "todo" } },
      { channel: "pipeline:moveStepItems", payload: { fromStepId: "nowhere", toStepId: "todo" } },
      { channel: "pipeline:moveStepItems", payload: { fromStepId: "review", toStepId: "nowhere" } },
      { channel: "pipeline:moveStepItems", payload: { fromStepId: "review", toStepId: "review" } },
      { sql: `UPDATE runs SET status = 'succeeded' WHERE id = '${RUN}'` },
      { channel: "pipeline:moveStepItems", payload: { fromStepId: "review", toStepId: "qa" } },
    ],
  },
  {
    what: "what a role's action is handed, and the steps a change to it would reach",
    arrange: async (db, history) => {
      run(db, seeded());
      atStart(db, history);
      // Version 2 renames Review; the item still finishes on version 1, which an older build
      // filed before Review routed its question.
      ensureCurrentVersion(db, PIPE);
      run(db, [`UPDATE items SET pipeline_version_id = (SELECT current_version_id FROM pipelines WHERE id = '${PIPE}')`]);
      const drawn = versionGraph(db);
      if (drawn === null) throw new Error("no version 1 to draw from");
      const saved = await arrangedAnswer<{ saved: boolean }>("pipeline:save", { pipelineId: PIPE, ...renamed(drawn, "review", "Check") });
      if (!saved.saved) throw new Error(`version 2 was not saved: ${JSON.stringify(saved)}`);
      run(db, [
        `UPDATE pipeline_versions SET routes = (SELECT json_group_array(json(value)) FROM json_each(pipeline_versions.routes) WHERE json_extract(value, '$.id') != 'r_review_asks') WHERE pipeline_id = '${PIPE}' AND number = 1`,
      ]);
    },
    calls: () => [
      { channel: "roleActions:inspect", payload: { role: "reviewer", action: "review" } },
      { channel: "roleActions:inspect", payload: { role: "implementer", action: "implement" } },
      { channel: "roleActions:inspect", payload: { role: "implementer", action: "polish" } },
      { channel: "roleActions:inspect", payload: { role: "nobody", action: "review" } },
      {
        sql: `INSERT INTO action_definitions (id, role, action, description, results, created_at, updated_at) VALUES ('${id(0xad1)}', 'implementer', 'polish', 'Polish it.', '[{"key":"done","label":"Done","meaning":"It shines."}]', 1, 1)`,
      },
      { channel: "roleActions:inspect", payload: { role: "implementer", action: "polish" } },
    ],
  },
  {
    what: "payloads the contract refuses",
    arrange: (db) => run(db, seeded()),
    calls: () => [
      ...refusals("pipeline:updateConflict", [undefined, {}, { pipelineId: "" }, { pipelineId: 4 }]),
      ...refusals("pipeline:templateStatus", [undefined, { pipelineId: "" }]),
      ...refusals("pipeline:keepOwnVersion", [null, { pipelineId: [] }]),
      ...refusals("record:updateConflict", [{}, { pipelineId: "" }]),
      ...refusals("record:templateStatus", [{ pipelineId: null }]),
      ...refusals("record:resolveUpdateConflict", [
        {},
        { deviceId: "", pipelineId: PIPE, resolution: "kept" },
        { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "dropped" },
        { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "kept", chatId: 3 },
        { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "kept", templateStepIds: { todo: "" } },
        { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "kept", templateStepIds: { "": "todo" } },
        { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "kept", templateStepIds: { "": "", review: 1 } },
        { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "published", graph: { steps: [], routes: [] } },
        { deviceId: ADMIN_DEVICE, pipelineId: PIPE, resolution: "published", graph: { steps: [{}], routes: [], entryStepId: null } },
      ]),
      ...refusals("pipeline:moveStepItems", [undefined, {}, { fromStepId: "review" }, { fromStepId: 1, toStepId: 2 }]),
      ...refusals("roleActions:inspect", [undefined, {}, { role: "reviewer" }, { role: 1, action: "review" }]),
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

const unexpected =
  (name: string) =>
  (): never => {
    throw new Error(`The engine was asked ${name}, which nothing here should ask.`);
  };

const asked: unknown[] = [];

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  steerRun: unexpected("steerRun"),
  notifyStateChange: (...args: unknown[]) => {
    asked.push({ fn: "notifyStateChange", args });
  },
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

type Client = { prepare: (source: string) => { raw: () => { all: () => unknown[][] } }; function: (name: string, options: object, fn: (...args: unknown[]) => unknown) => void };

function clientOf(handle: DbHandle): Client {
  return (handle.db as unknown as { $client: Client }).$client;
}

/** The migrations' clock and dice, stopped as `ported.migrations.test.ts` stops them, on the migrating connection only. */
function steady(client: Client): void {
  let drawn = 0;
  client.function("strftime", {}, (format: unknown, at: unknown) => {
    if (format !== "%s" || at !== "now") throw new Error(`strftime(${String(format)}, ${String(at)}) is not overridden`);
    return String(NOW_SECONDS);
  });
  client.function("unixepoch", {}, (modifier: unknown) => {
    if (modifier !== "subsec") throw new Error(`unixepoch(${String(modifier)}) is not overridden`);
    return NOW_SECONDS + 0.25;
  });
  client.function("randomblob", {}, (size: unknown) => {
    drawn += 1;
    const bytes = Buffer.alloc(Number(size));
    for (let i = 0; i < bytes.length; i++) bytes[i] = (drawn * 131 + i * 17 + 7) % 256;
    return bytes;
  });
  client.function("random", { safeIntegers: true }, () => {
    drawn += 1;
    return BigInt(drawn) * 1_000_003n;
  });
}

/** Every ordinary table but drizzle's journal, SQLite's own and FTS5's. */
function tablesOf(client: Client): string[] {
  const objects = client.prepare("SELECT name, sql FROM sqlite_master WHERE type = 'table' ORDER BY name").raw().all() as [string, string | null][];
  const virtual = objects.filter(([, text]) => (text ?? "").startsWith("CREATE VIRTUAL TABLE")).map(([name]) => name);
  return objects
    .map(([name]) => name)
    .filter((name) => !virtual.includes(name) && !virtual.some((table) => name.startsWith(`${table}_`)) && !name.startsWith("sqlite_") && name !== "__drizzle_migrations");
}

let scratch = "";
let migrated = "";
let userData = "";

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "log").mockImplementation(() => {});
  scratch = mkdtempSync(join(tmpdir(), "eo-ported-held-"));
  migrated = join(scratch, "migrated.db");
  const migrating = openDb(migrated);
  try {
    steady(clientOf(migrating));
    runMigrations(migrating.db, sourceTreeResources().migrations);
  } finally {
    migrating.close();
  }
});

afterAll(() => {
  vi.useRealTimers();
  clearHandlerRegistry();
  removeScratch(scratch);
  if (userData !== "") removeScratch(userData);
});

const rowsOf = (db: Db, table: string): unknown[] => db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`));

async function record(recordedCase: Case, index: number, history: TemplateHistory): Promise<unknown> {
  const path = join(scratch, `case-${index}.db`);
  copyFileSync(migrated, path);
  const handle = openDb(path);
  const db = handle.db;
  clearHandlerRegistry();
  const platform = fakePlatform();
  if (userData !== "") removeScratch(userData);
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(db, engine, { platform, galleryDirectory: sourceTreeResources().gallery });
  ids.next = 0;
  const names = tablesOf(clientOf(handle));
  vi.useFakeTimers({ toFake: ["Date"], now: NOW - DAY });
  let arranged: Arranged = { graph: { steps: [], routes: [], entryStepId: null } };
  try {
    await recordedCase.arrange(db, history);
    arranged = { graph: versionGraph(db) ?? arranged.graph };
  } finally {
    vi.useRealTimers();
  }
  const start = Object.fromEntries(names.map((table) => [table, rowsOf(db, table)]));
  const tables = Object.fromEntries(Object.entries(start).filter(([, rows]) => rows.length > 0));

  const heard: { effects: unknown[]; pushes: unknown[] } = { effects: [], pushes: [] };
  const listening = [
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];
  const calls: unknown[] = [];
  try {
    for (const call of recordedCase.calls(arranged)) {
      if ("sql" in call) {
        db.run(sql.raw(call.sql));
        calls.push(call);
        continue;
      }
      const now = call.now ?? NOW;
      heard.effects = [];
      heard.pushes = [];
      asked.length = 0;
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc(call.channel, call.payload === undefined ? undefined : structuredClone(call.payload));
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        ...call,
        now,
        result: JSON.parse(JSON.stringify(result ?? null)),
        effects: JSON.parse(JSON.stringify(heard.effects)),
        pushes: JSON.parse(JSON.stringify(heard.pushes)),
        engine: JSON.parse(JSON.stringify(asked)),
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  const after = Object.fromEntries(
    names.map((table) => [table, rowsOf(db, table)] as const).filter(([table, rows]) => JSON.stringify(rows) !== JSON.stringify(start[table])),
  );
  handle.close();
  return { what: recordedCase.what, names, tables, calls, after };
}

it("records what a held update, a step's clearance and a role's action answer, write and push, as the Rust must", async () => {
  const history = loadTemplateHistory(sourceTreeResources().gallery);
  const cases: unknown[] = [];
  for (const [index, recordedCase] of CASES.entries()) cases.push(await record(recordedCase, index, history));
  holdTo("ported-held-updates.json", { channels: CHANNELS, cases });
}, 60_000);
