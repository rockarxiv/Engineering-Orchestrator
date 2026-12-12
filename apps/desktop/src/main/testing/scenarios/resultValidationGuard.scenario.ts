import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const WRONG = { thisFieldDoesNotExist: true };

/** A guard stopping work: a result that fails its schema is sent back with the errors, twice, and then escalated in a comment (invariant 8). */
export const scenario: Scenario = {
  name: "result-validation-guard",
  description: "The Implementer answers three times with a result its action's schema refuses; EO re-prompts it with the validation errors twice, then stops and says so on the item.",
  liftedFrom: ["supervisor/resultValidation.test.ts", "supervisor/guardrails.test.ts", "supervisor/nonRetryableError.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      // Each attempt is a process of its own, resuming the thread with the validation errors.
      turns: [{ lines: [claude.init(), claude.result(WRONG)] }, { lines: [claude.init(), claude.result(WRONG)] }, { lines: [claude.init(), claude.result(WRONG)] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#3", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
