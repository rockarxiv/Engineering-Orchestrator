import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * The machine sleeps for two hours mid-run: wall time jumps, no timer sees it, and the shell says
 * it woke. Recorded as the TypeScript does it: the run is not stopped for the silence, but the
 * local lease on the item, last renewed before the sleep, is found expired after it and released
 * with a comment saying so — then the run finishes and routes as usual.
 */
export const scenario: Scenario = {
  name: "sleep-wake",
  description: "The Implementer's run is mid-turn when the machine sleeps for two hours; after the wake the run is not stopped for the silence, EO says the item's lease expired across the sleep, and the run then finishes and moves the item to Review.",
  liftedFrom: ["supervisor/inactivity.test.ts", "supervisor/interruptions.test.ts", "supervisor/watchSteps.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Thinking."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "sleep", ms: 2 * 60 * 60 * 1000 },
    { do: "wake" },
    { do: "advance", ms: 60_000 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 1000 },
  ],
};
