import type { Scenario } from "./format.js";
import { deliveryProject, START } from "./seed.js";

const project = deliveryProject("claude");

/** Greets whoever it is told to, and says when that is the world: two cases cover every line. */
const CODE = `export default async function run(ctx) {
  const who = ctx.inputs.who;
  if (who === "world") {
    return { ok: true, result: "done", detail: "Hello, world." };
  }
  return { ok: true, result: "other", detail: "Hello, " + who + "." };
}
`;

const passes = (who: string, result: string): string => `import assert from "node:assert/strict";
export default async function (harness) {
  const run = await harness.run({ inputs: { who: ${JSON.stringify(who)} } });
  assert.equal(run.outcome.result, ${JSON.stringify(result)});
}
`;

const MANIFEST = {
  name: "Greet",
  description: "Greets whoever it is told to.",
  inputs: { who: { type: "string", default: "world" } },
  needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false },
  results: ["done", "other"],
};

/**
 * A module saved from the catalogue with its cases, tested and approved (W8 C5: `modules:save`,
 * `moduleTests:run` and `modules:approve`, answered by the core under `core`): the save schedules
 * a run of its cases in the background, a person asks for another, and approving runs them once
 * more, at that moment, before the approval is written. Each run is a module host per case, in
 * test mode, whichever side owns the catalogue.
 */
export const scenario: Scenario = {
  name: "module-saved-and-tested",
  description:
    "A module is saved with two test cases, which run in the background; a person runs them again, and approving the module runs them a third time, every case passing with every line covered, before the approval is written.",
  liftedFrom: ["ipc/moduleCommands.test.ts", "ipc/moduleTestCommands.test.ts", "modules/runModuleTests.test.ts"],
  start: START,
  seed: project.seed,
  sql: project.sql,
  settings: {},
  cli: {},
  steps: [
    { do: "start" },
    {
      do: "invoke",
      channel: "modules:save",
      payload: {
        slug: "greet",
        name: "Greet",
        description: "Greets whoever it is told to.",
        code: CODE,
        manifest: MANIFEST,
        tests: [
          { description: "greets the world", source: passes("world", "done") },
          { description: "greets anyone else", source: passes("Ada", "other") },
        ],
      },
    },
    { do: "invoke", channel: "moduleTests:run", payload: { moduleId: "$latest:modules" } },
    { do: "invoke", channel: "modules:approve", payload: { id: "$latest:modules" } },
    { do: "invoke", channel: "modules:list", payload: {} },
  ],
};
