import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** A person stops a run mid-turn from the item page. */
export const scenario: Scenario = {
  name: "cancel-run",
  description: "The Implementer is mid-turn when the person cancels its run; the run ends cancelled, its CLI is ended, and the item stays where it was.",
  liftedFrom: ["supervisor/stoppedByHand.test.ts", "supervisor/interruptions.test.ts", "supervisor/streamFinalisation.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Working on it."), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "invoke", channel: "runs:cancel", payload: { runId: "$latest:runs" } },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 60_000 },
  ],
};
