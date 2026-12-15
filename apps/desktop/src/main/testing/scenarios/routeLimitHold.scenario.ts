import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, ITEM, PROJECT, SECOND_ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");
const LOCAL_PERSON = "01a0a0af-6d78-73d8-9954-953391d30f68";
const EARLIER = "01900000-0000-7000-8000-000000000401";
const HOUR = 3_600_000;

/** What the review action answers with when it approves (schemas/review.ts). */
const APPROVED = { verdict: "approve", feedback: "Reads well." };

/** A round of review: Review's `approved` into Merge Request, then a person sending it back. */
const round = (id: number, item: string, at: number) => [
  `('01900000-0000-7000-8000-000000000${id}', '${item}', 'review', 'merge_request', 'engine', 'run succeeded', 'approved', ${at})`,
  `('01900000-0000-7000-8000-000000000${id + 1}', '${item}', 'merge_request', 'review', 'human', NULL, NULL, ${at + HOUR / 2})`,
];

/**
 * A route's traversal limit (EO-921), as the loop carries it out (supervisor/routeLimits.ts;
 * lifted from supervisor/routeTraversalLimit.test.ts): Review's `approved` may be taken twice
 * since a person last commented, and SC-1 (since it was filed) and SC-2 (since a person's comment)
 * have each taken it twice and been sent back to Review by hand. The Reviewer approves each
 * again, the move to Merge Request, a builtin, happens, and the item is held there before it
 * runs, with one comment that says why, mentions the owner and carries whatever the installed
 * packs add (`routeLimitNotes`, asked of the pack under `core`). A held item stays held, and is
 * said once, across a tick and a relaunch; a person's reply releases it: Merge Request runs, and
 * the count starts again.
 */
export const scenario: Scenario = {
  name: "route-limit-hold",
  description:
    "Two items the Reviewer approves for the third time since a person last spoke are held on Merge Request with one comment each, stay held across a relaunch, and a person's reply releases one.",
  liftedFrom: ["supervisor/routeTraversalLimit.test.ts"],
  start: START,
  seed: [
    ...project.seed,
    {
      table: "comments",
      rows: [{ id: EARLIER, item_id: SECOND_ITEM, author_type: "human", author_id: LOCAL_PERSON, body: "Keep it small.", kind: "note", attachments: "[]", pinned: 0, created_at: START - 5 * HOUR }],
    },
  ],
  sql: [
    ...project.sql,
    `UPDATE step_routes SET traversal_limit = 2 WHERE pipeline_id = 'default' AND from_step_id = 'review' AND result_key = 'approved'`,
    story(ITEM, "SC-1", "Loops", "review"),
    story(SECOND_ITEM, "SC-2", "Loops after a word", "review"),
    `UPDATE items SET created_at = ${START - 6 * HOUR}, updated_at = ${START - 6 * HOUR} WHERE project_id = '${PROJECT}'`,
    `INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, reason, result_key, ts) VALUES ` +
      [...round(301, ITEM, START - 4 * HOUR), ...round(303, ITEM, START - 3 * HOUR), ...round(311, SECOND_ITEM, START - 4 * HOUR), ...round(313, SECOND_ITEM, START - 3 * HOUR)].join(", "),
  ],
  // Stored, so no launch asks git for one while the timeline is observed.
  settings: { "workspace.branchPrefix": { prefix: "eo" } },
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Reading the diff."), claude.result(APPROVED)] },
        { lines: [claude.init(), claude.text("Reading the other diff."), claude.result(APPROVED)] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 5000 },
    { do: "release", cli: "claude#2", n: 3 },
    { do: "advance", ms: 5000 },
    { do: "restart" },
    { do: "advance", ms: 5000 },
    { do: "invoke", channel: "comments:post", payload: { itemId: ITEM, body: "Ship it as it is." } },
    { do: "advance", ms: 5000 },
  ],
};
