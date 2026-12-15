import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude", { learningReview: true });

/**
 * A story dispatched to a Claude agent, its turn played to a valid result, the learning review's
 * fork of the finished thread, and the route taken to Review.
 */
export const scenario: Scenario = {
  name: "claude-run-to-completion",
  description: "A story on To Do is dispatched to the Implementer on the Claude CLI, which answers with a valid result; the item moves to Review, and the learning review forks the finished thread.",
  liftedFrom: ["supervisor/runSupervisor.test.ts", "engine.test.ts", "resultValidation.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.text("Looking at the item."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }],
    },
  },
  steps: [{ do: "start" }, { do: "advance", ms: 1000 }, { do: "release", cli: "claude#1", n: 1 }, { do: "release", cli: "claude#1", n: 2 }, { do: "advance", ms: 1000 }],
};
