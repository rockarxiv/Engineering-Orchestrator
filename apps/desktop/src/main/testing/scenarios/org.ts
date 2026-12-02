import type { RecordServerStep, Row, Scenario, Step } from "./format.js";
import { IMPLEMENTER, ITEM, PROJECT, REVIEWER, START } from "./seed.js";

/**
 * An organisation's record, for a scenario in organisation mode (rust/CORE.md §3.1, the
 * `recordServer` step): a record server holding the project and its story, an admin who signs a
 * desktop in to it, and the desktop's agents on the fake CLI. A plain function of plain data, as
 * seed.ts is.
 *
 * The project is the record's own, so on the record it is no moved project (`managed_at` is a
 * desktop's word for a project it handed over); the desktop holds none until it has signed in and
 * pulled it. The record's agents are on Claude too, as the agents a device runs are.
 */

export const ADMIN = "01900000-0000-7000-8000-0000000000a5";
export const EMAIL = "ada@example.com";
export const PASSWORD = "scenario-password";
/** `hashPassword(PASSWORD)` (identity/secrets.ts) over a fixed salt, so a seed can hold it. */
const PASSWORD_HASH = "scrypt$c2NlbmFyaW8tc2FsdC0wMQ$UwkCvPjkZZHRWWe6z8iVqAeEKktSsqXtHkWYOPlvS1pTIpLccZsdNT0pHV7O_ayVXQ8EkEp-sSeHJIRXsx5F6g";

/**
 * Implemented work goes straight to Done, a person's step, on both sides: what an organisation
 * scenario is about is the record and the device, and a Reviewer's dispatch after it would only
 * add a turn.
 */
const IMPLEMENTED_TO_DONE = `UPDATE step_routes SET target = 'ready_to_merge' WHERE from_step_id = 'todo' AND result_key = 'done'`;

/**
 * The desktop's half: its agents on the fake Claude CLI, and a keychain the device token can be
 * kept in. `delivery`: Delivery as it is, implemented work going on to Review, rather than to Done.
 */
export function desktopSide(options: { delivery?: boolean } = {}): Pick<Scenario, "seed" | "sql" | "keyring"> {
  return {
    seed: [
      {
        table: "action_settings",
        rows: [
          { id: "01900000-0000-7000-8000-0000000000d1", role: "implementer", action: "implement", learning_review: 0, updated_at: START },
          { id: "01900000-0000-7000-8000-0000000000d2", role: "reviewer", action: "review", learning_review: 0, updated_at: START },
        ],
      },
    ],
    sql: [`UPDATE agents SET provider = 'claude', config = json_set(config, '$.executablePath', '$FAKE_CLAUDE') WHERE id IN ('${IMPLEMENTER}', '${REVIEWER}')`, ...(options.delivery ? [] : [IMPLEMENTED_TO_DONE])],
    keyring: true,
  };
}

export const desktop = desktopSide();

/**
 * The record server, started with the admin, the project on Delivery and its story SC-1 on To Do;
 * `delivery` as `desktopSide`'s; `seed` and `sql` a scenario's own rows and statements, after these.
 */
export function recordStart(options: { delivery?: boolean; seed?: { table: string; rows: Row[] }[]; sql?: string[] } = {}): RecordServerStep {
  return {
    do: "recordServer",
    action: "start",
    seed: [
      { table: "people", rows: [{ id: ADMIN, name: "Ada", email: EMAIL, created_at: START, is_admin: 1, accepted_at: START, credential_kind: "password", password_hash: PASSWORD_HASH }] },
      { table: "projects", rows: [{ id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: START, updated_at: START, owner_id: ADMIN }] },
      {
        table: "action_settings",
        rows: [
          { id: "01900000-0000-7000-8000-0000000000d1", role: "implementer", action: "implement", learning_review: 0, updated_at: START },
          { id: "01900000-0000-7000-8000-0000000000d2", role: "reviewer", action: "review", learning_review: 0, updated_at: START },
        ],
      },
      ...(options.seed ?? []),
    ],
    sql: [
      // The item types a migration made in SQL, stamped with SQLite's own clock, which no harness
      // moves, and with ids random within that one millisecond: the record's change cursors carry
      // the newest to the desktop, so each is put at a moment of its own before the start.
      `UPDATE item_types SET created_at = ${START} - 3 + (CASE slug WHEN 'feature' THEN 0 WHEN 'story' THEN 1 ELSE 2 END), updated_at = ${START} - 3 + (CASE slug WHEN 'feature' THEN 0 WHEN 'story' THEN 1 ELSE 2 END)`,
      `UPDATE pipelines SET project_id = '${PROJECT}' WHERE id = 'default'`,
      `UPDATE agents SET provider = 'claude' WHERE id IN ('${IMPLEMENTER}', '${REVIEWER}')`,
      ...(options.delivery ? [] : [IMPLEMENTED_TO_DONE]),
      `INSERT INTO items (id, key, type_id, project_id, title, body, spec, pipeline_id, step_id, created_at, updated_at) VALUES ('${ITEM}', 'SC-1', ` +
        `(SELECT id FROM item_types WHERE slug = 'story'), '${PROJECT}', 'Rate limiting', 'Scenario work.', '{"acceptance_criteria":["It is done."]}', 'default', 'todo', ${START}, ${START})`,
      ...(options.sql ?? []),
    ],
  };
}

/** The admin signs the desktop in to the record. */
export const SIGN_IN: Step = { do: "invoke", channel: "session:signIn", payload: { address: "$RECORD_SERVER", email: EMAIL, password: PASSWORD } };
