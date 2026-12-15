import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** The agent's CLI dies mid-turn: the run ends failed and the item is told why (invariant 8). */
export const scenario: Scenario = {
  name: "cli-crash-mid-run",
  description: "The Implementer's CLI exits with an error mid-turn; the run fails, EO says so on the item, and the item is left where it was.",
  liftedFrom: ["supervisor/guardrails.test.ts", "supervisor/nonRetryableError.test.ts", "providers/claude.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Starting."), claude.exit(1, "the model connection dropped")] }, { lines: [claude.init(), claude.result(IMPLEMENTED)] }] } },
  steps: [{ do: "start" }, { do: "advance", ms: 1000 }, { do: "release", cli: "claude#1", n: 3 }, { do: "advance", ms: 1000 }, { do: "advance", ms: 120_000 }],
};
