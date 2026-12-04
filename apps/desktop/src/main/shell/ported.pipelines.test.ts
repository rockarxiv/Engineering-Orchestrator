import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `pipelines:list`, `moduleVersions:list`, `moduleVersions:get` and `moduleTests:list`, as the
 * TypeScript backend answers them, for rust/eo-core/src/ported/pipelines.rs
 * (rust/eo-core/src/ported/PORTING.md).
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
/** Where the column heads' workspaces are, written `<root>` in the recording. */
let root: string;
const ROOT = "<root>";

/** The tree a step's workspace may point into: a checkout (a `.git` is all it is asked for), a plain directory and a file. */
const DISK: ({ path: string; dir: true } | { path: string; text: string })[] = [
  { path: "repo", dir: true },
  { path: "repo/.git", dir: true },
  { path: "plain", dir: true },
  { path: "drive", dir: true },
  { path: "file.txt", text: "a file\n" },
];

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch the items these cases arrange.
  await backend.invoke("engine:pause", { cancelRunning: true });
  root = mkdtempSync(join(tmpdir(), "eo-ported-pipeline-steps-"));
  for (const entry of DISK) {
    const absolute = join(root, entry.path);
    if ("dir" in entry) mkdirSync(absolute, { recursive: true });
    else writeFileSync(absolute, entry.text);
  }
});

afterAll(async () => {
  await backend.stop();
  rmSync(root, { recursive: true, force: true });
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

/**
 * `pipelineSteps:list`, the column heads whole, recorded in `ported-pipelines-steps.json` for
 * the Rust port's `step_views`. Its workspaces stat the disk, so a case's rows point into the
 * tree `DISK` lays under a temporary directory, written `<root>` in the recording and made again
 * by the replay.
 */
const STEPS_TABLES = [
  "app_settings",
  "projects",
  "workspaces",
  "item_types",
  "items",
  "item_extensions",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "modules",
  "agents",
  "people",
  "groups",
  "group_members",
  "runs",
  "jobs",
  "mcp_servers",
  "agent_mcp_servers",
  "skills",
  "agent_skills",
  "action_definitions",
  "action_settings",
];

const LOCAL = "01a0a0af-6d78-73d8-9954-953391d30f68";
const P1 = "01900000-0000-7000-8000-0000000001a1";
const P2 = "01900000-0000-7000-8000-0000000001a2";
const P_OLD = "01900000-0000-7000-8000-0000000001a9";
const PIPE = (n: number): string => `01900000-0000-7000-8000-${String(n).padStart(12, "0")}`;
const SECRET = "0123456789abcdef0123456789abcdef";

interface StepsRow {
  id: string;
  pipelineId: string;
  position?: unknown;
  name?: unknown;
  type?: unknown;
  agentId?: string | null;
  entryAction?: string | null;
  instructionsSummary?: string | null;
  isTerminal?: unknown;
  planMode?: unknown;
  workspaceMode?: unknown;
  workspaceId?: string | null;
  offBoard?: unknown;
  ownerPersonId?: string | null;
  ownerGroupId?: string | null;
  inputs?: string;
  timeoutMs?: unknown;
  watchEvery?: unknown;
  watchGiveUp?: unknown;
  watchNever?: unknown;
  results?: string;
  retiredVersion?: unknown;
  moduleVersion?: unknown;
  brief?: string | null;
}

function stepsArrange(db: Db) {
  const raw = (statement: string, values: unknown[]): void => {
    // Each value bound in turn, as the `sql` tag binds a template's.
    const parts = statement.split("?");
    const chunks: unknown[] = [];
    parts.forEach((part, index) => {
      chunks.push(sql.raw(part));
      if (index < values.length) chunks.push(sql`${values[index]}`);
    });
    db.run(sql.join(chunks as Parameters<typeof sql.join>[0]));
  };
  return {
    setting(key: string, value: unknown): void {
      raw("INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (?, ?, 0)", [key, JSON.stringify(value)]);
    },
    project(projectId: string, name: string, createdAt: number, archivedAt: number | null = null): void {
      raw("INSERT INTO projects (id, name, key_prefix, archived_at, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)", [projectId, name, name.toUpperCase(), archivedAt, createdAt, createdAt]);
    },
    workspace(workspaceId: string, projectId: string | null, kind: string, config: unknown, position: number): void {
      raw("INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)", [workspaceId, projectId, kind, typeof config === "string" ? config : JSON.stringify(config), position, position, position]);
    },
    type(typeId: string): void {
      raw("INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at) VALUES (?, NULL, 'core', 'task', 'Task', 'Tasks', 0, '{}', '{}', 1)", [typeId]);
    },
    item(itemId: string, typeId: string, pipelineId: string | null, stepId: string | null, extra: { archivedAt?: number; versionId?: string | null; spec?: string } = {}): void {
      raw("INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, pipeline_version_id, archived_at, spec, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 10, 10)", [
        itemId,
        `K-${itemId}`,
        typeId,
        `Item ${itemId}`,
        pipelineId,
        stepId,
        extra.versionId ?? null,
        extra.archivedAt ?? null,
        extra.spec ?? "{}",
      ]);
    },
    pipeline(pipelineId: string, name: string, extra: { projectId?: string | null; entryStepId?: string | null; position?: number; archivedAt?: number; trialAt?: number; entryRules?: string; webhookUnattended?: number; currentVersionId?: string | null } = {}): void {
      raw("INSERT INTO pipelines (id, project_id, name, entry_step_id, position, archived_at, trial_at, entry_rules, webhook_unattended, current_version_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 10, 10)", [
        pipelineId,
        extra.projectId ?? null,
        name,
        extra.entryStepId ?? null,
        extra.position ?? 0,
        extra.archivedAt ?? null,
        extra.trialAt ?? null,
        extra.entryRules ?? "[]",
        extra.webhookUnattended ?? 0,
        extra.currentVersionId ?? null,
      ]);
    },
    step(row: StepsRow): void {
      raw(
        `INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, plan_mode, workspace_mode, workspace_id, off_board,
          owner_person_id, owner_group_id, inputs, timeout_ms, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, results, retired_version, module_version, brief)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        [
          row.id,
          row.pipelineId,
          row.position ?? 0,
          row.name ?? row.id,
          row.type ?? "agent",
          row.agentId ?? null,
          row.entryAction ?? null,
          row.instructionsSummary ?? null,
          row.isTerminal ?? 0,
          row.planMode ?? 0,
          row.workspaceMode ?? "isolated",
          row.workspaceId ?? null,
          row.offBoard ?? 0,
          row.ownerPersonId ?? null,
          row.ownerGroupId ?? null,
          row.inputs ?? "{}",
          row.timeoutMs ?? null,
          row.watchEvery ?? null,
          row.watchGiveUp ?? null,
          row.watchNever ?? 0,
          row.results ?? "[]",
          row.retiredVersion ?? null,
          row.moduleVersion ?? null,
          row.brief ?? null,
        ],
      );
    },
    route(routeId: string, pipelineId: string, from: string, resultKey: string, target: string, extra: { tone?: unknown; position?: unknown; traversalLimit?: unknown; label?: string } = {}): void {
      raw("INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)", [
        routeId,
        pipelineId,
        from,
        resultKey,
        extra.label ?? resultKey,
        extra.tone ?? "info",
        target,
        extra.position ?? 0,
        extra.traversalLimit ?? null,
      ]);
    },
    version(versionId: string, pipelineId: string, number: unknown, createdBy: string | null, extra: { releaseNotes?: string; steps?: string; createdAt?: unknown } = {}): void {
      raw("INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at, created_by, release_notes) VALUES (?, ?, ?, ?, '[]', NULL, '[]', ?, ?, ?)", [
        versionId,
        pipelineId,
        number,
        extra.steps ?? "[]",
        extra.createdAt ?? 100,
        createdBy,
        extra.releaseNotes ?? null,
      ]);
    },
    module(moduleId: string, slug: string, name: string, manifest: unknown): void {
      raw("INSERT INTO modules (id, slug, name, description, code, manifest, created_at, updated_at) VALUES (?, ?, ?, 'd', 'c', ?, 1, 1)", [moduleId, slug, name, typeof manifest === "string" ? manifest : JSON.stringify(manifest)]);
    },
    agent(agentId: string, name: string, extra: { role?: string; provider?: string; model?: string | null; config?: string; enabled?: number; archivedAt?: number; deletedAt?: number; projectId?: string | null } = {}): void {
      raw("INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, deleted_at, project_id) VALUES (?, ?, ?, ?, ?, 'Do it.', ?, ?, ?, ?, ?)", [
        agentId,
        name,
        extra.role ?? "implementer",
        extra.provider ?? "claude",
        extra.model === undefined ? "opus" : extra.model,
        extra.config ?? "{}",
        extra.enabled ?? 1,
        extra.archivedAt ?? null,
        extra.deletedAt ?? null,
        extra.projectId ?? null,
      ]);
    },
    person(personId: string, name: string, createdAt: number): void {
      raw("INSERT INTO people (id, name, created_at) VALUES (?, ?, ?)", [personId, name, createdAt]);
    },
    group(groupId: string, name: string): void {
      raw("INSERT INTO groups (id, name, created_at) VALUES (?, ?, 1)", [groupId, name]);
    },
    run(runId: string, itemId: string, status: string): void {
      raw("INSERT INTO runs (id, item_id, action, status) VALUES (?, ?, 'implement', ?)", [runId, itemId, status]);
    },
    job(jobId: string, pipelineId: string, trigger: unknown, extra: { deletedAt?: number; template?: string | null } = {}): void {
      raw("INSERT INTO jobs (id, name, trigger, pipeline_id, template, deleted_at, owner_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, 'p-owner', 1, 1)", [
        jobId,
        `Job ${jobId}`,
        typeof trigger === "string" ? trigger : JSON.stringify(trigger),
        pipelineId,
        extra.template ?? null,
        extra.deletedAt ?? null,
      ]);
    },
    server(serverId: string, name: string, connector: unknown, extra: { enabled?: number; archivedAt?: number } = {}): void {
      raw("INSERT INTO mcp_servers (id, name, transport, command, connector, enabled, archived_at, created_at, updated_at) VALUES (?, ?, 'stdio', 'run', ?, ?, ?, 1, 1)", [
        serverId,
        name,
        connector === null ? null : typeof connector === "string" ? connector : JSON.stringify(connector),
        extra.enabled ?? 1,
        extra.archivedAt ?? null,
      ]);
    },
    attach(agentId: string, serverId: string): void {
      raw("INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (?, ?, 1)", [agentId, serverId]);
    },
  };
}

type StepsArrange = ReturnType<typeof stepsArrange>;

const TYPE = "01900000-0000-7000-8000-0000000007e1";

/** `value` with the tree's real path written `<root>`, for the recording. */
function placeheld<T>(value: T): T {
  const swap = (item: unknown): unknown => {
    if (typeof item === "string") return item.split(root).join(ROOT);
    if (Array.isArray(item)) return item.map(swap);
    if (typeof item === "object" && item !== null) return Object.fromEntries(Object.entries(item).map(([key, inner]) => [key, swap(inner)]));
    return item;
  };
  return swap(value) as T;
}

/**
 * The board every rich case starts from: a project with two repositories' worth of disks, a
 * pipeline with every kind of step, and the pipelines beside it.
 */
function delivery(a: StepsArrange, at: (relative: string) => string): void {
  a.project(P1, "Alpha", 10);
  a.project(P2, "Beta", 20);
  a.project(P_OLD, "Old", 5, 1);
  a.type(TYPE);
  a.workspace("w-git", P1, "git-worktree", { name: "Repo", repoPath: at("repo"), baseBranch: "main" }, 0);
  a.workspace("w-gone", P1, "git-worktree", { name: "Gone", repoPath: at("missing") }, 1);
  a.workspace("w-plain", P1, "git-worktree", { name: "Plain", repoPath: at("plain") }, 2);
  a.workspace("w-folder", P1, "folder", { path: at("drive"), perItemSubfolder: true }, 3);
  a.workspace("w-file", P1, "folder", { path: at("file.txt") }, 4);
  a.workspace("w-scratch", P1, "scratch", {}, 5);
  a.workspace("w-other", P2, "none", {}, 0);
  a.module("m-send", "send", "Sender", { name: "Sender", description: "d", results: ["ok"], sideEffects: true });
  a.module("m-make", "make", "Maker", { name: "Maker", description: "d", results: ["ok"], needs: { create: true } });
  a.module("m-plain", "plain", "Plain", { name: "Plain", description: "d", results: ["ok"], needs: { create: false } });
  a.module("m-odd", "odd", "Odd", "[1,2]");
  a.agent("a-ok", "Builder", { model: null });
  a.agent("a-deleted", "Deleted one", { deletedAt: 5 });
  a.agent("a-archived", "Archived one", { archivedAt: 5 });
  a.agent("a-disabled", "Off", { enabled: 0 });
  a.agent("a-elsewhere", "Beta's", { projectId: P2 });
  a.agent("a-mine", "Alpha's", { projectId: P1, role: "reviewer", provider: "codex", model: "gpt-5" });
  a.agent("a-unbound", "Unbound", { provider: "" });
  a.agent("a-preview", "Preview", { config: '{"eoPreviewAgent":true}' });
  a.agent("a-sender", "Sender agent", { role: "support" });
  a.server("s-send", "helpdesk", { label: "Helpdesk", kind: "token", secretNames: ["TOKEN"], sideEffects: true });
  a.server("s-send2", "mailer", { label: "Mail", kind: "none", sideEffects: true });
  a.server("s-quiet", "reader", { label: "Reader", kind: "none" });
  a.server("s-off", "disabled", { label: "Off", kind: "none", sideEffects: true }, { enabled: 0 });
  a.server("s-gone", "archived", { label: "Gone", kind: "none", sideEffects: true }, { archivedAt: 2 });
  a.server("s-eo", "EO ", { label: "Shadow", kind: "none", sideEffects: true });
  a.server("s-bad", "broken", { label: "Bad", kind: "sometimes", sideEffects: true });
  a.server("s-plain", "plainserver", null);
  for (const server of ["s-send", "s-send2", "s-quiet", "s-off", "s-gone", "s-eo", "s-bad"]) a.attach("a-sender", server);
  a.attach("a-preview", "s-send");
  a.attach("a-disabled", "s-send");
  a.attach("a-ok", "s-quiet");
  a.person("p-dana", "Dana", 2);
  a.group("g-support", "Support team");

  const main = PIPE(1);
  a.pipeline(main, "Delivery", {
    projectId: P1,
    entryStepId: "s-build",
    webhookUnattended: 1,
    currentVersionId: "v-3",
    entryRules: JSON.stringify([
      { kind: "field", field: "customer_name" },
      { kind: "field" },
      { kind: "description" },
      { kind: "workspace", types: ["developer:story", "developer:bug"] },
      { kind: "module", module: "m-send", moduleVersion: 2, timeoutMs: 90_000 },
      { kind: "module", module: "m-gone", timeoutMs: 1500, message: "a green check" },
      { kind: "module" },
      { kind: "module", module: "m-make", timeoutMs: 120_000, message: "   " },
      { kind: "jiraKey" },
      { kind: "colour", extra: true },
      { kind: "field", field: "x", message: "  the customer's name  " },
      { kind: "description", timeoutMs: 60_000, moduleVersion: 3 },
    ]),
  });
  a.step({ id: "s-build", pipelineId: main, position: 0, name: "Build", agentId: "a-ok", entryAction: "implement", workspaceId: "w-git", results: '[{"key":"done","label":"Done"}]', inputs: '{"n":1.0,"t":"x","b":true}' });
  a.step({ id: "s-nobody", pipelineId: main, position: 1, name: "Nobody", entryAction: "review" });
  a.step({ id: "s-ghost-agent", pipelineId: main, position: 2, agentId: "a-missing", inputs: '{"bad":[1]}' });
  a.step({ id: "s-deleted", pipelineId: main, position: 3, agentId: "a-deleted", workspaceMode: "read" });
  a.step({ id: "s-archived", pipelineId: main, position: 4, agentId: "a-archived", workspaceMode: "sideways" });
  a.step({ id: "s-disabled", pipelineId: main, position: 5, agentId: "a-disabled" });
  a.step({ id: "s-elsewhere", pipelineId: main, position: 6, agentId: "a-elsewhere" });
  a.step({ id: "s-mine", pipelineId: main, position: 7, agentId: "a-mine", entryAction: "review", workspaceId: "w-git" });
  a.step({ id: "s-unbound", pipelineId: main, position: 8, agentId: "a-unbound" });
  a.step({ id: "s-preview", pipelineId: main, position: 9, agentId: "a-preview" });
  a.step({ id: "s-sender", pipelineId: main, position: 10, agentId: "a-sender", entryAction: "plan_comment_response" });
  a.step({
    id: "s-approve",
    pipelineId: main,
    position: 11,
    name: "Approve",
    type: "user",
    ownerPersonId: "p-dana",
    instructionsSummary: "Look it over",
    results: '[{"key":"yes","label":"Yes","tone":"success"},{"key":"no","label":"No","requiresComment":true}]',
    brief: '[{"show":"output","step":"s-build"},{"show":"comment","kind":"approval"},{"show":"field","field":"title"}]',
  });
  a.step({ id: "s-team", pipelineId: main, position: 12, name: "Team", type: "user", ownerGroupId: "g-support", ownerPersonId: "p-dana", brief: "[]" });
  a.step({ id: "s-lost-group", pipelineId: main, position: 13, type: "user", ownerGroupId: "g-gone", ownerPersonId: "p-gone", brief: '[{"show":"elsewhere"}]' });
  a.step({ id: "s-pr", pipelineId: main, position: 14, type: "builtin", entryAction: "open_pull_request", workspaceId: "none", timeoutMs: 60_000 });
  a.step({ id: "s-worktree", pipelineId: main, position: 15, type: "builtin", entryAction: "create_worktree", workspaceId: "w-folder", watchEvery: 5, watchGiveUp: 2.5 });
  a.step({ id: "s-wait", pipelineId: main, position: 16, type: "builtin", entryAction: "wait_until", workspaceId: "w-vanished", watchEvery: 5, watchGiveUp: 1, watchNever: 1 });
  a.step({ id: "s-send", pipelineId: main, position: 17, type: "module", entryAction: "m-send", moduleVersion: 2, watchEvery: 3 });
  a.step({ id: "s-make", pipelineId: main, position: 18, type: "module", entryAction: "m-make", workspaceId: "w-scratch" });
  a.step({ id: "s-plain", pipelineId: main, position: 19, type: "module", entryAction: "m-plain" });
  a.step({ id: "s-odd", pipelineId: main, position: 20, type: "module", entryAction: "m-odd" });
  a.step({ id: "s-missing-module", pipelineId: main, position: 21, type: "module", entryAction: "m-none" });
  a.step({ id: "s-no-module", pipelineId: main, position: 22, type: "module" });
  a.step({ id: "s-done", pipelineId: main, position: 23, name: "Done", type: "user", isTerminal: 1, planMode: "1" });
  a.step({ id: "s-talk", pipelineId: main, position: 24, name: "Talk", offBoard: 1 });
  a.step({ id: "s-retired", pipelineId: main, position: 25, name: "Review (old)", retiredVersion: 2 });
  a.step({ id: "s-retired-empty", pipelineId: main, position: 26, name: "Empty (old)", retiredVersion: 1 });
  a.route("r-1", main, "s-build", "done", "s-approve", { tone: "success", position: 1 });
  a.route("r-2", main, "s-approve", "no", "s-build", { tone: "danger", position: 0, traversalLimit: 3 });
  a.route("r-3", main, "s-approve", "yes", "terminal", { position: 2.5 });
  a.route("r-4", main, "s-team", "later", "user_attention", { tone: "warning", position: -1 });
  a.version("v-1", main, 1, null);
  a.version("v-2", main, 2, "template:delivery@4", { releaseNotes: "Added review\nFixed a typo" });
  a.version("v-3", main, 3, LOCAL);
  a.person(LOCAL, "You", 1);

  // Beside it: one it may hand to, one with no entry, one archived, a trial and another project's.
  const qa = PIPE(2);
  a.pipeline(qa, "QA", { projectId: P1, entryStepId: "q-1", position: 1 });
  a.step({ id: "q-1", pipelineId: qa, position: 0, name: "Check" });
  a.step({ id: "q-2", pipelineId: qa, position: 1, name: "Talk", offBoard: 1 });
  a.step({ id: "q-3", pipelineId: qa, position: 2, name: "Old check", retiredVersion: 1 });
  a.route("rq-1", qa, "q-1", "fail", "s-build", { label: "Send back", tone: "danger" });
  a.route("rq-2", qa, "q-1", "pass", "s-done", { label: "Ship it" });
  a.route("rq-3", qa, "q-1", "lost", "s-retired", { label: "Old" });
  const draft = PIPE(3);
  a.pipeline(draft, "Draft", { projectId: P1, position: 2 });
  a.step({ id: "d-1", pipelineId: draft, name: "Sketch" });
  a.route("rd-1", draft, "d-1", "go", "s-approve", { label: "Draft hand-off" });
  const archived = PIPE(4);
  a.pipeline(archived, "Archived", { projectId: P1, entryStepId: "x-1", position: 3, archivedAt: 5 });
  a.step({ id: "x-1", pipelineId: archived });
  a.route("rx-1", archived, "x-1", "go", "s-build", { label: "From the archive" });
  const trial = PIPE(5);
  a.pipeline(trial, "Trial", { projectId: P1, entryStepId: "t-1", position: 4, trialAt: 5 });
  a.step({ id: "t-1", pipelineId: trial });
  a.route("rt-1", trial, "t-1", "go", "s-build", { label: "From a trial" });
  const beta = PIPE(6);
  a.pipeline(beta, "Beta board", { projectId: P2, entryStepId: "b-1", position: 5 });
  a.step({ id: "b-1", pipelineId: beta });
  a.route("rb-1", beta, "b-1", "go", "s-build", { label: "Across projects" });
  const shared = PIPE(7);
  a.pipeline(shared, "Pipeline changes", { entryStepId: "c-1", position: 6 });
  a.step({ id: "c-1", pipelineId: shared, name: "Review the change" });

  // Work on it: live, archived, running, finishing on an older version, on a retired step.
  a.item("i-1", TYPE, main, "s-build", { versionId: "v-3" });
  a.item("i-2", TYPE, main, "s-build", { versionId: "v-2" });
  a.item("i-3", TYPE, main, "s-build", { archivedAt: 9, versionId: "v-1" });
  a.item("i-4", TYPE, main, "s-approve", { versionId: "v-1" });
  a.item("i-5", TYPE, main, "s-talk");
  a.item("i-6", TYPE, main, "s-retired", { versionId: "v-2" });
  a.item("i-7", TYPE, main, "s-retired", { versionId: "v-2" });
  a.item("i-8", TYPE, main, "s-retired-empty", { archivedAt: 3, versionId: "v-gone" });
  a.item("i-9", TYPE, qa, "q-1");
  a.item("i-10", "no-such-type", main, "s-build", { versionId: "v-1" });
  a.item("i-11", TYPE, main, null, { versionId: "v-1" });
  a.run("run-1", "i-1", "running");
  a.run("run-2", "i-3", "queued");
  a.run("run-3", "i-4", "succeeded");
  a.job("j-1", main, { kind: "webhook", path: "inbound-mail", secret: SECRET });
  a.job("j-2", main, { kind: "manual" }, { template: JSON.stringify({ type: "developer:story", title: "From a job", body: null }) });
  a.job("j-3", qa, { kind: "webhook", path: "qa-hook", secret: SECRET }, { deletedAt: 4 });
}

type StepsCase = { what: string; arrange: (a: StepsArrange, at: (relative: string) => string) => void; asks: unknown[] };

const MAIN = { pipelineId: PIPE(1) };

const STEPS_CASES: StepsCase[] = [
  { what: "nothing at all", arrange: () => {}, asks: [{ pipelineId: "nope" }, { pipelineId: "" }, { pipelineId: "nope", extra: 1 }] },
  {
    what: "the contract's refusals",
    arrange: () => {},
    asks: [undefined, null, [], "x", 7, true, {}, { pipelineId: 1 }, { pipelineId: null }, { pipelineId: ["a"] }, { pipelineId: {} }],
  },
  { what: "a board with every kind of column head, on its own project", arrange: delivery, asks: [MAIN, { pipelineId: PIPE(2) }, { pipelineId: PIPE(3) }, { pipelineId: PIPE(4) }, { pipelineId: PIPE(5) }, { pipelineId: PIPE(6) }, { pipelineId: PIPE(7) }, { pipelineId: "nope" }] },
  {
    what: "the same board with somebody else in the installation",
    arrange: (a, at) => {
      delivery(a, at);
      a.person("p-sam", "Sam", 3);
    },
    asks: [MAIN],
  },
  {
    what: "the same board read from the other project, with Beta active",
    arrange: (a, at) => {
      delivery(a, at);
      a.setting("ui.activeProjectId", P2);
    },
    asks: [MAIN, { pipelineId: PIPE(7) }, { pipelineId: PIPE(6) }],
  },
  {
    what: "a pipeline on no project, read from the active project",
    arrange: (a, at) => {
      a.project(P1, "Alpha", 10);
      a.project(P2, "Beta", 20);
      a.setting("ui.activeProjectId", P2);
      a.workspace("w-1", P2, "folder", { path: at("plain") }, 0);
      a.workspace("w-2", P2, "git-worktree", { name: "Repo", repoPath: at("repo") }, 1);
      a.workspace("w-3", P1, "scratch", {}, 0);
      a.agent("a-global", "Global");
      a.agent("a-beta", "Beta's", { projectId: P2 });
      a.pipeline(PIPE(10), "Loose", { entryStepId: "l-1" });
      a.step({ id: "l-1", pipelineId: PIPE(10), agentId: "a-global", entryAction: "implement" });
      a.step({ id: "l-2", pipelineId: PIPE(10), position: 1, agentId: "a-beta" });
      a.step({ id: "l-3", pipelineId: PIPE(10), position: 2, type: "user", ownerGroupId: "g-1" });
      a.group("g-1", "Night shift");
      a.pipeline(PIPE(11), "Beta's own", { projectId: P2, entryStepId: "o-1", position: 1 });
      a.step({ id: "o-1", pipelineId: PIPE(11), name: "Take it" });
      a.pipeline(PIPE(12), "Alpha's own", { projectId: P1, entryStepId: "o-2", position: 2 });
      a.step({ id: "o-2", pipelineId: PIPE(12) });
      a.pipeline(PIPE(13), "Also loose", { entryStepId: "o-3", position: 3 });
      a.step({ id: "o-3", pipelineId: PIPE(13), name: "Loose step" });
    },
    asks: [{ pipelineId: PIPE(10) }, { pipelineId: PIPE(11) }, { pipelineId: PIPE(13) }],
  },
  {
    what: "no project at all, and a stored project that is archived",
    arrange: (a) => {
      a.project(P_OLD, "Old", 5, 1);
      a.setting("ui.activeProjectId", P_OLD);
      a.agent("a-old", "Old project's", { projectId: P_OLD });
      a.pipeline(PIPE(20), "Lonely", { entryRules: JSON.stringify([{ kind: "description" }]) });
      a.step({ id: "n-1", pipelineId: PIPE(20), agentId: "a-old" });
      a.step({ id: "n-2", pipelineId: PIPE(20), position: 1, workspaceId: "none", type: "builtin", entryAction: "reply_on_pull_request" });
      a.pipeline(PIPE(21), "Other lonely", { entryStepId: "n-3", position: 1 });
      a.step({ id: "n-3", pipelineId: PIPE(21) });
    },
    asks: [{ pipelineId: PIPE(20) }],
  },
  {
    what: "a project whose first workspace is a repository",
    arrange: (a, at) => {
      a.project(P1, "Alpha", 10);
      a.workspace("w-b", P1, "folder", { path: at("drive") }, 1);
      a.workspace("w-a", P1, "git-worktree", { name: "Repo", repoPath: at("repo") }, 1);
      a.workspace("w-c", P1, "none", {}, 0.5);
      a.pipeline(PIPE(30), "Delivery", { projectId: P1 });
      a.step({ id: "g-1", pipelineId: PIPE(30), entryAction: "implement" });
      a.step({ id: "g-2", pipelineId: PIPE(30), position: 1, entryAction: "review" });
      a.step({ id: "g-3", pipelineId: PIPE(30), position: 2, entryAction: "plan_comment_response", workspaceId: "w-a" });
      a.step({ id: "g-4", pipelineId: PIPE(30), position: 3, type: "user", entryAction: "implement", workspaceId: "w-a" });
      a.step({ id: "g-5", pipelineId: PIPE(30), position: 4, entryAction: "implement", workspaceId: "w-b" });
      a.step({ id: "g-6", pipelineId: PIPE(30), position: 5, type: "builtin", entryAction: "open_pull_request", workspaceId: "w-a" });
    },
    asks: [{ pipelineId: PIPE(30) }],
  },
  {
    what: "a project whose workspaces start with a repository",
    arrange: (a, at) => {
      a.project(P1, "Alpha", 10);
      a.workspace("w-a", P1, "git-worktree", { name: "Repo", repoPath: at("repo") }, 0);
      a.pipeline(PIPE(31), "Delivery", { projectId: P1 });
      a.step({ id: "h-1", pipelineId: PIPE(31), entryAction: "implement" });
      a.step({ id: "h-2", pipelineId: PIPE(31), position: 1, entryAction: "refine" });
      a.step({ id: "h-3", pipelineId: PIPE(31), position: 2 });
      a.step({ id: "h-4", pipelineId: PIPE(31), position: 3, workspaceId: "none", entryAction: "implement" });
    },
    asks: [{ pipelineId: PIPE(31) }],
  },
  {
    what: "versions named by who filed them",
    arrange: (a) => {
      a.module("m-1", "notify", "Notify", { name: "Notify", description: "d", results: ["ok"] });
      a.person("p-1", "Dana", 1);
      const author = (n: number, createdBy: string | null): void => {
        a.pipeline(PIPE(40 + n), `By ${n}`, { position: n, currentVersionId: `va-${n}` });
        a.version(`va-${n}`, PIPE(40 + n), 1, createdBy);
      };
      author(0, null);
      author(1, "p-1");
      author(2, "p-unknown");
      author(3, "module:notify@4");
      author(4, "module:notify@0");
      author(5, "module:notify@1.5");
      author(6, "module:notify");
      author(7, "module:@3");
      author(8, "module:missing@2");
      author(9, "module:notify@x");
      author(10, "module:no@tify@ 7 ");
      author(11, "template:delivery@4.1");
      author(12, "template:delivery");
      author(13, "template:@1");
      author(14, "module:notify@0x10");
      author(15, "");
      author(16, "template:delivery@");
      // A pointer at nothing, and an empty one.
      a.pipeline(PIPE(60), "Points nowhere", { position: 60, currentVersionId: "va-none" });
      a.pipeline(PIPE(61), "Empty pointer", { position: 61, currentVersionId: "" });
      a.version("va-61", PIPE(61), 1, null);
    },
    asks: [...Array.from({ length: 17 }, (_, n) => ({ pipelineId: PIPE(40 + n) })), { pipelineId: PIPE(60) }, { pipelineId: PIPE(61) }],
  },
  {
    what: "older versions finishing and ghosts",
    arrange: (a) => {
      a.type(TYPE);
      const p = PIPE(70);
      a.pipeline(p, "Versions", { currentVersionId: "vv-4" });
      a.step({ id: "v-s", pipelineId: p });
      a.step({ id: "v-r1", pipelineId: p, position: 1, name: "Gone one", retiredVersion: 3 });
      a.step({ id: "v-r2", pipelineId: p, position: 0.5, name: "Gone two", retiredVersion: 2 });
      a.version("vv-1", p, 1, null);
      a.version("vv-2", p, 2, null);
      a.version("vv-3", p, 3, null);
      a.version("vv-4", p, 4, null);
      a.version("vv-other", PIPE(71), 9, null);
      for (const [n, version, step] of [
        [1, "vv-1", "v-s"],
        [2, "vv-1", "v-r1"],
        [3, "vv-3", "v-r1"],
        [4, "vv-3", "v-r2"],
        [5, "vv-4", "v-s"],
        [6, "vv-other", "v-s"],
        [7, null, "v-s"],
        [8, "vv-2", null],
      ] as const)
        a.item(`vi-${n}`, TYPE, p, step, { versionId: version });
      a.item("vi-9", TYPE, p, "v-r2", { versionId: "vv-2", archivedAt: 1 });
      a.item("vi-10", TYPE, PIPE(71), "v-r2", { versionId: "vv-2" });
    },
    asks: [{ pipelineId: PIPE(70) }],
  },
  {
    what: "no current version, so every version is older",
    arrange: (a) => {
      a.type(TYPE);
      const p = PIPE(72);
      a.pipeline(p, "Unversioned");
      a.step({ id: "u-s", pipelineId: p });
      a.version("uv-1", p, 1, null);
      a.version("uv-2", p, 2, null);
      a.item("ui-1", TYPE, p, "u-s", { versionId: "uv-1" });
      a.item("ui-2", TYPE, p, "u-s", { versionId: "uv-2" });
      a.item("ui-3", TYPE, p, "u-s", { versionId: "uv-2" });
    },
    asks: [{ pipelineId: PIPE(72) }],
  },
  {
    what: "webhook jobs and what a webhook may reach",
    arrange: (a) => {
      const p = PIPE(80);
      a.pipeline(p, "Hooks");
      a.step({ id: "k-1", pipelineId: p, type: "builtin", entryAction: "watch_pull_request" });
      a.step({ id: "k-2", pipelineId: p, position: 1, type: "builtin", entryAction: "nothing_known" });
      a.step({ id: "k-3", pipelineId: p, position: 2, type: "builtin" });
      a.step({ id: "k-4", pipelineId: p, position: 3, type: "agent", entryAction: "open_pull_request" });
      a.job("kj-1", p, { kind: "manual" });
      a.job("kj-2", p, { kind: "schedule", schedule: { kind: "daily", hour: 9, minute: 0 }, timeZone: "UTC" });
      a.job("kj-3", p, { kind: "webhook", path: "abc", secret: SECRET }, { deletedAt: 1 });
      const q = PIPE(81);
      a.pipeline(q, "Hooked", { position: 1 });
      a.step({ id: "k-5", pipelineId: q });
      a.job("kj-4", q, { kind: "webhook", path: "hooked", secret: SECRET, mapping: { title: "$.subject" } });
      a.job("kj-5", q, { kind: "manual" });
    },
    asks: [{ pipelineId: PIPE(80) }, { pipelineId: PIPE(81) }],
  },
  {
    what: "a server that sends, given to nobody a step runs",
    arrange: (a) => {
      a.agent("a-1", "Quiet");
      a.agent("a-2", "Loud");
      a.server("s-1", "helpdesk", { label: "Helpdesk", kind: "token", sideEffects: true, oauth: null, secretNames: [] });
      a.server("s-2", "zendesk", { label: "Zen", kind: "oauth", sideEffects: true, oauth: { authorizeUrl: "a", tokenUrl: "t", clientId: "c", scopes: ["x"], tokenSecretName: "T" } });
      a.server("s-3", "Zebra", { label: "Zebra", kind: "oauth", sideEffects: true, oauth: { authorizeUrl: "a", tokenUrl: "t", clientId: "c", scopes: [1], tokenSecretName: "T" } });
      a.server("s-4", "repo", { label: "Shadow", kind: "none", sideEffects: true });
      a.server("s-5", "constructor", { label: "Proto", kind: "none", sideEffects: true });
      a.server("s-6", "alpha", { label: "Alpha", kind: "none", sideEffects: "yes" });
      a.server("s-7", "Beta", { label: "Beta", kind: "none", sideEffects: true, secretNames: "x" });
      a.attach("a-2", "s-1");
      a.attach("a-2", "s-2");
      a.attach("a-2", "s-3");
      a.attach("a-2", "s-4");
      a.attach("a-2", "s-5");
      a.attach("a-2", "s-6");
      a.attach("a-2", "s-7");
      a.attach("a-2", "s-missing");
      const p = PIPE(90);
      a.pipeline(p, "Support");
      a.step({ id: "m-1", pipelineId: p, agentId: "a-1" });
      a.step({ id: "m-2", pipelineId: p, position: 1, agentId: "a-2" });
      a.step({ id: "m-3", pipelineId: p, position: 2, type: "user", agentId: "a-2" });
      a.step({ id: "m-4", pipelineId: p, position: 3, agentId: "a-2", offBoard: 1 });
    },
    asks: [{ pipelineId: PIPE(90) }],
  },
  {
    what: "rows the response schema refuses",
    arrange: (a) => {
      const bad = (n: number, step: Partial<StepsRow>): void => {
        a.pipeline(PIPE(100 + n), `Bad ${n}`, { position: n });
        a.step({ id: `bad-${n}`, pipelineId: PIPE(100 + n), ...step });
      };
      bad(0, { position: "first" });
      bad(1, { type: "robot" });
      bad(2, { timeoutMs: 0 });
      bad(3, { timeoutMs: 1.5 });
      bad(4, { moduleVersion: -2 });
      bad(5, { watchEvery: "often", watchGiveUp: 2 });
      bad(6, { name: 12 });
      // A step the board does not show is not held to anything.
      bad(7, { position: "first", offBoard: 1 });
      bad(8, { timeoutMs: 600_000, moduleVersion: 3 });
      a.pipeline(PIPE(120), "Bad tone");
      a.step({ id: "bt-1", pipelineId: PIPE(120) });
      a.route("bt-r", PIPE(120), "bt-1", "x", "terminal", { tone: "purple" });
      a.pipeline(PIPE(121), "Bad limit", { position: 1 });
      a.step({ id: "bl-1", pipelineId: PIPE(121) });
      a.route("bl-r", PIPE(121), "bl-1", "x", "terminal", { traversalLimit: 0 });
      a.pipeline(PIPE(122), "Bad position", { position: 2 });
      a.step({ id: "bp-1", pipelineId: PIPE(122) });
      a.route("bp-r", PIPE(122), "bp-1", "x", "terminal", { position: "last" });
      a.pipeline(PIPE(123), "Bad version", { position: 3, currentVersionId: "bv-1" });
      a.version("bv-1", PIPE(123), 0, null);
      a.pipeline(PIPE(124), "Bad version time", { position: 4, currentVersionId: "bv-2" });
      a.version("bv-2", PIPE(124), 1, null, { createdAt: "yesterday" });
      a.pipeline(PIPE(125), "Bad older version", { position: 5, currentVersionId: "bv-4" });
      a.version("bv-3", PIPE(125), 0, null);
      a.version("bv-4", PIPE(125), 1, null);
      a.type(TYPE);
      a.item("bi-1", TYPE, PIPE(125), null, { versionId: "bv-3" });
      a.pipeline(PIPE(126), "Bad ghost", { position: 6 });
      a.step({ id: "bg-1", pipelineId: PIPE(126), retiredVersion: "two" });
      a.item("bi-2", TYPE, PIPE(126), "bg-1");
    },
    asks: [...Array.from({ length: 9 }, (_, n) => ({ pipelineId: PIPE(100 + n) })), ...Array.from({ length: 7 }, (_, n) => ({ pipelineId: PIPE(120 + n) }))],
  },
  {
    what: "a hand-off target the response schema refuses",
    arrange: (a) => {
      a.project(P1, "Alpha", 1);
      a.pipeline(PIPE(127), "Bad hand-off target", { projectId: P1 });
      a.step({ id: "bh-1", pipelineId: PIPE(127) });
      a.pipeline(PIPE(128), "Next door", { position: 8, projectId: P1, entryStepId: "bh-2" });
      a.step({ id: "bh-2", pipelineId: PIPE(128), timeoutMs: -1 });
      a.step({ id: "bh-3", pipelineId: PIPE(128), position: 1 });
      a.pipeline(PIPE(129), "Off next door", { position: 9, projectId: P1, entryStepId: "bh-4" });
      a.step({ id: "bh-4", pipelineId: PIPE(129), position: "first", offBoard: 1 });
    },
    asks: [{ pipelineId: PIPE(127) }, { pipelineId: PIPE(128) }, { pipelineId: PIPE(129) }],
  },
];

describe("the column heads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const at = (relative: string): string => `${root}/${relative}`;
    const cases: RecordedCase[] = [];
    for (const { what, arrange: setUp, asks } of STEPS_CASES) {
      clearTables(db, STEPS_TABLES);
      setUp(stepsArrange(db), at);
      const calls: RecordedCall[] = [];
      for (const payload of asks) calls.push(await call(backend, "pipelineSteps:list", payload));
      cases.push(placeheld({ what, tables: snapshot(db, STEPS_TABLES), calls }));
    }
    holdTo("ported-pipelines-steps.json", { root: ROOT, disk: DISK, cases });
  });
});
