import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import {
  addConsolidationSlotTime,
  appendConsolidationNote,
  applyConsolidation,
  closeAbandonedConsolidations,
  consolidationSlotTime,
  consolidationState,
  consolidationWatermark,
  entriesNewSinceConsolidated,
  failConsolidation,
  getConsolidation,
  lastRestoredAt,
  markConsolidationRunComplete,
  markConsolidationStuckNoticed,
  recordSkippedConsolidation,
  runsDeliveredFromScopeSince,
  scopeTallies,
  skipConsolidation,
  startConsolidation,
} from "../db/repos/memoryConsolidationsRepo.js";
import { getMemory } from "../db/repos/memoriesRepo.js";
import { similarMemoryNeighbours } from "../db/repos/memorySearchRepo.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { holdTo } from "../testing/portedRecorder.js";
import { json, steadied } from "../testing/unportedRecorder.js";

/**
 * W7d S10c (rust/W7D.md): `memoryConsolidationsRepo.ts`, and the neighbours the consolidator reads
 * from the full-text index (`similarMemoryNeighbours`), recorded function by function for the Rust
 * core's `core/repo/consolidations.rs` into `ported-memory-consolidations-repo.json`, replayed by
 * `apps/shell/tests/ported/memory_consolidations_repo.rs`.
 *
 * As `ported.repo.test.ts` records the repo: each case arranges rows with fixed ids and times,
 * calls one function after another with the clock stopped, and records each call's arguments and
 * what it returned (a `Map` as `{ "$map" }`) or threw; then every row of every table. Ids either
 * side mints are renamed by first appearance.
 */

const NOW = 1_790_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const P1 = id(0x91);
const P2 = id(0x92);
const WS = id(0x81);
const TYPE = id(0x71);
const CONTAINER_TYPE = id(0x72);
const AGENT = id(0xe1);
const PERSON = id(0xa1);
const ITEM = (n: number): string => id(0x1000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MEMORY = (n: number): string => id(0x8000 + n);
const ROW = (n: number): string => id(0x8800 + n);
const MISSING = id(0xfff);

const TABLES = ["people", "projects", "workspaces", "item_types", "agents", "items", "runs", "run_events", "memories", "memory_consolidations"];

type Put = (table: string, row: Record<string, unknown>) => void;

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
}

interface Case {
  what: string;
  arrange: (put: Put) => void;
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
}

const project = { kind: "project", id: P1 };
const workspace = { kind: "workspace", id: WS };
const container = { kind: "container", id: ITEM(9) };

function base(put: Put): void {
  put("people", { id: PERSON, name: "Ada", created_at: 1 });
  put("projects", { id: P1, name: "Shop", key_prefix: "SHOP", created_at: 1, updated_at: 1 });
  put("projects", { id: P2, name: "Ops", key_prefix: "OPS", created_at: 2, updated_at: 2 });
  put("workspaces", { id: WS, project_id: P1, kind: "git-worktree", config: '{"name":"shop","repoPath":"/repos/shop"}', position: 0, created_at: 10, updated_at: 10 });
  put("item_types", { id: TYPE, project_id: P1, pack_slug: "developer", slug: "story", label: "Story", plural: "Stories", created_at: 1 });
  put("item_types", { id: CONTAINER_TYPE, project_id: P1, pack_slug: "developer", slug: "epic", label: "Epic", plural: "Epics", container: 1, created_at: 1 });
  put("agents", { id: AGENT, name: "Builder", role: "implementer", provider: "claude", model: "m", instructions: "Build.", config: "{}", updated_at: 1 });
  put("items", { id: ITEM(1), key: "SHOP-1", type_id: TYPE, title: "Item 1", body: "Body", project_id: P1, spec: "{}", created_at: 21, updated_at: 21 });
  put("items", { id: ITEM(9), key: "SHOP-9", type_id: CONTAINER_TYPE, title: "Launch", body: "Body", project_id: P1, spec: "{}", created_at: 29, updated_at: 29 });
  for (const n of [1, 2, 3, 4, 5, 6]) put("runs", { id: RUN(n), item_id: ITEM(1), agent_id: AGENT, action: "implement", status: "succeeded", synced_seq: -1, updated_at: n });
}

const memory = (put: Put, n: number, fields: Record<string, unknown> = {}): void =>
  put("memories", { id: MEMORY(n), scope_kind: "project", scope_id: P1, body: `Entry ${n}.`, source_kind: "run", source_run_id: RUN(1), source_item_id: ITEM(1), created_at: 100 + n, updated_at: 100 + n, project_id: P1, ...fields });

const row = (put: Put, n: number, fields: Record<string, unknown>): void =>
  put("memory_consolidations", { id: ROW(n), scope_kind: "project", scope_id: P1, trigger: "schedule", status: "succeeded", started_at: 1000 + n, finished_at: 1000 + n, retired_ids: [], written_ids: [], ...fields });

/** A `MemoryEntryView` of a row `memory` writes, as an answer is given it. */
const view = (n: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: MEMORY(n),
  scope: project,
  body: `Entry ${n}.`,
  source: { type: "run", runId: RUN(1), itemId: ITEM(1) },
  createdAt: 100 + n,
  updatedAt: 100 + n,
  retiredAt: null,
  retiredReason: null,
  consolidationId: null,
  contradictsRepositoryFile: false,
  ...fields,
});

const CASES: Case[] = [
  {
    what: "a consolidation begun, timed, noted, failed, skipped and closed",
    arrange: (put) => {
      base(put);
      row(put, 1, { status: "running", started_at: 500, finished_at: null });
      row(put, 2, { status: "running", scope_kind: "workspace", scope_id: WS, started_at: 600, finished_at: null, slot_held_ms: null });
    },
    calls: [
      { fn: "getConsolidation", args: [ROW(1)] },
      { fn: "getConsolidation", args: [MISSING] },
      { fn: "startConsolidation", args: [{ scope: project, trigger: "manual", now: NOW, id: ROW(10) }] },
      { fn: "startConsolidation", args: [{ scope: container, trigger: "container_done", now: NOW + 1 }] },
      { fn: "addConsolidationSlotTime", args: [ROW(10), 1500.6] },
      { fn: "addConsolidationSlotTime", args: [ROW(10), 0] },
      { fn: "addConsolidationSlotTime", args: [ROW(10), -3] },
      { fn: "addConsolidationSlotTime", args: [ROW(2), 20] },
      { fn: "addConsolidationSlotTime", args: [MISSING, 20] },
      { fn: "consolidationSlotTime", args: [ROW(10)] },
      { fn: "consolidationSlotTime", args: [ROW(2)] },
      { fn: "consolidationSlotTime", args: [MISSING] },
      { fn: "appendConsolidationNote", args: [ROW(10), "First."] },
      { fn: "appendConsolidationNote", args: [ROW(10), "Second."] },
      { fn: "appendConsolidationNote", args: [MISSING, "Nobody."] },
      { fn: "failConsolidation", args: [ROW(10), { reason: "timeout", note: "Too slow.", now: NOW + 5 }] },
      { fn: "markConsolidationStuckNoticed", args: [ROW(10), NOW + 6] },
      { fn: "recordSkippedConsolidation", args: [{ scope: container, trigger: "container_done", note: "Reopened.", now: NOW + 7 }] },
      { fn: "skipConsolidation", args: [ROW(1), { note: "Skipped.", now: NOW + 8 }] },
      { fn: "closeAbandonedConsolidations", args: [NOW + 9] },
      { fn: "closeAbandonedConsolidations", args: [NOW + 10] },
      { fn: "getConsolidation", args: [ROW(2)] },
    ],
  },
  {
    what: "a scope's state: settled, backing off, running and restored, and its watermark",
    arrange: (put) => {
      base(put);
      memory(put, 1, { updated_at: 1003 });
      memory(put, 2, { updated_at: 1002, created_at: 90 });
      memory(put, 3, { updated_at: 1010, source_kind: "person", source_person_id: PERSON, source_run_id: null, source_item_id: null });
      memory(put, 4, { updated_at: 1010, retired_at: 1010, retired_reason: "retired" });
      memory(put, 5, { scope_kind: "workspace", scope_id: WS, updated_at: 5 });
      row(put, 1, { started_at: 1001, finished_at: 1004, completes_run: 1 });
      row(put, 2, { status: "restored", started_at: 900, finished_at: 950, restored_at: 1020, trigger: "container_done" });
      row(put, 3, { status: "failed", started_at: 1005, finished_at: 1006, failure_reason: "timeout", note: "Slow.", trigger: "manual" });
      row(put, 4, { status: "failed", started_at: 1007, finished_at: null, failure_reason: null, stuck_noticed_at: 1100 });
      row(put, 5, { status: "running", started_at: 1008, finished_at: null });
      row(put, 6, { status: "skipped", scope_kind: "workspace", scope_id: WS, started_at: 700, finished_at: 710 });
      row(put, 7, { status: "failed", scope_kind: "workspace", scope_id: WS, started_at: 720, finished_at: 730, failure_reason: "budget" });
      row(put, 8, { status: "succeeded", scope_kind: "container", scope_id: ITEM(9), started_at: 800, finished_at: 810, completes_run: 0 });
      row(put, 9, { status: "restored", scope_kind: "container", scope_id: ITEM(9), trigger: "container_done", started_at: 820, finished_at: 830, restored_at: 840 });
      row(put, 11, { status: "restored", scope_kind: "container", scope_id: ITEM(9), trigger: "container_done", started_at: 850, finished_at: 860, restored_at: 835 });
    },
    calls: [
      { fn: "consolidationState", args: [project] },
      { fn: "consolidationState", args: [workspace] },
      { fn: "consolidationState", args: [container] },
      { fn: "consolidationState", args: [{ kind: "project", id: P2 }] },
      { fn: "consolidationWatermark", args: [project] },
      { fn: "consolidationWatermark", args: [container] },
      { fn: "entriesNewSinceConsolidated", args: [project] },
      { fn: "entriesNewSinceConsolidated", args: [workspace] },
      { fn: "markConsolidationRunComplete", args: [ROW(8)] },
      { fn: "consolidationWatermark", args: [container] },
      { fn: "markConsolidationRunComplete", args: [ROW(5)] },
      { fn: "consolidationWatermark", args: [project] },
      { fn: "entriesNewSinceConsolidated", args: [project] },
      { fn: "lastRestoredAt", args: [container, "container_done"] },
      { fn: "lastRestoredAt", args: [container, "manual"] },
      { fn: "lastRestoredAt", args: [project, "container_done"] },
    ],
  },
  {
    what: "every scope's tally, and the runs given each scope's memory",
    arrange: (put) => {
      base(put);
      memory(put, 1, { body: "Résumé — naïve 🚀." });
      memory(put, 2, { created_at: 50 });
      memory(put, 3, { source_kind: "person", source_person_id: PERSON, source_run_id: null, source_item_id: null, created_at: 10 });
      memory(put, 4, { retired_at: 200, retired_reason: "retired", created_at: 5 });
      memory(put, 5, { scope_kind: "workspace", scope_id: WS });
      memory(put, 6, { scope_kind: "container", scope_id: ITEM(9), source_kind: "person", source_person_id: null, source_run_id: null, source_item_id: null });
      const delivered = (run: number, seq: number, ts: number, entryIds: string[]) =>
        put("run_events", { run_id: RUN(run), seq, ts, type: "memory_delivered", payload: { type: "memory_delivered", entryIds } });
      delivered(1, 1, 300, [MEMORY(1), MEMORY(5)]);
      delivered(1, 2, 310, [MEMORY(2)]);
      delivered(2, 1, 320, [MEMORY(2), MEMORY(3)]);
      delivered(3, 1, 200, [MEMORY(1)]);
      delivered(4, 1, 400, [MEMORY(5)]);
      delivered(5, 1, 410, []);
      put("run_events", { run_id: RUN(6), seq: 1, ts: 420, type: "text", payload: { type: "text", entryIds: [MEMORY(1)] } });
    },
    calls: [
      { fn: "scopeTallies" },
      { fn: "runsDeliveredFromScopeSince", args: [project, 0] },
      { fn: "runsDeliveredFromScopeSince", args: [project, 200] },
      { fn: "runsDeliveredFromScopeSince", args: [project, 320] },
      { fn: "runsDeliveredFromScopeSince", args: [workspace, 0] },
      { fn: "runsDeliveredFromScopeSince", args: [container, 0] },
    ],
  },
  {
    what: "an answer applied: retired, merged, rewritten, kept, moved and refused",
    arrange: (put) => {
      base(put);
      for (const n of [1, 2, 3, 4, 5, 6]) memory(put, n);
      memory(put, 7, { contradicts_repository_file: 1 });
      memory(put, 8, { scope_kind: "workspace", scope_id: WS });
      memory(put, 9, { scope_kind: "container", scope_id: ITEM(9), source_run_id: RUN(2) });
      memory(put, 10, { scope_kind: "container", scope_id: ITEM(9), created_at: 150 });
      memory(put, 11, { updated_at: 999 });
      for (const n of [1, 2, 3, 4, 5]) row(put, n, { status: "running", finished_at: null, scope_kind: n === 4 ? "container" : "project", scope_id: n === 4 ? ITEM(9) : P1 });
    },
    calls: [
      {
        fn: "applyConsolidation",
        args: [
          {
            id: ROW(1),
            sent: [view(1), view(2), view(3), view(4), view(5), view(7, { contradictsRepositoryFile: true })],
            answer: {
              retire: [{ id: MEMORY(1), reason: "stale" }],
              merge: [{ from: [MEMORY(2), MEMORY(3)], body: "Merged two.", contradictsRepositoryFile: false }],
              rewrite: [
                { id: MEMORY(4), body: "  Entry 4.  ", contradictsRepositoryFile: false },
                { id: MEMORY(5), body: "Entry five.", contradictsRepositoryFile: true },
                { id: MEMORY(7), body: "Entry 7.", contradictsRepositoryFile: false },
              ],
            },
            note: "Folded.",
            now: NOW + 1,
          },
        ],
      },
      { fn: "applyConsolidation", args: [{ id: ROW(2), sent: [view(1), view(6)], answer: { retire: [{ id: MEMORY(6), reason: "x" }], merge: [], rewrite: [] }, note: null, now: NOW + 2 }] },
      { fn: "applyConsolidation", args: [{ id: ROW(3), sent: [view(11)], answer: { retire: [], merge: [], rewrite: [] }, note: null, now: NOW + 3 }] },
      { fn: "applyConsolidation", args: [{ id: ROW(3), sent: [view(11, { updatedAt: 999 })], answer: { retire: [], merge: [], rewrite: [] }, note: null, now: NOW + 3 }] },
      {
        fn: "applyConsolidation",
        args: [
          {
            id: ROW(4),
            sent: [view(9, { scope: container, source: { type: "run", runId: RUN(2), itemId: ITEM(1) } }), view(10, { scope: container, createdAt: 150 })],
            answer: { retire: [], merge: [], rewrite: [{ id: MEMORY(10), body: "Entry 10.", contradictsRepositoryFile: false }] },
            note: "Ended.",
            now: NOW + 4,
            writeTo: project,
          },
        ],
      },
      { fn: "applyConsolidation", args: [{ id: ROW(5), sent: [view(6), view(8, { scope: workspace })], answer: { retire: [], merge: [{ from: [MEMORY(6), MEMORY(8)], body: "Across.", contradictsRepositoryFile: false }], rewrite: [] }, note: null, now: NOW + 5 }] },
      { fn: "applyConsolidation", args: [{ id: ROW(5), sent: [view(6)], answer: { retire: [{ id: MEMORY(99), reason: "x" }], merge: [], rewrite: [] }, note: null, now: NOW + 6 }] },
      { fn: "getConsolidation", args: [ROW(1)] },
      { fn: "getMemory", args: [MEMORY(9)] },
    ],
  },
  {
    what: "each entry's neighbours by the full-text index",
    arrange: (put) => {
      base(put);
      memory(put, 1, { body: "Run pnpm install before the integration tests." });
      memory(put, 2, { body: "Integration tests need pnpm install first." });
      memory(put, 3, { body: "Deploys go out on Tuesdays after the review." });
      memory(put, 4, { body: "The review of deploys happens on Tuesdays." });
      memory(put, 5, { body: "a b" });
      memory(put, 6, { body: "Integration tests are flaky on Tuesdays.", retired_at: 9, retired_reason: "retired" });
      memory(put, 7, { body: `${"z".repeat(700)} integration` });
    },
    calls: [
      { fn: "similarMemoryNeighbours", args: [[view(1, { body: "Run pnpm install before the integration tests." }), view(3, { body: "Deploys go out on Tuesdays after the review." }), view(5, { body: "a b" })]] },
      {
        fn: "similarMemoryNeighbours",
        args: [
          [view(1, { body: "Run pnpm install before the integration tests." })],
          2,
          [{ id: MEMORY(1) }, { id: MEMORY(2) }, { id: MEMORY(3) }, { id: MEMORY(4) }, { id: MEMORY(6) }, { id: MEMORY(7) }],
        ],
      },
      { fn: "similarMemoryNeighbours", args: [[view(7, { body: `${"z".repeat(700)} integration` }), view(2, { body: "Integration tests need pnpm install first." })], 8, [{ id: MEMORY(1) }, { id: MEMORY(2) }, { id: MEMORY(7) }]] },
      { fn: "similarMemoryNeighbours", args: [[], 8, []] },
    ],
  },
];

function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  return {
    getConsolidation: (consolidationId: string) => getConsolidation(db, consolidationId),
    startConsolidation: (input: never) => startConsolidation(db, input),
    addConsolidationSlotTime: (consolidationId: string, ms: number) => addConsolidationSlotTime(db, consolidationId, ms),
    consolidationSlotTime: (consolidationId: string) => consolidationSlotTime(db, consolidationId),
    markConsolidationStuckNoticed: (consolidationId: string, at: number) => markConsolidationStuckNoticed(db, consolidationId, at),
    failConsolidation: (consolidationId: string, input: never) => failConsolidation(db, consolidationId, input),
    appendConsolidationNote: (consolidationId: string, note: string) => appendConsolidationNote(db, consolidationId, note),
    recordSkippedConsolidation: (input: never) => recordSkippedConsolidation(db, input),
    skipConsolidation: (consolidationId: string, input: never) => skipConsolidation(db, consolidationId, input),
    closeAbandonedConsolidations: (at: number) => closeAbandonedConsolidations(db, at),
    consolidationState: (scope: never) => consolidationState(db, scope),
    consolidationWatermark: (scope: never) => consolidationWatermark(db, scope),
    markConsolidationRunComplete: (consolidationId: string) => markConsolidationRunComplete(db, consolidationId),
    entriesNewSinceConsolidated: (scope: never) => entriesNewSinceConsolidated(db, scope),
    lastRestoredAt: (scope: never, trigger: never) => lastRestoredAt(db, scope, trigger),
    scopeTallies: () => scopeTallies(db),
    runsDeliveredFromScopeSince: (scope: never, since: number) => runsDeliveredFromScopeSince(db, scope, since),
    applyConsolidation: (input: never) => applyConsolidation(db, input),
    similarMemoryNeighbours: (...args: [never, number?, never?]) =>
      args.length === 1 ? similarMemoryNeighbours(db, args[0]) : similarMemoryNeighbours(db, args[0], args[1], args[2]),
    getMemory: (entryId: string) => getMemory(db, entryId),
  };
}

let handle: DbHandle;

beforeAll(() => {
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
  recordedCase.arrange((table, row) => {
    const columns = Object.keys(row);
    const values = Object.values(row).map((value) =>
      typeof value === "boolean" ? (value ? 1 : 0) : typeof value === "object" && value !== null ? JSON.stringify(value) : (value as string | number | null),
    );
    db.run(
      sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
        columns.map((column) => sql.identifier(column)),
        sql`, `,
      )}) VALUES (${sql.join(
        values.map((value) => sql`${value}`),
        sql`, `,
      )})`,
    );
  });
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);
  const table = functions(db);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      const recorded: Recorded = { fn: call.fn, args, now };
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
  }
  const steady = steadied(JSON.parse(JSON.stringify(calls)) as Recorded[], tables, snapshot(db));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what the consolidations' repository does, as core::repo::consolidations must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  const names = Object.keys(functions(handle.db)).filter((name) => name !== "getMemory");
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].filter((name) => name !== "getMemory").sort()).toEqual([...names].sort());
  holdTo("ported-memory-consolidations-repo.json", { functions: names, tables: TABLES, cases });
});
