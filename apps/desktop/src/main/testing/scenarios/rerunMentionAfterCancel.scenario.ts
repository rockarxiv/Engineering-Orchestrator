import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** What the review action answers with when it approves (schemas/review.ts). */
const APPROVED = { verdict: "approve", feedback: "Reads well." };

/**
 * Handing a step back to its agent after a person stopped it (#142, EO-135): the stop is a note
 * that names how to carry on, nothing is dispatched until somebody does, and `@reviewer rerun`
 * dispatches the step's own run — not a reply about it — whose verdict is routed.
 */
export const scenario: Scenario = {
  name: "rerun-mention-after-cancel",
  description:
    "The Reviewer is mid-review when the person cancels its run; EO notes the stop and dispatches nothing more for a minute. The person then posts @reviewer rerun, which dispatches a fresh review run of the step, and its approval routes the item on.",
  liftedFrom: ["supervisor/rerunMention.test.ts", "supervisor/stoppedByHand.test.ts", "supervisor/manualDispatch.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting", "review")],
  settings: {},
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Reading the diff."), claude.result(APPROVED)] },
        { lines: [claude.init(), claude.text("Reading the diff again."), claude.result(APPROVED)] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "invoke", channel: "runs:cancel", payload: { runId: "$latest:runs" } },
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "@reviewer rerun", mentions: ["reviewer"] } },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
