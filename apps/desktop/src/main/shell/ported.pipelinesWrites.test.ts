import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `pipelines:discardEdits`, as the TypeScript backend makes it: the answer, the rows it leaves
 * and the pushes it sends, for apps/shell/src/ported/pipelines_writes.rs
 * (apps/shell/src/ported/PORTING.md, "Writes"). Every other write of the group stays with the
 * backend, and that file's doc comment says why.
 *
 * A call the handler answers by throwing (a version on another pipeline, a live step the
 * snapshot schema refuses) is not recorded: an unpackaged backend answers it with the error's
 * own text, which the shell does not reproduce.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table the channel reads or writes. */
const TABLES = ["pipelines", "pipeline_steps", "step_routes", "pipeline_versions", "published_sections", "items", "module_versions"];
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
      db.run(sql`INSERT INTO pipelines (id, project_id, name, position, entry_step_id, current_version_id, diverged_from_version_id, diverged_at, entry_rules, created_at, updated_at)
        VALUES (${row.id}, NULL, ${"Delivery"}, 0, ${row.entryStepId ?? null}, ${row.currentVersionId ?? null}, ${row.divergedFrom ?? null}, ${row.divergedAt ?? null}, ${row.entryRules ?? "[]"}, ${EARLIER}, ${EARLIER})`);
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

    const cases: [string, () => void, [string, unknown?][]][] = [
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
    ];

    const recorded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of cases) {
      clearTables(db, TABLES);
      arrange();
      const tables = snapshot(db, TABLES);
      const calls = [];
      for (const [channel, payload] of asks) calls.push(await write(backend, NOW, channel, payload));
      recorded.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) }));
    }
    holdTo("ported-pipelines-writes.json", { cases: recorded });
  });
});
