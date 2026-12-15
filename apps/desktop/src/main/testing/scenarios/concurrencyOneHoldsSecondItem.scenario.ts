import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, SECOND_ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** Two stories ready at once: one runs, the other waits for the slot (invariant 10). */
export const scenario: Scenario = {
  name: "concurrency-one-holds-second-item",
  description: "Two stories are on To Do; only one is dispatched while the other waits, however long the first run takes, and the second is dispatched once the first has finished.",
  liftedFrom: ["supervisor/itemLock.test.ts", "supervisor/dispatchBlockers.test.ts", "supervisor/runSupervisor.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting"), story(SECOND_ITEM, "SC-2", "Pagination")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 30_000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 10_000 },
  ],
};
