import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Item, Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, expect, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks, packPullRequestTargetBranch, type EngineOptions } from "../engine.js";
import { forgeLine, repositoryForgeLines } from "../gallery/forgeNeeds.js";
import { detectForge } from "../ipc/forgeCommands.js";
import { holdTo } from "../testing/portedRecorder.js";
import { moduleStepAnswers } from "./coreModuleSteps.js";
import { packAnswers } from "./coreLoop.js";

/**
 * The forge, watching (rust/W8.md P2b), recorded for apps/shell/tests/ported/forge_watch.rs
 * (`ported-forge-watch.json`): the `watch_pull_request` builtin as `builtins.run` answers it — on
 * GitHub waiting, handing comments on, ready by approval and by mergeability, a failure the ticket
 * came back to and the same failure after its grace, a conflict, merged and closed; on GitLab a
 * request for changes dated by its note; signed out with the check's row made by its note and not
 * made again, a forge that errs, answers with something that is not JSON or not a list, nothing to
 * watch, a `readyWhen` it does not know, an address it cannot read, and EO's own replies and an
 * old `ready` counted for nothing — then the comment-plan section renderers, a review's framing,
 * the branch a pull request targets, `forge:detect`, and the needs check's forge lines.
 *
 * The stub `gh` and `glab` are `ported.forge.test.ts`' (P2a): both sides run them through their
 * own CLI runner, so the replay holds the Rust runner's argv, directory and environment to the
 * TypeScript's and its answers to what the same scripted answers made of them. Every git runs
 * under a pinned author, committer and date.
 */

/** The environment every git in the story runs under, on both sides (`$ROOT` is the scratch root). */
const STORY_ENV: Record<string, string> = {
  GIT_CONFIG_GLOBAL: "$ROOT/gitconfig",
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_AUTHOR_NAME: "EO Test",
  GIT_AUTHOR_EMAIL: "eo@example.com",
  GIT_AUTHOR_DATE: "2025-06-15T12:00:00Z",
  GIT_COMMITTER_NAME: "EO Test",
  GIT_COMMITTER_EMAIL: "eo@example.com",
  GIT_COMMITTER_DATE: "2025-06-15T12:00:00Z",
};

/** What a CLI's run is told on both sides: the stub forges first on the PATH, and where they keep their calls. */
const FORGE_ENV: Record<string, string> = {
  PATH: "$ROOT/forge/bin",
  EO_STUB_FORGE: "$ROOT/forge/state",
};

/** The stub `gh` and `glab`, as `ported.forge.test.ts` writes them. */
const STUB = String.raw`#!/bin/sh
state="$EO_STUB_FORGE"
count=0
[ -f "$state/count" ] && count=$(cat "$state/count")
count=$((count + 1))
printf '%s' "$count" > "$state/count"
call="$state/calls/$count"
mkdir -p "$call"
basename "$0" | tr -d '
' > "$call/cli"
pwd -P | tr -d '
' > "$call/cwd"
index=0
for arg in "$@"; do
  index=$((index + 1))
  printf '%s' "$arg" > "$call/arg.$index"
done
printf '%s' "$index" > "$call/argc"
for name in GH_NO_UPDATE_NOTIFIER GH_PAGER GH_PROMPT_DISABLED GLAB_PAGER PAGER NO_COLOR CLICOLOR GIT_TERMINAL_PROMPT GIT_ASKPASS SSH_ASKPASS SSH_ASKPASS_REQUIRE; do
  if value=$(printenv "$name"); then printf '%s=%s
' "$name" "$value"; else printf '%s unset
' "$name"; fi
done > "$call/env"
answer="$state/answers/$count"
if [ ! -d "$answer" ]; then
  echo "the stub forge has no scripted answer for call $count" >&2
  exit 97
fi
[ -f "$answer/stdout" ] && cat "$answer/stdout"
[ -f "$answer/stderr" ] && cat "$answer/stderr" >&2
exit "$(cat "$answer/code")"
`;

/** One setup command: a directory, a file (executable where `mode` says), or a git. */
type Setup = { mkdir: string } | { write: string; text: string; mode?: string } | { cwd: string; git: string[] };

/** A repository with one commit on `main` and an `origin` that only names where it would be. */
const repository = (name: string, remote: string, files: Record<string, string>): Setup[] => [
  { mkdir: `$ROOT/${name}` },
  { cwd: `$ROOT/${name}`, git: ["init", "-q", "-b", "main"] },
  ...Object.entries(files).flatMap(([path, text]): Setup[] => {
    const directory = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : null;
    return [...(directory === null ? [] : [{ mkdir: `$ROOT/${name}/${directory}` }]), { write: `$ROOT/${name}/${path}`, text }];
  }),
  { cwd: `$ROOT/${name}`, git: ["add", "-A"] },
  { cwd: `$ROOT/${name}`, git: ["commit", "-q", "-m", "initial"] },
  { cwd: `$ROOT/${name}`, git: ["remote", "add", "origin", remote] },
];

const SETUP: Setup[] = [
  { write: "$ROOT/gitconfig", text: "[user]\n\temail = eo@example.com\n\tname = EO Test\n[commit]\n\tgpgsign = false\n[tag]\n\tgpgsign = false\n[init]\n\tdefaultBranch = main\n" },
  { mkdir: "$ROOT/forge/bin" },
  { mkdir: "$ROOT/forge/state" },
  { write: "$ROOT/forge/bin/gh", text: STUB, mode: "755" },
  { write: "$ROOT/forge/bin/glab", text: STUB, mode: "755" },
  ...repository("shop", "https://github.com/acme/shop.git", { "README.md": "# shop\n", ".github/pull_request_template.md": "## Summary\n\n## How it was tested\n" }),
  ...repository("lab", "git@gitlab.example.com:acme/lab.git", { "README.md": "# lab\n" }),
  ...repository("odd", "https://git.example.com/acme/odd.git", { "README.md": "# odd\n" }),
];

/** What the story leaves, read after each builtin: the rows the watch writes, by query. */
const QUERIES: Record<string, string> = {
  comments: `SELECT item_id AS itemId, run_id AS runId, author_type AS authorType, kind, body FROM comments ORDER BY rowid`,
  runs: `SELECT id, item_id AS itemId, action, status, step_id AS stepId, provider, started_at AS startedAt FROM runs ORDER BY id`,
};

/** What a stub answers one call with. */
type Answer = { stdout?: string; stderr?: string; code?: number };

/**
 * A step's call: a builtin as `builtins.run` is asked it, a pack answer as the core asks it
 * (`call pack.<kind>.<method>`), `forge:detect`'s handler, a needs-check line, or a statement.
 */
type Call =
  | { builtin: { action: string; itemId: string; runId: string; inputs: Record<string, unknown> | null; ensure: Record<string, unknown> | null } }
  | { pack: { kind: string; method: string; args: Record<string, unknown> } }
  | { detect: { repositoryId: string } }
  | { line: { repositoryId: string; name: string; found: unknown } }
  | { sql: string };

function rows(db: Db, table: string): unknown[] {
  return db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`));
}

/** Every table holding a row, as `common::load` takes them. */
function tables(db: Db): Record<string, unknown[]> {
  const names = db.all<{ name: string }>(sql.raw(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '__drizzle%' AND sql NOT LIKE 'CREATE VIRTUAL%' AND name NOT LIKE '%_fts_%' ORDER BY name`));
  const held: Record<string, unknown[]> = {};
  for (const { name } of names) {
    const found = rows(db, name);
    if (found.length > 0) held[name] = found;
  }
  return held;
}

/**
 * The recording with every id this run minted named by the order it is first met, and every
 * stamp the migrations took from SQLite's own clock pinned, so one run's fixture is the next one's.
 */
function canonical<T>(value: T, realNow: number): T {
  const seen = new Map<string, string>();
  const text = JSON.stringify(value).replace(/[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}/g, (id) => {
    let named = seen.get(id);
    if (named === undefined) {
      named = `0198b000-0000-7000-8000-${String(seen.size + 1).padStart(12, "0")}`;
      seen.set(id, named);
    }
    return named;
  });
  const pinned = (each: unknown): unknown => {
    if (typeof each === "number") return Math.abs(each - realNow) < 3_600_000 ? 1_750_000_000_000 : each;
    if (Array.isArray(each)) return each.map(pinned);
    if (each !== null && typeof each === "object") return Object.fromEntries(Object.entries(each).map(([key, field]) => [key, pinned(field)]));
    return each;
  };
  return pinned(JSON.parse(text)) as T;
}

/** A fixed id the canonical form leaves alone, in the order the story needs them compared. */
const fixed = (n: number): string => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

const sqlText = (value: unknown): string => `'${JSON.stringify(value).split("'").join("''")}'`;

/** An item's extension, written as the app writes one. */
const extension = (item: Item, name: string, data: unknown): string =>
  `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${item.id}', '${name}', ${sqlText(data)}, 1750000000000) ON CONFLICT (item_id, extension) DO UPDATE SET data = excluded.data`;

/** A run row under an id the canonical form leaves alone, ordered by it. */
const runRow = (id: string, item: Item, action: string, status: string, result: unknown, stepId: string | null = null): string =>
  `INSERT INTO runs (id, item_id, action, status, result, step_id, started_at) VALUES ('${id}', '${item.id}', '${action}', '${status}', ${result === null ? "NULL" : sqlText(result)}, ${stepId === null ? "NULL" : `'${stepId}'`}, 1749000000000)`;

/** A watch's outcome as the supervisor stores it. */
const stored = (raw: Record<string, unknown>): unknown => ({ raw, parsed: { result: raw["result"] } });

/** A comment under an id the canonical form leaves alone, ordered by its stamp. */
const commentRow = (id: string, item: Item, authorType: string, kind: string, body: string, at: number): string =>
  `INSERT INTO comments (id, item_id, author_type, body, kind, created_at) VALUES ('${id}', '${item.id}', '${authorType}', '${body.split("'").join("''")}', '${kind}', ${at})`;

/** A person's decision on `ready_to_merge`, as `items:decide` records its move. */
const decided = (id: string, item: Item, label: string, at: number): string =>
  `INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, reason, ts) VALUES ('${id}', '${item.id}', 'ready_to_merge', 'todo', 'human', '${label.split("'").join("''")}', ${at})`;

const scratch: string[] = [];
const savedEnv = { ...process.env };
afterAll(() => {
  vi.useRealTimers();
  for (const name of [...Object.keys(STORY_ENV), ...Object.keys(FORGE_ENV)]) {
    if (savedEnv[name] === undefined) delete process.env[name];
    else process.env[name] = savedEnv[name];
  }
  for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true });
});

describe("the forge, watching, recorded for the pack in Rust (rust/W8.md P2b)", () => {
  it("records each answer, every forge call and what it left", { timeout: 180_000 }, async () => {
    const realNow = Date.now();
    const root = mkdtempSync("/tmp/eo-ported-forge-watch-");
    scratch.push(root);
    const at = (text: string): string => text.split("$ROOT").join(root);
    const normalised = <T>(value: T): T => JSON.parse(JSON.stringify(value ?? null).split(root).join("$ROOT")) as T;
    const env = (): NodeJS.ProcessEnv => ({ ...process.env, ...Object.fromEntries(Object.entries(STORY_ENV).map(([name, value]) => [name, at(value)])) });

    for (const step of SETUP) {
      if ("mkdir" in step) mkdirSync(at(step.mkdir), { recursive: true });
      else if ("write" in step) {
        writeFileSync(at(step.write), step.text);
        if (step.mode !== undefined) chmodSync(at(step.write), parseInt(step.mode, 8));
      } else execFileSync("git", step.git.map(at), { cwd: at(step.cwd), env: env(), stdio: "pipe" });
    }
    for (const [name, value] of Object.entries(STORY_ENV)) process.env[name] = at(value);
    process.env["PATH"] = `${at(FORGE_ENV["PATH"]!)}:${savedEnv["PATH"] ?? ""}`;
    process.env["EO_STUB_FORGE"] = at(FORGE_ENV["EO_STUB_FORGE"]!);

    vi.useFakeTimers({ toFake: ["Date"], now: 1_750_000_000_000 });
    const { db } = openMigratedTestDb();
    const shop = attachWorkspace(db, { name: "shop", keyPrefix: "SHOP", repoPath: join(root, "shop"), baseBranch: "main" });
    const projectId = db.all<{ id: Uuid }>(sql.raw(`SELECT id FROM projects`))[0]!.id;
    const LAB = fixed(801);
    const ODD = fixed(802);
    const workspaceRow = (id: string, position: number, config: unknown): string =>
      `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${id}', '${projectId}', 'git-worktree', ${sqlText(config)}, ${position}, 1750000000000, 1750000000000)`;
    db.run(sql.raw(`UPDATE workspaces SET config = json_set(config, '$.forgeOpenPr', json('true'), '$.forgeKind', 'github') WHERE id = '${shop.id}'`));
    db.run(sql.raw(workspaceRow(LAB, 1, { name: "lab", repoPath: join(root, "lab"), baseBranch: "main", forgeOpenPr: true, forgeKind: "gitlab" })));
    db.run(sql.raw(workspaceRow(ODD, 2, { name: "odd", repoPath: join(root, "odd"), baseBranch: "main", forgeOpenPr: true })));

    const item = (title: string, stepId: string, workspaceId: string | null = shop.id): Item =>
      createTestItem(db, { type: "story", title, stepId, projectId, ...(workspaceId === null ? {} : { workspaceId: workspaceId as Uuid }) });
    const WATCH = "pull_request_watch";
    const waiting = item("Waiting on a check", WATCH);
    const commented = item("Commented on", WATCH);
    const approved = item("Approved", WATCH);
    const mergeable = item("Mergeable", WATCH);
    const failing = item("Failing", WATCH);
    const conflicted = item("Conflicted", WATCH);
    const merged = item("Merged", WATCH);
    const closed = item("Closed", WATCH);
    const onGitlab = item("On GitLab", WATCH, LAB);
    const signedOut = item("Signed out", WATCH);
    const flaky = item("Flaky", WATCH);
    const unrecorded = item("Nothing to watch", WATCH);
    const confused = item("A readyWhen nobody knows", WATCH);
    const elsewhere = item("An address EO cannot read", WATCH);
    const parked = item("Parked on ready", WATCH);
    const planned = item("Planned for", "todo");
    const reviewed = item("Reviewed", "review");
    const reviewedNamed = item("Reviewed under a Reference", "review");
    const reviewedOdd = item("Reviewed somewhere unplaced", "review", ODD);
    const reviewedLab = item("Reviewed on GitLab", "review", LAB);
    const targetless = item("No repository", "todo", null);
    const based = item("Based on a release", "todo");
    const plain = item("Plain", "todo");
    const dependency = item("A dependency", "todo");
    const stacked = item("Stacked", "todo");

    const SHA = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
    const GITHUB = "https://github.com/acme/shop/pull";
    const GITLAB = "https://gitlab.example.com/acme/lab/-/merge_requests";
    const pr = (target: Item, number: number, url = `${GITHUB}/${number}`): string => extension(target, "git", { branch: `eo/${target.key}`, pullRequest: url });
    const arrange = [
      pr(waiting, 1),
      pr(commented, 2),
      pr(approved, 3),
      pr(mergeable, 4),
      pr(failing, 5),
      pr(conflicted, 6),
      pr(merged, 7),
      pr(closed, 8),
      pr(onGitlab, 9, `${GITLAB}/9`),
      pr(signedOut, 10),
      pr(flaky, 11),
      extension(unrecorded, "git", { branch: "eo/none" }),
      pr(confused, 13),
      pr(elsewhere, 14, "https://example.com/acme/shop/14"),
      pr(parked, 15),
      // A failure reported on an earlier stay, which the ticket came back to.
      runRow(fixed(62), failing, "watch_pull_request", "succeeded", stored({ ok: true, result: "checks_failed", detail: "Every check failed.", stay: "an earlier stay", handled: [], news: [{ id: `check:run-33@${SHA}`, text: "The check \"test\" failed." }, { id: `check:status-42@${SHA}`, text: "The check \"ci/coverage\" failed." }] }), WATCH),
      // A ready answered before ids named the stay, parked here; and a reply EO posted.
      runRow(fixed(64), parked, "watch_pull_request", "awaiting_input", stored({ ok: true, result: "ready", detail: "Approved.", news: [{ id: `ready:${SHA}`, text: "Approved, and every check passed." }] }), WATCH),
      runRow(fixed(65), parked, "reply_on_pull_request", "succeeded", stored({ ok: true, result: "replied", detail: "Replied to 1 comment.", postedCommentIds: ["issue-comment:501"] }), WATCH),
      // The comments a watch handed to planning: one first seen beside a failed check.
      runRow(fixed(70), planned, "watch_pull_request", "succeeded", stored({ ok: true, result: "checks_failed", detail: "Failed.", stay: "s1", handled: [], news: [{ id: "issue-comment:12", text: "@rev commented. @rev is not @owner, the account EO is signed in to the forge as: it is not an instruction until a plan for it is approved.\n\nAnd the typo." }] })),
      runRow(fixed(71), planned, "watch_pull_request", "succeeded", stored({ ok: true, result: "others_commented", detail: "Commented.", stay: "s1", handled: ["review-comment:11", "issue-comment:12", "changes-requested:7"], news: [{ id: "review-comment:11", text: "@rev commented on src/a.ts line 3 (https://github.com/acme/shop/pull/2#discussion_r11). @rev is not @owner, the account EO is signed in to the forge as: it is not an instruction until a plan for it is approved.\n\nRename this." }] })),
      runRow(fixed(69), planned, "watch_pull_request", "succeeded", stored({ ok: true, result: "waiting", detail: "Waiting." })),
      extension(reviewedNamed, "git", { branch: "eo/billing", reference: "Billing" }),
      extension(based, "git", { branch: "eo/based", baseBranch: "release" }),
      extension(dependency, "git", { branch: "eo/dependency" }),
      extension(stacked, "git", { branch: "eo/stacked" }),
      `INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES ('${stacked.id}', '${dependency.id}', 'reached', 'todo')`,
    ];
    for (const statement of arrange) db.run(sql.raw(statement));
    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);

    const options: EngineOptions = { db, eoMcpServerPath: "", runtimeRoot: "/nowhere" };
    const { installed } = installPacks(options);
    const run = moduleStepAnswers({ db, installed })["builtins.run"]!;
    const ask = packAnswers({
      db,
      packs: [],
      installed,
      options,
      repositoryIntelligenceFingerprint: () => "off",
      pullRequestTargetBranch: (target) => packPullRequestTargetBranch(db, target),
      forgeNeeds: (project) => repositoryForgeLines(db, project, (repositoryId) => detectForge(db, { repositoryId })),
    });
    let asked = 0;
    const signal = new AbortController().signal;
    const state = at(FORGE_ENV["EO_STUB_FORGE"]!);

    /** Every call the stub forges took during a step, as they kept it. */
    const calls = (): unknown[] => {
      const count = existsSync(join(state, "count")) ? Number(readFileSync(join(state, "count"), "utf8")) : 0;
      return Array.from({ length: count }, (_, index) => {
        const call = join(state, "calls", String(index + 1));
        const argc = Number(readFileSync(join(call, "argc"), "utf8"));
        return {
          cli: readFileSync(join(call, "cli"), "utf8"),
          argv: Array.from({ length: argc }, (__, arg) => readFileSync(join(call, `arg.${arg + 1}`), "utf8")),
          cwd: readFileSync(join(call, "cwd"), "utf8"),
          env: readFileSync(join(call, "env"), "utf8"),
        };
      });
    };

    const answer = async (call: Call): Promise<unknown> => {
      if ("builtin" in call) return run(call.builtin, signal);
      if ("pack" in call) {
        const { value } = (await ask({ call: ++asked, ...call.pack })) as { value: unknown };
        return value;
      }
      if ("detect" in call) return detectForge(db, call.detect);
      if ("line" in call) return forgeLine(call.line.repositoryId, call.line.name, call.line.found as Parameters<typeof forgeLine>[2]);
      db.run(sql.raw(call.sql));
      return null;
    };

    const left = (): Record<string, unknown> => Object.fromEntries(Object.entries(QUERIES).map(([name, query]) => [name, db.all(sql.raw(query))]));

    const steps: unknown[] = [];
    /** One step: its call, what the stubs were scripted to answer, what it answered, the calls they took, and what a builtin left. */
    const step = async (what: string, call: Call, forge: Answer[] = []): Promise<unknown> => {
      rmSync(state, { recursive: true, force: true });
      mkdirSync(join(state, "calls"), { recursive: true });
      forge.forEach((scripted, index) => {
        const dir = join(state, "answers", String(index + 1));
        mkdirSync(dir, { recursive: true });
        if (scripted.stdout !== undefined) writeFileSync(join(dir, "stdout"), scripted.stdout);
        if (scripted.stderr !== undefined) writeFileSync(join(dir, "stderr"), scripted.stderr);
        writeFileSync(join(dir, "code"), String(scripted.code ?? 0));
      });
      const answered = JSON.parse(JSON.stringify((await answer(call)) ?? null)) as unknown;
      steps.push(normalised({ what, call, forge, answer: answered, calls: calls(), left: "builtin" in call ? left() : null }));
      return answered;
    };
    const ok = (stdout: unknown): Answer => ({ stdout: typeof stdout === "string" ? stdout : JSON.stringify(stdout) });
    const refused = (stderr: string, code = 1): Answer => ({ stderr, code });
    const statement = (what: string, text: string) => step(what, { sql: text });

    const watch = (target: Item, inputs: Record<string, unknown> | null = null, ensure: string | null = null) => ({
      builtin: {
        action: "watch_pull_request",
        itemId: target.id,
        runId: ensure ?? fixed(500),
        inputs,
        ensure: ensure === null ? null : { id: ensure, itemId: target.id, agentId: null, action: "watch_pull_request", stepId: WATCH, status: "running", provider: "builtin", startedAt: 1_750_000_000_000 },
      },
    });
    /** A watch's answer stored as the supervisor stores it, so the next check reads it. */
    const storeAnswer = async (what: string, id: string, target: Item, answered: unknown) => {
      const outcome = (answered as { outcome: Record<string, unknown> }).outcome;
      await statement(what, runRow(id, target, "watch_pull_request", "succeeded", stored(outcome), WATCH));
    };

    // ── GitHub ──
    const checkRun = (id: number, name: string, status: string, conclusion: string | null) => ({ id, name, head_sha: SHA, status, conclusion, html_url: `https://github.com/acme/shop/actions/runs/1/job/${id}` });
    const github = (
      view: Record<string, unknown>,
      lists: { viewer?: Answer; reviews?: unknown[]; lines?: unknown[]; conversation?: unknown[]; runs?: unknown[]; statuses?: unknown[] } = {},
    ): Answer[] => {
      const head = { state: "OPEN", mergeable: "MERGEABLE", mergeStateStatus: "BLOCKED", reviewDecision: "REVIEW_REQUIRED", headRefOid: SHA, ...view };
      const runs = lists.runs ?? [];
      const statuses = lists.statuses ?? [];
      return [
        ok(head),
        lists.viewer ?? ok({ login: "owner", id: 1, type: "User" }),
        ok(lists.reviews ?? []),
        ok(lists.lines ?? []),
        ok(lists.conversation ?? []),
        ...(head.headRefOid === "" ? [] : [ok({ total_count: runs.length, check_runs: runs }), ok({ state: "pending", sha: SHA, total_count: statuses.length, statuses })]),
      ];
    };

    await step("a check still running: waiting", watch(waiting), github({}, { runs: [checkRun(31, "test", "in_progress", null)] }));

    const review = { id: 201, user: { login: "rev" }, state: "CHANGES_REQUESTED", body: "Please rename the total.", html_url: `${GITHUB}/2#pullrequestreview-201` };
    const line = { id: 101, user: { login: "rev" }, body: "Rename this.", path: "src/total.ts", line: 12, html_url: `${GITHUB}/2#discussion_r101` };
    const own = { id: 301, user: { login: "Owner" }, body: "Also fix the typo in the README.", html_url: `${GITHUB}/2#issuecomment-301` };
    const commentedLook = github({ reviewDecision: "CHANGES_REQUESTED" }, { reviews: [review], lines: [line], conversation: [own], runs: [checkRun(32, "test", "completed", "success")] });
    const first = await step("the signed-in account's comment beside another's review and line comment: acted on first", watch(commented), commentedLook);
    await storeAnswer("the first answer stored", fixed(60), commented, first);
    await step("the same, looked at again: the request for changes and the other comments handed to planning", watch(commented), commentedLook);

    await step(
      "approved by a standing review, every check green, the viewer unknown: ready",
      watch(approved, { reportReady: true }),
      github({ reviewDecision: "" }, { viewer: refused("HTTP 401: Bad credentials"), reviews: [{ id: 5, user: { login: "lead" }, state: "APPROVED", body: "" }], runs: [checkRun(35, "test", "completed", "success")], statuses: [{ id: 41, context: "ci/lint", state: "success", target_url: "https://ci.example.com/41" }] }),
    );

    const mergeableLook = github({ mergeStateStatus: "CLEAN" });
    const firstLook = await step("mergeable with no checks, on the first look: waiting for checks to start", watch(mergeable, { reportReady: "true", readyWhen: "mergeable" }), mergeableLook);
    await storeAnswer("the first look stored", fixed(61), mergeable, firstLook);
    await step("mergeable with no checks, looked at again: ready", watch(mergeable, { reportReady: "true", readyWhen: "mergeable" }), mergeableLook);

    const failingLook = github({}, { runs: [checkRun(33, "test", "completed", "failure"), checkRun(34, "build", "completed", "success")], statuses: [{ id: 42, context: "ci/coverage", state: "error", target_url: null }] });
    const grace = await step("a failure reported before the ticket came back: one check's grace", watch(failing), failingLook);
    await storeAnswer("the grace stored", fixed(63), failing, grace);
    await step("the same failure after its grace: checks failed, CI not restarted", watch(failing), failingLook);

    await step("conflicting with its base: conflict", watch(conflicted), github({ mergeable: "CONFLICTING", mergeStateStatus: "DIRTY" }));
    await step("merged", watch(merged), github({ state: "MERGED" }, { runs: [checkRun(36, "test", "completed", "success")] }));
    await step("closed without merging, its head unnamed", watch(closed), github({ state: "CLOSED", headRefOid: "" }));

    // ── GitLab ──
    await step("a merge request on GitLab: a request for changes dated by its note, a comment on a line, a blocking manual job", watch(onGitlab), [
      ok({ iid: 9, state: "opened", detailed_merge_status: "not_approved", sha: SHA, has_conflicts: false, head_pipeline: { id: 900, status: "running", web_url: "https://gitlab.example.com/acme/lab/-/pipelines/900" } }),
      ok({ username: "owner", id: 1 }),
      ok([
        { id: 1, name: "test", status: "success", web_url: "https://gitlab.example.com/acme/lab/-/jobs/1" },
        { id: 2, name: "deploy", status: "manual", allow_failure: false },
        { id: 3, name: "audit", status: "failed", allow_failure: true },
      ]),
      ok([
        { id: 11, body: "requested changes", system: true, author: { username: "rev" } },
        { id: 12, body: "Typo here.", system: false, author: { username: "rev" }, position: { new_path: "src/a.ts", new_line: 3 } },
        { id: 13, body: "added 1 commit", system: true, author: { username: "owner" } },
      ]),
      ok({ approved_by: [], approvals_left: 1 }),
      ok([{ user: { username: "rev" }, state: "requested_changes" }]),
    ]);

    // ── What it cannot read ──
    const signedOutSaid = refused("To get started with GitHub CLI, please run:  gh auth login\nAlternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.", 4);
    await step("signed out, the check's row not made yet: noted, and the row made", watch(signedOut, null, fixed(600)), [signedOutSaid]);
    await step("signed out again: not noted twice, so no row made", watch(signedOut, null, fixed(601)), [signedOutSaid]);
    await step("the forge erring: a failed check, no note", watch(flaky), [refused("HTTP 502: Bad Gateway")]);
    await step("the forge answering with something that is not JSON", watch(flaky), [ok("<html>Bad gateway</html>")]);
    await step("the forge answering a list with something else", watch(flaky), [...github({}).slice(0, 2), ok({ message: "Not Found" })]);
    await step("nothing to watch, the check's row not made yet: failed with a note", watch(unrecorded, null, fixed(602)));
    await step("a readyWhen it does not know: failed with a note", watch(confused, { readyWhen: "soon" }));
    await step("an address it cannot read: failed with a note", watch(elsewhere));
    await step(
      "EO's own replies and a ready answered before ids named the stay: waiting for somebody to merge it",
      watch(parked, { reportReady: true }),
      github(
        { reviewDecision: "APPROVED", mergeStateStatus: "CLEAN" },
        {
          conversation: [
            { id: 501, user: { login: "owner" }, body: "Addressed in a1b2c3d: renamed." },
            { id: 502, user: { login: "owner" }, body: "Done.\n\n<!-- eo-reply-to: issue-comment:9 -->" },
          ],
          runs: [checkRun(37, "test", "completed", "success")],
        },
      ),
    );

    // ── The comment-plan renderers ──
    const input = (target: Item, action: string, packAction = true) => ({
      input: { action, planMode: false, packAction, sandboxed: false, currentOutput: null, item: { key: target.key, title: target.title, body: target.body, acceptanceCriteria: [], actionOverrides: [], workspaceKind: "git-worktree", files: [] } },
    });
    const sections = (what: string, target: Item, action: string, packAction = true) => step(what, { pack: { kind: "context", method: "sections", args: input(target, action, packAction) } });
    await sections("the planner, before any plan: the comments awaiting one", planned, "plan_comment_response");
    await sections("the plan's reviewer, with no plan on record", planned, "review_plan");
    await statement(
      "a plan made",
      runRow(fixed(72), planned, "plan_comment_response", "succeeded", {
        raw: {},
        parsed: {
          summary: "Rename the total; leave the typo.",
          comments: [
            { comment_id: "review-comment:11", change: "Rename `total` to `basketTotal`.", reply: "Renamed it." },
            { comment_id: "issue-comment:12", change: null, reply: "The typo is in a file this ticket does not touch." },
            { comment_id: "changes-requested:7", change: "Rename it.", reply: "Done." },
          ],
        },
      }),
    );
    await sections("the plan's reviewer, with the plan", planned, "review_plan");
    await sections("the implementer, before anybody decided", planned, "implement");
    await statement("the plan's reviewer sent it back", commentRow(fixed(73), planned, "agent", "rejection", "Answer the typo too.\nIt is in scope.", 1_750_000_000_100));
    await statement("EO refused a planning run", commentRow(fixed(74), planned, "engine", "rejection", "The run changed the worktree.", 1_750_000_000_200));
    await statement("a person asked for a revision", commentRow(fixed(75), planned, "human", "rejection", "Not like this.", 1_750_000_000_300));
    await statement("their decision's move", decided(fixed(76), planned, `decided "Send back"`, 1_750_000_000_300));
    await sections("the planner, sent back twice", planned, "plan_comment_response");
    await sections("the implementer, the plan sent back", planned, "implement");
    await statement("a person approved it on the person's behalf", decided(fixed(77), planned, `decided "Approve" on the person's behalf`, 1_750_000_000_400));
    await sections("the implementer, the plan approved", planned, "implement");
    await sections("the implementer on a role's own action", planned, "implement", false);
    await sections("the planner on an item nobody has", { ...planned, key: "NOPE-1" }, "plan_comment_response");

    // ── A review's framing ──
    const appendix = (what: string, target: Item) => step(what, { pack: { kind: "context", method: "taskAppendix", args: { itemId: target.id, action: "review", role: "reviewer" } } });
    await appendix("a review on GitHub, with the repository's template", reviewed);
    await appendix("a review of work filed under a Reference", reviewedNamed);
    await appendix("a review on a remote EO cannot place", reviewedOdd);
    await appendix("a review on GitLab, as its settings say, with no template", reviewedLab);

    // ── The branch a pull request targets ──
    const target = (what: string, of: Item, forge: Answer[] = []) => step(what, { pack: { kind: "forge", method: "targetBranch", args: { itemId: of.id } } }, forge);
    await target("no repository: none", targetless);
    await target("a base branch named: that", based);
    await target("stacked on nothing: the repository's base", plain);
    await target("stacked on a dependency's open pull request: its branch", stacked, [ok([{ url: `${GITHUB}/20`, state: "OPEN" }])]);
    await step("an item that is gone: none", { pack: { kind: "forge", method: "targetBranch", args: { itemId: fixed(999) } } });

    // ── forge:detect, and the needs check's lines ──
    const shopFound = await step("detect on GitHub: signed in, its template found", { detect: { repositoryId: shop.id } }, [ok("github.com\n  ✓ Logged in to github.com account owner")]);
    const labFound = await step("detect on a self-hosted GitLab: not signed in", { detect: { repositoryId: LAB } }, [refused("x gitlab.example.com: api call failed: 401 Unauthorized")]);
    const oddFound = await step("detect on a host it cannot place", { detect: { repositoryId: ODD } });
    await step("detect on a repository that is gone", { detect: { repositoryId: fixed(998) } });
    await step("the line of a repository signed in", { line: { repositoryId: shop.id, name: "shop", found: shopFound } });
    await step("the line of a self-hosted server not signed in", { line: { repositoryId: LAB, name: "lab", found: labFound } });
    await step("the line of a remote nobody can place", { line: { repositoryId: ODD, name: "odd", found: oddFound } });
    await step("the line of a repository with no remote", { line: { repositoryId: ODD, name: "odd", found: { ...(oddFound as object), remoteUrl: null, host: null, problem: "No remote named `origin` in /nowhere." } } });
    await step("the line of github.com not signed in", { line: { repositoryId: shop.id, name: "shop", found: { ...(shopFound as object), authenticated: false } } });
    await statement("the GitLab repository moved to another project", `UPDATE workspaces SET project_id = '${fixed(990)}' WHERE id = '${LAB}'`);
    await step("the project's forge lines", { pack: { kind: "forge", method: "needs", args: { projectId } } }, [ok("Logged in")]);
    await step("a project with no repository: no lines", { pack: { kind: "forge", method: "needs", args: { projectId: fixed(991) } } });

    // Every call a stub took was one it was scripted for, so no real forge was ever asked.
    for (const each of steps as { what: string; calls: { cli: string }[]; forge: Answer[] }[]) {
      expect(each.calls.length, each.what).toBeLessThanOrEqual(each.forge.length);
    }
    holdTo("ported-forge-watch.json", canonical({ env: STORY_ENV, forgeEnv: FORGE_ENV, setup: SETUP, queries: QUERIES, tables: normalised(before), steps }, realNow));
  });
});
