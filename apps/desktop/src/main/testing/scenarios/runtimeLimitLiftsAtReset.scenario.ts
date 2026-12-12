import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const MINUTE = 60_000;

/**
 * A runtime held for its plan limit lifts by itself at the reset the backend named (EO-798):
 * nothing before it, the message resolved at it, and the run the limit stopped carried on in
 * its own thread with nobody replying.
 */
export const scenario: Scenario = {
  name: "runtime-limit-lifts-at-reset",
  description:
    "The Implementer's Claude CLI refuses its turn with the five-hour window full until fifteen minutes on; EO stops the run and holds the runtime. Ten minutes on it is still held; past the reset the hold lifts, its message is resolved, and the stopped run is resumed in its own thread, whose result moves the item to Review.",
  liftedFrom: ["supervisor/runtimeLimit.test.ts", "supervisor/quotaLimit.test.ts", "supervisor/limitHoldLift.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Reading the item."), claude.rateLimit("rejected", (START + 15 * MINUTE) / 1000), claude.result({ half: "an answer, cut off" })] },
        { lines: [claude.init(), claude.result(IMPLEMENTED)] },
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 4 },
    { do: "advance", ms: 10 * MINUTE },
    { do: "advance", ms: 6 * MINUTE },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
