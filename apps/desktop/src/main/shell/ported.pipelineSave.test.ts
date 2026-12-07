import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { ensureCurrentVersion } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C4a (rust/W8.md): `pipeline:save` and `pipeline:validate` as the core answers them
 * (`rust/eo-core/src/core/channels/pipelines/save.rs`).
 *
 * Each case is a project's rows (a pipeline with a version, its items, people and a group) and
 * calls in turn with the clock stopped: a channel through the real handlers
 * (`registerAllHandlers`, `dispatchIpc`), or a statement that moves the rows between calls. Each
 * call records its answer, its pushes, its shell effects and what it asked of the engine; each
 * case its rows before and after. A case may make the database a replica (`markReplica`).
 *
 * Ids the backend minted are renamed in order of first appearance (whole or inside a JSON
 * column), so the file is the same on every run. The replay is
 * `apps/shell/tests/ported/pipeline_save.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;
const PREFIX = "01900000-0000-7000-8000-";
const id = (n: number): string => `${PREFIX}${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const STORY = id(0x71);
const PIPE = id(0x51);
const OTHER_PIPE = id(0x52);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_REVIEW = id(0x63);
const S_DONE = id(0x64);
const S_CHAT = id(0x65);
const S_NEW = id(0x66);
const S_ELSEWHERE = id(0x67);
const AGENT = id(0xe1);
const ARI = id(0xa1);
const GROUP = id(0xb1);
const WORKSPACE = id(0xc1);
const ITEM = (n: number): string => id(0x1000 + n);

/** Every table the channels read or write, parents first. */
const TABLES = [
  "app_settings",
  "people",
  "groups",
  "projects",
  "item_types",
  "agents",
  "action_definitions",
  "action_settings",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "published_sections",
  "items",
] as const;

const CHANNELS: IpcChannel[] = ["pipeline:save", "pipeline:validate", "pipeline:versions", "projects:staffing"];

type Call = { channel: IpcChannel; payload?: unknown; now?: number } | { sql: string };

interface Case {
  what: string;
  replica?: true;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  const run = (statement: ReturnType<typeof sql>): void => {
    db.run(statement);
  };
  return {
    /** People, a group, two projects (the first active), a story type and an implementer. */
    catalogue(): void {
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 1)`);
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${ARI}, 'Ari', 2, 0)`);
      run(sql`INSERT INTO groups (id, name, created_at) VALUES (${GROUP}, 'Reviewers', 3)`);
      run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${OTHER_PROJECT}, 'Ops', 'OPS', 2, 2)`);
      run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', ${JSON.stringify(PROJECT)}, 1)`);
      run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${STORY}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0,
                    '{"type":"object","properties":{"size":{"type":"string"}},"required":[]}', '{}', 1)`,
      );
      run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${AGENT}, 'Builder', 'implementer', 'claude', 'm', 'Build it.', '{}', 1, 0)`,
      );
    },
    /** "Delivery": To do → Build → Review (waits on Ari) → Done, an off-board chat step; filed as v1. */
    delivery(): void {
      run(
        sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', 1, 1, 1, ${S_TODO})`,
      );
      const step = (stepId: string, position: number, name: string, type: string, fields: { agent?: string; terminal?: boolean; offBoard?: boolean; results?: string; owner?: string } = {}): void => {
        run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, instructions_summary, is_terminal, off_board, results, owner_person_id)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${fields.agent ?? null}, ${`${name}, here.`},
                      ${fields.terminal === true ? 1 : 0}, ${fields.offBoard === true ? 1 : 0}, ${fields.results ?? "[]"}, ${fields.owner ?? null})`,
        );
      };
      step(S_TODO, 0, "To do", "user", { results: '[{"key":"start","label":"Start","tone":"success","requiresComment":false}]' });
      step(S_BUILD, 1, "Build", "agent", { agent: AGENT });
      step(S_REVIEW, 2, "Review", "user", { owner: ARI, results: '[{"key":"approve","label":"Approve","tone":"success","requiresComment":false}]' });
      step(S_DONE, 3, "Done", "user", { terminal: true });
      step(S_CHAT, 4, "Chat", "user", { offBoard: true, owner: ARI });
      const route = (routeN: number, from: string, key: string, target: string): void => {
        run(
          sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit)
              VALUES (${id(0x5000 + routeN)}, ${PIPE}, ${from}, ${key}, ${key}, 'info', ${target}, ${routeN}, ${routeN === 1 ? 3 : null})`,
        );
      };
      route(1, S_TODO, "start", S_BUILD);
      route(2, S_BUILD, "done", S_REVIEW);
      route(3, S_REVIEW, "approve", S_DONE);
      ensureCurrentVersion(db, PIPE);
    },
    /** "Ops intake", in the other project, with one step. */
    elsewhere(): void {
      run(sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id) VALUES (${OTHER_PIPE}, ${OTHER_PROJECT}, 'Ops intake', 2, 1, 1, ${S_ELSEWHERE})`);
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_ELSEWHERE}, ${OTHER_PIPE}, 0, 'Inbox', 'user', 1)`);
    },
    /** An item of Delivery standing on `stepId`, on the version Delivery is on now. */
    work(n: number, stepId: string, fields: { archived?: boolean } = {}): void {
      run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, spec, pipeline_id, step_id, pipeline_version_id, archived_at, created_at, updated_at)
            SELECT ${ITEM(n)}, ${`SHOP-${n}`}, ${STORY}, ${`Work ${n}`}, ${PROJECT}, '{}', ${PIPE}, ${stepId}, current_version_id,
                   ${fields.archived === true ? 8 : null}, 20, 20 FROM pipelines WHERE id = ${PIPE}`,
      );
    },
    diverged(): void {
      run(sql`UPDATE pipelines SET diverged_from_version_id = current_version_id, diverged_at = 40 WHERE id = ${PIPE}`);
    },
    /** The record's agents section, published. */
    agentsPublished(): void {
      run(
        sql`INSERT INTO published_sections (section, subject_id, published_at, published_by, published_by_name, document)
            VALUES ('agents', '', 45, ${ARI}, 'Ari', '{"agents":[],"skills":[],"modules":[]}')`,
      );
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The graph a save sends.

type Fields = Record<string, unknown>;

const step = (stepId: string, position: number, name: string, type: string, fields: Fields = {}): Fields => ({
  id: stepId,
  pipelineId: PIPE,
  position,
  name,
  type,
  agentId: null,
  entryAction: null,
  instructionsSummary: `${name}, here.`,
  isTerminal: false,
  planMode: false,
  ...fields,
});

const route = (n: number, from: string, key: string, target: string, fields: Fields = {}): Fields => ({
  id: id(0x5000 + n),
  pipelineId: PIPE,
  fromStepId: from,
  resultKey: key,
  label: key,
  tone: "info",
  target,
  position: n,
  ...fields,
});

const STEPS = {
  todo: step(S_TODO, 0, "To do", "user", { results: [{ key: "start", label: "Start", tone: "success" }] }),
  build: step(S_BUILD, 1, "Build", "agent", { agentId: AGENT }),
  review: step(S_REVIEW, 2, "Review", "user", { results: [{ key: "approve", label: "Approve", tone: "success" }] }),
  done: step(S_DONE, 3, "Done", "user", { isTerminal: true }),
};

const ROUTES = [route(1, S_TODO, "start", S_BUILD), route(2, S_BUILD, "done", S_REVIEW), route(3, S_REVIEW, "approve", S_DONE)];

const graph = (change: (graph: { steps: Fields[]; routes: Fields[]; entryStepId: string | null } & Fields) => void = () => {}): Fields => {
  const drawn = { pipelineId: PIPE, steps: structuredClone(Object.values(STEPS)), routes: structuredClone(ROUTES), entryStepId: S_TODO as string | null };
  change(drawn);
  return drawn;
};

const renamed = (stepId: string, name: string) => (drawn: { steps: Fields[] }) => {
  for (const each of drawn.steps) if (each.id === stepId) each.name = name;
};

const withoutReview = (drawn: { steps: Fields[]; routes: Fields[] }): void => {
  drawn.steps = drawn.steps.filter((each) => each.id !== S_REVIEW);
  drawn.routes = [route(1, S_TODO, "start", S_BUILD), route(2, S_BUILD, "done", S_DONE)];
};

const ACTION = { role: "implementer", action: "polish", description: "Polish it.", results: [{ key: "done", label: "Done", meaning: "It shines." }] };

const refusals = (channel: IpcChannel, payloads: unknown[]): Call[] => payloads.map((payload) => ({ channel, payload }));

const CASES: Case[] = [
  {
    what: "a save that renames a step, files v2, keeps the off-board step and the owners, and a second that changes nothing",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
    },
    calls: [
      { channel: "pipeline:save", payload: graph(renamed(S_BUILD, "Make")) },
      { channel: "pipeline:save", payload: graph(renamed(S_BUILD, "Make")), now: NOW + 1 },
      { channel: "pipeline:validate", payload: graph(renamed(S_BUILD, "Make")) },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE } },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE, from: 1, to: 3, graph: 1 } },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE, from: 2, graph: 9, to: 9 } },
      { channel: "pipeline:versions", payload: { pipelineId: id(0x5f) } },
    ],
  },
  {
    what: "a save that adds a step and moves the entry, a route's limit kept, cleared and set",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
    },
    calls: [
      {
        channel: "pipeline:save",
        payload: graph((drawn) => {
          drawn.steps.push(step(S_NEW, 4, "Triage", "user", { results: [{ key: "go", label: "Go", tone: "info", requiresComment: true }] }));
          drawn.routes.push(route(4, S_NEW, "go", S_TODO));
          drawn.entryStepId = S_NEW;
        }),
      },
      {
        channel: "pipeline:save",
        payload: graph((drawn) => {
          drawn.routes[0] = route(1, S_TODO, "start", S_BUILD, { traversalLimit: null });
          drawn.routes[1] = route(2, S_BUILD, "done", S_REVIEW, { traversalLimit: 5 });
        }),
        now: NOW + 2,
      },
    ],
  },
  {
    what: "what the validator refuses: no terminal step, a route to nowhere, a hand-off to another project, a workspace that is gone",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
      r.elsewhere();
    },
    calls: [
      { channel: "pipeline:save", payload: graph((drawn) => (drawn.steps[3] = step(S_DONE, 3, "Done", "user"))) },
      { channel: "pipeline:validate", payload: graph((drawn) => (drawn.steps[3] = step(S_DONE, 3, "Done", "user"))) },
      { channel: "pipeline:save", payload: graph((drawn) => drawn.routes.push(route(4, S_REVIEW, "reject", id(0x6f)))) },
      { channel: "pipeline:save", payload: graph((drawn) => drawn.routes.push(route(4, S_REVIEW, "reject", S_ELSEWHERE))) },
      { channel: "pipeline:validate", payload: graph((drawn) => drawn.routes.push(route(4, S_REVIEW, "reject", S_ELSEWHERE))) },
      { channel: "pipeline:save", payload: graph((drawn) => (drawn.steps[1] = { ...STEPS.build, workspaceId: WORKSPACE })) },
      { channel: "pipeline:save", payload: graph((drawn) => (drawn.entryStepId = null)) },
      { channel: "pipeline:save", payload: graph((drawn) => (drawn.steps[1] = { ...STEPS.build, agentId: id(0xe9) })) },
      { channel: "pipeline:validate", payload: { ...graph(), entryRules: [{ kind: "field", field: "size", types: ["developer:story"] }, { kind: "field", field: "colour", types: ["developer:epic"] }] } },
      { channel: "pipeline:save", payload: { ...graph(), entryRules: [{ kind: "field", field: "size", types: ["developer:story"] }] }, now: NOW + 3 },
      // A module rule this installation could not run (EO-736): no module host here (W8 LA-2).
      {
        sql: `INSERT INTO modules (id, slug, name, description, code, manifest, source, approved_at, created_at, updated_at)
              VALUES ('${id(0x7a)}', 'lint', 'Lint', 'Lints.', 'export default 1', '{"name":"Lint","description":"Lints.","inputs":{},"results":["pass","refuse"],"needs":{"bin":["eo-lint"]}}', 'user', 2, 1, 1)`,
      },
      { channel: "pipeline:save", payload: { ...graph(), entryRules: [{ kind: "module", module: id(0x7a) }, { kind: "module", module: id(0x7a) }] } },
      { channel: "pipeline:validate", payload: { ...graph(), entryRules: [{ kind: "module", module: id(0x7a) }] } },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE, graph: 2 } },
      { channel: "pipeline:versions", payload: { pipelineId: OTHER_PIPE } },
      { channel: "projects:staffing", payload: { projectId: PROJECT } },
      { channel: "projects:staffing", payload: { projectId: OTHER_PROJECT } },
      { sql: `UPDATE agents SET project_id = '${OTHER_PROJECT}' WHERE id = '${AGENT}'` },
      { channel: "projects:staffing", payload: { projectId: PROJECT } },
      { sql: `UPDATE agents SET project_id = NULL, enabled = 0 WHERE id = '${AGENT}'` },
      { channel: "projects:staffing", payload: { projectId: PROJECT } },
      { sql: `UPDATE pipeline_steps SET agent_id = NULL WHERE id = '${S_BUILD}'` },
      { channel: "projects:staffing", payload: { projectId: PROJECT } },
    ],
  },
  {
    what: "removing a step work stands on, archived work counted apart, and after it moves",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
      r.work(1, S_REVIEW);
      r.work(2, S_REVIEW, { archived: true });
    },
    calls: [
      { channel: "pipeline:save", payload: graph(withoutReview) },
      { channel: "pipeline:validate", payload: graph(withoutReview) },
      { sql: `UPDATE items SET step_id = '${S_DONE}'` },
      { channel: "pipeline:save", payload: graph(withoutReview), now: NOW + 4 },
      { channel: "pipeline:save", payload: graph(), now: NOW + 5 },
    ],
  },
  {
    what: "a step's watch: set, kept where the save leaves it out, then turned off",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
    },
    calls: [
      { channel: "pipeline:save", payload: graph((drawn) => (drawn.steps[2] = { ...STEPS.review, watch: { everyMinutes: 15, neverGivesUp: false } })) },
      { sql: `UPDATE pipeline_steps SET watch_every_minutes = 10, watch_give_up_hours = 24 WHERE id = '${S_REVIEW}'` },
      { channel: "pipeline:save", payload: graph(renamed(S_REVIEW, "Check")), now: NOW + 6 },
      { channel: "pipeline:validate", payload: graph(renamed(S_REVIEW, "Check")) },
      { channel: "pipeline:save", payload: graph((drawn) => (drawn.steps[2] = { ...STEPS.review, name: "Check", watch: null })), now: NOW + 7 },
      { channel: "pipeline:save", payload: graph((drawn) => (drawn.steps[2] = { ...STEPS.review, watch: { everyMinutes: 5, giveUpAfterHours: 2, neverGivesUp: true }, brief: [] })), now: NOW + 8 },
    ],
  },
  {
    what: "a restore: the owners the version froze, a person gone, and a version no longer kept",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
    },
    calls: [
      { sql: `UPDATE pipeline_steps SET owner_person_id = NULL, owner_group_id = '${GROUP}' WHERE id = '${S_REVIEW}'` },
      { channel: "pipeline:save", payload: graph(renamed(S_REVIEW, "Group check")) },
      { channel: "pipeline:save", payload: { ...graph(), restoredFrom: 1 }, now: NOW + 9 },
      { channel: "pipeline:save", payload: { ...graph(), restoredFrom: 2 }, now: NOW + 10 },
      { channel: "pipeline:save", payload: { ...graph(), restoredFrom: 9 }, now: NOW + 11 },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE, graph: 1, from: 2 } },
      { sql: `UPDATE pipelines SET current_version_id = (SELECT id FROM pipeline_versions WHERE number = 2) WHERE id = '${PIPE}'` },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE, to: 2 } },
    ],
  },
  {
    what: "a diverged copy files no version",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
      r.diverged();
    },
    calls: [
      { channel: "pipeline:save", payload: graph(renamed(S_BUILD, "Make")) },
      { channel: "pipeline:save", payload: graph(renamed(S_BUILD, "Craft")), now: NOW + 12 },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE } },
      { sql: `UPDATE pipelines SET diverged_from_version_id = '${id(0x5e)}' WHERE id = '${PIPE}'` },
      { channel: "pipeline:versions", payload: { pipelineId: PIPE } },
    ],
  },
  {
    what: "a publish carrying action definitions: written with the graph, refused, and rolled back with a graph that strands work",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
      r.work(1, S_REVIEW);
    },
    calls: [
      { channel: "pipeline:validate", payload: { ...graph((drawn) => (drawn.steps[1] = { ...STEPS.build, entryAction: "polish" })), actions: [ACTION] } },
      { channel: "pipeline:save", payload: { ...graph((drawn) => (drawn.steps[1] = { ...STEPS.build, entryAction: "polish" })), actions: [ACTION] } },
      { channel: "pipeline:save", payload: { ...graph(), actions: [{ ...ACTION, action: "tidy", results: [] }] }, now: NOW + 13 },
      { channel: "pipeline:save", payload: { ...graph(withoutReview), actions: [{ ...ACTION, action: "tidy", learningReview: true }] }, now: NOW + 14 },
      { channel: "pipeline:save", payload: { ...graph(), actions: [{ ...ACTION, action: "tidy", learningReview: true }] }, now: NOW + 15 },
    ],
  },
  {
    what: "a publish carrying definitions whose fields only ajv reads: one refused in its words, one written (W8 LD-3)",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
    },
    calls: [
      { channel: "pipeline:validate", payload: { ...graph(), actions: [{ ...ACTION, fields: { properties: { code: { type: "string", pattern: "^[a-z]+$" } }, required: ["code", "code"] } }] } },
      { channel: "pipeline:save", payload: { ...graph(), actions: [{ ...ACTION, fields: { properties: { n: { minimum: "one" } } } }] } },
      { channel: "pipeline:validate", payload: { ...graph(), actions: [{ ...ACTION, fields: { properties: { code: { type: "string", pattern: "^[a-z]+$" }, kind: { oneOf: [{ const: 1 }, { const: 2 }] } } } }] } },
      { channel: "pipeline:save", payload: { ...graph((drawn) => (drawn.steps[1] = { ...STEPS.build, entryAction: "polish" })), actions: [{ ...ACTION, fields: { properties: { code: { type: "string", pattern: "^[a-z]+$" }, kind: { oneOf: [{ const: 1 }, { const: 2 }] } } } }] }, now: NOW + 16 },
    ],
  },
  {
    what: "a desktop whose agents section the record publishes refuses a publish carrying definitions",
    replica: true,
    arrange: (r) => {
      r.catalogue();
      r.delivery();
      r.agentsPublished();
    },
    calls: [
      { channel: "pipeline:save", payload: { ...graph(), actions: [ACTION, { ...ACTION, action: "tidy" }] } },
      { channel: "pipeline:save", payload: { ...graph(), actions: [ACTION] } },
      { channel: "pipeline:save", payload: graph(renamed(S_BUILD, "Make")) },
    ],
  },
  {
    what: "payloads the contract refuses",
    arrange: (r) => {
      r.catalogue();
      r.delivery();
    },
    calls: [
      ...refusals("pipeline:save", [
        undefined,
        null,
        [],
        {},
        { pipelineId: PIPE, steps: [], routes: [] },
        { ...graph(), entryStepId: 7 },
        { ...graph(), restoredFrom: 0 },
        { ...graph(), restoredFrom: 1.5 },
        { ...graph(), entryRules: [{ kind: "" }] },
        { ...graph(), entryRules: [{ kind: "field", types: [] }] },
        { ...graph(), actions: [{ role: "implementer" }] },
        graph((drawn) => (drawn.steps[0] = { ...STEPS.todo, type: "robot", timeoutMs: 1.5 })),
        graph((drawn) => (drawn.steps[0] = { ...STEPS.todo, inputs: { a: [1] }, moduleVersion: 0 })),
        graph((drawn) => (drawn.steps[0] = { ...STEPS.todo, watch: { everyMinutes: "5" }, brief: [{ show: "nothing" }] })),
        graph((drawn) => (drawn.routes[0] = route(1, S_TODO, "start", S_BUILD, { traversalLimit: 0, tone: "loud" }))),
        graph((drawn) => (drawn.routes[0] = route(1, S_TODO, "start", S_BUILD, { traversalLimit: 2.5 }))),
        graph((drawn) => (drawn.steps[0] = { ...STEPS.todo, results: [{ key: "", label: "Go" }] })),
      ]),
      ...refusals("pipeline:validate", [undefined, {}, { ...graph(), restoredFrom: "x", entryStepId: undefined }]),
      ...refusals("projects:staffing", [undefined, {}, { projectId: 4 }]),
      ...refusals("pipeline:versions", [undefined, {}, { pipelineId: PIPE, from: 0 }, { pipelineId: PIPE, graph: 1.5, to: "2" }, { pipelineId: 3, extra: true }]),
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

let handle: DbHandle;
let userData: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/**
 * Every id the backend minted renamed in order of first appearance, whole or inside a JSON
 * column: what the case wrote itself (`01900000-…`) and the local person keep theirs.
 */
function steadied<T>(recorded: T): T {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (minted.startsWith(PREFIX) || minted === LOCAL_PERSON_ID) return minted;
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, name);
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return rename(recorded) as T;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  vi.useFakeTimers({ toFake: ["Date"], now: NOW - 1_000 });
  try {
    recordedCase.arrange(rows(db));
  } finally {
    vi.useRealTimers();
  }
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { effects: unknown[]; pushes: unknown[] } = { effects: [], pushes: [] };
  const listening = [
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
    ...(recordedCase.replica === true ? [markReplica(db, () => true)] : []),
  ];

  const calls: unknown[] = [];
  try {
    for (const call of recordedCase.calls) {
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
  return steadied({ what: recordedCase.what, ...(recordedCase.replica === true ? { replica: true } : {}), tables, calls, after: snapshot(db) });
}

it("records what pipeline:save and pipeline:validate answer, write and push, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-pipeline-save.json", { channels: CHANNELS, tables: TABLES, cases });
});
