import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { GIT_WORKTREE_KIND, PLAN_COMMENT_RESPONSE_ACTION, type Agent, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { getAgent, getItem, listAgents, listStepsForPipeline } from "../db/repos/index.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks, packReachedGateWarning } from "../engine.js";
import { packMeaningInForce } from "../registry.js";
import { verifyRun, type PreparedWorkspace } from "../supervisor/workspaceKind.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The git kind's verifying and stacking (rust/W8.md P1b), recorded for
 * apps/shell/tests/ported/git_verify.rs (`ported-git-verify.json`): one story told to the
 * TypeScript's kind with real git in a scratch repository and a scratch remote — branches cut
 * from a dependency's (the stack target), a tie between two dependencies escalated and answered
 * in the thread, a stacked branch restacked when its dependency moves and again once it has
 * merged, `verify` for `implement` (a passing check, a failing test command, uncommitted work, a
 * Reference a commit must not name), `review` and `plan_comment_response`, `artifacts`, what a
 * sandboxed agent is lent, and the warning a `reached` edge gets — each step's answer beside what
 * it left: the repository's and the remote's branches, and the rows the kind writes.
 *
 * Every git in the story runs under a pinned author, committer and date, the kind's rebases
 * included, so the replay's commits are these. What the Rust kind asks Node while that part is
 * Node's (`kinds.lend`, the repository index) is recorded per step as the TypeScript's kind
 * answers it. `verify` and `artifacts` are recorded with the `packAction` `coreLoop.ts` gives
 * them, which the replay holds the core's own answer to.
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

/** One setup command: a directory, a file, or a git. */
type Setup = { mkdir: string } | { write: string; text: string } | { cwd: string; git: string[] };

const SETUP: Setup[] = [
  { write: "$ROOT/gitconfig", text: "[user]\n\temail = eo@example.com\n\tname = EO Test\n[commit]\n\tgpgsign = false\n[tag]\n\tgpgsign = false\n[init]\n\tdefaultBranch = main\n" },
  { cwd: "$ROOT", git: ["init", "-q", "--bare", "-b", "main", "origin.git"] },
  { mkdir: "$ROOT/shop" },
  { cwd: "$ROOT/shop", git: ["init", "-q", "-b", "main"] },
  { write: "$ROOT/shop/README.md", text: "# shop\n" },
  { cwd: "$ROOT/shop", git: ["add", "-A"] },
  { cwd: "$ROOT/shop", git: ["commit", "-q", "-m", "initial"] },
  { cwd: "$ROOT/shop", git: ["remote", "add", "origin", "$ROOT/origin.git"] },
  { cwd: "$ROOT/shop", git: ["push", "-q", "origin", "main"] },
  // An extra writable path a repository may lend a sandboxed agent.
  { mkdir: "$ROOT/cache" },
];

/** What the story leaves, read after each step: the rows the kind writes, by query. */
const QUERIES: Record<string, string> = {
  extensions: `SELECT item_id AS itemId, extension, data FROM item_extensions ORDER BY (SELECT key FROM items WHERE items.id = item_extensions.item_id), extension`,
  runEvents: `SELECT run_id AS runId, seq, type, payload FROM run_events ORDER BY rowid`,
  comments: `SELECT item_id AS itemId, author_type AS authorType, kind, body FROM comments ORDER BY rowid`,
};

/** A step's call: a `kinds.*` method, a git in a checkout, a statement, a file, or the warning. */
type Call =
  | { kinds: string; args: Record<string, unknown> }
  | { cwd: string; git: string[] }
  | { sql: string }
  | { write: string; text: string }
  | { warn: { itemId: string; dependencyId: string; stepId: string } };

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

/** A run row the verifiers can append to, under an id the canonical form leaves alone. */
function runRow(id: string, item: Item, action: string): string {
  return `INSERT INTO runs (id, item_id, action, status) VALUES ('${id}', '${item.id}', '${action}', 'running')`;
}

/** A comment on the thread, as a person or EO wrote it, under an id the canonical form leaves alone. */
function commentRow(id: string, item: Item, authorType: string, body: string, kind: string, at: number): string {
  return `INSERT INTO comments (id, item_id, author_type, body, kind, created_at) VALUES ('${id}', '${item.id}', '${authorType}', '${body}', '${kind}', ${at})`;
}

const scratch: string[] = [];
const savedEnv = { ...process.env };
afterAll(() => {
  vi.useRealTimers();
  for (const name of Object.keys(STORY_ENV)) {
    if (savedEnv[name] === undefined) delete process.env[name];
    else process.env[name] = savedEnv[name];
  }
  for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true });
});

describe("the git kind's verifying and stacking, recorded for the core (rust/W8.md P1b)", () => {
  it("records each answer and what it left, with real git and a scratch remote", { timeout: 120_000 }, async () => {
    const realNow = Date.now();
    const root = mkdtempSync("/tmp/eo-ported-git-");
    scratch.push(root);
    const at = (text: string): string => text.split("$ROOT").join(root);
    const normalised = <T>(value: T): T => JSON.parse(JSON.stringify(value ?? null).split(root).join("$ROOT")) as T;
    const env = (): NodeJS.ProcessEnv => ({ ...process.env, ...Object.fromEntries(Object.entries(STORY_ENV).map(([name, value]) => [name, at(value)])) });

    for (const step of SETUP) {
      if ("mkdir" in step) mkdirSync(at(step.mkdir), { recursive: true });
      else if ("write" in step) writeFileSync(at(step.write), step.text);
      else execFileSync("git", step.git.map(at), { cwd: at(step.cwd), env: env(), stdio: "pipe" });
    }
    for (const [name, value] of Object.entries(STORY_ENV)) process.env[name] = at(value);

    vi.useFakeTimers({ toFake: ["Date"], now: 1_750_000_000_000 });
    const { db } = openMigratedTestDb();
    const workspace = attachWorkspace(db, { name: "shop", keyPrefix: "SHOP", repoPath: join(root, "shop"), baseBranch: "main", testCommand: "test -f README.md" });
    const projectId = db.all<{ id: Uuid }>(sql.raw(`SELECT id FROM projects`))[0]!.id;
    const story = (title: string): Item => createTestItem(db, { type: "story", title, stepId: "todo", workspaceId: workspace.id, projectId });
    const first = story("Checkout page");
    const second = story("Basket totals");
    const third = story("Coupon codes");
    const fourth = story("Gift cards");
    const fifth = story("Receipts");
    // The second item waits on the first; the third on the first and the fourth, neither building on the other.
    const edge = (item: Item, dependency: Item): string => `INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES ('${item.id}', '${dependency.id}', 'reached', 'todo')`;
    for (const statement of [edge(second, first), edge(third, first), edge(third, fourth)]) db.run(sql.raw(statement));
    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);
    const agents = listAgents(db);
    const agent = (role: string): Agent => agents.find((each) => each.role === role)!;

    const worktreeRoot = join(root, "worktrees");
    // The git kind as the composition root installs it (invariant 13), the repository index off.
    const kind = installPacks({ db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot }).installed.kinds.get(GIT_WORKTREE_KIND)!;
    const fresh = (item: Item): Item => getItem(db, item.id)!;
    const signal = new AbortController().signal;
    let attachments = 0;

    /** What the Rust kind asks Node during one step, answered as the TypeScript's kind answers it. */
    type Forward = { method: string; args: Record<string, unknown>; answer: unknown };

    /** `coreLoop.ts`'s `kinds.*` answers, over the kind. */
    const answer = async (call: Call): Promise<unknown> => {
      if ("kinds" in call) {
        const args = call.args;
        const item = fresh(args.item as Item);
        switch (call.kinds) {
          case "prepare":
            return kind.prepare(item, String(args.action), { signal });
          case "attach": {
            // As `coreLoop.ts` answers it: the attachment held under the next id.
            const attached = await kind.attach(item, getAgent(db, (args.agent as Agent).id)!, args.workspace as PreparedWorkspace);
            return { ...attached, attachmentId: `a${++attachments}` };
          }
          case "verify":
          case "artifacts": {
            const run = {
              id: String(args.runId) as Uuid,
              action: String(args.action),
              packAction: args.packAction as boolean,
              workspace: { cwd: String(args.cwd), kind: kind.slug, workspaceId: item.workspaceId },
              result: args.result,
              ended: args.ended === "escalated" ? ("escalated" as const) : ("succeeded" as const),
            };
            return call.kinds === "verify" ? verifyRun(kind, item, run) : kind.artifacts(item, run);
          }
        }
        throw new Error(`no kinds.${call.kinds}`);
      }
      if ("git" in call) {
        execFileSync("git", call.git, { cwd: call.cwd, env: process.env, stdio: "pipe" });
        return null;
      }
      if ("sql" in call) {
        db.run(sql.raw(call.sql));
        return null;
      }
      if ("warn" in call) {
        return packReachedGateWarning(db, getItem(db, call.warn.itemId as Uuid)!, getItem(db, call.warn.dependencyId as Uuid)!, call.warn.stepId);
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
    /**
     * One step: its call as the Rust is asked it (items and agents by id, paths as `$ROOT`), what
     * it answered, the forwards the Rust may ask during it, and what it left.
     */
    const step = async (what: string, call: Call, forwards: Forward[] = []): Promise<unknown> => {
      const answered = await answer(call);
      const asked =
        "kinds" in call
          ? {
              ...call,
              args: Object.fromEntries(
                Object.entries(call.args).flatMap(([name, value]): [string, unknown][] => {
                  if (name === "item") return [["itemId", (value as Item).id]];
                  if (name === "agent") return [["agentId", (value as Agent).id]];
                  return [[name, value]];
                }),
              ),
            }
          : call;
      steps.push(normalised({ what, call: asked, answer: answered, forwards, left: left() }));
      return answered;
    };
    const lend = async (item: Item, who: Agent, prepared: PreparedWorkspace): Promise<Forward> => {
      const lent = await kind.lend!(fresh(item), getAgent(db, who.id)!, prepared);
      return { method: "lend", args: { slug: GIT_WORKTREE_KIND, itemId: item.id, agentId: who.id, workspace: prepared }, answer: { mcpServers: lent.mcpServers, notices: lent.notices } };
    };
    const slug = GIT_WORKTREE_KIND;
    const prepare = async (what: string, item: Item): Promise<PreparedWorkspace | null> => {
      const prepared = (await step(what, { kinds: "prepare", args: { slug, item, action: "implement" } })) as { ok: boolean; workspace?: PreparedWorkspace };
      return prepared.ok ? prepared.workspace! : null;
    };
    /** `kinds.verify` or `kinds.artifacts` as the core asks it, with the pack's meaning `coreLoop.ts` gives the run. */
    const checked = (method: "verify" | "artifacts", what: string, item: Item, cwd: string, runId: string, action: string, ended: "succeeded" | "escalated" = "succeeded", result: unknown = { raw: {} }, role: string | null = null) =>
      step(what, { kinds: method, args: { slug, item, runId, cwd, action, result, ended, role, packAction: packMeaningInForce(db, fresh(item), role, action) } });
    const commit = async (what: string, cwd: string, file: string, text: string, message: string): Promise<void> => {
      await step(`${what}: written`, { write: join(cwd, file), text });
      await step(`${what}: staged`, { cwd, git: ["add", "-A"] });
      await step(`${what}: committed`, { cwd, git: ["commit", "-q", "-m", message] });
    };
    const RUN_ONE = "00000000-0000-4000-8000-00000000a001";
    const REVIEW_ONE = "00000000-0000-4000-8000-00000000a002";
    const RUN_TWO = "00000000-0000-4000-8000-00000000b001";
    const RUN_FIVE = "00000000-0000-4000-8000-00000000e001";

    // A branch cut from the base, worked on, and checked.
    const one = (await prepare("a branch cut for the first item, from the remote's base", first))!;
    await commit("the first item's implementer", one.cwd, "checkout.txt", "checkout\n", "Add the checkout page");
    await step("the first item's implement run", { sql: runRow(RUN_ONE, first, "implement") });
    await checked("verify", "the first item's implementation checked, and its branch's commit recorded", first, one.cwd, RUN_ONE, "implement");
    await checked("artifacts", "the first item's diff", first, one.cwd, RUN_ONE, "implement");
    await step("the repository's test command fails", { sql: `UPDATE workspaces SET config = json_set(config, '$.testCommand', 'echo "1 of 3 tests failed: totals"; exit 1')` });
    await checked("verify", "an implementer's success refused: the test command fails", first, one.cwd, RUN_ONE, "implement");
    await step("the test command passes again", { sql: `UPDATE workspaces SET config = json_set(config, '$.testCommand', 'test -f README.md')` });
    await step("work left uncommitted in the first item's checkout", { write: join(one.cwd, "scratch.txt"), text: "unsaved\n" });
    await checked("verify", "an implementer's success refused: work left uncommitted", first, one.cwd, RUN_ONE, "implement");
    await step("the uncommitted work cleared", { cwd: one.cwd, git: ["clean", "-fdq"] });
    await checked("verify", "an implement run that escalated, outside plan mode", first, one.cwd, RUN_ONE, "implement", "escalated");
    await step("the first item's review run", { sql: runRow(REVIEW_ONE, first, "review") });
    await checked("verify", "a review run: nothing checked, the branch's commit recorded", first, one.cwd, REVIEW_ONE, "review");
    await checked("verify", "a planning run with no planning round", first, one.cwd, REVIEW_ONE, PLAN_COMMENT_RESPONSE_ACTION, "succeeded", { parsed: { plan: [] }, raw: {} });

    // A branch cut from a dependency's, restacked as it moves.
    const two = (await prepare("a branch cut for the second item, stacked on the first item's", second))!;
    await commit("the second item's implementer", two.cwd, "basket.txt", "basket\n", "Add basket totals");
    await step("the second item's implement run", { sql: runRow(RUN_TWO, second, "implement") });
    await checked("verify", "the stacked branch checked against its dependency's", second, two.cwd, RUN_TWO, "implement");
    await checked("artifacts", "the stacked branch's diff, its own commits only", second, two.cwd, RUN_TWO, "implement");
    await commit("the first item's branch moves on", one.cwd, "checkout.txt", "checkout, with tax\n", "Add tax to the checkout page");
    await prepare("the second item prepared again, restacked onto the first item's new tip", second);
    await checked("verify", "the restacked branch checked", second, two.cwd, RUN_TWO, "implement");

    // A tie between two open dependencies, escalated, then answered in the thread.
    await prepare("a branch for the third item refused: two open dependencies tie", third);
    await step("EO asks in the thread", { sql: commentRow("00000000-0000-4000-8000-0000000000c0", third, "engine", "Which should it build on?", "escalation", 1_750_000_000_000) });
    await step("a person answers the tie in the thread", { sql: commentRow("00000000-0000-4000-8000-0000000000c1", third, "human", `Build it on ${first.key} and ${fourth.key}`, "note", 1_750_000_000_001) });
    await prepare("the third item refused again, the answer quoted back", third);
    await step("a person names the first item", { sql: commentRow("00000000-0000-4000-8000-0000000000c2", third, "human", first.key, "note", 1_750_000_000_002) });
    await prepare("a branch cut for the third item, stacked on the one the person named", third);

    // The dependency merged: the stacked branch restacked onto the base, and no longer stacked.
    await step("the first item's branch merged on the remote", { cwd: one.cwd, git: ["push", "-q", "origin", "HEAD:refs/heads/main", "HEAD:refs/heads/eo/SHOP-1"] });
    await prepare("the second item prepared once its dependency has merged", second);
    await checked("verify", "the branch checked once its dependency has merged", second, two.cwd, RUN_TWO, "implement");

    // A Reference names the work, and a commit names a key it must not.
    await step("the fifth item filed under a Reference", {
      sql: `INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES ('${fifth.id}', 'git', '{"reference":"receipts-v2"}', 1750000000000) ON CONFLICT (item_id, extension) DO UPDATE SET data = json_set(data, '$.reference', 'receipts-v2')`,
    });
    const five = (await prepare("a branch cut for the fifth item, named for its Reference", fifth))!;
    await commit("the fifth item's implementer", five.cwd, "receipts.txt", "receipts\n", `Add receipts\n\nFor ${fifth.key}.`);
    await step("the fifth item's implement run", { sql: runRow(RUN_FIVE, fifth, "implement") });
    await checked("verify", "a commit naming the item's key, where a Reference names the work", fifth, five.cwd, RUN_FIVE, "implement");

    // What a sandboxed agent may write, and the extra paths it may not.
    await step("the implementer sandboxed", { sql: `UPDATE agents SET config = json_set(config, '$.sandboxed', json('true')) WHERE role = 'implementer'` });
    await step("the attach of a sandboxed implementer", { kinds: "attach", args: { slug, item: first, agent: agent("implementer"), workspace: one } }, [await lend(first, agent("implementer"), one)]);
    await step("extra writable paths, one of them the repository's git directory", {
      sql: `UPDATE workspaces SET config = json_set(config, '$.extraWritablePaths', json('["${join(root, "cache")}", "${join(root, "shop", ".git")}", "${join(root, "missing")}"]'))`,
    });
    await step("the attach of a sandboxed implementer, given the extra paths", { kinds: "attach", args: { slug, item: first, agent: agent("implementer"), workspace: one } }, [await lend(first, agent("implementer"), one)]);

    // The warning a `reached` edge gets, at each step of the dependency's pipeline.
    for (const each of listStepsForPipeline(db, fresh(first).pipelineId!)) {
      await step(`the warning for an edge reached at "${each.name}"`, { warn: { itemId: second.id, dependencyId: first.id, stepId: each.id } });
    }

    holdTo("ported-git-verify.json", canonical({ env: STORY_ENV, setup: SETUP, queries: QUERIES, tables: normalised(before), worktreeRoot: "$ROOT/worktrees", steps }, realNow));
  });
});
