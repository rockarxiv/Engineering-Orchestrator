import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * "Agents are still working", answered Keep EO open: the close is prevented and nothing about the
 * run changes, nor anything after it — the next step is dispatched as if nobody had asked.
 */
export const scenario: Scenario = {
  name: "quit-keep-open",
  description:
    "The person quits while the Implementer's run is mid-turn; EO asks whether to close with agents working, the person keeps EO open, the close is prevented, and the run carries on to its result, which moves the item to Review, where the Reviewer is dispatched at the next tick.",
  liftedFrom: ["shutdownCoordinator.test.ts", "supervisor/quitEndsAgentTrees.test.ts", "startMain.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "closeRequested", kind: "quit", answer: "keep-open" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 1 },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 30_000 },
  ],
};
