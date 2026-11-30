import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, ITEM, QUESTION, START, story } from "./seed.js";

const project = deliveryProject("claude", { commentTool: true });

/** A blocking question to the person ends the run: awaiting input, and no process left running (invariant 9). */
export const scenario: Scenario = {
  name: "escalation-ends-run",
  description: "Mid-turn the Implementer asks the person a blocking question through the eo server's comment tool; the run ends awaiting input with an open mention, and its CLI is ended.",
  liftedFrom: ["supervisor/escalation.test.ts", "supervisor/clarification.test.ts", "supervisor/runSupervisor.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("I need to ask first."), claude.eo("comment", QUESTION)] }] } },
  steps: [{ do: "start" }, { do: "advance", ms: 1000 }, { do: "release", cli: "claude#1", n: 2 }, { do: "release", cli: "claude#1", n: 1 }, { do: "advance", ms: 1000 }],
};
