import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** EO is quit cleanly mid-run and relaunched: the run is stopped on the way out and carried on in its thread after. */
export const scenario: Scenario = {
  name: "quit-mid-run-resumes",
  description: "The backend is stopped cleanly while the Implementer's run is mid-turn, ending its CLI, and started again on the same database; the run is carried on in its own thread, whose result moves the item to Review.",
  liftedFrom: ["supervisor/quitEndsAgentTrees.test.ts", "shutdownCoordinator.test.ts", "supervisor/reconcile.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] }, { lines: [claude.init(), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "restart" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
