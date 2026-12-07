import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, PROJECT, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** The repository the story works in: on this machine, at `$SCENARIO_HOME/shop`. */
const REPOSITORY = "01900000-0000-7000-8000-0000000000a3";

/**
 * A story that starts where the shipped Delivery pipeline starts, on its Worktree step (rust/W8.md
 * LF-3): the `create_worktree` builtin prepares the checkout of the branch the item names and
 * routes it on, the Index step skips with the repository index off, and the Implementer is
 * dispatched into that checkout, its work verified and the story moved to Review. The worktree
 * step was the one builtin a launch with no backend still asked Node's pack for, which escalated
 * every new item at its first step; `git-worktree-run-to-review` starts past it, on To Do.
 */
export const scenario: Scenario = {
  name: "worktree-step-to-review",
  description:
    "A story on the Worktree step of Delivery, in a git repository whose branch already holds a commit, has its checkout prepared by the create_worktree builtin, skips the index, is dispatched to the Implementer in that checkout, and moves to Review once its work is verified.",
  liftedFrom: ["packs/developer/builtins.test.ts", "packs/developer/workspace/dispatchWorkspace.test.ts", "supervisor/runSupervisor.test.ts"],
  start: START,
  seed: project.seed,
  sql: [
    ...project.sql,
    `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${REPOSITORY}', '${PROJECT}', 'git-worktree', ` +
      `'{"name":"shop","repoPath":"$SCENARIO_HOME/shop","baseBranch":"main"}', 0, ${START}, ${START})`,
    story(ITEM, "SC-1", "Rate limiting", "worktree"),
    `UPDATE items SET workspace_id = '${REPOSITORY}' WHERE id = '${ITEM}'`,
    `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${ITEM}', 'git', '{"branch":"eo/SC-1"}', ${START})`,
  ],
  settings: {},
  repositories: [{ name: "shop", branches: { "eo/SC-1": { "src/limit.ts": "export const LIMIT = 100;\n" } } }],
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.text("Looking at the branch."), claude.result(IMPLEMENTED)] }],
    },
  },
  steps: [
    { do: "start" },
    // The Worktree step, then Index, then To Do's dispatch, a tick each.
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 30000 },
    { do: "advance", ms: 30000 },
    { do: "release", cli: "claude#1", n: 3 },
  ],
};
