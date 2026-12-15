import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, PROJECT, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** The repository the story works in: on this machine, at `$SCENARIO_HOME/shop`. */
const REPOSITORY = "01900000-0000-7000-8000-0000000000a3";

/**
 * A story in a git repository run to Review (rust/W8.md P1a): the boot's stale sweep, then the
 * Implementer's checkout cut from the branch the item already names, lent to it with its fence,
 * the work verified against it, and the same checkout prepared again and lent to the Reviewer.
 */
export const scenario: Scenario = {
  name: "git-worktree-run-to-review",
  description:
    "A story whose branch already holds a commit is dispatched to the Implementer in a worktree of its repository; the run's result is verified against the branch and the item moves to Review, where the Reviewer is dispatched into the same worktree.",
  liftedFrom: ["packs/developer/workspace/dispatchWorkspace.test.ts", "packs/developer/workspace/gitKind.test.ts", "supervisor/runSupervisor.test.ts"],
  start: START,
  seed: project.seed,
  sql: [
    ...project.sql,
    `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${REPOSITORY}', '${PROJECT}', 'git-worktree', ` +
      `'{"name":"shop","repoPath":"$SCENARIO_HOME/shop","baseBranch":"main"}', 0, ${START}, ${START})`,
    story(ITEM, "SC-1", "Rate limiting"),
    `UPDATE items SET workspace_id = '${REPOSITORY}' WHERE id = '${ITEM}'`,
    `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${ITEM}', 'git', '{"branch":"eo/SC-1"}', ${START})`,
  ],
  settings: {},
  repositories: [{ name: "shop", branches: { "eo/SC-1": { "src/limit.ts": "export const LIMIT = 100;\n" } } }],
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.text("Looking at the branch."), claude.result(IMPLEMENTED)] }, { lines: [claude.init(), claude.text("Reading the change.")] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    // The Reviewer is dispatched on a later tick.
    { do: "advance", ms: 30000 },
    { do: "release", cli: "claude#2", n: 2 },
  ],
};
