import type { Scenario } from "./format.js";

/**
 * The rows most scenarios start from: one project working on the seeded Delivery pipeline, and
 * its Implementer and Reviewer on the fake CLIs. A plain function of plain data, so scenario
 * files stay loadable by scripts/scenarios.mjs.
 */

/** 2026-11-02 09:00 UTC: a Monday, nowhere near a daylight-saving change. */
export const START = Date.UTC(2026, 10, 2, 9, 0, 0);

export const PROJECT = "01900000-0000-7000-8000-0000000000a1";
export const ITEM = "01900000-0000-7000-8000-0000000000c1";
export const SECOND_ITEM = "01900000-0000-7000-8000-0000000000c2";
/** The seeded agents (migration 0181's ids). */
export const IMPLEMENTER = "019fb8c6-de91-7cdd-b0c6-3250561e04fb";
export const REVIEWER = "019fb8c6-de91-7f78-9211-9e193bba2ad9";

export type Backend = "claude" | "codex";

/**
 * What each backend's agents are configured with, as `json_set` path/value pairs: the fake CLI
 * as the executable, and for Codex the person's own Codex home (here, the harness's empty one)
 * rather than a locked-down home of EO's, which would need a sign-in to link in.
 */
const FAKE_CONFIG: Record<Backend, string[]> = {
  claude: [`'$.executablePath', '$FAKE_CLAUDE'`],
  codex: [`'$.executablePath', '$FAKE_CODEX'`, `'$.inheritAmbientConfig', json('true')`],
};

/** The project, Delivery given to it, and the two agents on `backend`'s fake. */
/**
 * `learningReview`: whether a finished run is followed by the learning review's fork (EO-718),
 * which is a turn of its own on the fake CLI. Off unless a scenario is about it, as a person can
 * set it per action (EO-911), so every other scenario scripts only the runs it is about.
 */
export function deliveryProject(backend: Backend, options: { commentTool?: boolean; learningReview?: boolean } = {}): Pick<Scenario, "seed" | "sql"> {
  const config = [...FAKE_CONFIG[backend], ...(options.commentTool ? [`'$.enableCommentTool', json('true')`] : [])];
  return {
    seed: [
      { table: "projects", rows: [{ id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: START, updated_at: START }] },
      ...(options.learningReview
        ? []
        : [
            {
              table: "action_settings",
              rows: [
                { id: "01900000-0000-7000-8000-0000000000d1", role: "implementer", action: "implement", learning_review: 0, updated_at: START },
                { id: "01900000-0000-7000-8000-0000000000d2", role: "reviewer", action: "review", learning_review: 0, updated_at: START },
              ],
            },
          ]),
    ],
    sql: [
      `UPDATE pipelines SET project_id = '${PROJECT}' WHERE id = 'default'`,
      `UPDATE agents SET provider = '${backend}', config = json_set(config, ${config.join(", ")}) WHERE id IN ('${IMPLEMENTER}', '${REVIEWER}')`,
    ],
  };
}

/** A story on `step` of Delivery, created at the start. */
export function story(id: string, key: string, title: string, step = "todo"): string {
  return (
    `INSERT INTO items (id, key, type_id, project_id, title, body, spec, pipeline_id, step_id, created_at, updated_at) ` +
    `VALUES ('${id}', '${key}', (SELECT id FROM item_types WHERE slug = 'story'), '${PROJECT}', '${title}', 'Scenario work.', ` +
    `'{"acceptance_criteria":["It is done."]}', 'default', '${step}', ${START}, ${START})`
  );
}

/** What the implement action answers with (ImplementOutputSchema). */
export const IMPLEMENTED = { branch: "eo/SC-1", summary: "Did the work.", handoff: "Nothing to flag." };

/** A blocking question to the person, through the `eo` server's comment tool, as an agent escalates. */
export const QUESTION = { body: "@user Should this handle empty input?", mentions: ["user"], blocking: true };
