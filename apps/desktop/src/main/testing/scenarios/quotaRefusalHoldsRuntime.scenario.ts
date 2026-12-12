import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, SECOND_ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const MINUTE = 60_000;

/**
 * A backend refusing a turn for its plan's quota (EO-172, EO-798): the run is stopped rather
 * than failed, its item told why and when the window comes back, the runtime held with one
 * message to the person, and the next item held with a note of its own (invariant 8); the
 * person's "Carry on now" lifts the hold, and the stopped run is carried on in its own thread.
 */
export const scenario: Scenario = {
  name: "quota-refusal-holds-runtime",
  description:
    "Mid-turn the Implementer's Claude CLI reports its five-hour window full and ends the turn with half an answer; EO stops the run without re-prompting it, notes the limit and its reset on the item, sends one message offering Carry on now, and holds the second Claude item with a note. Ten minutes on nothing has been dispatched; the person answers Carry on now, and the stopped run is resumed in its thread and moves its item to Review.",
  liftedFrom: ["supervisor/quotaLimit.test.ts", "supervisor/runtimeLimit.test.ts", "supervisor/limitHoldLift.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting"), story(SECOND_ITEM, "SC-2", "Audit log")],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.rateLimit("rejected", (START + 15 * MINUTE) / 1000), claude.result({ half: "an answer, cut off" })] },
        { lines: [claude.init(), claude.result(IMPLEMENTED)] },
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 10 * MINUTE },
    { do: "invoke", channel: "messages:answer", payload: { messageId: "$latest:messages", answer: "Carry on now" } },
    { do: "advance", ms: 10_000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
