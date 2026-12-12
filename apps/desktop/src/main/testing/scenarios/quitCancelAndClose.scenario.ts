import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * "Agents are still working", answered Stop agents and close: EO is paused for good first, the
 * run is stopped with the intent to carry it on, and EO quits. Relaunched it stays paused and
 * starts nothing; the person's Resume carries the stopped run on in its own thread.
 */
export const scenario: Scenario = {
  name: "quit-cancel-and-close",
  description:
    "The person quits while the Implementer's run is mid-turn and answers Stop agents and close; EO persists its pause and the run to be carried on, stops the run and its CLI, and quits. Relaunched, EO is paused and dispatches nothing; the person resumes it, the stopped run is carried on in its own thread, and its result moves the item to Review.",
  liftedFrom: ["shutdownCoordinator.test.ts", "supervisor/quitEndsAgentTrees.test.ts", "supervisor/interruptions.test.ts", "supervisor/streamFinalisation.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Halfway there."), claude.result(IMPLEMENTED)] }, { lines: [claude.init(), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "closeRequested", kind: "quit", answer: "cancel-and-close" },
    { do: "advance", ms: 5000 },
    { do: "start" },
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "engine:resume" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
