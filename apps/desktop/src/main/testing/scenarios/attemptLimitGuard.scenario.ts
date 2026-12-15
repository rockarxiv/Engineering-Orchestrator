import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/**
 * The attempt limit (invariant 8): two attempts that fail, the third refused before anything
 * starts and said so on the item; the person's reply starts a fresh initiation with a full
 * allowance, which finishes.
 */
export const scenario: Scenario = {
  name: "attempt-limit-guard",
  description:
    "With the attempt limit at two, the Implementer's CLI dies mid-turn twice; the third attempt is refused before any CLI starts, parked awaiting input with an escalation on the item, and nothing more is dispatched until the person replies, which starts a fresh initiation that moves the item to Review.",
  liftedFrom: ["supervisor/attemptLimit.test.ts", "supervisor/guardrails.test.ts", "supervisor/nonRetryableError.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: { "engine.guards": { perItemAttemptLimit: 2 } },
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.exit(1, "the model connection dropped")] },
        { lines: [claude.init(), claude.exit(1, "the model connection dropped again")] },
        { lines: [claude.init(), claude.text("Starting over."), claude.result(IMPLEMENTED)] },
        // The Reviewer's, which the item moves on to.
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    // Past the retry's backoff: the second attempt.
    { do: "advance", ms: 60_000 },
    { do: "release", cli: "claude#2", n: 2 },
    // Past it again: the third is refused, and stays refused.
    { do: "advance", ms: 60_000 },
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "The connection is fixed now: try again.", parentId: "$latest:comments" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#3", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
