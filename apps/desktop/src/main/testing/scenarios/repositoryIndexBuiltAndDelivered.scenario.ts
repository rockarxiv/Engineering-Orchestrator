import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, ITEM, PROJECT, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** The repository the story works in: on this machine, at `$SCENARIO_HOME/shop`. */
const REPOSITORY = "01900000-0000-7000-8000-0000000000a3";

/**
 * A story's checkout indexed and the index handed to its agents (rust/W8.md P3b): Delivery's
 * Index step cuts the worktree and builds the index with the indexer in EO's cache (the fake,
 * `Scenario.indexer`), a person's Refresh brings it up to date under the item's claim, the
 * Implementer's run is started with the index's server beside `eo` and asks it where a name is
 * declared, the index is brought up to date at the handover, and the Reviewer's run is lent the
 * same server.
 */
export const scenario: Scenario = {
  name: "repository-index-built-and-delivered",
  description:
    "With the repository index switched on, a story on Delivery's Index step has its worktree cut and indexed and moves to the Implementer; a person refreshes the index; the Implementer's run is delivered the index's server, calls it, and hands over to a Reviewer delivered the same.",
  liftedFrom: ["packs/developer/repositoryIntelligence/indexStep.test.ts", "packs/developer/repositoryIntelligence/agentDelivery.test.ts", "packs/developer/repositoryIntelligence/handover.test.ts", "packs/developer/workspace/gitKind.test.ts", "ipc/repositoryIntelligenceCommands.test.ts"],
  start: START,
  seed: project.seed,
  sql: [
    ...project.sql,
    `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${REPOSITORY}', '${PROJECT}', 'git-worktree', ` +
      `'{"name":"shop","repoPath":"$SCENARIO_HOME/shop","baseBranch":"main"}', 0, ${START}, ${START})`,
    story(ITEM, "SC-1", "Rate limiting", "repository_index"),
    `UPDATE items SET workspace_id = '${REPOSITORY}' WHERE id = '${ITEM}'`,
    `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${ITEM}', 'git', '{"branch":"eo/SC-1"}', ${START})`,
  ],
  settings: { "repositoryIntelligence.enabled": true },
  repositories: [{ name: "shop", branches: { "eo/SC-1": { "src/limit.ts": "export const LIMIT = 100;\n" } } }],
  indexer: true,
  observe: ["repository_indexes"],
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.tool("repo", "symbols", { query: "LIMIT" }), claude.result(IMPLEMENTED)] },
        { lines: [claude.init(), claude.text("Reading the change.")] },
      ],
    },
  },
  steps: [
    // The Index step runs at the start, and the story moves to the Implementer's step.
    { do: "start" },
    // A person refreshes the index from Settings while nothing is working in the checkout.
    { do: "invoke", channel: "repositoryIntelligence:syncRepositoryIndex", payload: { id: "$latest:repository_indexes" } },
    // The Implementer is dispatched on a later tick.
    { do: "advance", ms: 30000 },
    { do: "release", cli: "claude#1", n: 3 },
    // The Reviewer is dispatched on a later tick.
    { do: "advance", ms: 30000 },
    { do: "release", cli: "claude#2", n: 2 },
  ],
};
