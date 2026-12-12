import { join } from "node:path";
import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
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
 * W8 C5 (rust/W8.md): the module catalogue's channels the core answers
 * (`rust/eo-core/src/core/channels/modules/`): `modules:list`, `modules:save`, `modules:approve`,
 * `modules:readiness`, `moduleVersions:restore` and `moduleTests:run`, `:save` and `:delete`.
 *
 * Each case is a catalogue's rows (modules with their cases and versions, a pipeline whose module
 * step is pinned to one) and calls in turn through the real handlers (`registerAllHandlers`,
 * `dispatchIpc`) with the real module host (`modules/moduleHost.mjs`, test mode, a host per case),
 * so the runs, their coverage and the refusals that read them are what EO's own runner gives.
 * `Date` is stopped for the whole case, so a run's `ranAt` and `durationMs` are the clock's.
 *
 * A save, a restore and a case's save or delete schedule a run in the background. The call after
 * one is a barrier — `moduleTests:run` on a module that does not exist — which waits in the same
 * queue, so the background run has finished, been stored and pushed by the time it answers: the
 * push is recorded on the barrier, on both sides.
 *
 * Readiness answers what this machine has: the directories searched and the machine's name are
 * blanked here and in the replay. Ids the backend minted are renamed in order of first
 * appearance, whole or inside a JSON column (a version's frozen cases, a filed pipeline graph), as
 * `steadyIds` renames whole ones. The replay is `apps/shell/tests/ported/modules.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;
const PREFIX = "01900000-0000-7000-8000-";
const id = (n: number): string => `${PREFIX}${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const AGENT = id(0xe1);
const PIPE = id(0x51);
const HELD_PIPE = id(0x52);
const S_TODO = id(0x61);
const S_STEP = id(0x62);
const S_DONE = id(0x63);
const H_STEP = id(0x64);
const H_DONE = id(0x65);
const GREET = id(0xd1);
const PARTIAL = id(0xd2);
const FAILING = id(0xd3);
const BARE = id(0xd4);
const REACHING = id(0xd5);
const FOLLOWED = id(0xd6);
const NEEDY = id(0xd7);
const GONE = id(0xd8);
const NOWHERE = id(0xdf);
const CASE = (n: number): string => id(0x4000 + n);
const GRANT = id(0x7001);

/** Every table the channels read or write, parents first. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "agents",
  "modules",
  "module_tests",
  "module_versions",
  "module_test_results",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "module_trial_grants",
  "published_sections",
  "messages",
] as const;

const CHANNELS: IpcChannel[] = [
  "modules:list",
  "modules:save",
  "modules:approve",
  "modules:readiness",
  "moduleVersions:restore",
  "moduleTests:run",
  "moduleTests:save",
  "moduleTests:delete",
];

type Call = { channel: IpcChannel; payload?: unknown } | { sql: string };

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

const needs = (fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  bin: [],
  env: [],
  network: false,
  item: false,
  comment: false,
  attach: false,
  create: false,
  ...fields,
});

const manifest = (name: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  name,
  description: `${name}, as a module.`,
  inputs: { who: { type: "string", default: "world" } },
  needs: needs(),
  results: ["done", "failed"],
  ...fields,
});

/** Every line runs for "world" and for anyone else: full coverage from two cases. */
const GREET_CODE = `export default async function (ctx) {
  const who = ctx.inputs.who;
  if (who === "world") {
    return { ok: true, result: "done", detail: "Hello, world." };
  }
  return { ok: true, result: "failed", detail: "Hello, " + who + "." };
}
`;

/** Half its lines are behind a branch no case takes. */
const PARTIAL_CODE = `export default async function (ctx) {
  const who = ctx.inputs.who;
  if (who === "nobody") {
    const shout = who.toUpperCase();
    const twice = shout + shout;
    const thrice = twice + shout;
    const again = thrice + twice;
    return { ok: true, result: "failed", detail: again };
  }
  return { ok: true, result: "done", detail: who };
}
`;

const passes = (inputs: Record<string, string>, result: string): string => `import assert from "node:assert/strict";
export default async function (harness) {
  const run = await harness.run({ inputs: ${JSON.stringify(inputs)} });
  assert.equal(run.outcome.result, ${JSON.stringify(result)});
}
`;

/** Fails with an assertion, whose failure is its message alone (no stack, so no paths). */
const FAILS = `import assert from "node:assert/strict";
export default async function (harness) {
  await harness.run({});
  assert.fail("the greeting was not the one asked for");
}
`;

function rows(db: Db) {
  const run = (statement: ReturnType<typeof sql>): void => {
    db.run(statement);
  };
  const module = (
    moduleId: string,
    slug: string,
    name: string,
    code: string,
    fields: { manifest?: Record<string, unknown>; approvedAt?: number; archivedAt?: number } = {},
  ): void => {
    run(
      sql`INSERT INTO modules (id, slug, name, description, code, manifest, source, approved_at, created_at, updated_at, archived_at)
          VALUES (${moduleId}, ${slug}, ${name}, ${`${name}, as a module.`}, ${code}, ${JSON.stringify(fields.manifest ?? manifest(name))}, 'user',
                  ${fields.approvedAt ?? null}, 10, 20, ${fields.archivedAt ?? null})`,
    );
  };
  const testCase = (caseId: string, moduleId: string, description: string, source: string, at: number): void => {
    run(
      sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at)
          VALUES (${caseId}, ${moduleId}, ${description}, ${source}, ${at}, ${at})`,
    );
  };
  const version = (versionId: string, moduleId: string, number: number, name: string, code: string, tests: unknown[], approvedAt: number | null, fields: { manifest?: Record<string, unknown> } = {}): void => {
    run(
      sql`INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at)
          VALUES (${versionId}, ${moduleId}, ${number}, ${name}, ${`${name}, as a module.`}, ${code}, ${JSON.stringify(fields.manifest ?? manifest(name))},
                  ${JSON.stringify(tests)}, ${approvedAt}, ${10 + number})`,
    );
  };
  return {
    people(): void {
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 1)`);
    },
    project(): void {
      run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${AGENT}, 'Builder', 'implementer', 'claude', 'm', 'Build it.', '{}', 1, 0)`,
      );
    },
    /** Greet: two passing cases covering every line, not yet approved. */
    greet(fields: { approvedAt?: number } = {}): void {
      module(GREET, "greet", "Greet", GREET_CODE, fields);
      testCase(CASE(1), GREET, "greets the world", passes({ who: "world" }, "done"), 1);
      testCase(CASE(2), GREET, "greets anyone else", passes({ who: "Ada" }, "failed"), 2);
    },
    /** Partial: one passing case that leaves half its lines unrun. */
    partial(): void {
      module(PARTIAL, "partial", "Partial", PARTIAL_CODE);
      testCase(CASE(3), PARTIAL, "greets the world", passes({ who: "world" }, "done"), 3);
    },
    /** Failing: one case passes, one fails. */
    failing(): void {
      module(FAILING, "failing", "Failing", GREET_CODE);
      testCase(CASE(4), FAILING, "greets the world", passes({ who: "world" }, "done"), 4);
      testCase(CASE(5), FAILING, "says the right thing", FAILS, 5);
    },
    /** Bare: no cases at all. */
    bare(): void {
      module(BARE, "bare", "Bare", GREET_CODE);
    },
    /** Reaching: an entry check that declares it comments and attaches. */
    reaching(): void {
      module(REACHING, "reaching", "Reaching", GREET_CODE, {
        manifest: manifest("Reaching", { entryCheck: true, needs: needs({ comment: true, attach: true }) }),
      });
      testCase(CASE(6), REACHING, "greets the world", passes({ who: "world" }, "done"), 6);
    },
    /** Gone: deleted. */
    gone(): void {
      module(GONE, "gone", "Gone", GREET_CODE, { archivedAt: 9 });
    },
    /** Needy: declares a binary nothing has, one only a run's directory can say about, and a secret. */
    needy(): void {
      module(NEEDY, "needy", "Needy", GREET_CODE, {
        manifest: manifest("Needy", { needs: needs({ bin: ["eo-c5-no-such-binary", "./tools/run"], env: ["EO_C5_TOKEN"] }) }),
      });
    },
    /**
     * Followed: approved at v1, with a v2 saved since (its code changed, its cases the same) that
     * is not yet approved; Delivery runs it pinned at v1, and Held runs it at v1 too, routing a
     * result v2 no longer declares.
     */
    followed(): void {
      const v2Manifest = manifest("Followed", { results: ["done"] });
      module(FOLLOWED, "followed", "Followed", GREET_CODE, { manifest: v2Manifest });
      testCase(CASE(7), FOLLOWED, "greets the world", passes({ who: "world" }, "done"), 7);
      testCase(CASE(8), FOLLOWED, "greets anyone else", passes({ who: "Ada" }, "failed"), 8);
      const frozen = [
        { id: CASE(7), description: "greets the world", source: passes({ who: "world" }, "done"), createdAt: 7, updatedAt: 7 },
        { id: CASE(8), description: "greets anyone else", source: passes({ who: "Ada" }, "failed"), createdAt: 8, updatedAt: 8 },
      ];
      version(id(0x3001), FOLLOWED, 1, "Followed", "export default async function () { return { ok: true, result: 'done', detail: '' }; }\n", frozen, 11);
      version(id(0x3002), FOLLOWED, 2, "Followed", GREET_CODE, frozen, null, { manifest: v2Manifest });
    },
    /** Delivery: To do → Step (`moduleId` at `pinned`) → Done, filed as its first version. */
    delivery(moduleId: string, pinned: number | null): void {
      run(
        sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', 1, 1, 1, ${S_TODO})`,
      );
      run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, results, inputs, is_terminal)
            VALUES (${S_TODO}, ${PIPE}, 0, 'To do', 'user', '[{"key":"start","label":"Start","tone":"success"}]', '{"level":"strict"}', 0)`,
      );
      run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, module_version, results, inputs, timeout_ms, is_terminal)
            VALUES (${S_STEP}, ${PIPE}, 1, 'Greet', 'module', ${moduleId}, ${pinned}, '[]', '{"level":"strict"}', 60000, 0)`,
      );
      run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, results, inputs, is_terminal)
            VALUES (${S_DONE}, ${PIPE}, 2, 'Done', 'user', '[]', '{"level":"strict"}', 1)`,
      );
      run(
        sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
            VALUES (${id(0x5001)}, ${PIPE}, ${S_TODO}, 'start', 'Start', 'info', ${S_STEP}, 0),
                   (${id(0x5002)}, ${PIPE}, ${S_STEP}, 'done', 'Done', 'success', ${S_DONE}, 1)`,
      );
      ensureCurrentVersion(db, PIPE);
    },
    /** Held: Step (`moduleId` at v1) → Done on "failed", which v2 no longer declares. */
    held(moduleId: string): void {
      run(
        sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id)
            VALUES (${HELD_PIPE}, ${PROJECT}, 'Held', 2, 1, 1, ${H_STEP})`,
      );
      run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, module_version, results, inputs, timeout_ms, is_terminal)
            VALUES (${H_STEP}, ${HELD_PIPE}, 0, 'Greet', 'module', ${moduleId}, 1, '[]', '{"level":"strict"}', 60000, 0)`,
      );
      run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, results, inputs, is_terminal)
            VALUES (${H_DONE}, ${HELD_PIPE}, 1, 'Done', 'user', '[]', '{"level":"strict"}', 1)`,
      );
      run(
        sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
            VALUES (${id(0x5003)}, ${HELD_PIPE}, ${H_STEP}, 'done', 'Done', 'success', ${H_DONE}, 0),
                   (${id(0x5004)}, ${HELD_PIPE}, ${H_STEP}, 'failed', 'Failed', 'danger', ${H_DONE}, 1)`,
      );
      ensureCurrentVersion(db, HELD_PIPE);
    },
    /** A trial grant on Greet for Delivery, of more than Greet declares. */
    grant(): void {
      run(
        sql`INSERT INTO module_trial_grants (id, module_id, trial_pipeline_id, granted_by, granted_at, needs)
            VALUES (${GRANT}, ${GREET}, ${PIPE}, ${LOCAL_PERSON_ID}, 15, ${JSON.stringify(needs({ comment: true }))})`,
      );
    },
  };
}

const refusals = (channel: IpcChannel, payloads: unknown[]): Call[] => payloads.map((payload) => (payload === undefined ? { channel } : { channel, payload }));
/** Waits behind whatever the call before it scheduled (see the file's comment). */
const BARRIER: Call = { channel: "moduleTests:run", payload: { moduleId: NOWHERE } };

const saving = (fields: Record<string, unknown>): Record<string, unknown> => ({
  slug: "hello",
  name: "Hello",
  description: "Says hello.",
  code: GREET_CODE,
  manifest: manifest("Hello"),
  ...fields,
});

const CASES: Case[] = [
  {
    what: "an empty catalogue, what nothing names, and the payloads every channel refuses",
    arrange: (r) => {
      r.people();
    },
    calls: [
      { channel: "modules:list", payload: {} },
      { channel: "modules:list" },
      { channel: "modules:approve", payload: { id: NOWHERE } },
      { channel: "moduleTests:run", payload: { moduleId: NOWHERE } },
      { channel: "moduleTests:delete", payload: { id: CASE(99) } },
      { channel: "moduleTests:save", payload: { moduleId: NOWHERE, description: "a case", source: "export default async () => {}" } },
      { channel: "moduleVersions:restore", payload: { moduleId: NOWHERE, number: 1 } },
      { channel: "modules:readiness", payload: { moduleId: NOWHERE } },
      ...refusals("modules:list", ["x", { includeArchived: 1 }, null]),
      ...refusals("modules:save", [
        undefined,
        {},
        saving({ slug: "Not A Slug" }),
        saving({ slug: "" }),
        saving({ description: "   " }),
        saving({ name: 7 }),
        saving({ source: "elsewhere" }),
        saving({ manifest: { name: "Hello" } }),
        saving({ manifest: 3 }),
        saving({ tests: "none" }),
        saving({ tests: [{ description: "  ", source: "" }] }),
        saving({ tests: [3] }),
        saving({ id: 4, originalScript: 5 }),
      ]),
      ...refusals("modules:approve", [undefined, {}, { id: 3 }, { id: GREET, acknowledgeLowCoverage: "yes" }]),
      ...refusals("moduleTests:run", [undefined, {}, { moduleId: null }]),
      ...refusals("moduleTests:save", [{}, { moduleId: GREET, description: " ", source: "s" }, { moduleId: GREET, description: "d", source: "" }, { id: 1, moduleId: GREET, description: "d", source: "s" }]),
      ...refusals("moduleTests:delete", [undefined, {}, { id: 1 }]),
      ...refusals("moduleVersions:restore", [undefined, {}, { moduleId: GREET }, { moduleId: GREET, number: 1.5 }, { moduleId: GREET, number: 0 }, { moduleId: GREET, number: "1" }]),
      ...refusals("modules:readiness", [undefined, {}, { moduleId: 1 }, { moduleId: GREET, stepId: 2 }, { moduleId: GREET, change: { conversationId: 1 } }, { moduleId: GREET, change: "x" }]),
    ],
  },
  {
    what: "a module made with its cases, run in the background, listed, and its slug refused to another",
    arrange: (r) => {
      r.people();
      r.gone();
    },
    calls: [
      { channel: "modules:save", payload: saving({ tests: [{ description: "  greets the world  ", source: passes({ who: "world" }, "done") }] }) },
      BARRIER,
      { channel: "modules:list", payload: {} },
      { channel: "modules:list", payload: { includeArchived: true } },
      { channel: "modules:save", payload: saving({ name: "Hello again" }) },
      { channel: "modules:save", payload: saving({ slug: "gone", source: "architect", originalScript: "#!/bin/sh\necho hi\n" }) },
      BARRIER,
      { channel: "modules:save", payload: saving({ slug: "bare-made", name: "Bare made", tests: [] }) },
      BARRIER,
      { channel: "modules:list", payload: { includeArchived: false } },
    ],
  },
  {
    what: "approving: every case passing over the bar, a run asked for, and a module that no longer runs its tests",
    arrange: (r) => {
      r.people();
      r.greet();
      r.gone();
    },
    calls: [
      { channel: "moduleTests:run", payload: { moduleId: GREET } },
      { channel: "modules:list", payload: {} },
      { channel: "modules:approve", payload: { id: GREET } },
      { channel: "modules:list", payload: {} },
      { channel: "modules:approve", payload: { id: GONE } },
      { channel: "moduleTests:run", payload: { moduleId: GONE } },
    ],
  },
  {
    what: "approving under the coverage bar: refused until the figure is acknowledged",
    arrange: (r) => {
      r.people();
      r.partial();
    },
    calls: [
      { channel: "modules:approve", payload: { id: PARTIAL } },
      { channel: "modules:approve", payload: { id: PARTIAL, acknowledgeLowCoverage: false } },
      { channel: "modules:approve", payload: { id: PARTIAL, acknowledgeLowCoverage: true } },
      { channel: "modules:list", payload: {} },
    ],
  },
  {
    what: "a failing case refuses approval; the case mended, approved; a case deleted withdraws it",
    arrange: (r) => {
      r.people();
      r.failing();
    },
    calls: [
      { channel: "modules:approve", payload: { id: FAILING } },
      { channel: "moduleTests:save", payload: { id: CASE(5), moduleId: FAILING, description: "greets Ada", source: passes({ who: "Ada" }, "failed") } },
      BARRIER,
      { channel: "modules:approve", payload: { id: FAILING } },
      { channel: "moduleTests:save", payload: { moduleId: FAILING, description: "  greets Grace  ", source: passes({ who: "Grace" }, "failed") } },
      BARRIER,
      { channel: "modules:approve", payload: { id: FAILING } },
      { channel: "moduleTests:delete", payload: { id: CASE(4) } },
      BARRIER,
      { channel: "moduleTests:delete", payload: { id: CASE(4) } },
      { channel: "modules:list", payload: {} },
    ],
  },
  {
    what: "no cases, and an entry check that reaches beyond reading, are refused before anything runs",
    arrange: (r) => {
      r.people();
      r.bare();
      r.reaching();
    },
    calls: [
      { channel: "modules:approve", payload: { id: BARE } },
      { channel: "modules:approve", payload: { id: REACHING } },
      { channel: "moduleTests:run", payload: { moduleId: BARE } },
      { channel: "modules:list", payload: {} },
    ],
  },
  {
    what: "an approved module saved again: its approval withdrawn, a trial grant beyond it withdrawn, its tests run again",
    arrange: (r) => {
      r.people();
      r.project();
      r.greet({ approvedAt: 30 });
      r.delivery(GREET, null);
      r.grant();
    },
    calls: [
      { channel: "modules:save", payload: saving({ id: GREET, slug: "greet", name: "Greet", description: "Greet, as a module.", manifest: manifest("Greet") }) },
      BARRIER,
      { channel: "modules:save", payload: saving({ id: GREET, slug: "greet", name: "Greet", description: "Greets.", code: `${GREET_CODE}// changed\n`, manifest: manifest("Greet", { needs: needs({ network: true }) }) }) },
      BARRIER,
      { channel: "modules:save", payload: saving({ id: NOWHERE, slug: "nowhere" }) },
      { channel: "modules:approve", payload: { id: GREET } },
      { channel: "modules:list", payload: {} },
    ],
  },
  {
    what: "approving a newer version moves the pipelines pinned below it, or holds one it would break; then a restore",
    arrange: (r) => {
      r.people();
      r.project();
      r.followed();
      r.delivery(FOLLOWED, 1);
      r.held(FOLLOWED);
    },
    calls: [
      { channel: "modules:approve", payload: { id: FOLLOWED } },
      { channel: "modules:list", payload: {} },
      { channel: "moduleVersions:restore", payload: { moduleId: FOLLOWED, number: 1 } },
      BARRIER,
      { channel: "moduleVersions:restore", payload: { moduleId: FOLLOWED, number: 9 } },
      { channel: "modules:list", payload: {} },
    ],
  },
  {
    what: "readiness: in the shared scope, on a step that runs it, on one that does not, deleted, and a change nothing proposed",
    arrange: (r) => {
      r.people();
      r.project();
      r.needy();
      r.gone();
      r.delivery(NEEDY, null);
    },
    calls: [
      { channel: "modules:readiness", payload: { moduleId: NEEDY } },
      { channel: "modules:readiness", payload: { moduleId: NEEDY, stepId: null, change: null } },
      { channel: "modules:readiness", payload: { moduleId: NEEDY, stepId: S_STEP } },
      { channel: "modules:readiness", payload: { moduleId: NEEDY, stepId: S_DONE } },
      { channel: "modules:readiness", payload: { moduleId: GONE } },
      { channel: "modules:readiness", payload: { moduleId: NEEDY, change: { conversationId: id(0x1001), messageId: id(0x2001) } } },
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

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  steerRun: unexpected("steerRun"),
  notifyStateChange: () => {},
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
  registerAllHandlers(handle.db, engine, { platform, moduleHostPath: join(import.meta.dirname, "../modules/moduleHost.mjs") });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** `steadyIds`, inside strings too: what a case wrote itself and the local person keep theirs. */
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

/**
 * Every table's rows. A stored run's fingerprint is a digest over its cases' ids, which a save
 * mints, so it is blanked here and in the replay: whether it is still about what is saved is
 * what the catalogue's `testsStale` says, and every list recorded holds that to the Rust's.
 */
function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(
    TABLES.map((table) => {
      const found: Record<string, unknown>[] = db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`));
      return [table, table === "module_test_results" ? found.map((row) => ({ ...row, fingerprint: "" })) : found];
    }),
  );
}

/** What a readiness answer says about this machine, blanked (and in the replay). */
function blanked(result: unknown): unknown {
  const check = (result as { ok?: boolean; data?: { check?: Record<string, unknown> | null } }).data?.check;
  if (check !== undefined && check !== null) {
    check.searched = [];
    check.device = "";
  }
  return result;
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
  ];

  const calls: unknown[] = [];
  // Stopped for the whole case, so a run in the background between calls reads the same clock.
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      if ("sql" in call) {
        db.run(sql.raw(call.sql));
        calls.push(call);
        continue;
      }
      heard.effects = [];
      heard.pushes = [];
      const result = await dispatchIpc(call.channel, call.payload === undefined ? undefined : structuredClone(call.payload));
      calls.push({
        ...call,
        now: NOW,
        result: blanked(JSON.parse(JSON.stringify(result ?? null))),
        effects: JSON.parse(JSON.stringify(heard.effects)),
        pushes: JSON.parse(JSON.stringify(heard.pushes)),
      });
    }
  } finally {
    vi.useRealTimers();
    for (const stop of listening) stop();
  }
  return steadied({ what: recordedCase.what, tables, calls, after: snapshot(db) });
}

it("records what the module catalogue's channels answer, write and push, as the Rust must", { timeout: 120_000 }, async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-modules.json", { channels: CHANNELS, tables: TABLES, cases });
});
