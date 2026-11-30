import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `pipelines:list`, `moduleVersions:list`, `moduleVersions:get` and `moduleTests:list`, as the
 * TypeScript backend answers them, for apps/shell/src/ported/pipelines.rs
 * (apps/shell/src/ported/PORTING.md).
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read. */
const TABLES = ["app_settings", "projects", "items", "pipelines", "pipeline_steps", "modules", "module_versions", "module_tests"];

const PROJECT_A = "01900000-0000-7000-8000-0000000000a1";
const PROJECT_B = "01900000-0000-7000-8000-0000000000b1";
const MODULE_1 = "01900000-0000-7000-8000-0000000000d1";
const MODULE_2 = "01900000-0000-7000-8000-0000000000d2";

/** An id for the `n`th row of a kind, fixed and sortable. */
const id = (kind: string, n: number): string => `01900000-0000-7000-8000-${kind}${String(n).padStart(12 - kind.length, "0")}`;

interface PipelineRow {
  id: string;
  projectId?: string | null;
  name: string;
  icon?: string | null;
  entryStepId?: string | null;
  position?: number;
  archivedAt?: number | null;
  trialAt?: number | null;
  entryRules?: string;
}

interface StepRow {
  id: string;
  pipelineId: string;
  position?: number;
  name?: string;
  type?: string;
  entryAction?: string | null;
  offBoard?: unknown;
  retiredVersion?: number | null;
  moduleVersion?: unknown;
}

function arrange(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    project(projectId: string, keyPrefix: string, managedAt: number | null = null): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${projectId}, ${keyPrefix}, ${keyPrefix}, ${managedAt}, 10, 10)`);
    },
    item(itemId: string, key: string, projectId: string | null, pipelineId: string | null): void {
      db.run(sql`INSERT INTO items (id, key, type_id, title, project_id, pipeline_id, created_at, updated_at) VALUES (${itemId}, ${key}, 'task', ${key}, ${projectId}, ${pipelineId}, 10, 10)`);
    },
    pipeline(row: PipelineRow): void {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, icon, entry_step_id, position, archived_at, trial_at, entry_rules, created_at, updated_at)
        VALUES (${row.id}, ${row.projectId ?? null}, ${row.name}, ${row.icon ?? null}, ${row.entryStepId ?? null}, ${row.position ?? 0}, ${row.archivedAt ?? null}, ${row.trialAt ?? null}, ${row.entryRules ?? "[]"}, 10, 10)`);
    },
    step(row: StepRow): void {
      const offBoard = row.offBoard ?? 0;
      const moduleVersion = row.moduleVersion ?? null;
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, off_board, retired_version, module_version)
        VALUES (${row.id}, ${row.pipelineId}, ${row.position ?? 0}, ${row.name ?? row.id}, ${row.type ?? "agent"}, ${row.entryAction ?? null}, ${offBoard}, ${row.retiredVersion ?? null}, ${moduleVersion})`);
    },
    module(moduleId: string, slug: string, name: string, manifest: unknown, archivedAt: number | null = null): void {
      db.run(sql`INSERT INTO modules (id, slug, name, description, code, manifest, archived_at, created_at, updated_at)
        VALUES (${moduleId}, ${slug}, ${name}, ${`What ${name} does`}, 'export default async () => ({ result: "ok" })', ${JSON.stringify(manifest)}, ${archivedAt}, 10, 20)`);
    },
    version(versionId: string, moduleId: string, number: number, manifest: unknown, tests: string, approvedAt: number | null = null): void {
      db.run(sql`INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at)
        VALUES (${versionId}, ${moduleId}, ${number}, ${`Version ${number}`}, ${`v${number} of it`}, ${`// v${number}`}, ${JSON.stringify(manifest)}, ${tests}, ${approvedAt}, ${1_000 + number})`);
    },
    test(testId: string, moduleId: string, description: string, createdAt: number, updatedAt: number = createdAt): void {
      db.run(sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at)
        VALUES (${testId}, ${moduleId}, ${description}, ${`export default async (t) => t.equal(1, 1) // ${description}`}, ${createdAt}, ${updatedAt})`);
    },
  };
}

type Arrange = ReturnType<typeof arrange>;

const MANIFEST = { name: "Notify", description: "Tells someone", results: ["ok", "failed"] };

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
});

afterAll(async () => {
  await backend.stop();
});

const PIPELINE_PAYLOADS: unknown[] = [
  {},
  { includeArchived: true },
  { includeArchived: false },
  { projectId: null },
  { projectId: null, includeArchived: true },
  { projectId: PROJECT_A },
  { projectId: PROJECT_A, includeArchived: true },
  { projectId: PROJECT_B },
  { projectId: PROJECT_B, includeArchived: true },
  { projectId: "nobody" },
];

/** A project-less pipeline with one step on the board. */
function onBoard(a: Arrange, pipelineId: string, name: string, position = 0): void {
  a.pipeline({ id: pipelineId, name, position });
  a.step({ id: `${pipelineId}-s`, pipelineId });
}

const PIPELINE_STATES: [string, (a: Arrange) => void][] = [
  ["no pipelines", () => {}],
  ["one pipeline on the board", (a) => onBoard(a, id("e", 1), "Delivery")],
  [
    "a project's pipelines and the shared ones",
    (a) => {
      a.project(PROJECT_A, "AAA");
      a.project(PROJECT_B, "BBB", 5);
      // Ordered by position, then by id.
      a.pipeline({ id: id("e", 2), projectId: PROJECT_A, name: "Second of a tie", position: 1 });
      a.pipeline({ id: id("e", 1), projectId: PROJECT_A, name: "First of a tie", position: 1, icon: "rocket", entryStepId: "e1-s" });
      a.step({ id: "e1-s", pipelineId: id("e", 1), name: "Build" });
      // Only off the board: no work, so only an archive's list shows it.
      a.pipeline({ id: id("e", 3), projectId: PROJECT_A, name: "Talk", position: 0 });
      a.step({ id: "e3-s", pipelineId: id("e", 3), offBoard: 1 });
      a.pipeline({ id: id("e", 4), projectId: PROJECT_B, name: "Gone", position: 2, archivedAt: 100 });
      a.step({ id: "e4-s", pipelineId: id("e", 4) });
      a.pipeline({ id: id("e", 5), name: "Pipeline changes", position: 3 });
      a.step({ id: "e5-s", pipelineId: id("e", 5) });
      a.pipeline({ id: id("e", 6), name: "Discussions", position: 4 });
      a.step({ id: "e6-s1", pipelineId: id("e", 6), offBoard: 1 });
      a.step({ id: "e6-s2", pipelineId: id("e", 6), offBoard: "1", position: 1 });
      onBoard(a, id("e", 7), "Loose", 5);
      onBoard(a, id("e", 8), "Unsplit", 6);
      a.pipeline({ id: id("e", 9), name: "Trial", position: 7, trialAt: 1 });
      a.step({ id: "e9-s", pipelineId: id("e", 9) });
      a.pipeline({ id: id("e", 10), projectId: PROJECT_A, name: "Fractional", position: -1.5 });
      a.step({ id: "e10-s", pipelineId: id("e", 10) });
      // Another project's, served to the managed one by an item standing on it.
      a.pipeline({ id: id("e", 11), projectId: "01900000-0000-7000-8000-0000000000c1", name: "Served", position: 8 });
      a.step({ id: "e11-s", pipelineId: id("e", 11) });
      a.item(id("f", 1), "BBB-1", PROJECT_B, id("e", 11));
      a.item(id("f", 2), "AAA-1", PROJECT_A, id("e", 11));
      a.item(id("f", 3), "BBB-2", PROJECT_B, null);
      // A retired step on the board is not work; it still keeps a pipeline from being shared.
      a.pipeline({ id: id("e", 12), projectId: PROJECT_A, name: "Retired work", position: 9 });
      a.step({ id: "e12-s1", pipelineId: id("e", 12), retiredVersion: 2 });
      a.step({ id: "e12-s2", pipelineId: id("e", 12), offBoard: 1, position: 1 });
      a.pipeline({ id: id("e", 13), name: "Retired shared", position: 10 });
      a.step({ id: "e13-s1", pipelineId: id("e", 13), retiredVersion: 2 });
      a.step({ id: "e13-s2", pipelineId: id("e", 13), offBoard: 1, position: 1 });
      // Off the board is `Number(value) === 1`, nothing else.
      a.pipeline({ id: id("e", 14), name: "Odd flags", position: 11 });
      a.step({ id: "e14-s1", pipelineId: id("e", 14), offBoard: 2 });
      a.pipeline({ id: id("e", 15), name: "Word flags", position: 12 });
      a.step({ id: "e15-s1", pipelineId: id("e", 15), offBoard: "yes" });
      a.pipeline({ id: id("e", 16), name: "Spaced flags", position: 13 });
      a.step({ id: "e16-s1", pipelineId: id("e", 16), offBoard: " 1 " });
      a.setting("pipelines.sharedUntilSplit", [id("e", 8), 5, null]);
    },
  ],
  [
    "the unsplit setting stored as a string",
    (a) => {
      a.project(PROJECT_A, "AAA");
      onBoard(a, "x", "One letter");
      onBoard(a, "xy", "Two letters", 1);
      onBoard(a, "q", "Another letter", 2);
      a.setting("pipelines.sharedUntilSplit", "xyz");
    },
  ],
  [
    "the unsplit setting stored as null",
    (a) => {
      a.project(PROJECT_A, "AAA");
      onBoard(a, id("e", 1), "Loose");
      a.setting("pipelines.sharedUntilSplit", null);
    },
  ],
  [
    "a managed project with nothing on it",
    (a) => {
      a.project(PROJECT_B, "BBB", 0);
      onBoard(a, id("e", 1), "Loose");
      a.pipeline({ id: id("e", 2), name: "Empty", position: 1 });
      a.pipeline({ id: id("e", 3), projectId: PROJECT_A, name: "Not mine", position: 2 });
    },
  ],
];

const MODULE_CALLS: [string, unknown][] = [
  ["moduleTests:list", { moduleId: MODULE_1 }],
  ["moduleTests:list", { moduleId: MODULE_2 }],
  ["moduleTests:list", { moduleId: "gone" }],
  ["moduleVersions:list", { moduleId: MODULE_1 }],
  ["moduleVersions:list", { moduleId: MODULE_2 }],
  ["moduleVersions:list", { moduleId: "gone" }],
  ["moduleVersions:get", { moduleId: MODULE_1, number: 1 }],
  ["moduleVersions:get", { moduleId: MODULE_1, number: 2 }],
  ["moduleVersions:get", { moduleId: MODULE_1, number: 3 }],
  ["moduleVersions:get", { moduleId: MODULE_1, number: 4 }],
  ["moduleVersions:get", { moduleId: MODULE_1, number: 9_007_199_254_740_991 }],
  ["moduleVersions:get", { moduleId: MODULE_2, number: 1 }],
  ["moduleVersions:get", { moduleId: "gone", number: 1 }],
];

/** A pipeline pinning `MODULE_1`'s `version` with a module step. */
function pinningStep(a: Arrange, n: number, name: string, version: unknown, extra: Partial<PipelineRow> = {}, step: Partial<StepRow> = {}): void {
  a.pipeline({ id: id("e", n), name, position: n, ...extra });
  a.step({ id: `pin-${n}`, pipelineId: id("e", n), type: "module", entryAction: MODULE_1, moduleVersion: version, ...step });
}

const MODULE_STATES: [string, (a: Arrange) => void, [string, unknown][]][] = [
  ["no modules", () => {}, MODULE_CALLS],
  [
    "a module with no versions and no tests",
    (a) => {
      a.module(MODULE_1, "notify", "Notify", MANIFEST);
    },
    MODULE_CALLS,
  ],
  [
    "a module's history",
    (a) => {
      a.module(MODULE_1, "notify", "Notify", MANIFEST);
      a.module(MODULE_2, "old", "Old", MANIFEST, 500);
      a.version(
        id("d", 11),
        MODULE_1,
        1,
        {
          name: "Notify",
          description: "Tells someone",
          inputs: { region: { type: "string", description: "Where", default: "eu", extra: 1 }, count: { type: "number", default: 2 }, quiet: { type: "boolean", default: null } },
          needs: { bin: ["git"], env: ["TOKEN", "_x1"], network: true, extra: "dropped" },
          results: ["ok", "failed"],
          sideEffects: true,
          watch: false,
          entryCheck: true,
          extraKey: "dropped",
        },
        '[{"id":"t-old","description":"An old case","source":"// old","createdAt":1.0,"updatedAt":2.5,"extra":true},{"id":"t-older","description":"Older","source":"","createdAt":0,"updatedAt":-0}]',
        900,
      );
      a.version(id("d", 12), MODULE_1, 2, { name: "Notify", description: "Tells someone", needs: {}, results: ["ok"] }, "[]");
      a.version(id("d", 14), MODULE_1, 4, MANIFEST, '[{"id":"stale","description":"Not read","source":"","createdAt":1,"updatedAt":1}]', 950);
      a.version(id("d", 21), MODULE_2, 1, MANIFEST, "[]", 400);
      // Live cases: oldest first, a tie broken on id.
      a.test(id("c", 3), MODULE_1, "Third by id", 30);
      a.test(id("c", 2), MODULE_1, "Second by id", 30);
      a.test(id("c", 1), MODULE_1, "First", 5, 7.5);
      a.test(id("c", 9), MODULE_2, "Another module's", 1);
      // What pins each version, by pipeline name.
      pinningStep(a, 1, "Zeta", 1);
      pinningStep(a, 2, "alpha", 1);
      pinningStep(a, 3, "beta", 1);
      pinningStep(a, 4, "_under", 1);
      pinningStep(a, 5, "10 things", 1);
      pinningStep(a, 6, "2 things", 1);
      pinningStep(a, 7, "Archived", 1, { archivedAt: 3 });
      pinningStep(a, 8, "Trial", 1, { trialAt: 3 });
      pinningStep(a, 9, "Retired", 1, {}, { retiredVersion: 1 });
      pinningStep(a, 10, "Not a module step", 1, {}, { type: "agent" });
      pinningStep(a, 11, "Both", 2, { entryRules: JSON.stringify([{ kind: "module", module: MODULE_1, moduleVersion: 2 }]) });
      pinningStep(a, 12, "Text pin", "one");
      pinningStep(a, 13, "Unpinned", null);
      pinningStep(a, 14, "Twice", 4);
      a.step({ id: "pin-14b", pipelineId: id("e", 14), type: "module", entryAction: MODULE_1, moduleVersion: 4, position: 1 });
      a.pipeline({ id: id("e", 20), name: "Beta", position: 20, entryRules: JSON.stringify([{ kind: "module", module: MODULE_1, moduleVersion: 1 }, { kind: "label", module: MODULE_1, moduleVersion: 2 }]) });
      a.pipeline({ id: id("e", 21), name: "String pin", position: 21, entryRules: JSON.stringify([{ kind: "module", module: MODULE_1, moduleVersion: "2" }]) });
      a.pipeline({ id: id("e", 22), name: "Real pin", position: 22, entryRules: '[{"kind":"module","module":"' + MODULE_1 + '","moduleVersion":4.0}]' });
      a.pipeline({ id: id("e", 23), name: "Unreadable rules", position: 23, entryRules: "nope" });
      a.pipeline({ id: id("e", 24), name: "Rules not a list", position: 24, entryRules: JSON.stringify({ kind: "module", module: MODULE_1, moduleVersion: 1 }) });
      a.pipeline({ id: id("e", 25), name: "Archived rule", position: 25, archivedAt: 1, entryRules: JSON.stringify([{ kind: "module", module: MODULE_1, moduleVersion: 1 }]) });
      a.pipeline({ id: id("e", 26), name: "Another module", position: 26 });
      a.step({ id: "pin-26", pipelineId: id("e", 26), type: "module", entryAction: MODULE_2, moduleVersion: 1 });
    },
    MODULE_CALLS,
  ],
  [
    "older versions whose tests are not a list",
    (a) => {
      a.module(MODULE_1, "notify", "Notify", MANIFEST);
      a.version(id("d", 11), MODULE_1, 1, MANIFEST, '"abc"');
      a.version(id("d", 12), MODULE_1, 2, MANIFEST, '{"length":4}');
      a.version(id("d", 13), MODULE_1, 3, MANIFEST, '"ab😀"');
      a.version(id("d", 14), MODULE_1, 4, MANIFEST, "7");
      a.test(id("c", 1), MODULE_1, "Live", 1);
    },
    [
      ["moduleVersions:list", { moduleId: MODULE_1 }],
      ["moduleVersions:get", { moduleId: MODULE_1, number: 4 }],
      ["moduleTests:list", { moduleId: MODULE_1 }],
    ],
  ],
];

/** Payloads each contract refuses, and a few it accepts beside them. */
const REFUSALS: [string, unknown][] = [
  ...(["pipelines:list", "moduleTests:list", "moduleVersions:list", "moduleVersions:get"] as const).flatMap((channel): [string, unknown][] => [
    [channel, undefined],
    [channel, null],
    [channel, []],
    [channel, "x"],
    [channel, 7],
  ]),
  ["pipelines:list", { projectId: 1 }],
  ["pipelines:list", { includeArchived: "yes" }],
  ["pipelines:list", { projectId: 2, includeArchived: 3 }],
  ["pipelines:list", { includeArchived: null }],
  ["pipelines:list", { projectId: "x", extra: 1 }],
  ...(["moduleTests:list", "moduleVersions:list"] as const).flatMap((channel): [string, unknown][] => [
    [channel, {}],
    [channel, { moduleId: 1 }],
    [channel, { moduleId: null }],
    [channel, { moduleId: "gone", extra: true }],
  ]),
  ["moduleVersions:get", {}],
  ["moduleVersions:get", { moduleId: 1 }],
  ["moduleVersions:get", { number: 1 }],
  ["moduleVersions:get", { moduleId: "m", number: "1" }],
  ["moduleVersions:get", { moduleId: "m", number: null }],
  ["moduleVersions:get", { moduleId: "m", number: 1.5 }],
  ["moduleVersions:get", { moduleId: "m", number: 0 }],
  ["moduleVersions:get", { moduleId: "m", number: -1 }],
  ["moduleVersions:get", { moduleId: "m", number: -1.5 }],
  ["moduleVersions:get", { moduleId: "m", number: 1e20 }],
  ["moduleVersions:get", { moduleId: "m", number: -1e20 }],
  ["moduleVersions:get", { moduleId: "m", number: 9_007_199_254_740_992 }],
  ["moduleVersions:get", { moduleId: "m", number: -9_007_199_254_740_991 }],
  ["moduleVersions:get", { moduleId: [], number: -3 }],
  ["moduleVersions:get", { moduleId: "m", number: 2, extra: 1 }],
];

describe("the pipeline and module reads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const cases: RecordedCase[] = [];
    const record = async (what: string, setUp: (a: Arrange) => void, asked: [string, unknown][]): Promise<void> => {
      clearTables(db, TABLES);
      setUp(arrange(db));
      const calls: RecordedCall[] = [];
      for (const [channel, payload] of asked) calls.push(await call(backend, channel, payload));
      cases.push({ what, tables: snapshot(db, TABLES), calls });
    };
    for (const [what, setUp] of PIPELINE_STATES) {
      await record(
        what,
        setUp,
        PIPELINE_PAYLOADS.map((payload) => ["pipelines:list", payload]),
      );
    }
    for (const [what, setUp, asked] of MODULE_STATES) await record(what, setUp, asked);
    await record("the contract's refusals", () => {}, REFUSALS);
    holdTo("ported-pipelines.json", { cases });
  });
});
