import type { Scenario } from "./format.js";
import { ITEM, PROJECT, START } from "./seed.js";

/**
 * A person reads what the decision on an item is about, sets the item's output, and reads it
 * again (rust/W8.md, LD-1). Two things the screen is told, each something a Rust core with no
 * backend once missed:
 *
 * - **The output's push.** `items:setOutput` is a ported write: its comment is announced as an
 *   effect, and the TypeScript's comment listener (`engine.ts`' `announceItem`) pushes
 *   `items:changed` for it beside the handler's own push. The core's comment listener is a bus
 *   subscriber, which a ported write's effect never reached, so under `core` and `rust` the
 *   item's own push went missing.
 * - **The brief.** `items:brief` on a step that declares none and that no pack recognises: what
 *   the step asks, the item's current output (none, then the one just set), and the verdict the
 *   step before it gave.
 */
export const scenario: Scenario = {
  name: "output-announced-and-briefed",
  description: "A decision's brief is read, the item's output is set and announced to the screen, and the brief read again shows the new output beside the verdict from the step before.",
  liftedFrom: ["ipc/itemBrief.test.ts", "changeAnnouncers.test.ts"],
  start: START,
  seed: [
    { table: "projects", rows: [{ id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: START, updated_at: START }] },
    { table: "pipelines", rows: [{ id: "intake", name: "Intake", project_id: PROJECT, entry_step_id: "triage", created_at: START, updated_at: START }] },
    {
      table: "pipeline_steps",
      rows: [
        { id: "triage", pipeline_id: "intake", position: 0, name: "Triage", type: "user", is_terminal: 0 },
        { id: "check", pipeline_id: "intake", position: 1, name: "Check", type: "user", is_terminal: 0, instructions_summary: "Confirm it shipped." },
        { id: "done", pipeline_id: "intake", position: 2, name: "Done", type: "user", is_terminal: 1 },
      ],
    },
  ],
  sql: [
    `INSERT INTO items (id, key, type_id, project_id, title, body, pipeline_id, step_id, created_at, updated_at) ` +
      `VALUES ('${ITEM}', 'SC-1', (SELECT id FROM item_types WHERE slug = 'story' AND project_id IS NULL), '${PROJECT}', 'Ship the fix', 'Scenario work.', 'intake', 'check', ${START - 5000}, ${START - 1000})`,
    `INSERT INTO comments (id, item_id, author_type, author_id, body, kind, pinned, created_at) VALUES ` +
      `('01900000-0000-7000-8000-0000000000d1', '${ITEM}', 'human', NULL, 'Looks right: send it on.', 'approval', 0, ${START - 2000})`,
    `INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, reason, result_key, ts) VALUES ` +
      `('01900000-0000-7000-8000-0000000000e1', '${ITEM}', 'triage', 'check', 'human', NULL, NULL, ${START - 1000})`,
  ],
  settings: {},
  cli: {},
  steps: [
    { do: "start" },
    { do: "invoke", channel: "items:brief", payload: { itemId: ITEM } },
    { do: "invoke", channel: "items:setOutput", payload: { itemId: ITEM, body: "Shipped in 1.4.2." } },
    { do: "invoke", channel: "items:brief", payload: { itemId: ITEM } },
    { do: "advance", ms: 1000 },
  ],
};
