import { codex } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("codex");

/** The same as claude-run-to-completion, on the Codex app-server. */
export const scenario: Scenario = {
  name: "codex-run-to-completion",
  description: "A story on To Do is dispatched to the Implementer on the Codex app-server, whose turn ends with a valid result; the item moves to Review and the Reviewer is dispatched.",
  liftedFrom: ["supervisor/runSupervisor.test.ts", "providers/codex.test.ts", "supervisor/codexBudget.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    codex: {
      turns: [[codex.turnStarted(), codex.agentMessage(JSON.stringify(IMPLEMENTED)), codex.tokenUsage(100, 20), codex.turnCompleted()], [codex.turnStarted()]],
    },
  },
  steps: [{ do: "start" }, { do: "advance", ms: 1000 }, { do: "release", cli: "codex#1", n: 2 }, { do: "release", cli: "codex#1", n: 2 }, { do: "advance", ms: 1000 }],
};
