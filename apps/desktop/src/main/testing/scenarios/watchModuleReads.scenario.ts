import type { Scenario } from "./format.js";
import { intakePipeline } from "./scheduledJobFires.scenario.js";
import { IMPLEMENTER, PROJECT, START } from "./seed.js";

const JOB = "01900000-0000-7000-8000-0000000000b7";
const MODULE = "01900000-0000-7000-8000-0000000000e7";
const OWNER = "01a0a0af-6d78-73d8-9954-953391d30f68";
const FEATURE = "01900000-0000-7000-8000-0000000000f1";
const STORY = "01900000-0000-7000-8000-0000000000f2";
const FINISHED = "01900000-0000-7000-8000-0000000000f3";
const ARCHIVED = "01900000-0000-7000-8000-0000000000f4";
const ATTACHMENT = "01900000-0000-7000-8000-0000000000f5";
const REPOSITORY = "01900000-0000-7000-8000-0000000000f6";

/**
 * A watch module that reads what EO holds rather than finding anything: every read a module can
 * make of the board (`ctx.items()`, filtered and paged, and refused), of one item whole
 * (`ctx.itemByKey()`, for work, for a container and for no item), of an item's history
 * (`ctx.runs()`, `ctx.transitions()`) and of a file (`ctx.readAttachment()`), all of it
 * answered on fd 6 by whichever side owns the watch intake. What it read is its check's detail,
 * which `job_watch_checks` keeps whole.
 */
const CODE = `export default async function run(ctx) {
  const read = {
    page: await ctx.items(),
    stories: await ctx.items({ type: "story" }),
    second: await ctx.items({ limit: 1, offset: 1 }),
    finished: await ctx.items({ atTerminalStep: true }),
    under: await ctx.items({ parentKey: "SC-1", text: "WORK" }),
    keys: await ctx.items({ keys: ["SC-2", "SC-9"] }),
    nothing: await ctx.items({ limit: 600 }),
    story: ctx.itemByKey("SC-2"),
    feature: ctx.itemByKey("SC-1"),
    archived: ctx.itemByKey("SC-4"),
    inRepository: ctx.itemByKey("SC-3"),
    missing: ctx.itemByKey("SC-99"),
    runs: await ctx.runs("SC-2"),
    moves: await ctx.transitions("SC-2"),
    noRuns: await ctx.runs("SC-99"),
    file: await ctx.readAttachment("${ATTACHMENT}"),
    noFile: await ctx.readAttachment("01900000-0000-7000-8000-0000000000ff"),
  };
  return { ok: true, result: "waiting", detail: JSON.stringify(read), findings: [] };
}`;

const MANIFEST = {
  name: "Board reader",
  description: "Reads the board.",
  inputs: {},
  needs: { bin: [], env: [], network: false, item: false, comment: false, attach: false, create: false },
  results: ["broken"],
  watch: true,
};

const at = (minutes: number): number => START - minutes * 60_000;

export const scenario: Scenario = {
  name: "watch-module-reads",
  description:
    "A watch module run as an intake check reads the board with every filter and page ctx.items() takes, reads a story, a container and a missing key whole with ctx.itemByKey(), and reads runs, step moves and attachments; what it read is kept as its check's detail.",
  liftedFrom: ["modules/moduleItemRead.test.ts", "modules/runModule.test.ts", "jobs/watch.test.ts"],
  start: START,
  seed: [
    ...intakePipeline,
    {
      table: "modules",
      rows: [
        {
          id: MODULE,
          slug: "board-reader",
          name: "Board reader",
          description: "Reads the board.",
          code: CODE,
          manifest: JSON.stringify(MANIFEST),
          approved_at: at(60),
          created_at: at(60),
          updated_at: at(60),
        },
      ],
    },
    {
      table: "jobs",
      rows: [
        {
          id: JOB,
          project_id: PROJECT,
          name: "Board reader",
          trigger: JSON.stringify({ kind: "watch", moduleId: MODULE, inputs: {}, everyMinutes: 60, waitWhileOpen: false }),
          pipeline_id: "intake",
          template: JSON.stringify({ type: "story", title: "Read", body: null }),
          owner_id: OWNER,
          created_at: at(60),
          updated_at: at(60),
        },
      ],
    },
  ],
  sql: [
    // Statements rather than rows, since each names its type by slug.
    `INSERT INTO items (id, key, type_id, project_id, title, body, spec, pipeline_id, step_id, created_by, created_at, updated_at) VALUES ` +
      `('${FEATURE}', 'SC-1', (SELECT id FROM item_types WHERE slug = 'feature' AND project_id IS NULL), '${PROJECT}', 'Login rework', 'The container.', NULL, 'intake', NULL, '${OWNER}', ${at(50)}, ${at(40)}), ` +
      `('${STORY}', 'SC-2', (SELECT id FROM item_types WHERE slug = 'story' AND project_id IS NULL), '${PROJECT}', 'Rework the login form', 'Work to do.', '{"acceptance_criteria":["It logs in."]}', 'intake', 'triage', '${OWNER}', ${at(49)}, ${at(30)}), ` +
      `('${FINISHED}', 'SC-3', (SELECT id FROM item_types WHERE slug = 'story' AND project_id IS NULL), '${PROJECT}', 'Finished work', NULL, NULL, 'intake', 'done', NULL, ${at(48)}, ${at(20)}), ` +
      `('${ARCHIVED}', 'SC-4', (SELECT id FROM item_types WHERE slug = 'bug' AND project_id IS NULL), '${PROJECT}', 'Old bug', NULL, NULL, 'intake', 'done', NULL, ${at(47)}, ${at(10)})`,
    `UPDATE items SET parent_id = '${FEATURE}' WHERE id IN ('${STORY}', '${FINISHED}')`,
    // A repository that is not on this machine: what its config says is all a read takes of it.
    `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${REPOSITORY}', '${PROJECT}', 'git-worktree', ` +
      `'{"name":"web","repoPath":"/nonexistent/eo-scenario/web","baseBranch":"develop","forgeReviewers":["grace"]}', 0, ${at(60)}, ${at(60)})`,
    // SC-3 is in it with no dependency, so its pull request targets the repository's base; SC-2
    // is in it and waits on SC-3 under the same container, so its pull request stacks on SC-3's
    // branch, unless the forge or git says it merged. Neither can say here — the repository is
    // not on this machine, so nothing is started and no forge is asked — and an unmerged
    // dependency is the one stacked on.
    `UPDATE items SET workspace_id = '${REPOSITORY}' WHERE id IN ('${FINISHED}', '${STORY}')`,
    `UPDATE items SET archived_at = ${at(5)}, priority = 2 WHERE id = '${ARCHIVED}'`,
    `INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES ('${STORY}', '${FINISHED}', 'finished', NULL), ('${ARCHIVED}', '${STORY}', 'reached', 'done')`,
    `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ` +
      `('${STORY}', 'git', '{"branch":"eo/SC-2","pullRequest":"https://forge.example/pr/2","reviewers":["ada"]}', ${at(30)}), ` +
      `('${STORY}', 'jira', '{"key":"OPS-12","id":"10012","sync":true,"pullPending":false}', ${at(30)}), ` +
      `('${FINISHED}', 'git', '{"branch":"eo/SC-3-finished-work"}', ${at(20)})`,
    `INSERT INTO comments (id, item_id, author_type, author_id, body, kind, pinned, created_at) VALUES ` +
      `('01900000-0000-7000-8000-000000000101', '${STORY}', 'agent', '${IMPLEMENTER}', 'Started on the form.', 'note', 0, ${at(35)}), ` +
      `('01900000-0000-7000-8000-000000000102', '${STORY}', 'human', NULL, 'Keep the old layout — café users rely on it.', 'note', 1, ${at(34)})`,
    `INSERT INTO runs (id, item_id, agent_id, action, step_id, status, attempt, result, error, started_at, ended_at, cost_cents) VALUES ` +
      `('01900000-0000-7000-8000-000000000201', '${STORY}', '${IMPLEMENTER}', 'implement', 'triage', 'failed', 1, NULL, 'It broke.', ${at(33)}, ${at(32)}, 12), ` +
      `('01900000-0000-7000-8000-000000000202', '${STORY}', NULL, 'triage', 'triage', 'succeeded', 2, '{"parsed":{"result":"accepted","note":"ok"}}', NULL, ${at(31)}, ${at(30)}, NULL)`,
    `INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, reason, ts) VALUES ` +
      `('01900000-0000-7000-8000-000000000301', '${STORY}', NULL, 'triage', 'human', 'Filed', ${at(49)}), ` +
      `('01900000-0000-7000-8000-000000000302', '${STORY}', 'triage', 'gone-step', '${IMPLEMENTER}', NULL, ${at(30)})`,
    `INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at) VALUES ` +
      `('${ATTACHMENT}', '${STORY}', NULL, '/nonexistent/eo-scenario/form.png', 'form.png', 'image/png', 4, 1, ${at(29)})`,
  ],
  settings: {},
  cli: {},
  steps: [{ do: "start" }, { do: "advance", ms: 1_000 }],
};

