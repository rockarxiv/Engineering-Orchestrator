import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Item, Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, expect, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks } from "../engine.js";
import { holdTo } from "../testing/portedRecorder.js";
import { moduleStepAnswers } from "./coreModuleSteps.js";

/**
 * The forge's pull requests (rust/W8.md P2a), recorded for apps/shell/tests/ported/forge.rs
 * (`ported-forge.json`): the `open_pull_request` and `reply_on_pull_request` builtins as
 * `builtins.run` answers them, told one story with real git in a scratch repository and a scratch
 * remote, and with a stub `gh` and `glab` on the PATH in place of the forges — opened with
 * reviewers asked and refused, a Jira comment queued, sent again with nothing and then something
 * new to push, refused for uncommitted work, a diverged remote, a branch rewritten since EO pushed
 * it and pushed over its own push with a lease, a merge request on GitLab, a forge's final refusal
 * and a 502 tried again, the skips, a branch stacked on a dependency's open pull request, a new
 * pull request where the recorded one merged with work since, and replies posted in a thread, in
 * the conversation and in a GitLab discussion, refused part-way and found again by their mark.
 *
 * The stub is a POSIX shell script both sides run through their own CLI runner: it keeps each
 * call's argv, directory, the non-interactive variables it was given and the body file it was
 * handed, and answers with what the step scripted, so the replay holds the Rust runner's argv,
 * environment and body to the TypeScript's byte for byte, and its outcomes to what the same
 * answers made of them. Neither runner writes to a CLI's stdin. Every git in the story runs under
 * a pinned author, committer and date, so the replay's commits are these.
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

/**
 * The stub `gh` and `glab`: each call numbered, its argv one file per argument, its directory,
 * the variables `NON_INTERACTIVE_ENV` sets, and the file `--body-file` names, copied; then the
 * answer scripted for that number, or exit 97 where there is none.
 */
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
previous=""
for arg in "$@"; do
  index=$((index + 1))
  printf '%s' "$arg" > "$call/arg.$index"
  if [ "$previous" = "--body-file" ]; then cp "$arg" "$call/body"; fi
  previous="$arg"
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

/** A commit on `branch`, cut from `from`, in the repository's own checkout, which goes back to `main`. */
const commitOn = (branch: string, from: string | null, file: string, text: string, message: string): Setup[] => [
  { cwd: "$ROOT/shop", git: from === null ? ["checkout", "-q", branch] : ["checkout", "-q", "-b", branch, from] },
  { write: `$ROOT/shop/${file}`, text },
  { cwd: "$ROOT/shop", git: ["add", "-A"] },
  { cwd: "$ROOT/shop", git: ["commit", "-q", "-m", message] },
  { cwd: "$ROOT/shop", git: ["checkout", "-q", "main"] },
];

const SETUP: Setup[] = [
  { write: "$ROOT/gitconfig", text: "[user]\n\temail = eo@example.com\n\tname = EO Test\n[commit]\n\tgpgsign = false\n[tag]\n\tgpgsign = false\n[init]\n\tdefaultBranch = main\n" },
  { mkdir: "$ROOT/forge/bin" },
  { mkdir: "$ROOT/forge/state" },
  { write: "$ROOT/forge/bin/gh", text: STUB, mode: "755" },
  { write: "$ROOT/forge/bin/glab", text: STUB, mode: "755" },
  { cwd: "$ROOT", git: ["init", "-q", "--bare", "-b", "main", "origin.git"] },
  { mkdir: "$ROOT/shop" },
  { cwd: "$ROOT/shop", git: ["init", "-q", "-b", "main"] },
  { write: "$ROOT/shop/README.md", text: "# shop\n" },
  { mkdir: "$ROOT/shop/.github/PULL_REQUEST_TEMPLATE" },
  { write: "$ROOT/shop/.github/PULL_REQUEST_TEMPLATE/bug.md", text: "## Bug\n" },
  { write: "$ROOT/shop/.github/PULL_REQUEST_TEMPLATE/feature.md", text: "## Feature\n" },
  { mkdir: "$ROOT/shop/.gitlab/merge_request_templates" },
  { write: "$ROOT/shop/.gitlab/merge_request_templates/Default.md", text: "## What changed\n\n## How it was checked\n" },
  { cwd: "$ROOT/shop", git: ["add", "-A"] },
  { cwd: "$ROOT/shop", git: ["commit", "-q", "-m", "initial"] },
  { cwd: "$ROOT/shop", git: ["remote", "add", "origin", "$ROOT/origin.git"] },
  { cwd: "$ROOT/shop", git: ["push", "-q", "origin", "main"] },
  ...commitOn("eo/SHOP-1", "main", "checkout.txt", "checkout\n", "Add the checkout page"),
  { cwd: "$ROOT/shop", git: ["worktree", "add", "-q", "-b", "eo/SHOP-2", "$ROOT/worktrees/SHOP-2", "main"] },
  { write: "$ROOT/worktrees/SHOP-2/basket.txt", text: "unsaved\n" },
  // A branch the remote holds a commit of that the local one does not, and the other way round.
  ...commitOn("eo/SHOP-3", "main", "coupons.txt", "coupons\n", "Add coupon codes"),
  { cwd: "$ROOT/shop", git: ["push", "-q", "origin", "eo/SHOP-3"] },
  ...commitOn("theirs", "eo/SHOP-3", "coupons.txt", "coupons, theirs\n", "Somebody else's coupons"),
  { cwd: "$ROOT/shop", git: ["push", "-q", "origin", "theirs:refs/heads/eo/SHOP-3"] },
  { cwd: "$ROOT/shop", git: ["branch", "-q", "-D", "theirs"] },
  ...commitOn("eo/SHOP-3", null, "coupons.txt", "coupons, ours\n", "Our coupons"),
  ...commitOn("eo/SHOP-4", "main", "gift.txt", "gift cards\n", "Add gift cards"),
  ...commitOn("eo/SHOP-5", "main", "receipts.txt", "receipts\n", "Add receipts"),
  ...commitOn("eo/SHOP-6", "main", "refunds.txt", "refunds\n", "Add refunds"),
  ...commitOn("eo/SHOP-7", "main", "invoices.txt", "invoices\n", "Add invoices"),
  ...commitOn("eo/SHOP-9", "eo/SHOP-1", "search.txt", "search\n", "Add search"),
];

/** What the story leaves, read after each builtin: the rows the builtins write, by query. */
const QUERIES: Record<string, string> = {
  extensions: `SELECT item_id AS itemId, extension, data FROM item_extensions ORDER BY (SELECT key FROM items WHERE items.id = item_extensions.item_id), extension`,
  comments: `SELECT item_id AS itemId, run_id AS runId, author_type AS authorType, kind, body FROM comments ORDER BY rowid`,
  runs: `SELECT id, status, result FROM runs ORDER BY id`,
  outbox: `SELECT item_id AS itemId, workspace_id AS workspaceId, channel, kind, payload, attempts, next_attempt_at AS nextAttemptAt FROM outbox ORDER BY rowid`,
};

/** What a stub answers one call with. */
type Answer = { stdout?: string; stderr?: string; code?: number };

/** A step's call: a builtin as `builtins.run` is asked it, a git, a statement, or a file. */
type Call = { builtin: { action: string; itemId: string; runId: string } } | { cwd: string; git: string[] } | { sql: string } | { write: string; text: string };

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

/** A run row, under an id the canonical form leaves alone. */
const runRow = (id: string, item: Item, action: string, status: string, result: unknown = null, verification: unknown = null, startedAt: number | null = null): string =>
  `INSERT INTO runs (id, item_id, action, status, result, verification, started_at) VALUES ('${id}', '${item.id}', '${action}', '${status}', ${result === null ? "NULL" : sqlText(result)}, ${verification === null ? "NULL" : sqlText(verification)}, ${startedAt ?? "NULL"})`;

/** A watch's answer that handed `handled` on, as the supervisor stores it. */
const watched = (handled: string[], answer = "author_commented"): unknown => ({ raw: { ok: true, result: answer, handled }, parsed: { result: answer } });

/** An implementer's answer, as the supervisor stores it. */
const implemented = (summary: string, replies?: { comment_id: string; reply: string }[]): unknown => ({
  raw: {},
  parsed: { branch: "eo/work", summary, files_changed: [], tests_run: true, handoff: "Read the diff.", ...(replies ? { replies } : {}) },
});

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

describe("the forge's pull requests, recorded for the pack in Rust (rust/W8.md P2a)", () => {
  it("records each builtin's answer, every forge call and what it left", { timeout: 180_000 }, async () => {
    const realNow = Date.now();
    const root = mkdtempSync("/tmp/eo-ported-forge-");
    scratch.push(root);
    const at = (text: string): string => text.split("$ROOT").join(root);
    // Where the push goes from the repository, as `readPushDestination` fingerprints it (EO-910).
    const fingerprint = `sha256:${createHash("sha256").update(`${join(root, "shop")}\0${join(root, "origin.git")}`, "utf8").digest("hex")}`;
    const normalised = <T>(value: T): T =>
      JSON.parse(
        JSON.stringify(value ?? null)
          .split(fingerprint)
          .join("$FINGERPRINT")
          .split(root)
          .join("$ROOT")
          .replace(/\/[^"\s]*?\/eo-pr-[A-Za-z0-9]{6}\/body\.md/g, "$BODY"),
      ) as T;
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
    const workspace = attachWorkspace(db, { name: "shop", keyPrefix: "SHOP", repoPath: join(root, "shop"), baseBranch: "main" });
    const projectId = db.all<{ id: Uuid }>(sql.raw(`SELECT id FROM projects`))[0]!.id;
    const story = (title: string, body: string | null = null): Item => createTestItem(db, { type: "story", title, stepId: "todo", workspaceId: workspace.id, projectId, ...(body === null ? {} : { body }) });
    const checkout = story("Checkout page", "A page to pay on.");
    const basket = story("Basket totals");
    const coupons = story("Coupon codes");
    const gifts = story("Gift cards");
    const receipts = story("Receipts");
    const refunds = story("Refunds", "Money back, for an order returned.");
    const invoices = story("Invoices");
    const wishlist = story("Wishlist");
    const search = story("Search");
    const replies = story("Replies on GitHub");
    const retried = story("Replies retried");
    const gitlabReplies = story("Replies on GitLab");
    const nowhere = story("Replies with nowhere to go");
    const storefront = createTestItem(db, { type: "feature", title: "Storefront", stepId: null, projectId });

    const GITHUB = "https://github.com/acme/shop/pull";
    const GITLAB = "https://gitlab.example.com/acme/shop/-/merge_requests";
    const arrange = [
      `UPDATE workspaces SET config = json_set(config, '$.forgeOpenPr', json('true'), '$.forgeKind', 'github', '$.forgeReviewers', json('["alice","bob","eo-bot"]')) WHERE id = '${workspace.id}'`,
      `UPDATE items SET spec = '{"acceptance_criteria":["A person can pay","The total includes tax"]}' WHERE id = '${checkout.id}'`,
      `INSERT INTO jira_connections (id, name, base_url, flavour, email, created_at, updated_at) VALUES ('${fixed(900)}', 'acme', 'https://acme.atlassian.net', 'cloud', 'eo@example.com', 1750000000000, 1750000000000)`,
      `INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) VALUES ('${fixed(901)}', '${projectId}', 'jira', '{"connectionId":"${fixed(900)}","projectKey":"SHOP"}', 1750000000000, 1750000000000)`,
      `INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES ('${search.id}', '${checkout.id}', 'reached', 'todo')`,
      extension(checkout, "jira", { key: "SHOP-J1", sync: true }),
      ...[checkout, basket, coupons, gifts, receipts, refunds, invoices, search].map((item) => extension(item, "git", { branch: `eo/${item.key}` })),
      extension(receipts, "git", { branch: `eo/${receipts.key}`, reviewers: ["carol"] }),
      extension(replies, "git", { branch: "eo/replies", pullRequest: `${GITHUB}/3` }),
      extension(retried, "git", { branch: "eo/retried", pullRequest: `${GITHUB}/11` }),
      extension(gitlabReplies, "git", { branch: "eo/gitlab", pullRequest: `${GITLAB}/7` }),
      // What the checkout's runs said: the implementer's checks and summary, the reviewer's description.
      runRow(fixed(1), checkout, "implement", "succeeded", implemented("Added the checkout page."), { steps: [{ name: "test", ok: true }, { name: "lint", ok: true, skipped: true }, { name: "build", ok: false }] }, 1_749_000_000_001),
      runRow(fixed(2), checkout, "review", "succeeded", { raw: {}, parsed: { verdict: "approve", pull_request_body: "## Checkout\n\nAdds the checkout page." } }, null, 1_749_000_000_002),
      runRow(fixed(3), invoices, "implement", "succeeded", implemented("Added invoices, one per order."), null, 1_749_000_000_003),
      // The replies: a round the watch answered, the implementation after it, and the reply runs.
      runRow(fixed(10), replies, "watch_pull_request", "succeeded", watched(["review-comment:101", "review:201", "changes-requested:201", "issue-comment:301"])),
      runRow(fixed(11), replies, "implement", "succeeded", implemented("Tightened the totals.", [{ comment_id: "review-comment:101", reply: "Renamed the total." }])),
      runRow(fixed(12), replies, "reply_on_pull_request", "running"),
      runRow(fixed(13), replies, "reply_on_pull_request", "running"),
      runRow(fixed(20), retried, "watch_pull_request", "succeeded", watched(["issue-comment:401", "issue-comment:402"])),
      runRow(fixed(21), retried, "implement", "succeeded", implemented("Fixed both.")),
      runRow(fixed(22), retried, "reply_on_pull_request", "running"),
      runRow(fixed(23), retried, "reply_on_pull_request", "running"),
      runRow(fixed(30), gitlabReplies, "watch_pull_request", "succeeded", watched(["note:701", "changes-requested:note-702"], "author_commented")),
      runRow(fixed(31), gitlabReplies, "implement", "succeeded", implemented("Rebased onto main.", [{ comment_id: "changes-requested:note-702", reply: "Rebased it." }])),
      runRow(fixed(32), gitlabReplies, "reply_on_pull_request", "running"),
      runRow(fixed(40), nowhere, "watch_pull_request", "succeeded", watched(["issue-comment:901"])),
      runRow(fixed(41), nowhere, "implement", "succeeded", implemented("Answered it.")),
      runRow(fixed(42), nowhere, "reply_on_pull_request", "running"),
      runRow(fixed(43), nowhere, "reply_on_pull_request", "running"),
    ];
    for (const statement of arrange) db.run(sql.raw(statement));
    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);

    const worktreeRoot = join(root, "worktrees");
    // The builtins as the composition root installs them (invariant 13), answered as `coreModuleSteps.ts` answers `builtins.run`.
    const { installed } = installPacks({ db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot });
    const run = moduleStepAnswers({ db, installed })["builtins.run"]!;
    const signal = new AbortController().signal;
    const state = at(FORGE_ENV["EO_STUB_FORGE"]!);

    /** Every call the stub forges took during a step, as they kept it. */
    const calls = (): unknown[] => {
      const count = existsSync(join(state, "count")) ? Number(readFileSync(join(state, "count"), "utf8")) : 0;
      return Array.from({ length: count }, (_, index) => {
        const call = join(state, "calls", String(index + 1));
        const argc = Number(readFileSync(join(call, "argc"), "utf8"));
        const body = join(call, "body");
        return {
          cli: readFileSync(join(call, "cli"), "utf8"),
          argv: Array.from({ length: argc }, (__, arg) => readFileSync(join(call, `arg.${arg + 1}`), "utf8")),
          cwd: readFileSync(join(call, "cwd"), "utf8"),
          env: readFileSync(join(call, "env"), "utf8"),
          body: existsSync(body) ? readFileSync(body, "utf8") : null,
        };
      });
    };

    const answer = async (call: Call): Promise<unknown> => {
      if ("builtin" in call) return run({ ...call.builtin, inputs: null, ensure: null }, signal);
      if ("git" in call) {
        execFileSync("git", call.git, { cwd: call.cwd, env: process.env, stdio: "pipe" });
        return null;
      }
      if ("sql" in call) {
        db.run(sql.raw(call.sql));
        return null;
      }
      writeFileSync(call.write, call.text);
      return null;
    };

    /** The repository's and the remote's branches as git reports them, and the rows. */
    const left = (): Record<string, unknown> => {
      const refs = (cwd: string): string => execFileSync("git", ["for-each-ref", "--format=%(refname) %(objectname)", "refs/heads"], { cwd, encoding: "utf8" });
      const queried = Object.fromEntries(Object.entries(QUERIES).map(([name, query]) => [name, db.all(sql.raw(query))]));
      return { branches: refs(join(root, "shop")), remote: refs(join(root, "origin.git")), ...queried };
    };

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
      const answered = await answer(call);
      const taken = calls();
      steps.push(normalised({ what, call, forge, answer: answered, calls: taken, left: "builtin" in call ? left() : null }));
      return answered;
    };
    const open = (what: string, item: Item, forge: Answer[] = []) => step(what, { builtin: { action: "open_pull_request", itemId: item.id, runId: fixed(500) } }, forge);
    const reply = (what: string, item: Item, runId: string, forge: Answer[] = []) => step(what, { builtin: { action: "reply_on_pull_request", itemId: item.id, runId } }, forge);
    const shop = join(root, "shop");
    const git = (what: string, args: string[], cwd = shop) => step(what, { cwd, git: args });
    const statement = (what: string, text: string) => step(what, { sql: text });
    const ok = (stdout: unknown): Answer => ({ stdout: typeof stdout === "string" ? stdout : JSON.stringify(stdout) });
    const refused = (stderr: string): Answer => ({ stderr, code: 1 });
    const listed = (url: string, state: string, author?: string): Answer => ok([{ url, state, ...(author ? { author: { login: author } } : {}) }]);

    // Opened, with reviewers asked: the author left out, the bulk request refused, then each alone.
    await open("the checkout opened: pushed, created, read back and reviewers asked", checkout, [
      ok("[]"),
      ok(`Creating pull request for eo/SHOP-1 into main in acme/shop\n\n${GITHUB}/1\n`),
      listed(`${GITHUB}/1`, "OPEN", "eo-bot"),
      refused("could not request reviewers: 'bob' not found"),
      ok(""),
      refused("GraphQL: Could not resolve to a User with the login of 'bob'.\n(requestReviewsByLogin)"),
    ]);
    await statement("the repository's default reviewers cleared", `UPDATE workspaces SET config = json_set(config, '$.forgeReviewers', json('[]'))`);
    await open("the checkout sent again: still open, nothing new to push", checkout, [listed(`${GITHUB}/1`, "OPEN")]);
    await git("the checkout's branch moves on: checked out", ["checkout", "-q", "eo/SHOP-1"]);
    await step("the checkout's branch moves on: written", { write: join(shop, "checkout.txt"), text: "checkout, with tax\n" });
    await git("the checkout's branch moves on: committed", ["commit", "-q", "-am", "Add tax"]);
    await git("the checkout's branch moves on: back on main", ["checkout", "-q", "main"]);
    await open("the checkout sent again: the new commit pushed", checkout, [listed(`${GITHUB}/1`, "OPEN")]);

    // Refused before anything is pushed.
    await open("the basket refused: its worktree holds uncommitted work", basket);
    await open("the coupons refused: the remote branch has diverged", coupons);

    // Pushed over EO's own push, with a lease, once the branch was rewritten.
    await open("the gift cards opened", gifts, [ok("[]"), ok(`${GITHUB}/4\n`), listed(`${GITHUB}/4`, "OPEN")]);
    await git("the gift cards' branch rewritten: checked out", ["checkout", "-q", "eo/SHOP-4"]);
    await git("the gift cards' branch rewritten: amended", ["commit", "-q", "--amend", "-m", "Add gift cards, reworded"]);
    await git("the gift cards' branch rewritten: back on main", ["checkout", "-q", "main"]);
    await open("the gift cards sent again: pushed over EO's own push with a lease", gifts, [listed(`${GITHUB}/4`, "OPEN")]);

    // GitLab: a draft merge request with the repository's template, and its reviewer.
    await statement("the repository is on GitLab, opening drafts", `UPDATE workspaces SET config = json_set(config, '$.forgeKind', 'gitlab', '$.forgeDraft', json('true'))`);
    await open("the receipts opened on GitLab", receipts, [
      ok("[]"),
      ok(`Creating merge request for eo/SHOP-5 into main in acme/shop\n\n${GITLAB}/5\n`),
      ok([{ iid: 5, web_url: `${GITLAB}/5`, state: "opened", author: { username: "eo-bot" } }]),
      ok(""),
    ]);
    await reply("replies on a GitLab merge request: one in its discussion, one in its notes", gitlabReplies, fixed(32), [
      ok({ iid: 7, sha: "def4560000000000000000000000000000000000" }),
      ok([{ id: "d1", notes: [{ id: 701, author: { username: "rev" }, body: "Rename this." }] }]),
      ok({ id: 801 }),
      ok({ id: 802 }),
    ]);
    await reply("replies with no pull request recorded", nowhere, fixed(42));
    await statement("a GitHub address recorded on a GitLab repository", extension(nowhere, "git", { branch: "eo/nowhere", pullRequest: `${GITHUB}/12` }));
    await reply("replies to a pull request EO cannot tell which forge's it is", nowhere, fixed(43));
    await statement("the repository back on GitHub", `UPDATE workspaces SET config = json_set(config, '$.forgeKind', 'github', '$.forgeDraft', json('false'))`);

    // The skips, and the forge's refusals.
    await statement("the repository stops opening pull requests", `UPDATE workspaces SET config = json_set(config, '$.forgeOpenPr', json('false'))`);
    await open("the refunds skipped: the repository does not open pull requests", refunds);
    await statement("the repository opens pull requests again", `UPDATE workspaces SET config = json_set(config, '$.forgeOpenPr', json('true'))`);
    await open("the refunds refused by the forge for good", refunds, [ok("[]"), refused("HTTP 403: Resource not accessible by integration (https://api.github.com/graphql)")]);
    await open("the invoices opened once the forge answered again", invoices, [refused("HTTP 502: Bad Gateway"), ok("[]"), ok(`${GITHUB}/7\n`), listed(`${GITHUB}/7`, "OPEN")]);
    await open("the wishlist skipped: it has no branch", wishlist);
    await open("a feature skipped: it holds work", storefront);

    // Stacked on a dependency's open pull request; a new one where the recorded one merged.
    await open("the search stacked on the checkout's open pull request", search, [listed(`${GITHUB}/1`, "OPEN"), ok("[]"), ok(`${GITHUB}/9\n`), listed(`${GITHUB}/9`, "OPEN")]);
    await open("the checkout sent once its pull request merged, with work since", checkout, [
      listed(`${GITHUB}/1`, "MERGED"),
      listed(`${GITHUB}/1`, "MERGED"),
      ok(`${GITHUB}/10\n`),
      listed(`${GITHUB}/10`, "OPEN"),
    ]);

    // Replies on GitHub: in a line comment's thread, and in the conversation.
    const SHA = "abc1230000000000000000000000000000000000";
    await reply("replies on GitHub: a thread, a review with its request for changes, a conversation comment", replies, fixed(12), [
      ok({ headRefOid: SHA }),
      ok([
        { id: 100, user: { login: "rev" }, body: "What is this total?" },
        { id: 101, in_reply_to_id: 100, user: { login: "rev" }, body: "Rename it." },
      ]),
      ok({ id: 501 }),
      ok({ id: 502 }),
      ok({ id: 503 }),
    ]);
    await reply("replies again with nothing owed", replies, fixed(13));
    await reply("replies refused part-way", retried, fixed(22), [ok({ headRefOid: SHA }), ok({ id: 601 }), refused("HTTP 500: Internal Server Error")]);
    await reply("replies again: the one the forge took despite refusing found by its mark", retried, fixed(23), [
      ok({ headRefOid: SHA }),
      ok("[]"),
      ok([
        { id: 601, user: { login: "owner" }, body: `Addressed in ${SHA}: Fixed both.\n\n<!-- eo-reply-to: issue-comment:401 -->` },
        { id: 602, user: { login: "Owner" }, body: `In reply to ${GITHUB}/11#issuecomment-402:\n\nAddressed in ${SHA}: Fixed both.\n\n<!-- eo-reply-to: issue-comment:402 -->` },
      ]),
      ok({ login: "owner" }),
    ]);

    // Every call a stub took was one it was scripted for, so no real forge was ever asked.
    for (const each of steps as { what: string; calls: { cli: string }[]; forge: Answer[] }[]) {
      expect(each.calls.length, each.what).toBeLessThanOrEqual(each.forge.length);
    }
    holdTo("ported-forge.json", canonical({ env: STORY_ENV, forgeEnv: FORGE_ENV, setup: SETUP, queries: QUERIES, tables: normalised(before), worktreeRoot: "$ROOT/worktrees", steps }, realNow));
  });
});
