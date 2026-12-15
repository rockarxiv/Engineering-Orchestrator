import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * A run interrupted before its backend named a thread has nothing to be carried on in: on
 * relaunch reconciliation marks it orphaned, records the item as staying where it is, says so on
 * the item (invariant 8), and the step is dispatched afresh — an interruption, not an attempt.
 */
export const scenario: Scenario = {
  name: "crash-before-thread-orphans",
  description:
    "The backend crashes after the Implementer's CLI started but before it said which session it is on; on relaunch the run is marked orphaned with a note on the item and a transition that keeps it on To Do, and a fresh run of the step finishes and moves it to Review.",
  liftedFrom: ["supervisor/reconcile.test.ts", "supervisor/interruptions.test.ts", "supervisor/lostThread.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.result(IMPLEMENTED)] }, { lines: [claude.init(), claude.text("From the top."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "crash" },
    { do: "advance", ms: 5000 },
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
