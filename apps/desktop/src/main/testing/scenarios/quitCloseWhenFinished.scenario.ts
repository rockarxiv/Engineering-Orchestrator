import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * "Agents are still working", answered Close when finished: no new run starts, the one going is
 * let finish and its result routed, and EO quits once it is idle; relaunched, nothing was
 * persisted as paused, so the next step is dispatched.
 */
export const scenario: Scenario = {
  name: "quit-close-when-finished",
  description:
    "The person closes the main window while the Implementer's run is mid-turn and answers Close when finished; the run finishes and moves the item to Review, no Reviewer run starts, and EO quits once idle. Relaunched, EO is not paused, and the Reviewer is dispatched.",
  liftedFrom: ["shutdownCoordinator.test.ts", "supervisor/quitEndsAgentTrees.test.ts", "supervisor/guardrails.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "closeRequested", kind: "window", answer: "close-when-finished" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 1000 },
    { do: "start" },
    { do: "advance", ms: 1000 },
  ],
};
