import { tmpdir } from "node:os";
import { join } from "node:path";
import { eq, sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import { MODULE_ENTRY_RULE_KIND, qualifiedItemType, type EntryDoor, type EntryRule, type Item, type ModuleManifest, type Uuid } from "@eo/core";
import { moduleEntryChecks, type ModuleEntryCheck } from "@eo/engine";
import type { DbHandle } from "../db/client.js";
import { addDependency, listDependencies, createPipeline, createStep, getItem, getItemType, insertItemType, postComment, saveModule } from "../db/repos/index.js";
import { approveModule } from "../db/repos/modulesRepo.js";
import { pipelines } from "../db/schema.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { configureEntryChecks, moduleEntryRefusal } from "../modules/entryChecks.js";
import { moduleItemReader } from "../modules/moduleItemRead.js";
import type { ModuleHostLauncher } from "../modules/runModule.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";

/**
 * W8 LC-2 (rust/W8.md): a pipeline's `module` entry rule judged on an item that exists — a move,
 * a decision, a run's hand-off — which `call pack.modules.entryRefusal` asked the backend until
 * then and the core now runs on its own module host
 * (`rust/eo-core/src/core/jobs/entry.rs`, `EntryChecker::existing_refusal`).
 *
 * Each case is an installation's rows and one arrival (the door, the item as it would enter, the
 * step it leaves, the checks the door met), judged by `moduleEntryRefusal` with the real module
 * host (`modules/moduleHost.mjs`). What the core asks of the running loop rather than reads — the
 * branch the item's pull request would target and `launcher.items.context` — is kept as the
 * TypeScript was answered, and handed back to the replay in the same order, so the replay holds
 * the rest: which module runs, `ctx.item()` (the item as it would enter, built from the rows),
 * `ctx.entry`, the readiness and every refusal's words. The modules that refuse say what they
 * were shown, so the view is in the verdict. Ids minted here are renamed in order of first
 * appearance; `Date.now()` is held. The replay is `apps/shell/tests/ported/entry_refusal.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const NOW = 1_750_000_000_000;
const NOWHERE = "/nonexistent/eo-lc2-repository";

const TABLES = [
  "people",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "modules",
  "module_versions",
  "items",
  "item_extensions",
  "item_deps",
  "comments",
  "transitions",
  "runs",
  "attachments",
] as const;

const CHECK_MANIFEST: ModuleManifest = {
  name: "Gate",
  description: "An entry check.",
  inputs: {},
  needs: { bin: [], env: [], network: false, item: true, comment: false, attach: false, create: false },
  results: ["pass", "refuse"],
  entryCheck: true,
};

/** What the module was shown, said back as its refusal. */
const ECHO = `export default async function check(ctx) {
  const shown = { item: ctx.item(), entry: ctx.entry };
  return { ok: true, result: "refuse", reason: JSON.stringify(shown) };
}`;
const PASS = `export default async function check() { return { ok: true, result: "pass" }; }`;
const BARE = `export default async function check() { return { ok: true, result: "refuse" }; }`;
const NEITHER = `export default async function check() { return { ok: true, result: "maybe" }; }`;
const CRASH = `export default async function check() { return { ok: false, reason: "the gate fell over." }; }`;
const HANG = `export default async function check() { await new Promise((resolve) => setTimeout(resolve, 60000)); return { ok: true, result: "pass" }; }`;
const RUN = `export default async function check(ctx) {
  return { ok: true, result: "refuse", reason: "ran on " + JSON.stringify(ctx.run.step) + " from " + JSON.stringify(ctx.run.cameFrom) };
}`;

interface Arrival {
  door: EntryDoor;
  item: Item;
  fromStepId: string | null;
  checks: ModuleEntryCheck[];
}

interface Recorded {
  what: string;
  configured: boolean;
  tables: Record<string, unknown[]>;
  arrival: Arrival;
  /** What `targetBranch(item)` answered, each time it was asked. */
  targets: (string | null)[];
  /** What `launcher.items.context` was asked and answered, each time, the cwd blanked. */
  contexts: { workspace: unknown; answered: unknown }[];
  verdict: string | null;
}

let handle: DbHandle;
let targets: (string | null)[] = [];
let contexts: { workspace: unknown; answered: unknown }[] = [];

/**
 * The branch a pull request would target, as the developer pack decides it for what these cases
 * hold (`pullRequestTargetBranch`, which a test outside the pack may not import — invariant 13):
 * the repository's base, or, for an item that would stack on a dependency, a branch the pack
 * alone could name.
 */
const targetBranch = async (item: Item): Promise<string | null> => {
  const stacks = listDependencies(handle.db, item.id as Uuid).some((edge) => edge.wait === "reached");
  const answer = item.workspaceId === null ? null : stacks ? `release/${item.key ?? "none"}` : "main";
  targets.push(answer);
  return answer;
};

function launcher(): ModuleHostLauncher {
  const reader = moduleItemReader(handle.db, { targetBranch });
  return {
    execPath: process.execPath,
    hostPath: join(import.meta.dirname, "../modules/moduleHost.mjs"),
    hostEnv: { ELECTRON_RUN_AS_NODE: "1" },
    items: {
      ...reader,
      context: async (input) => {
        const answered = await reader.context(input);
        contexts.push({ workspace: { ...input.workspace, cwd: input.workspace.cwd === tmpdir() ? "<tmpdir>" : input.workspace.cwd }, answered });
        return answered;
      },
    },
  };
}

function configure(on: boolean): void {
  configureEntryChecks(on ? { launcher: launcher(), secrets: { directory: join(tmpdir(), "eo-lc2-no-secrets"), store: { isEncryptionAvailable: () => false, encryptString: () => Buffer.from(""), decryptString: () => "" } }, targetBranch } : null);
}

function module(slug: string, code: string, manifest: Partial<ModuleManifest> = {}, approve = true): string {
  const saved = saveModule(handle.db, { slug, name: manifest.name ?? slug, description: "An entry check.", code, manifest: { ...CHECK_MANIFEST, name: manifest.name ?? slug, ...manifest } });
  if (!saved.ok) throw new Error(saved.reason);
  if (approve) approveModule(handle.db, saved.module.id);
  return saved.module.id;
}

interface World {
  workspaceId: Uuid;
  projectId: Uuid;
  from: { pipelineId: string; stepId: string };
  to: { pipelineId: string; stepId: string };
}

function world(): World {
  insertItemType(handle.db, null, {
    packSlug: "local",
    slug: "change",
    label: "Change",
    plural: "Changes",
    container: false,
    specShape: { type: "object", properties: { size: { type: "string" }, urgent: { type: "boolean" } }, required: ["size"] },
    actionOverrides: {},
  });
  const workspace = attachWorkspace(handle.db, { name: "acme", keyPrefix: "ACME", repoPath: NOWHERE, baseBranch: "main" });
  const made = (name: string, position: number) => {
    const pipeline = createPipeline(handle.db, { name, position });
    const step = createStep(handle.db, { pipelineId: pipeline.id as Uuid, position: 0, name: `${name} start`, type: "user" });
    createStep(handle.db, { pipelineId: pipeline.id as Uuid, position: 1, name: `${name} done`, type: "user", isTerminal: true });
    handle.db.update(pipelines).set({ entryStepId: step.id }).where(eq(pipelines.id, pipeline.id)).run();
    return { pipelineId: pipeline.id, stepId: step.id };
  };
  const from = made("Intake", 8);
  const to = made("Release", 9);
  return { workspaceId: workspace.id as Uuid, projectId: workspace.projectId as Uuid, from, to };
}

function file(w: World, title: string, fields: Partial<{ workspace: boolean }> = {}): Item {
  return createTestItem(handle.db, {
    type: "change",
    title,
    body: `${title}, described.`,
    spec: { size: "small" },
    projectId: w.projectId,
    ...(fields.workspace === false ? {} : { workspaceId: w.workspaceId }),
    pipelineId: w.from.pipelineId as Uuid,
    stepId: w.from.stepId as Uuid,
  } as never);
}

function entering(item: Item, to: { pipelineId: string; stepId: string }): Item {
  const current = getItem(handle.db, item.id as Uuid)!;
  return { ...current, pipelineId: to.pipelineId as Uuid, stepId: to.stepId as Uuid, pipelineVersionId: null };
}

function checksFor(item: Item, rules: EntryRule[]): ModuleEntryCheck[] {
  const type = getItemType(handle.db, item.typeId)!;
  return moduleEntryChecks(rules, qualifiedItemType(type));
}

const rule = (moduleId: string, fields: Partial<EntryRule> = {}): EntryRule => ({ kind: MODULE_ENTRY_RULE_KIND, module: moduleId, ...fields });

interface Case {
  what: string;
  configured?: boolean;
  arrange: (w: World) => { door: EntryDoor; item: Item; fromStepId: string | null; rules: EntryRule[] };
}

const CASES: Case[] = [
  {
    what: "a module that lets it in",
    arrange: (w) => {
      const item = file(w, "Passes");
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("gate", PASS))] };
    },
  },
  {
    what: "what a module is shown of an item that exists, on a move",
    arrange: (w) => {
      const other = file(w, "Earlier work");
      const item = file(w, "Shown");
      postComment(handle.db, { itemId: item.id as Uuid, author: { type: "human" }, kind: "note", body: "Please look." });
      addDependency(handle.db, item.id as Uuid, other.id as Uuid, { wait: "none" });
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("echo", ECHO), { message: "an echo" })] };
    },
  },
  {
    what: "a stacked item's target asked of the pack, on a hand-off",
    arrange: (w) => {
      const other = file(w, "Base");
      const item = file(w, "Stacked");
      addDependency(handle.db, item.id as Uuid, other.id as Uuid, { wait: "reached", stepId: w.to.stepId });
      return { door: "route", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("echo", ECHO))] };
    },
  },
  {
    what: "an item with no workspace, and ctx.run as the loop builds it",
    arrange: (w) => {
      const item = file(w, "Homeless", { workspace: false });
      return { door: "route", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("run", RUN))] };
    },
  },
  {
    what: "refusals in each of the module's words",
    arrange: (w) => {
      const item = file(w, "Refused");
      return { door: "move", item: entering(item, w.to), fromStepId: null, rules: [rule(module("bare", BARE))] };
    },
  },
  {
    what: "an answer that is neither",
    arrange: (w) => {
      const item = file(w, "Neither");
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("neither", NEITHER))] };
    },
  },
  {
    what: "a module that crashes",
    arrange: (w) => {
      const item = file(w, "Crashed");
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("crash", CRASH))] };
    },
  },
  {
    what: "a module that does not answer in time",
    arrange: (w) => {
      const item = file(w, "Slow");
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("hang", HANG), { timeoutMs: 1500 })] };
    },
  },
  {
    what: "the first module passes and the second refuses",
    arrange: (w) => {
      const item = file(w, "Twice");
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("gate", PASS)), rule(module("bare", BARE), { message: "a second look" })] };
    },
  },
  {
    what: "an unapproved module, one that is no entry check, and one that is not here",
    arrange: (w) => {
      const item = file(w, "Unfit");
      return {
        door: "move",
        item: entering(item, w.to),
        fromStepId: w.from.stepId,
        rules: [rule(module("unapproved", PASS, {}, false)), rule(module("plain", PASS, { entryCheck: false })), rule("01900000-0000-7000-8000-00000000dead")],
      };
    },
  },
  {
    what: "a pinned version that is not kept",
    arrange: (w) => {
      const item = file(w, "Pinned");
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("gate", PASS), { moduleVersion: 7 })] };
    },
  },
  {
    what: "a module that needs a binary this machine lacks",
    arrange: (w) => {
      const item = file(w, "Needy");
      const needy = module("needy", PASS, { needs: { ...CHECK_MANIFEST.needs, bin: ["eo-lc2-no-such-binary"] } });
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(needy)] };
    },
  },
  {
    what: "no module host",
    configured: false,
    arrange: (w) => {
      const item = file(w, "Hostless");
      return { door: "move", item: entering(item, w.to), fromStepId: w.from.stepId, rules: [rule(module("gate", PASS))] };
    },
  },
  {
    what: "an item on no pipeline",
    arrange: (w) => {
      const item = file(w, "Loose");
      return { door: "move", item: { ...entering(item, w.to), pipelineId: null }, fromStepId: w.from.stepId, rules: [rule(module("gate", BARE))] };
    },
  },
];

const recorded: Recorded[] = [];

/** What the migrations stamped by the wall clock (SQL defaults), held to one moment. */
function pinTimes(): void {
  for (const table of TABLES) {
    const columns = handle.db.all<{ name: string }>(sql.raw(`SELECT name FROM pragma_table_info('${table}')`));
    for (const { name } of columns.filter((column) => column.name.endsWith("_at"))) {
      handle.db.run(sql.raw(`UPDATE "${table}" SET "${name}" = 1700000000000 WHERE "${name}" IS NOT NULL AND "${name}" != ${NOW}`));
    }
  }
}

beforeAll(async () => {
  vi.spyOn(Date, "now").mockReturnValue(NOW);
  for (const each of CASES) {
    handle = openMigratedTestDb();
    try {
      configure(each.configured !== false);
      const w = world();
      const arranged = each.arrange(w);
      const checks = checksFor(arranged.item, arranged.rules);
      pinTimes();
      const tables = snapshot(handle.db, TABLES);
      targets = [];
      contexts = [];
      const verdict = await moduleEntryRefusal(handle.db, { door: arranged.door, item: arranged.item, creating: false, fromStepId: arranged.fromStepId, checks });
      recorded.push({
        what: each.what,
        configured: each.configured !== false,
        tables,
        arrival: { door: arranged.door, item: arranged.item, fromStepId: arranged.fromStepId, checks },
        targets,
        contexts,
        verdict,
      });
    } finally {
      configureEntryChecks(null);
      handle.close();
    }
  }
}, 120_000);

afterAll(() => {
  vi.restoreAllMocks();
});

/**
 * `steadyIds`, inside strings too: a module that says what it was shown says the item's id in
 * its refusal, and a JSON column names ids in its text.
 */
function steady<T>(value: T): T {
  const names = new Map<string, string>();
  const uuid = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
  const rename = (found: string): string => {
    if (found.startsWith("01900000-0000-7000-8000-")) return found;
    const name = names.get(found) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(found, name);
    return name;
  };
  const walk = (each: unknown): unknown => {
    if (typeof each === "string") return each.replace(uuid, rename);
    if (Array.isArray(each)) return each.map(walk);
    if (typeof each === "object" && each !== null) return Object.fromEntries(Object.entries(each).map(([key, item]) => [key, walk(item)]));
    return each;
  };
  return walk(value) as T;
}

it("records what a module entry rule says of an item that exists", () => {
  holdTo("ported-entry-refusal.json", steady({ cases: recorded }));
});
