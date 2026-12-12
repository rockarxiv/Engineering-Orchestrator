import { copyFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import { migrateCarriedSchemas } from "../actionDefinitionAdoption.js";
import { openDb, type Db, type DbHandle } from "../db/client.js";
import { runMigrations } from "../db/migrate.js";
import { ensureCurrentVersion, syncItemTypes } from "../db/repos/index.js";
import { defaultPacks } from "../engine.js";
import { compareTemplateVersions, loadTemplateHistory, type TemplateHistory, type TemplateVersion } from "../gallery/history.js";
import { backfillPipelineOrigins } from "../gallery/origins.js";
import { splitSharedPipelinesOrHold } from "../gallery/sharedPipelines.js";
import { applyTemplateUpdates } from "../gallery/templateUpdates.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { itemTypeContributions } from "../packs/pack.js";
import { fakePlatform, sourceTreeResources } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";
import { deliveryProject, ITEM, PROJECT, story, SYSTEM } from "../testing/scenarios/seed.js";

/**
 * W8 LB-3 (rust/W8.md): the assistant's draft card read for Publish, published as a new pipeline
 * or on the record that holds its template update, marked published, and the chat about a held
 * template update opened on both halves (`assist:openUpdateConflict`, `record:updateConflictChat`),
 * as the core answers them (`rust/eo-core/src/core/channels/assist_publish.rs`,
 * `core::roles::update_conflict_chat`).
 *
 * Each case starts from a database the backend's migrations built with their clock and dice
 * stopped, arranges the scenarios' Delivery on it through the template passes `startMain` runs
 * (as `ported.heldUpdates.test.ts` does, so a held update is held as it is in life), adds the
 * assistant's chats and the turns that answered with a draft, then makes calls in turn through the
 * real handlers (`registerAllHandlers`, `dispatchIpc`) with the clock stopped. Each call records
 * its answer, pushes, shell effects and what it asked of the engine; each case its rows before
 * (every table that has any) and the tables a call changed, after.
 *
 * Ids come from one counter (`00000000-0000-7000-8000-<n>`), restarted for each case, so the
 * file is the same on every run. The replay is `apps/shell/tests/ported/assist_publish.rs`.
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
const MISSING = id(0xfff);
const chatId = (n: number): string => id(0xc400 + n);
const commentId = (n: number): string => id(0xc500 + n);
const runId = (n: number): string => id(0xc600 + n);

const CHANNELS: IpcChannel[] = [
  "assist:draft",
  "assist:draftPublished",
  "assist:publishNew",
  "assist:publishOnRecord",
  "assist:openUpdateConflict",
  "record:updateConflictChat",
];

type Call = { channel: IpcChannel; payload?: unknown; now?: number } | { sql: string };
type Graph = { steps: Record<string, unknown>[]; routes: Record<string, unknown>[]; entryStepId: string | null };

interface Arranged {
  /** The held update's id, where one is held. */
  conflictId: string;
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

/** The graph of the version `PIPE` is on, off-board steps and all. */
function versionGraph(db: Db): Graph {
  const [row] = db.all<{ steps: string; routes: string; entry_step_id: string | null }>(
    sql.raw(`SELECT steps, routes, entry_step_id FROM pipeline_versions WHERE id = (SELECT current_version_id FROM pipelines WHERE id = '${PIPE}')`),
  );
  if (row === undefined) throw new Error("no version to draw from");
  return { steps: JSON.parse(row.steps) as Graph["steps"], routes: JSON.parse(row.routes) as Graph["routes"], entryStepId: row.entry_step_id };
}

const run = (db: Db, statements: string[]): void => {
  for (const statement of statements) db.run(sql.raw(statement));
};

/** The seed, and every installed pack's item types on its project, as `startMain` gives them. */
function seed(db: Db): void {
  run(db, seeded());
  syncItemTypes(db, itemTypeContributions(defaultPacks({ db })));
}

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
  seed(db);
  atStart(db, through(history, { [DELIVERY]: "1.1" }));
  run(db, [`UPDATE pipeline_steps SET results = json_set(results, '$[0].label', 'Ship it') WHERE id = 'ready_to_merge'`]);
  atStart(db, history);
  ensureCurrentVersion(db, PIPE);
}

/** Delivery on this build's template, nothing held. */
function current(db: Db, history: TemplateHistory): void {
  seed(db);
  atStart(db, history);
}

const heldId = (db: Db): string => {
  const [open] = db.all<{ id: string }>(sql.raw(`SELECT id FROM pipeline_update_conflicts WHERE resolved_at IS NULL`));
  return open?.id ?? "";
};

// ---------------------------------------------------------------------------------------------
// The assistant's chats, and the turns that answered with a draft.

/** An assistant chat (`step` "assist"), on Delivery's project. */
function chat(n: number, fields: { archivedAt?: number } = {}): string {
  return (
    `INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at) ` +
    `VALUES ('${chatId(n)}', 'ASK-${n}', (SELECT id FROM item_types WHERE slug = 'feature'), 'Chat ${n}', NULL, '${PROJECT}', '{}', ` +
    `'discussions', 'assist', ${fields.archivedAt ?? "NULL"}, 20, 20)`
  );
}

/** A comment by `who` on chat `chatN`, at `at`, under a run and a parent where given. */
function comment(n: number, chatN: number, who: "human" | "agent", at: number, fields: { runN?: number; parentN?: number; body?: string; kind?: string } = {}): string {
  const body = (fields.body ?? `Comment ${n}`).replaceAll("'", "''");
  return (
    `INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at) ` +
    `VALUES ('${commentId(n)}', '${chatId(chatN)}', '${who}', '${who === "agent" ? SYSTEM : LOCAL_PERSON_ID}', ` +
    `${fields.runN === undefined ? "NULL" : `'${runId(fields.runN)}'`}, ${fields.parentN === undefined ? "NULL" : `'${commentId(fields.parentN)}'`}, ` +
    `'${body}', '${fields.kind ?? "note"}', NULL, '[]', 0, NULL, ${at})`
  );
}

/**
 * A person's ask (comment `n`), then the assistant's turn on it: run `n`, its message (comment
 * `n + 1`) and its draft card (comment `n + 2`), each at `at`.
 */
function turn(n: number, chatN: number, at: number, draft: unknown, trial?: unknown): string[] {
  const outcome = { message: "Here is the pipeline.", questions: [], proposals: [], draft, ...(trial === undefined ? {} : { trial }) };
  return [
    comment(n, chatN, "human", at, { body: "Change the pipeline, please." }),
    `INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, result, started_at, ended_at, synced_seq, updated_at) ` +
      `VALUES ('${runId(n)}', '${chatId(chatN)}', '${SYSTEM}', 'assist', 'assist', 'succeeded', NULL, ` +
      `'${JSON.stringify({ parsed: outcome }).replaceAll("'", "''")}', ${at}, ${at}, -1, ${at})`,
    comment(n + 1, chatN, "agent", at, { runN: n, parentN: n, body: "Here is the pipeline." }),
    comment(n + 2, chatN, "agent", at, { runN: n, parentN: n, body: "The draft.", kind: "decision" }),
  ];
}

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

/** A new pipeline: a person's Check, then Done or Dropped. */
const HOTFIX = {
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

/** Delivery as it stands, as a draft for it says it, with `name` on its Done step. */
function deliveryDraft(db: Db, doneName: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  const graph = versionGraph(db);
  const agents = new Map(db.all<{ id: string; name: string }>(sql.raw(`SELECT id, name FROM agents`)).map((agent) => [agent.id, agent.name]));
  return {
    rationale: "Done is Shipped now.",
    entryStepId: graph.entryStepId,
    target: { pipelineId: PIPE },
    steps: graph.steps
      .filter((each) => each.offBoard !== true)
      .map((each) => ({
        id: each.id,
        position: each.position,
        name: each.id === "ready_to_merge" ? doneName : each.name,
        type: each.type,
        agent: typeof each.agentId === "string" ? (agents.get(each.agentId) ?? null) : null,
        entryAction: each.entryAction,
        instructionsSummary: each.instructionsSummary ?? null,
        isTerminal: each.isTerminal,
        planMode: each.planMode ?? false,
      })),
    routes: graph.routes.map((route) => ({
      fromStepId: route.fromStepId,
      resultKey: route.resultKey,
      label: route.label,
      tone: route.tone,
      target: route.target,
      position: route.position,
    })),
    ...extra,
  };
}

const conflictChat = (n: number): string => `UPDATE pipeline_update_conflicts SET chat_id = '${chatId(n)}' WHERE resolved_at IS NULL`;

const card = (chatN: number, n: number) => ({ conversationId: chatId(chatN), messageId: commentId(n) });
const refusals = (channel: IpcChannel, payloads: unknown[]): Call[] => payloads.map((payload) => ({ channel, payload }));

const CASES: Case[] = [
  {
    what: "a new pipeline's draft read, created and created again, around what is not a draft card",
    arrange: (db, history) => {
      current(db, history);
      run(db, [chat(1), chat(2, { archivedAt: 25 }), ...turn(1, 1, 1000, HOTFIX)]);
    },
    calls: () => [
      { channel: "assist:draft", payload: card(1, 3) },
      { channel: "assist:draft", payload: card(1, 1) },
      { channel: "assist:draft", payload: card(1, 2) },
      { channel: "assist:draft", payload: { conversationId: MISSING, messageId: commentId(3) } },
      { channel: "assist:draft", payload: card(2, 3) },
      { channel: "assist:draft", payload: { conversationId: ITEM, messageId: commentId(3) } },
      { channel: "assist:draftPublished", payload: card(1, 3) },
      { channel: "assist:draftPublished", payload: card(1, 1) },
      { channel: "assist:draftPublished", payload: card(2, 3) },
      { channel: "assist:draftPublished", payload: { conversationId: MISSING, messageId: commentId(3) } },
      { channel: "assist:publishOnRecord", payload: card(1, 3) },
      { channel: "assist:publishOnRecord", payload: card(1, 1) },
      { channel: "assist:publishNew", payload: card(1, 1) },
      { channel: "assist:publishNew", payload: card(1, 3) },
      { channel: "assist:publishNew", payload: card(1, 3), now: NOW + 1000 },
      { channel: "assist:draft", payload: card(1, 3), now: NOW + 2000 },
    ],
  },
  {
    what: "a design card's draft read with its trial, one whose plan fits and one whose does not",
    arrange: (db, history) => {
      current(db, history);
      run(db, [chat(1), chat(2), ...turn(1, 1, 1000, HOTFIX, planTo("check")), ...turn(5, 2, 1000, HOTFIX, planTo("nowhere"))]);
    },
    calls: () => [
      { channel: "assist:draft", payload: card(1, 3) },
      { channel: "assist:draft", payload: card(2, 7) },
      { channel: "assist:publishNew", payload: card(1, 3) },
    ],
  },
  {
    what: "a held update's draft read in its own chat and another, then published on the record that holds it",
    arrange: (db, history) => {
      held(db, history);
      const draft = deliveryDraft(db, "Shipped");
      run(db, [chat(1), chat(2), conflictChat(1), ...turn(1, 1, 1000, draft), ...turn(5, 2, 1000, draft)]);
    },
    calls: () => [
      { channel: "assist:draft", payload: card(1, 3) },
      { channel: "assist:draft", payload: card(2, 7) },
      { channel: "assist:draftPublished", payload: card(1, 3) },
      { channel: "assist:draftPublished", payload: card(2, 7) },
      { channel: "assist:publishNew", payload: card(1, 3) },
      { channel: "assist:publishOnRecord", payload: card(1, 3) },
      { channel: "assist:draftPublished", payload: card(1, 3) },
      { channel: "assist:draft", payload: card(1, 3) },
      { channel: "assist:publishOnRecord", payload: card(1, 3) },
    ],
  },
  {
    what: "a held update's draft published through the editor, then marked published",
    arrange: async (db, history) => {
      held(db, history);
      run(db, [chat(1), conflictChat(1), ...turn(1, 1, 1000, deliveryDraft(db, "Shipped"))]);
      const read = await arrangedAnswer<{ steps: unknown[]; routes: unknown[]; entryStepId: string }>("assist:draft", card(1, 3));
      const saved = await arrangedAnswer<{ saved: boolean }>("pipeline:save", { pipelineId: PIPE, steps: read.steps, routes: read.routes, entryStepId: read.entryStepId });
      if (!saved.saved) throw new Error(`the draft was not saved: ${JSON.stringify(saved)}`);
    },
    calls: () => [
      { channel: "assist:draftPublished", payload: card(1, 3) },
      { channel: "assist:draftPublished", payload: card(1, 3) },
      { channel: "assist:draft", payload: card(1, 3) },
    ],
  },
  {
    what: "a held update's drafts that cannot resolve it: one offered after the last publish, one naming template steps wrongly, one renaming the pipeline",
    arrange: (db, history) => {
      held(db, history);
      run(db, [
        chat(1),
        conflictChat(1),
        ...turn(1, 1, 1000, deliveryDraft(db, "Shipped")),
        ...turn(5, 1, NOW - DAY / 2, deliveryDraft(db, "Shipped")),
      ]);
    },
    calls: () => [
      { channel: "assist:draft", payload: card(1, 3) },
      { channel: "assist:draft", payload: card(1, 7) },
      { channel: "assist:draftPublished", payload: card(1, 7) },
      { channel: "assist:draftPublished", payload: card(1, 3) },
      { sql: `UPDATE runs SET result = json_set(result, '$.parsed.draft.templateStepIds', json('{"nope":"todo"}')) WHERE id = '${runId(5)}'` },
      { channel: "assist:draft", payload: card(1, 7) },
      { channel: "assist:draftPublished", payload: card(1, 7) },
      { sql: `UPDATE runs SET result = json_set(result, '$.parsed.draft.templateStepIds', json('{"todo":"zzz"}')) WHERE id = '${runId(5)}'` },
      { channel: "assist:draft", payload: card(1, 7) },
      { channel: "assist:publishOnRecord", payload: card(1, 7) },
      { sql: `UPDATE runs SET result = json_set(result, '$.parsed.draft.name', 'Shipping', '$.parsed.draft.templateStepIds', json('{}')) WHERE id = '${runId(5)}'` },
      { channel: "assist:draft", payload: card(1, 7) },
      { channel: "assist:publishOnRecord", payload: card(1, 7) },
    ],
  },
  {
    what: "the chat about a held update opened, found again, and refused once it is resolved or gone",
    arrange: held,
    calls: ({ conflictId }) => [
      { channel: "assist:openUpdateConflict", payload: { conflictId, commentId: null } },
      { channel: "assist:openUpdateConflict", payload: { conflictId, commentId: null }, now: NOW + 1000 },
      { channel: "assist:openUpdateConflict", payload: { conflictId: MISSING, commentId: null } },
      { sql: `UPDATE pipeline_update_conflicts SET chat_id = NULL, resolved_at = ${NOW - 1}` },
      { channel: "assist:openUpdateConflict", payload: { conflictId, commentId: null } },
      { channel: "record:updateConflictChat", payload: { conflictId, answeringDeviceId: ADMIN_DEVICE, commentId: null } },
    ],
  },
  {
    what: "the chat about a held update with no assistant to answer it",
    arrange: (db, history) => {
      held(db, history);
      run(db, [`UPDATE agents SET enabled = 0 WHERE role = 'system'`]);
    },
    calls: ({ conflictId }) => [
      { channel: "assist:openUpdateConflict", payload: { conflictId, commentId: null } },
      { channel: "record:updateConflictChat", payload: { conflictId, answeringDeviceId: null, commentId: null } },
    ],
  },
  {
    what: "the record's chat about a held update, its first turn handed to the first device to ask",
    arrange: held,
    calls: ({ conflictId }) => [
      { channel: "record:updateConflictChat", payload: { conflictId, answeringDeviceId: ARI_DEVICE, commentId: null } },
      { channel: "record:updateConflictChat", payload: { conflictId, answeringDeviceId: ADMIN_DEVICE, commentId: null }, now: NOW + 1000 },
      { channel: "record:updateConflictChat", payload: { conflictId, answeringDeviceId: ARI_DEVICE, commentId: ITEM } },
      { channel: "record:updateConflictChat", payload: { conflictId: MISSING, answeringDeviceId: ARI_DEVICE, commentId: null } },
      { channel: "assist:openUpdateConflict", payload: { conflictId, commentId: null } },
    ],
  },
  {
    what: "payloads the contract refuses",
    arrange: seed,
    calls: () => [
      ...refusals("assist:draft", [undefined, {}, { conversationId: chatId(1) }, { conversationId: 3, messageId: commentId(1) }]),
      ...refusals("assist:draftPublished", [null, { messageId: commentId(1) }]),
      ...refusals("assist:publishNew", [{ conversationId: chatId(1), messageId: [] }]),
      ...refusals("assist:publishOnRecord", [{}]),
      ...refusals("assist:openUpdateConflict", [undefined, {}, { conflictId: "", commentId: null }, { conflictId: MISSING }, { conflictId: MISSING, commentId: 4 }]),
      ...refusals("record:updateConflictChat", [{}, { conflictId: "", answeringDeviceId: null, commentId: null }, { conflictId: MISSING, commentId: null }, { conflictId: MISSING, answeringDeviceId: 3, commentId: null }]),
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
  if (process.env.EO_DEBUG === undefined) vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "log").mockImplementation(() => {});
  scratch = mkdtempSync(join(tmpdir(), "eo-ported-publish-"));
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
  const platform = fakePlatform(process.env.EO_DEBUG === undefined ? {} : { isPackaged: false });
  if (userData !== "") removeScratch(userData);
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(db, engine, { platform, galleryDirectory: sourceTreeResources().gallery });
  ids.next = 0;
  const names = tablesOf(clientOf(handle));
  vi.useFakeTimers({ toFake: ["Date"], now: NOW - DAY });
  let arranged: Arranged;
  try {
    await recordedCase.arrange(db, history);
    arranged = { conflictId: heldId(db) };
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

it("records what the assistant's Publish and the chat about a held update answer, write and push, as the Rust must", async () => {
  const history = loadTemplateHistory(sourceTreeResources().gallery);
  const cases: unknown[] = [];
  for (const [index, recordedCase] of CASES.entries()) cases.push(await record(recordedCase, index, history));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls({ conflictId: "" }).flatMap((call) => ("channel" in call ? [call.channel] : []))));
  if ([...called].sort().join() !== [...CHANNELS].sort().join()) throw new Error("every channel this slice ports must be recorded, and only those");
  holdTo("ported-assist-publish.json", { channels: CHANNELS, cases });
}, 120_000);
