import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `pipelines:discardEdits`, `pipelines:create`, `pipelines:update`, `pipelines:delete`,
 * `pipelines:setWebhookUnattended` and `modules:archive`, as the TypeScript backend makes them:
 * the answer, the rows each leaves and the pushes it sends, for
 * rust/eo-core/src/ported/pipelines_writes.rs (rust/eo-core/src/ported/PORTING.md, "Writes").
 * Every other write of the group stays with the backend, and that file's doc comment says why.
 *
 * Recorded on a solo desktop, where no published section locks anything: what a lock answers
 * is the backend's (`sectionLock`), and apps/shell/tests/ported/pipelines_writes.rs holds the
 * Rust to asking it first.
 *
 * A call the handler answers by throwing (a pipeline that is not there to update, a JSON column
 * that does not parse, a job trigger its schema refuses) names a fragment of the error it
 * throws. The unpackaged backend recorded here answers with the error's own text, which the
 * shell does not reproduce; so the case is held to throwing that error, and recorded as a
 * packaged backend answers it (`handleIpcRequest`, `exposeErrorDetails: false`). What it wrote
 * and pushed before throwing is recorded as it is. (The discard's own throws, a version on
 * another pipeline or a live step the snapshot schema refuses, are held by
 * apps/shell/tests/ported/pipelines_writes.rs instead.)
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table the channel reads or writes. */
const TABLES = [
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "published_sections",
  "items",
  "module_versions",
  "projects",
  "app_settings",
  "jobs",
  "runs",
  "item_types",
  "item_extensions",
  "modules",
];
const NOW = 1_750_000_000_000;
const EARLIER = 1_700_000_000_000;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const PIPE = id(0x81);
const PIPE_OTHER = id(0x82);
const S_TODO = id(0x501);
const S_REVIEW = id(0x502);
const S_DONE = id(0x503);
const S_EXTRA = id(0x504);
const S_MOD = id(0x505);
const S_SPARE = id(0x506);
const S_OTHER = id(0x507);
const V1 = id(0x601);
const V2 = id(0x602);
const V_BAD = id(0x603);
const V_OTHER = id(0x604);
const V_MISSING = id(0x6ff);
const MODULE = id(0x701);
const MODULE_BARE = id(0x702);
const ITEM = (n: number): string => id(0x1000 + n);
const TYPE = id(0x71);
const PIPE_THIRD = id(0x83);
const PROJECT_A = id(0x91);
const PROJECT_B = id(0x92);
const PROJECT_C = id(0x93);
const PROJECT_GONE = id(0x9f);
const MODULE_OLD = id(0x703);
const WEBHOOK = { kind: "webhook", path: "orders-in", secret: "s".repeat(32) };
/** What a zod `.parse` that refused throws: its issues, as JSON. */
const ZOD = '"code": "';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * A case with the ids its writes minted (`uuidv7()`, random past the frozen clock) renamed, in
 * the order they first appear, to fixed ids of the same shape, so the recording is the same on
 * every run. An id the case arranged or asked with is kept: apps/shell's `replay_writes` matches
 * minted ids by order of appearance. (The same as ported.projectsWrites.test.ts's.)
 */
function steadied(recorded: RecordedWriteCase): RecordedWriteCase {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const asked of recorded.calls) collect(asked.payload);
  const names = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (!UUID.test(value) || known.has(value)) return value;
      const name = names.get(value) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
      names.set(value, name);
      return name;
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    ...recorded,
    calls: recorded.calls.map((asked) => ({ ...asked, result: rename(asked.result), pushes: rename(asked.pushes) as RecordedWriteCase["calls"][number]["pushes"] })),
    after: rename(recorded.after) as RecordedWriteCase["after"],
  };
}

/**
 * A call that threw `fragment` (in an unpackaged backend's words), as a packaged backend answers
 * it: "Internal error", and the writes and pushes it made before throwing as they were.
 */
function asPackaged(made: RecordedWrite, fragment: string): RecordedWrite {
  const result = made.result as { ok: boolean; error?: { message?: unknown; issues?: unknown } };
  expect(result.ok, `${made.channel} was to throw ${fragment}`).toBe(false);
  expect(result.error?.issues, `${made.channel} was to throw rather than refuse`).toBeUndefined();
  expect(String(result.error?.message)).toContain(fragment);
  return { ...made, result: { ok: false, error: { message: "Internal error" } } };
}

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch the items these cases arrange.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

interface PipelineRow {
  id: string;
  projectId?: string | null;
  icon?: string | null;
  position?: number;
  archivedAt?: number | null;
  webhookUnattended?: boolean;
  previewItem?: string | null;
  entryStepId?: string | null;
  currentVersionId?: string | null;
  divergedFrom?: string | null;
  divergedAt?: number | null;
  entryRules?: string;
}

interface StepRow {
  id: string;
  pipelineId?: string;
  position: number;
  name: string;
  type?: string;
  entryAction?: string | null;
  isTerminal?: boolean;
  inputs?: string;
  watch?: [number, number, boolean] | null;
  results?: string;
  workspaceMode?: string;
  workspaceId?: string | null;
  ownerGroupId?: string | null;
  timeoutMs?: number | null;
  retired?: number | null;
  moduleVersion?: number | null;
  brief?: string | null;
  offBoard?: boolean;
}

/** The published document: four steps, three routes, entry rules to pin. */
const DOCUMENT_STEPS = JSON.stringify([
  {
    id: S_TODO,
    pipelineId: PIPE,
    position: 0,
    name: "Todo",
    type: "agent",
    agentId: id(0x901),
    entryAction: "implement",
    instructionsSummary: "Write it",
    isTerminal: false,
    planMode: true,
    workspaceMode: "read",
    workspaceId: id(0x911),
    inputs: { b: 1, "10": "x", "2": true },
    timeoutMs: 60000,
    watch: { everyMinutes: 5 },
    results: [],
    moduleVersion: null,
    brief: null,
    offBoard: false,
    ownerPersonId: null,
    ownerGroupId: null,
    stray: "dropped",
  },
  {
    id: S_REVIEW,
    pipelineId: PIPE,
    position: 1.5,
    name: "Review",
    type: "user",
    entryAction: null,
    instructionsSummary: null,
    isTerminal: false,
    planMode: false,
    results: [
      { key: "approve", label: "Approve", tone: "success" },
      { key: "reject", label: "Send back", requiresComment: true },
    ],
  },
  {
    id: S_MOD,
    pipelineId: PIPE,
    position: 2,
    name: "Notify",
    type: "module",
    entryAction: MODULE,
    instructionsSummary: null,
    isTerminal: false,
    planMode: false,
    moduleVersion: 1,
    inputs: { channel: "#eo" },
  },
  {
    id: S_DONE,
    pipelineId: PIPE,
    position: 3,
    name: "Done",
    type: "builtin",
    entryAction: null,
    instructionsSummary: null,
    isTerminal: true,
    planMode: false,
    offBoard: true,
  },
]).replace('"position":2,', '"position":2.0,');

const DOCUMENT_ROUTES = JSON.stringify([
  { id: id(0xa01), pipelineId: PIPE, fromStepId: S_TODO, resultKey: "done", label: "Done", tone: "success", target: S_REVIEW, position: 0 },
  { id: id(0xa02), pipelineId: PIPE, fromStepId: S_REVIEW, resultKey: "approve", label: "Approve", tone: "success", target: S_MOD, position: 1 },
  { id: id(0xa03), pipelineId: PIPE, fromStepId: S_REVIEW, resultKey: "reject", label: "Send back", tone: "danger", target: S_TODO, position: 2, traversalLimit: 2 },
  { id: id(0xa04), pipelineId: PIPE, fromStepId: S_MOD, resultKey: "sent", label: "Sent", tone: "info", target: S_DONE, position: 3 },
]);

const DOCUMENT_RULES = JSON.stringify([
  { kind: "module", module: MODULE },
  { kind: "module", module: MODULE, moduleVersion: 1, timeoutMs: 5000 },
  { kind: "module", module: MODULE_BARE },
  { kind: "field", field: "summary", types: ["developer:story"], message: "Say what it is" },
]);

describe("the pipeline writes the shell makes in Rust", () => {
  it("write, answer and push as the TypeScript backend does", async () => {
    const db = backend.db;

    const pipeline = (row: PipelineRow): void => {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, icon, position, archived_at, webhook_unattended, preview_item, entry_step_id, current_version_id, diverged_from_version_id, diverged_at, entry_rules, created_at, updated_at)
        VALUES (${row.id}, ${row.projectId ?? null}, ${"Delivery"}, ${row.icon ?? null}, ${row.position ?? 0}, ${row.archivedAt ?? null}, ${row.webhookUnattended === true ? 1 : 0}, ${row.previewItem ?? null}, ${row.entryStepId ?? null}, ${row.currentVersionId ?? null}, ${row.divergedFrom ?? null}, ${row.divergedAt ?? null}, ${row.entryRules ?? "[]"}, ${EARLIER}, ${EARLIER})`);
    };
    const step = (row: StepRow): void => {
      const watch = row.watch ?? null;
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, plan_mode, workspace_mode, workspace_id, off_board, inputs, timeout_ms, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, owner_person_id, owner_group_id, results, retired_version, module_version, brief)
        VALUES (${row.id}, ${row.pipelineId ?? PIPE}, ${row.position}, ${row.name}, ${row.type ?? "agent"}, NULL, ${row.entryAction ?? null}, NULL, ${row.isTerminal === true ? 1 : 0}, 0, ${row.workspaceMode ?? "isolated"}, ${row.workspaceId ?? null}, ${row.offBoard === true ? 1 : 0}, ${row.inputs ?? "{}"}, ${row.timeoutMs ?? null}, ${watch?.[0] ?? null}, ${watch?.[1] ?? null}, ${watch?.[2] === true ? 1 : 0}, NULL, ${row.ownerGroupId ?? null}, ${row.results ?? "[]"}, ${row.retired ?? null}, ${row.moduleVersion ?? null}, ${row.brief ?? null})`);
    };
    const route = (n: number, from: string, resultKey: string, target: string, position: number, limit: number | null = null): void => {
      db.run(sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit)
        VALUES (${id(0xb00 + n)}, ${PIPE}, ${from}, ${resultKey}, ${resultKey}, ${"info"}, ${target}, ${position}, ${limit})`);
    };
    const version = (versionId: string, number: number, steps: string = DOCUMENT_STEPS, routes: string = DOCUMENT_ROUTES, rules: string = DOCUMENT_RULES, pipelineId: string = PIPE): void => {
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at, created_by, release_notes)
        VALUES (${versionId}, ${pipelineId}, ${number}, ${steps}, ${routes}, ${S_TODO}, ${rules}, ${EARLIER}, NULL, NULL)`);
    };
    const published = (versionId: string | null): void => {
      db.run(sql`INSERT INTO published_sections (section, subject_id, version_id, version_number, published_at, published_by, published_by_name, document)
        VALUES (${"pipelines"}, ${PIPE}, ${versionId}, 2, ${EARLIER}, NULL, ${"Dana"}, NULL)`);
    };
    const item = (n: number, stepId: string, versionId: string | null, archivedAt: number | null = null, pipelineId: string = PIPE): void => {
      db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, pipeline_version_id, archived_at, created_at, updated_at)
        VALUES (${ITEM(n)}, ${`EO-${n}`}, ${TYPE}, ${`Item ${n}`}, ${pipelineId}, ${stepId}, ${versionId}, ${archivedAt}, ${EARLIER}, ${EARLIER})`);
    };
    const moduleVersion = (n: number, moduleId: string, number: number, approvedAt: number | null): void => {
      db.run(sql`INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at)
        VALUES (${id(0x710 + n)}, ${moduleId}, ${number}, ${"Notify"}, ${""}, ${"export default () => {}"}, ${"{}"}, ${"[]"}, ${approvedAt}, ${EARLIER})`);
    };
    const modules = (): void => {
      moduleVersion(1, MODULE, 1, EARLIER);
      moduleVersion(2, MODULE, 2, EARLIER);
      moduleVersion(3, MODULE, 3, null);
    };
    const project = (projectId: string, createdAt: number, archivedAt: number | null = null): void => {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at, archived_at)
        VALUES (${projectId}, ${`Project ${projectId.slice(-3)}`}, ${`P${projectId.slice(-2)}`}, ${createdAt}, ${createdAt}, ${archivedAt})`);
    };
    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, ${EARLIER})`);
    };
    const itemType = (): void => {
      db.run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, created_at)
        VALUES (${TYPE}, NULL, ${"developer"}, ${"story"}, ${"Story"}, ${"Stories"}, ${EARLIER})`);
    };
    const extension = (itemId: string, name: string, data: unknown): void => {
      db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${itemId}, ${name}, ${JSON.stringify(data)}, ${EARLIER})`);
    };
    const run = (n: number, itemId: string, status: string): void => {
      db.run(sql`INSERT INTO runs (id, item_id, action, status, result, verification, checks, dispatched_in, updated_at)
        VALUES (${id(0xc00 + n)}, ${itemId}, ${"implement"}, ${status}, ${'{"ok":true}'}, NULL, ${"[]"}, ${'["device"]'}, ${EARLIER})`);
    };
    const job = (n: number, pipelineId: string, trigger: unknown, template: unknown = null, deletedAt: number | null = null): void => {
      db.run(sql`INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, created_at, updated_at, deleted_at)
        VALUES (${id(0xd00 + n)}, NULL, ${`Job ${n}`}, ${JSON.stringify(trigger)}, ${pipelineId}, ${template === null ? null : JSON.stringify(template)}, ${id(0xe01)}, ${EARLIER}, ${EARLIER}, ${deletedAt})`);
    };
    const customModule = (moduleId: string, slug: string, archivedAt: number | null = null): void => {
      db.run(sql`INSERT INTO modules (id, slug, name, description, code, manifest, source, approved_at, created_at, updated_at, archived_at)
        VALUES (${moduleId}, ${slug}, ${"Notify"}, ${"Says so"}, ${"export default () => {}"}, ${'{"inputs":[]}'}, ${"user"}, ${EARLIER}, ${EARLIER}, ${EARLIER}, ${archivedAt})`);
    };

    /** The graph as this machine edited it: Todo renamed and tuned, Review gone, an extra step. */
    const editedGraph = (extraItems: boolean): void => {
      step({
        id: S_TODO,
        position: 5,
        name: "Todo (mine)",
        inputs: '{"z":1,"1":2}',
        watch: [10.5, 24.5, true],
        workspaceId: id(0x912),
        ownerGroupId: "team-a",
        brief: JSON.stringify([{ show: "comment", kind: "note" }]),
        timeoutMs: 1000,
      });
      step({ id: S_DONE, position: 6, name: "Done", type: "builtin", isTerminal: true });
      step({ id: S_EXTRA, position: 7, name: "Extra", type: "user", results: JSON.stringify([{ key: "ok", label: "OK" }]) });
      step({ id: S_REVIEW, position: 1, name: "Review", type: "user", retired: 1 });
      route(1, S_TODO, "done", S_EXTRA, 0, 3);
      route(2, S_EXTRA, "ok", S_DONE, 1);
      if (extraItems) {
        item(1, S_EXTRA, V2);
        item(2, S_EXTRA, null, EARLIER);
      }
    };

    const discard = (pipelineId: unknown = PIPE): [string, unknown] => ["pipelines:discardEdits", { pipelineId }];

    /** A call: its channel, its payload (none at all where absent), and what it throws, where it does. */
    type Ask = [channel: string, payload?: unknown, throws?: string];
    const cases: [string, () => void, Ask[]][] = [
      [
        "the payload refused",
        () => {},
        [["pipelines:discardEdits"], ["pipelines:discardEdits", null], ["pipelines:discardEdits", {}], ["pipelines:discardEdits", { pipelineId: 7 }], ["pipelines:discardEdits", { pipelineId: null }], ["pipelines:discardEdits", []]],
      ],
      ["a pipeline that does not exist", () => {}, [discard(id(0x8f))]],
      [
        "a pipeline nobody edited locally",
        () => {
          pipeline({ id: PIPE, currentVersionId: V2 });
          version(V2, 2);
        },
        [discard()],
      ],
      [
        "diverged from no version, and nothing published",
        () => {
          pipeline({ id: PIPE, divergedAt: EARLIER });
          version(V2, 2);
        },
        [discard()],
      ],
      [
        "diverged from a version that has not arrived",
        () => {
          pipeline({ id: PIPE, divergedFrom: V_MISSING, divergedAt: EARLIER });
          version(V2, 2);
        },
        [discard()],
      ],
      [
        "the published row is asked before the divergence's own version",
        () => {
          pipeline({ id: PIPE, divergedFrom: V2, divergedAt: EARLIER });
          version(V2, 2);
          published(V_MISSING);
        },
        [discard()],
      ],
      [
        "a document this build cannot read",
        () => {
          pipeline({ id: PIPE, divergedFrom: V2, divergedAt: EARLIER, currentVersionId: V2 });
          version(V2, 2, JSON.stringify([{ id: S_TODO, pipelineId: PIPE, position: 0, type: "agent" }]));
          editedGraph(false);
        },
        [discard()],
      ],
      [
        "a document whose route has no tone",
        () => {
          pipeline({ id: PIPE, divergedFrom: V2, divergedAt: EARLIER, currentVersionId: V2 });
          version(V2, 2, DOCUMENT_STEPS, JSON.stringify([{ id: id(0xa01), pipelineId: PIPE, fromStepId: S_TODO, resultKey: "done", label: "Done", target: S_DONE, position: 0 }]));
          editedGraph(false);
        },
        [discard()],
      ],
      [
        "work standing on the step the rollback would remove, with a v3 filed first",
        () => {
          pipeline({ id: PIPE, divergedFrom: V2, divergedAt: EARLIER, entryStepId: S_TODO });
          version(V2, 2);
          published(V2);
          editedGraph(true);
          step({ id: S_SPARE, position: 8, name: "Spare", type: "user" });
          item(3, S_SPARE, null);
          item(4, S_TODO, null);
          item(5, S_TODO, null, null, PIPE_OTHER);
        },
        [discard()],
      ],
      [
        "the published version restored over a stale current version",
        () => {
          pipeline({ id: PIPE, divergedFrom: V1, divergedAt: EARLIER, entryStepId: S_EXTRA, currentVersionId: V2, entryRules: JSON.stringify([{ kind: "description" }]) });
          version(V1, 1, "[]", "[]", "[]");
          version(V2, 2);
          version(V_OTHER, 1, "[]", "[]", "[]", PIPE_OTHER);
          published(V2);
          modules();
          editedGraph(false);
          item(6, S_TODO, V2);
          item(7, S_TODO, V1);
          item(8, S_DONE, V2, EARLIER);
          item(9, S_OTHER, V2, null, PIPE_OTHER);
          step({ id: S_OTHER, pipelineId: PIPE_OTHER, position: 0, name: "Elsewhere" });
        },
        [discard(), discard()],
      ],
      [
        "a published row with no version falls back to the divergence's, on a pipeline with no current version",
        () => {
          pipeline({ id: PIPE, divergedFrom: V2, divergedAt: EARLIER, entryStepId: S_TODO });
          version(V2, 2);
          published(null);
          moduleVersion(4, MODULE, 1, null);
          moduleVersion(5, MODULE, 2, null);
          editedGraph(false);
          item(10, S_TODO, null);
          item(11, S_DONE, V2);
        },
        [discard()],
      ],
      [
        "a current version whose document cannot be read is not caught up",
        () => {
          pipeline({ id: PIPE, divergedFrom: V2, divergedAt: EARLIER, entryStepId: S_TODO, currentVersionId: V_BAD });
          version(V2, 2);
          version(V_BAD, 4, "[{}]");
          editedGraph(false);
          item(12, S_TODO, V_BAD);
        },
        [discard()],
      ],
      [
        "a current version that names no row is filed afresh",
        () => {
          pipeline({ id: PIPE, divergedFrom: V2, divergedAt: EARLIER, entryStepId: S_TODO, currentVersionId: V_MISSING });
          version(V2, 2);
          step({ id: S_TODO, position: 0, name: "Todo" });
          step({ id: S_DONE, position: 1, name: "Done", type: "builtin", isTerminal: true });
          step({ id: S_REVIEW, position: 2, name: "Review", type: "user" });
          step({ id: S_MOD, position: 3, name: "Notify", type: "module", entryAction: MODULE });
        },
        [discard()],
      ],
      // ── pipelines:create ──
      [
        "pipelines:create refuses what its contract does not accept",
        () => {
          project(PROJECT_A, EARLIER);
        },
        [
          ["pipelines:create"],
          ["pipelines:create", null],
          ["pipelines:create", {}],
          ["pipelines:create", []],
          ["pipelines:create", { projectId: 7, name: 7, icon: 7 }],
          ["pipelines:create", { projectId: null, name: "" }],
          ["pipelines:create", { projectId: PROJECT_A, name: "N", icon: false }],
          ["pipelines:create", { name: "N" }],
          ["pipelines:create", { projectId: null, name: null }],
        ],
      ],
      [
        "pipelines:create on the project named, with an icon, a null one and none",
        () => {
          project(PROJECT_A, EARLIER);
          project(PROJECT_B, EARLIER + 1);
          setting("ui.activeProjectId", PROJECT_A);
        },
        [
          ["pipelines:create", { projectId: PROJECT_B, name: "Mine", icon: "rocket" }],
          ["pipelines:create", { projectId: PROJECT_A, name: "Second", icon: null }],
          ["pipelines:create", { projectId: PROJECT_A, name: "Third" }],
        ],
      ],
      [
        "pipelines:create on the project the window shows",
        () => {
          project(PROJECT_A, EARLIER);
          project(PROJECT_B, EARLIER + 1);
          setting("ui.activeProjectId", PROJECT_B);
        },
        [["pipelines:create", { projectId: null, name: "Here" }]],
      ],
      [
        "pipelines:create where the shown project is archived goes on the oldest live one",
        () => {
          project(PROJECT_A, EARLIER, EARLIER);
          project(PROJECT_B, EARLIER + 2);
          project(PROJECT_C, EARLIER + 1);
          setting("ui.activeProjectId", PROJECT_A);
        },
        [["pipelines:create", { projectId: null, name: "Oldest" }]],
      ],
      [
        "pipelines:create where nothing is shown, or something that is not a project id",
        () => {
          project(PROJECT_B, EARLIER + 1);
          project(PROJECT_A, EARLIER);
          setting("ui.activeProjectId", 5);
        },
        [["pipelines:create", { projectId: null, name: "Oldest" }]],
      ],
      [
        "pipelines:create with no setting at all",
        () => {
          project(PROJECT_B, EARLIER + 1);
          project(PROJECT_A, EARLIER);
        },
        [["pipelines:create", { projectId: null, name: "Oldest" }]],
      ],
      [
        "pipelines:create with no live project, or one that is not here, makes nothing",
        () => {
          project(PROJECT_A, EARLIER, EARLIER);
          setting("ui.activeProjectId", PROJECT_A);
        },
        [
          ["pipelines:create", { projectId: null, name: "Nowhere" }],
          ["pipelines:create", { projectId: PROJECT_GONE, name: "Nowhere" }],
        ],
      ],
      [
        "pipelines:create on the gallery's Preview makes nothing, on an archived project something",
        () => {
          project(PROJECT_A, EARLIER);
          project(PROJECT_B, EARLIER + 1, EARLIER);
          setting("gallery.previewProjectId", PROJECT_A);
          setting("ui.activeProjectId", PROJECT_A);
        },
        [
          ["pipelines:create", { projectId: PROJECT_A, name: "Preview" }],
          ["pipelines:create", { projectId: null, name: "Preview" }],
          ["pipelines:create", { projectId: PROJECT_B, name: "Archived" }],
        ],
      ],
      [
        "pipelines:create where the remembered Preview has gone",
        () => {
          project(PROJECT_A, EARLIER);
          setting("gallery.previewProjectId", PROJECT_GONE);
        },
        [["pipelines:create", { projectId: PROJECT_A, name: "Fine" }]],
      ],
      [
        "pipelines:create where the remembered Preview is a number",
        () => {
          project(PROJECT_A, EARLIER);
          setting("gallery.previewProjectId", 7);
          setting("ui.activeProjectId", null);
        },
        [["pipelines:create", { projectId: null, name: "Fine" }]],
      ],

      // ── pipelines:update ──
      [
        "pipelines:update refuses what its contract does not accept",
        () => {
          pipeline({ id: PIPE });
        },
        [
          ["pipelines:update"],
          ["pipelines:update", null],
          ["pipelines:update", {}],
          ["pipelines:update", { id: 5 }],
          ["pipelines:update", { id: PIPE, name: "" }],
          ["pipelines:update", { id: PIPE, name: 5, icon: 5, position: "2" }],
          ["pipelines:update", { id: PIPE, position: null }],
          ["pipelines:update", { id: PIPE, name: null }],
          ["pipelines:update", { name: "x", id: null }],
        ],
      ],
      [
        "pipelines:update writes each field sent, and the time",
        () => {
          project(PROJECT_A, EARLIER);
          pipeline({ id: PIPE, projectId: PROJECT_A, icon: "old", position: 3, entryStepId: S_TODO, previewItem: '{"title":"x"}' });
          pipeline({ id: PIPE_OTHER, archivedAt: EARLIER });
          step({ id: S_TODO, position: 0, name: "Todo" });
        },
        [
          ["pipelines:update", { id: PIPE, name: "Renamed" }],
          ["pipelines:update", { id: PIPE, icon: null }],
          ["pipelines:update", { id: PIPE, icon: "star", position: 2.5 }],
          ["pipelines:update", { id: PIPE }],
          ["pipelines:update", { id: PIPE, position: 7, name: "N", icon: "x" }],
          ["pipelines:update", { id: PIPE_OTHER, position: -1 }],
        ],
      ],

      // ── pipelines:setWebhookUnattended ──
      [
        "pipelines:setWebhookUnattended refuses what its contract does not accept",
        () => {
          pipeline({ id: PIPE });
        },
        [
          ["pipelines:setWebhookUnattended"],
          ["pipelines:setWebhookUnattended", null],
          ["pipelines:setWebhookUnattended", {}],
          ["pipelines:setWebhookUnattended", { pipelineId: 1, unattended: "yes" }],
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE }],
          ["pipelines:setWebhookUnattended", { unattended: true }],
        ],
      ],
      [
        "pipelines:setWebhookUnattended refuses to turn on where no live webhook job files onto it",
        () => {
          pipeline({ id: PIPE });
          pipeline({ id: PIPE_OTHER });
          pipeline({ id: PIPE_THIRD, webhookUnattended: true });
          job(1, PIPE, { kind: "manual" }, { type: "developer:story", title: "Daily {date}" });
          job(2, PIPE, WEBHOOK, null, EARLIER);
          job(3, PIPE_OTHER, { ...WEBHOOK, path: "other-one" });
          job(4, PIPE, { kind: "schedule", schedule: { kind: "daily", hour: 9, minute: 0 }, timeZone: "Europe/London" }, { type: "t", title: "T", body: null });
          job(5, PIPE, { kind: "schedule", schedule: { kind: "weekly", weekday: 6, hour: 23, minute: 59 }, timeZone: "UTC", catchUpWithinMinutes: 0 });
          job(6, PIPE, { kind: "schedule", schedule: { kind: "cron", expression: "0 9 * * 1" }, timeZone: "UTC" });
          job(7, PIPE, { kind: "from-discussion", conversationId: id(0xe02) }, { type: "t", title: "T", body: "B" });
          job(8, PIPE, { kind: "watch", moduleId: MODULE, everyMinutes: 1, inputs: { a: 1 }, waitWhileOpen: true });
          job(9, PIPE, { kind: "watch", moduleId: MODULE, everyMinutes: 60 });
        },
        [
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE, unattended: true }],
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE_THIRD, unattended: true }],
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE, unattended: false }],
        ],
      ],
      [
        "pipelines:setWebhookUnattended turns on where a webhook job files onto it, and off",
        () => {
          pipeline({ id: PIPE });
          pipeline({ id: PIPE_OTHER, webhookUnattended: true });
          job(1, PIPE, { kind: "manual" });
          job(2, PIPE, { ...WEBHOOK, mapping: { title: "$.title", body: null, eventKey: "$.id", spec: { a: "$.a" } } });
          job(3, PIPE_OTHER, { ...WEBHOOK, path: "123", mapping: {} });
          job(4, PIPE, { ...WEBHOOK, path: "a-b", secret: "😀".repeat(32), mapping: { spec: {} } });
        },
        [
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE, unattended: true }],
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE_OTHER, unattended: false }],
        ],
      ],
      [
        "pipelines:setWebhookUnattended writes nothing where the setting is already as asked",
        () => {
          pipeline({ id: PIPE, webhookUnattended: true });
          pipeline({ id: PIPE_OTHER });
          job(1, PIPE, WEBHOOK);
        },
        [
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE, unattended: true }],
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE_OTHER, unattended: false }],
        ],
      ],

      // ── pipelines:delete ──
      [
        "pipelines:delete refuses what its contract does not accept",
        () => {
          pipeline({ id: PIPE });
        },
        [["pipelines:delete"], ["pipelines:delete", null], ["pipelines:delete", {}], ["pipelines:delete", { id: 3 }], ["pipelines:delete", { pipelineId: PIPE }]],
      ],
      [
        "pipelines:delete is refused while a run is active on its work, archived work included",
        () => {
          itemType();
          pipeline({ id: PIPE });
          step({ id: S_TODO, position: 0, name: "Todo" });
          step({ id: S_DONE, position: 1, name: "Done", type: "builtin", isTerminal: true });
          item(1, S_TODO, null);
          item(2, S_DONE, null, EARLIER);
          run(1, ITEM(2), "queued");
        },
        [["pipelines:delete", { id: PIPE }]],
      ],
      [
        "pipelines:delete is refused while a run is running on its work",
        () => {
          itemType();
          pipeline({ id: PIPE });
          step({ id: S_TODO, position: 0, name: "Todo" });
          item(1, S_TODO, null);
          run(1, ITEM(1), "running");
        },
        [["pipelines:delete", { id: PIPE }]],
      ],
      [
        "pipelines:delete archives the pipeline and the work on its live steps",
        () => {
          itemType();
          pipeline({ id: PIPE, entryStepId: S_TODO });
          pipeline({ id: PIPE_OTHER });
          step({ id: S_TODO, position: 0, name: "Todo", inputs: '{"a":1}', results: '[{"key":"ok","label":"OK"}]', brief: "[]" });
          step({ id: S_DONE, position: 1, name: "Done", type: "builtin", isTerminal: true });
          step({ id: S_REVIEW, position: 2, name: "Review", type: "user", retired: 1 });
          step({ id: S_OTHER, pipelineId: PIPE_OTHER, position: 0, name: "Elsewhere" });
          item(1, S_TODO, null);
          item(2, S_DONE, null, EARLIER);
          item(3, S_REVIEW, null);
          item(4, S_OTHER, null, null, PIPE_OTHER);
          item(6, S_TODO, null, null, PIPE_OTHER);
          item(7, S_DONE, null);
          db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, spec, created_at, updated_at)
            VALUES (${ITEM(5)}, ${"EO-5"}, ${id(0x7f)}, ${"Untyped"}, ${PIPE}, ${S_TODO}, NULL, ${EARLIER}, ${EARLIER})`);
          db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, spec, created_at, updated_at)
            VALUES (${ITEM(8)}, ${"EO-8"}, ${TYPE}, ${"Nowhere"}, ${PIPE}, NULL, ${'{"size":3}'}, ${EARLIER}, ${EARLIER})`);
          extension(ITEM(1), "developer:jira", { key: "J-1" });
          extension(ITEM(4), "developer:jira", { key: "J-4" });
          run(1, ITEM(1), "awaiting_input");
          run(2, ITEM(4), "running");
          run(3, ITEM(1), "done");
          run(4, ITEM(5), "queued");
        },
        [["pipelines:delete", { id: PIPE }]],
      ],
      [
        "pipelines:delete of a pipeline that is not here, and of one archived already",
        () => {
          pipeline({ id: PIPE, archivedAt: EARLIER });
        },
        [
          ["pipelines:delete", { id: PIPE_OTHER }],
          ["pipelines:delete", { id: PIPE }],
        ],
      ],

      // ── modules:archive ──
      [
        "modules:archive refuses what its contract does not accept",
        () => {
          customModule(MODULE, "notify");
        },
        [["modules:archive"], ["modules:archive", null], ["modules:archive", {}], ["modules:archive", { id: null }], ["modules:archive", "x"]],
      ],
      [
        "modules:archive of a module that is not here",
        () => {
          customModule(MODULE, "notify");
        },
        [["modules:archive", { id: MODULE_BARE }]],
      ],
      [
        "modules:archive is refused while any step runs the module, retired ones included",
        () => {
          customModule(MODULE, "notify");
          pipeline({ id: PIPE });
          pipeline({ id: PIPE_OTHER, archivedAt: EARLIER });
          step({ id: S_MOD, position: 0, name: "Notify", type: "module", entryAction: MODULE });
          step({ id: S_REVIEW, position: 1, name: "Old notify", type: "module", entryAction: MODULE, retired: 2 });
          step({ id: S_OTHER, pipelineId: PIPE_OTHER, position: 0, name: "Notify too", type: "module", entryAction: MODULE });
          step({ id: S_TODO, position: 2, name: "Agent", type: "agent", entryAction: MODULE });
          step({ id: S_SPARE, position: 3, name: "Empty", type: "module" });
          step({ id: S_EXTRA, position: 4, name: "Bare", type: "module", entryAction: MODULE_BARE });
        },
        [["modules:archive", { id: MODULE }]],
      ],
      [
        "modules:archive of a module nothing runs, and of one archived already",
        () => {
          customModule(MODULE, "notify");
          customModule(MODULE_BARE, "bare");
          customModule(MODULE_OLD, "old", EARLIER);
          pipeline({ id: PIPE });
          step({ id: S_MOD, position: 0, name: "Notify", type: "module", entryAction: MODULE });
        },
        [
          ["modules:archive", { id: MODULE_BARE }],
          ["modules:archive", { id: MODULE_OLD }],
        ],
      ],

      // ── What throws, and what reads past what would ──
      [
        "pipelines:create throws on a shown project that is not JSON, and on a Preview it cannot bind",
        () => {
          project(PROJECT_A, EARLIER);
          db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${"ui.activeProjectId"}, ${"{"}, ${EARLIER})`);
          setting("gallery.previewProjectId", true);
        },
        [
          ["pipelines:create", { projectId: null, name: "N" }, "JSON"],
          ["pipelines:create", { projectId: PROJECT_A, name: "N" }, "SQLite3 can only bind"],
          ["pipelines:create", { projectId: PROJECT_GONE, name: "N" }],
        ],
      ],
      [
        "pipelines:create throws on a remembered Preview that is an object",
        () => {
          project(PROJECT_A, EARLIER);
          setting("gallery.previewProjectId", { id: PROJECT_A });
        },
        [["pipelines:create", { projectId: PROJECT_A, name: "N" }, "Too few parameter values"]],
      ],
      [
        "pipelines:update and :setWebhookUnattended throw on a pipeline that is not here",
        () => {
          pipeline({ id: PIPE });
        },
        [
          ["pipelines:update", { id: PIPE_OTHER, name: "N" }, "no pipeline"],
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE_OTHER, unattended: false }, "no pipeline"],
        ],
      ],
      [
        "pipelines:update and :setWebhookUnattended throw on a pipeline whose JSON does not parse",
        () => {
          pipeline({ id: PIPE, entryRules: "{" });
          pipeline({ id: PIPE_OTHER, previewItem: "nope" });
          job(1, PIPE_OTHER, WEBHOOK);
        },
        [
          ["pipelines:update", { id: PIPE, name: "N" }, "JSON"],
          ["pipelines:setWebhookUnattended", { pipelineId: PIPE_OTHER, unattended: true }, "JSON"],
        ],
      ],
      [
        "pipelines:update writes and pushes, then fails a position the response schema refuses",
        () => {
          pipeline({ id: PIPE });
          db.run(sql`UPDATE pipelines SET position = ${"high"} WHERE id = ${PIPE}`);
        },
        [["pipelines:update", { id: PIPE, name: "N" }, "fails its own schema"]],
      ],
      [
        "pipelines:setWebhookUnattended throws on a job its schemas refuse, and reads none to turn off",
        () => {
          const bad: unknown[] = [
            "webhook",
            { kind: "email" },
            { ...WEBHOOK, path: "Ab-c" },
            { ...WEBHOOK, path: "ab" },
            { ...WEBHOOK, path: "-abc" },
            { ...WEBHOOK, path: "a".repeat(65) },
            { ...WEBHOOK, secret: "s".repeat(31) },
            { ...WEBHOOK, secret: "é".repeat(31) },
            // 62 UTF-16 units, and 31 code points, which is what this zod counts.
            { ...WEBHOOK, secret: "😀".repeat(31) },
            { ...WEBHOOK, mapping: { spec: { a: 1 } } },
            { ...WEBHOOK, mapping: { title: 5 } },
            { ...WEBHOOK, mapping: [] },
            { kind: "schedule", schedule: { kind: "daily", hour: 24, minute: 0 }, timeZone: "UTC" },
            { kind: "schedule", schedule: { kind: "daily", hour: 1, minute: 1.5 }, timeZone: "UTC" },
            { kind: "schedule", schedule: { kind: "weekly", weekday: 7, hour: 1, minute: 1 }, timeZone: "UTC" },
            { kind: "schedule", schedule: { kind: "cron", expression: "" }, timeZone: "UTC" },
            { kind: "schedule", schedule: { kind: "hourly" }, timeZone: "UTC" },
            { kind: "schedule", schedule: { kind: "daily", hour: 1, minute: 1 }, timeZone: "" },
            { kind: "schedule", schedule: { kind: "daily", hour: 1, minute: 1 }, timeZone: "UTC", catchUpWithinMinutes: -1 },
            { kind: "from-discussion", conversationId: "" },
            { kind: "watch", moduleId: MODULE, everyMinutes: 0 },
            { kind: "watch", moduleId: MODULE, everyMinutes: 5, inputs: [] },
            { kind: "watch", moduleId: MODULE, everyMinutes: 5, waitWhileOpen: "yes" },
            { kind: "watch", moduleId: "", everyMinutes: 5 },
            null,
          ];
          bad.forEach((trigger, n) => {
            pipeline({ id: id(0x8a0 + n) });
            job(n + 1, id(0x8a0 + n), { kind: "manual" });
            job(n + 101, id(0x8a0 + n), trigger);
          });
          const templates: unknown[] = [{ type: "", title: "T" }, { type: "t", title: "T", body: 5 }, "x", []];
          templates.forEach((template, n) => {
            pipeline({ id: id(0x8c0 + n) });
            job(n + 201, id(0x8c0 + n), WEBHOOK, template);
          });
          pipeline({ id: id(0x8d0) });
          db.run(sql`INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, created_at, updated_at)
            VALUES (${id(0xdff)}, NULL, ${"Broken"}, ${"{"}, ${id(0x8d0)}, NULL, ${id(0xe01)}, ${EARLIER}, ${EARLIER})`);
        },
        [
          ...Array.from({ length: 25 }, (_, n): Ask => ["pipelines:setWebhookUnattended", { pipelineId: id(0x8a0 + n), unattended: true }, ZOD]),
          ...Array.from({ length: 4 }, (_, n): Ask => ["pipelines:setWebhookUnattended", { pipelineId: id(0x8c0 + n), unattended: true }, ZOD]),
          ["pipelines:setWebhookUnattended", { pipelineId: id(0x8d0), unattended: true }, "JSON"],
          ["pipelines:setWebhookUnattended", { pipelineId: id(0x8a0), unattended: false }],
        ],
      ],
      [
        "pipelines:delete throws on a live step or a typed item whose JSON does not parse",
        () => {
          itemType();
          pipeline({ id: PIPE });
          pipeline({ id: PIPE_OTHER });
          pipeline({ id: PIPE_THIRD });
          pipeline({ id: id(0x84) });
          step({ id: S_TODO, position: 0, name: "Todo", results: "[" });
          step({ id: S_OTHER, pipelineId: PIPE_OTHER, position: 0, name: "Elsewhere" });
          item(1, S_OTHER, null, null, PIPE_OTHER);
          db.run(sql`UPDATE items SET spec = ${"{"} WHERE id = ${ITEM(1)}`);
        },
        [
          ["pipelines:delete", { id: PIPE }, "JSON"],
          ["pipelines:delete", { id: PIPE_THIRD }, "JSON"],
        ],
      ],
      [
        "pipelines:delete throws on an extension that is not JSON",
        () => {
          itemType();
          pipeline({ id: PIPE });
          step({ id: S_TODO, position: 0, name: "Todo" });
          item(1, S_TODO, null);
          item(2, S_TODO, null);
          db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(2)}, ${"developer:jira"}, ${"{"}, ${EARLIER})`);
        },
        [["pipelines:delete", { id: PIPE }, "JSON"]],
      ],
      [
        "pipelines:delete throws on an active run that is not JSON",
        () => {
          itemType();
          pipeline({ id: PIPE });
          step({ id: S_TODO, position: 0, name: "Todo" });
          item(1, S_TODO, null);
          run(1, ITEM(9), "running");
          db.run(sql`UPDATE runs SET checks = ${"nope"} WHERE id = ${id(0xc01)}`);
        },
        [["pipelines:delete", { id: PIPE }, "JSON"]],
      ],
      [
        "pipelines:delete reads past what it does not hydrate: retired steps, untyped items, finished runs",
        () => {
          itemType();
          pipeline({ id: PIPE });
          step({ id: S_TODO, position: 0, name: "Todo" });
          step({ id: S_REVIEW, position: 1, name: "Review", retired: 1, inputs: "{" });
          item(1, S_TODO, null);
          db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, spec, created_at, updated_at)
            VALUES (${ITEM(2)}, ${"EO-2"}, ${id(0x7f)}, ${"Untyped"}, ${PIPE}, ${S_TODO}, ${"{"}, ${EARLIER}, ${EARLIER})`);
          db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(2)}, ${"developer:jira"}, ${"{"}, ${EARLIER})`);
          run(1, ITEM(1), "done");
          db.run(sql`UPDATE runs SET result = ${"{"} WHERE id = ${id(0xc01)}`);
        },
        [["pipelines:delete", { id: PIPE }]],
      ],
      [
        "modules:archive throws on a manifest or any step whose JSON does not parse, unless the module is not here",
        () => {
          customModule(MODULE, "notify");
          customModule(MODULE_BARE, "bare");
          db.run(sql`UPDATE modules SET manifest = ${"{"} WHERE id = ${MODULE_BARE}`);
          pipeline({ id: PIPE_OTHER, archivedAt: EARLIER });
          step({ id: S_OTHER, pipelineId: PIPE_OTHER, position: 0, name: "Elsewhere", brief: "nope", retired: 3 });
        },
        [
          ["modules:archive", { id: MODULE_OLD }],
          ["modules:archive", { id: MODULE_BARE }, "JSON"],
          ["modules:archive", { id: MODULE }, "JSON"],
        ],
      ],
    ];

    const recorded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of cases) {
      clearTables(db, TABLES);
      arrange();
      const tables = snapshot(db, TABLES);
      const calls = [];
      for (const [channel, payload, throws] of asks) {
        const made = await write(backend, NOW, channel, payload);
        calls.push(throws === undefined ? made : asPackaged(made, throws));
      }
      recorded.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) }));
    }
    holdTo("ported-pipelines-writes.json", { cases: recorded });
  });
});
