import type { ForgeAnswer, Scenario } from "./format.js";
import { deliveryProject, ITEM, PROJECT, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** The repository the story works in: on this machine, at `$SCENARIO_HOME/shop`, with its `origin` beside it. */
const REPOSITORY = "01900000-0000-7000-8000-0000000000a3";

/** The pull request the stub forge opens, and the head commit its checks ran on. */
const PULL_REQUEST = "https://github.com/acme/shop/pull/7";
const SHA = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

const ok = (stdout: unknown): ForgeAnswer => ({ stdout: typeof stdout === "string" ? stdout : JSON.stringify(stdout) });

/** A check run on the head commit, as GitHub's REST API lists it. */
const checkRun = (status: string, conclusion: string | null) => ({
  id: 11,
  name: "test",
  head_sha: SHA,
  status,
  conclusion,
  html_url: "https://github.com/acme/shop/actions/runs/1/job/11",
});

/**
 * One check of the pull request, as `watchPullRequest.ts` asks GitHub: the pull request itself,
 * the signed-in account, its reviews, its line comments, its conversation, and the head commit's
 * check runs and statuses, each list one page.
 */
const looked = (state: string, run: ReturnType<typeof checkRun>): ForgeAnswer[] => [
  ok({ state, mergeable: "MERGEABLE", mergeStateStatus: "BLOCKED", reviewDecision: "REVIEW_REQUIRED", headRefOid: SHA }),
  ok({ login: "owner", id: 1, type: "User" }),
  ok([]),
  ok([]),
  ok([]),
  ok({ total_count: 1, check_runs: [run] }),
  ok({ state: "pending", sha: SHA, total_count: 0, statuses: [] }),
];

/**
 * A story's pull request opened and then watched until it merged (rust/W8.md P2b), through a stub
 * `gh` (`Scenario.forge`) whose every call is observed: Merge Request pushes the story's branch to
 * the repository's `origin` and opens the pull request, which is recorded and moves the story to
 * the watch; the watch's first look finds a check still running and keeps waiting, saying nothing;
 * five minutes on, its next look finds the pull request merged and the story goes to Done.
 */
export const scenario: Scenario = {
  name: "pull-request-opened-and-watched",
  description:
    "A story on Merge Request in a git repository that opens pull requests has its branch pushed and its pull request opened through the forge's CLI; the watch then checks the pull request, waits while a check runs, and moves the story to Done once the forge reports it merged.",
  liftedFrom: ["packs/developer/forge/openForItem.test.ts", "packs/developer/forge/watchPullRequest.test.ts", "packs/developer/builtins.test.ts", "supervisor/watches.test.ts"],
  start: START,
  seed: project.seed,
  sql: [
    ...project.sql,
    `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${REPOSITORY}', '${PROJECT}', 'git-worktree', ` +
      `'{"name":"shop","repoPath":"$SCENARIO_HOME/shop","baseBranch":"main","forgeOpenPr":true,"forgeKind":"github"}', 0, ${START}, ${START})`,
    story(ITEM, "SC-1", "Rate limiting", "merge_request"),
    `UPDATE items SET workspace_id = '${REPOSITORY}' WHERE id = '${ITEM}'`,
    `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${ITEM}', 'git', '{"branch":"eo/SC-1"}', ${START})`,
  ],
  settings: {},
  repositories: [{ name: "shop", branches: { "eo/SC-1": { "src/limit.ts": "export const LIMIT = 100;\n" } }, remote: true }],
  forge: {
    answers: [
      // Opening it: none open for the branch yet, created, and read back.
      ok("[]"),
      ok(`Creating pull request for eo/SC-1 into main in acme/shop\n\n${PULL_REQUEST}\n`),
      ok([{ url: PULL_REQUEST, state: "OPEN", author: { login: "owner" } }]),
      // The watch's first look: open, its one check still running.
      ...looked("OPEN", checkRun("in_progress", null)),
      // Its next: merged, the check passed.
      ...looked("MERGED", checkRun("completed", "success")),
    ],
  },
  cli: {},
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 30000 },
    { do: "advance", ms: 300000 },
    { do: "advance", ms: 300000 },
  ],
};
