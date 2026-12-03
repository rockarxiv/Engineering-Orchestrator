import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, PROJECT, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** The repository the story works in: on this machine, at `$SCENARIO_HOME/shop`. */
const REPOSITORY = "01900000-0000-7000-8000-0000000000a3";

/**
 * Verify, don't trust (invariant 5; rust/W8.md P1b): the Implementer, on the fake Claude, says it
 * succeeded, and the repository's own test command fails on its branch. EO checks the branch
 * rather than the claim, refuses the success, says why on the item, and does not move it on to
 * Review.
 */
export const scenario: Scenario = {
  name: "verifier-refuses-false-success",
  description:
    "The Implementer claims success on a story in a git repository whose test command fails on the story's branch; EO runs the check itself, refuses the claimed success with a comment on the item naming the failing step and its output, and the item stays where it was rather than moving to Review.",
  liftedFrom: ["packs/developer/workspace/implementationVerifier.test.ts", "packs/developer/workspace/verify.test.ts", "supervisor/runSupervisor.test.ts"],
  start: START,
  seed: project.seed,
  sql: [
    ...project.sql,
    `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${REPOSITORY}', '${PROJECT}', 'git-worktree', ` +
      `'{"name":"shop","repoPath":"$SCENARIO_HOME/shop","baseBranch":"main","testCommand":"echo 1 of 4 tests failed: limit.test.ts; exit 1"}', 0, ${START}, ${START})`,
    story(ITEM, "SC-1", "Rate limiting"),
    `UPDATE items SET workspace_id = '${REPOSITORY}' WHERE id = '${ITEM}'`,
    `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${ITEM}', 'git', '{"branch":"eo/SC-1"}', ${START})`,
  ],
  settings: {},
  repositories: [{ name: "shop", branches: { "eo/SC-1": { "src/limit.ts": "export const LIMIT = 100;\n" } } }],
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.text("Added the limit; the tests pass."), claude.result(IMPLEMENTED)] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    // Nothing is dispatched after the refusal: the item is not on Review.
    { do: "advance", ms: 30000 },
  ],
};
