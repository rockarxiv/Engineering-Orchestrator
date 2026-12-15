import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** The backend dies mid-run; relaunched on the same database, it reconciles the run and carries it on in its thread. */
export const scenario: Scenario = {
  name: "crash-restart-reconciles",
  description: "The backend crashes while the Implementer's run is mid-turn; on relaunch, reconciliation finds the run still marked running and carries it on in its own thread, whose result moves the item to Review.",
  liftedFrom: ["supervisor/reconcile.test.ts", "supervisor/recoveryClosingResult.test.ts", "supervisor/interruptions.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] }, { lines: [claude.init(), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "crash" },
    { do: "advance", ms: 5000 },
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
