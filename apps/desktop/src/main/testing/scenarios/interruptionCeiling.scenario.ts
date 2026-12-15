import { claude } from "./cli.js";
import type { Scenario, Step } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** A crash, and the relaunch after it: one interruption of the run that was going. */
const CRASH_AND_RELAUNCH: Step[] = [{ do: "crash" }, { do: "advance", ms: 5000 }, { do: "start" }];

/**
 * The interruption ceiling (`MAX_INTERRUPTIONS_PER_INITIATION`): a run carried on in its thread
 * after each of four crashes is not carried on after the fifth, in case what keeps taking EO down
 * is the work itself. Reconciliation orphans it instead, records the item as staying where it is
 * and says so on the item (invariant 8), and the step is dispatched afresh in an initiation of its
 * own, which finishes.
 */
export const scenario: Scenario = {
  name: "interruption-ceiling",
  description:
    "The backend crashes five times while the Implementer's run is going; after each of the first four, reconciliation carries it on in its own thread, and after the fifth it is orphaned instead, with a note on the item and a transition keeping it on To Do. The step's fresh initiation finishes and moves the item to Review.",
  liftedFrom: ["supervisor/reconcile.test.ts", "supervisor/interruptions.test.ts", "supervisor/outOfMemory.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.result(IMPLEMENTED)] },
        // The four turns that carry the thread on, each cut short by the next crash.
        { lines: [claude.init()] },
        { lines: [claude.init()] },
        { lines: [claude.init()] },
        { lines: [claude.init()] },
        // The fresh initiation's, and the Reviewer's after it.
        { lines: [claude.init(), claude.text("Starting afresh."), claude.result(IMPLEMENTED)] },
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 1 },
    ...CRASH_AND_RELAUNCH,
    ...CRASH_AND_RELAUNCH,
    ...CRASH_AND_RELAUNCH,
    ...CRASH_AND_RELAUNCH,
    ...CRASH_AND_RELAUNCH,
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#6", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
