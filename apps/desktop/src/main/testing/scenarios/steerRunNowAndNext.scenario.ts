import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * A person's comment said to the agent while it works (EO-176): "now" reaches the running turn
 * on the CLI's stdin, with no run row, lock or transition of its own; "next" is recorded and
 * left for the next turn. The comment is the record either way (invariant 4).
 */
export const scenario: Scenario = {
  name: "steer-run-now-and-next",
  description:
    "While the Implementer's turn is running, the person posts one comment to be said now, which reaches the running CLI as a user message, and one for its next turn, which does not; the turn then finishes and moves the item to Review.",
  liftedFrom: ["supervisor/steering.test.ts", "supervisor/oneLiveTurn.test.ts", "supervisor/standInReply.test.ts", "supervisor/livePush.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Working on it."), claude.text("Using a token bucket, as asked.", "msg_2"), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "Use a token bucket, not a fixed window.", delivery: "now" } },
    { do: "advance", ms: 1000 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "Afterwards, note the limits in the README.", delivery: "next" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 1000 },
  ],
};
