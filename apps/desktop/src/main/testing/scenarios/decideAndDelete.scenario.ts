import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, SECOND_ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** A sign-off step on Delivery, decided by a person: approving finishes the item, sending it back returns it to To Do. */
const SIGN_OFF = [
  `INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, results) VALUES ('signoff', 'default', 10, 'Sign-off', 'user', ` +
    `'[{"key":"approved","label":"Approve","tone":"success","requiresComment":false},{"key":"send_back","label":"Send back","tone":"danger","requiresComment":true}]')`,
  `INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position) VALUES ('01900000-0000-7000-8000-0000000000f1', 'default', 'signoff', 'approved', 'Approve', 'success', 'ready_to_merge', 0)`,
  `INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position) VALUES ('01900000-0000-7000-8000-0000000000f2', 'default', 'signoff', 'send_back', 'Send back', 'danger', 'todo', 1)`,
];

/**
 * A person decides on a human step while the Implementer works on another item; deleting that
 * item is refused while its run is live, and goes through, events and all, once the run is
 * stopped (rust/W7D.md, S13a: `items:decide` and `items:delete`, answered by the core under
 * `core`). Deleting an item whose run is still live (`cancelActiveRun`) is left to the channel
 * recordings: the stopped run's buffer flushes after its rows have gone, which the TypeScript
 * meets as an unhandled foreign-key failure.
 */
export const scenario: Scenario = {
  name: "decide-and-delete",
  description:
    "An item waiting on a person's sign-off is approved with a comment and moves to Done; deleting the item the Implementer is working on is refused until its run is stopped, then both items are deleted with everything written about them.",
  liftedFrom: ["ipc/decide.test.ts", "ipc/deleteItemCommand.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, ...SIGN_OFF, story(ITEM, "SC-1", "Pricing page", "signoff"), story(SECOND_ITEM, "SC-2", "Rate limiting")],
  settings: {},
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Working on it."), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "invoke", channel: "items:decide", payload: { itemId: ITEM, resultKey: "send_back", comment: "" } },
    { do: "invoke", channel: "items:decide", payload: { itemId: ITEM, resultKey: "approved", comment: "Looks right." } },
    { do: "invoke", channel: "items:delete", payload: { itemId: SECOND_ITEM } },
    { do: "invoke", channel: "runs:cancel", payload: { runId: "$latest:runs" } },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 60_000 },
    { do: "invoke", channel: "items:delete", payload: { itemId: SECOND_ITEM } },
    { do: "invoke", channel: "items:delete", payload: { itemId: ITEM } },
    { do: "advance", ms: 1000 },
  ],
};
