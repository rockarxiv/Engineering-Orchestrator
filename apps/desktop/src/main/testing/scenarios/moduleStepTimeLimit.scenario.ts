import type { Scenario } from "./format.js";
import { deliveryProject, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const MODULE = "01900000-0000-7000-8000-0000000000e8";
const LIMIT_MS = 2 * 60_000;

/**
 * Waits for CI, badly: it asks for ten minutes whatever it is told, having said what it was told,
 * and says it is waiting on purpose (`$MODULE_WAITING`, testing/scenarioRunner.ts).
 */
const CODE = `import { writeFileSync } from "node:fs";
export default async function run(ctx) {
  ctx.log("limit " + ctx.timeoutMs);
  writeFileSync("$MODULE_WAITING/" + process.pid, "");
  await new Promise((resolve) => setTimeout(resolve, 600000));
  return { ok: true, result: "merged", detail: "" };
}`;

const manifest = (name: string) =>
  JSON.stringify({ name, description: "Waits for CI and merges.", inputs: {}, needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false }, results: ["merged"] });

/**
 * A module step held to the step's own time limit (EO-162): a module that runs past it is stopped,
 * its run parked awaiting input with an escalation naming the limit and where it is set, and the
 * item left where it was.
 */
export const scenario: Scenario = {
  name: "module-step-time-limit",
  description:
    "A story reaches a module step whose time limit is two minutes, and its module waits for ten. At two minutes EO stops the module and its host, parks the run awaiting input with an escalation that names the limit and how to raise it, and leaves the story on the step, where nothing more is started.",
  liftedFrom: ["supervisor/moduleTimeLimit.test.ts", "supervisor/moduleSteps.test.ts", "modules/runModule.test.ts", "modules/registry.test.ts"],
  start: START,
  seed: [
    ...project.seed,
    {
      table: "modules",
      rows: [
        { id: MODULE, slug: "merge", name: "Merge", description: "Waits for CI and merges.", code: CODE, manifest: manifest("Merge"), approved_at: START - 3_600_000, created_at: START - 3_600_000, updated_at: START - 3_600_000 },
      ],
    },
  ],
  sql: [
    ...project.sql,
    `INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, timeout_ms) VALUES ('merge_step', 'default', 15, 'Merge', 'module', '${MODULE}', ${LIMIT_MS})`,
    `INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, target, position) VALUES ('01900000-0000-7000-8000-0000000000ea', 'default', 'merge_step', 'merged', 'Merged', 'ready_to_merge', 0)`,
    story(ITEM, "SC-1", "Rate limiting", "merge_step"),
  ],
  settings: {},
  cli: {},
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 60_000 },
    // Past the step's two minutes.
    { do: "advance", ms: 60_000 },
    { do: "advance", ms: 10_000 },
  ],
};
