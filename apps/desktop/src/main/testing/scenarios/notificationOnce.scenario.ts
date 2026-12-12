import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, ITEM, QUESTION, START, story } from "./seed.js";

const project = deliveryProject("claude", { commentTool: true });

/** The second question the resumed turn asks: a new comment, so a new notification. */
const AGAIN = { body: "@user And an empty body?", mentions: ["user"], blocking: true };

/**
 * A blocking question notifies the person once (rust/CORE.md W2's "notification-once"): not again
 * on the reads that follow, not after a relaunch, which reads it as already known; its click
 * raises the window and opens the item, once; answered, the badge empties; and the next question
 * is a new notification.
 */
export const scenario: Scenario = {
  name: "notification-once",
  description:
    "The Implementer's blocking question is notified once and its badge set; later reads and a relaunch do not notify it again, its click opens the item once, the reply empties the badge, and the resumed turn's new question notifies anew.",
  liftedFrom: ["notifications.test.ts", "supervisor/escalation.test.ts", "startMain.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.eo("comment", QUESTION)] }, { lines: [claude.init(), claude.eo("comment", AGAIN)] }, { lines: [claude.init()] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "click", notification: 0 },
    { do: "click", notification: 0 },
    { do: "advance", ms: 60_000 },
    { do: "restart" },
    { do: "advance", ms: 1000 },
    { do: "click", notification: 0 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "Yes: empty input gets a 400.", parentId: "$latest:comments" } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "click", notification: 0 },
  ],
};
