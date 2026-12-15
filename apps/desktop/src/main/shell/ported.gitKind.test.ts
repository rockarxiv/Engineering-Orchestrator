import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { GIT_WORKTREE_KIND, INTERPRET_ACTION, type Agent, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { getItem, getStep, listActiveRuns, listAgents } from "../db/repos/index.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks } from "../engine.js";
import { itemWorkDoors, type HeldWorktree } from "../ipc/deleteItemCommand.js";
import { listWorktreesCommand, releaseWorktreeCommand } from "../ipc/worktreeCommands.js";
import type { PreparedWorkspace, WorkspaceAttachment } from "../supervisor/workspaceKind.js";
import { holdTo } from "../testing/portedRecorder.js";
import { moduleStepAnswers } from "./coreModuleSteps.js";

/**
 * The git kind's checkouts (rust/W8.md P1a), recorded for apps/shell/tests/ported/git_kind.rs
 * (`ported-git-kind.json`): one story told to the TypeScript's kind with real git in a scratch
 * repository — `prepare` in both modes, `attach` for three roles and the sync at handover by
 * attachment, `release` settled and collected, the stale sweep, reference checkouts,
 * `capacityKeyOf`, the item-delete doors (`items.heldWorktrees/removeWorktree/
 * releaseReferenceCheckouts`) and `worktrees:list/release` — each step's answer beside what it
 * left: the repository's worktrees and branches, its `info/exclude`, and the rows the kind writes.
 *
 * The repository is built by recorded commands under a pinned author, committer and date, so the
 * replay builds the same commits; every path under the scratch root is `$ROOT`. The root is
 * `/tmp/eo-ported-git-XXXXXX` on both sides, so a checkout's size (its `.git` file names the root)
 * is the same number. What the Rust kind asks Node while those parts are Node's (`kinds.lend`,
 * `kinds.syncIndex`) is recorded per step as the TypeScript's own kind answers it, with the arguments
 * the Rust is to send; where a branch is cut from is the Rust's own since P1b.
 *
 * The story ends with the `create_worktree` step (rust/W8.md LF-3) as the core asks it of the pack
 * (`builtins.run`, answered by `coreModuleSteps.ts`): the checkout cut again and reattached, the
 * run's row told where it is unless the row is still the step's to make, an item whose repository
 * is gone, an item on a workspace of the core's kind, and an item nobody has.
 */

/** The environment every git in the story runs under, on both sides (`$ROOT` is the scratch root). */
const STORY_ENV: Record<string, string> = { GIT_CONFIG_GLOBAL: "$ROOT/gitconfig", GIT_CONFIG_NOSYSTEM: "1" };

/** What the setup's commits are made under, so their ids are the replay's. */
const COMMIT_ENV: Record<string, string> = {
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
  { write: "$ROOT/gitconfig", text: "[user]\n\temail = Dana.Smith@example.com\n\tname = Dana Smith\n[commit]\n\tgpgsign = false\n[tag]\n\tgpgsign = false\n[init]\n\tdefaultBranch = main\n" },
  { mkdir: "$ROOT/shop" },
  { cwd: "$ROOT/shop", git: ["init", "-q", "-b", "main"] },
  { write: "$ROOT/shop/README.md", text: "# shop\n" },
  { cwd: "$ROOT/shop", git: ["add", "-A"] },
  { cwd: "$ROOT/shop", git: ["commit", "-q", "-m", "initial"] },
  { cwd: "$ROOT/shop", git: ["checkout", "-q", "-b", "release"] },
  { write: "$ROOT/shop/CHANGELOG.md", text: "## 1.0\n" },
  { cwd: "$ROOT/shop", git: ["add", "-A"] },
  { cwd: "$ROOT/shop", git: ["commit", "-q", "-m", "release notes"] },
  { cwd: "$ROOT/shop", git: ["checkout", "-q", "main"] },
];

/** What the story leaves, read after each step: the rows the kind writes, by query. */
const QUERIES: Record<string, string> = {
  items: `SELECT key, step_id AS stepId, updated_at AS updatedAt FROM items ORDER BY key`,
  extensions: `SELECT item_id AS itemId, extension, data, updated_at AS updatedAt FROM item_extensions ORDER BY item_id, extension`,
  settings: `SELECT key, value FROM app_settings WHERE key LIKE 'workspace.%' ORDER BY key`,
  outbox: `SELECT item_id AS itemId, channel, kind, payload FROM outbox ORDER BY rowid`,
  comments: `SELECT item_id AS itemId, author_type AS authorType, kind, body FROM comments ORDER BY rowid`,
  indexes: `SELECT item_id AS itemId, index_path AS indexPath, status FROM repository_indexes ORDER BY rowid`,
  runs: `SELECT id, item_id AS itemId, action, cwd, updated_at AS updatedAt FROM runs ORDER BY rowid`,
};

/** A step's call: a `kinds.*` or `items.*` method, a channel, or a change made beside the kind. */
type Call =
  | { kinds: string; args: Record<string, unknown> }
  | { items: string; args: Record<string, unknown> }
  | { channel: string; payload: unknown }
  | { capacityKeyOf: Item }
  | { builtin: Record<string, unknown> }
  | { sql: string }
  | { write: string; text: string };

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

/** The worktree step's runs, and the rows the story's end names that nothing has. */
const STEP_RUNS = ["00000000-0000-4000-8000-00000000f001", "00000000-0000-4000-8000-00000000f002", "00000000-0000-4000-8000-00000000f003", "00000000-0000-4000-8000-00000000f004", "00000000-0000-4000-8000-00000000f005", "00000000-0000-4000-8000-00000000f006"] as const;
const GONE_WORKSPACE = "00000000-0000-4000-8000-00000000f0a1";
const FOLDER_WORKSPACE = "00000000-0000-4000-8000-00000000f0a2";
const GONE_ITEM = "00000000-0000-4000-8000-00000000f0a3";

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

describe("the git kind's checkouts, recorded for the core (rust/W8.md P1a)", () => {
  it("records each method's answer and what it left, with real git", { timeout: 120_000 }, async () => {
    const realNow = Date.now();
    const root = mkdtempSync("/tmp/eo-ported-git-");
    scratch.push(root);
    const at = (text: string): string => text.split("$ROOT").join(root);
    const normalised = <T>(value: T): T => JSON.parse(JSON.stringify(value ?? null).split(root).join("$ROOT")) as T;

    for (const step of SETUP) {
      if ("mkdir" in step) mkdirSync(at(step.mkdir), { recursive: true });
      else if ("write" in step) writeFileSync(at(step.write), step.text);
      else execFileSync("git", step.git, { cwd: at(step.cwd), env: { ...process.env, ...Object.fromEntries(Object.entries(STORY_ENV).map(([name, value]) => [name, at(value)])), ...COMMIT_ENV }, stdio: "pipe" });
    }
    for (const [name, value] of Object.entries(STORY_ENV)) process.env[name] = at(value);

    vi.useFakeTimers({ toFake: ["Date"], now: 1_750_000_000_000 });
    const { db } = openMigratedTestDb();
    const workspace = attachWorkspace(db, { name: "shop", keyPrefix: "SHOP", repoPath: join(root, "shop"), baseBranch: "main" });
    const projectId = db.all<{ id: Uuid }>(sql.raw(`SELECT id FROM projects`))[0]!.id;
    const story = (title: string): Item => createTestItem(db, { type: "story", title, stepId: "todo", workspaceId: workspace.id, projectId });
    const first = story("Checkout page");
    const second = story("Basket totals");
    const third = story("Read the release");
    const fourth = story("Coupon codes");
    // The reference checkouts' notes name a run nobody made, as `common::load` leaves them.
    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);
    const agents = listAgents(db);
    const agent = (role: string): Agent => agents.find((each) => each.role === role)!;

    const worktreeRoot = join(root, "worktrees");
    // The git kind as the composition root installs it (invariant 13), the repository index off.
    const { installed } = installPacks({ db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot });
    const kind = installed.kinds.get(GIT_WORKTREE_KIND)!;
    const builtinRun = moduleStepAnswers({ db, installed })["builtins.run"]!;
    const doors = itemWorkDoors(db, undefined, worktreeRoot);
    const attachments = new Map<string, WorkspaceAttachment>();
    let nextAttachment = 1;
    const fresh = (item: Item): Item => getItem(db, item.id)!;
    const signal = new AbortController().signal;

    /** What the Rust kind asks Node during one step, answered as the TypeScript's kind answers it. */
    type Forward = { method: string; args: Record<string, unknown>; answer: unknown };

    /** `coreLoop.ts`'s `kinds.*` and `items.*` answers, over the kind and the doors. */
    const answer = async (call: Call): Promise<unknown> => {
      if ("kinds" in call) {
        const args = call.args;
        switch (call.kinds) {
          case "prepare":
            return kind.prepare(fresh(args.item as Item), String(args.action), { signal });
          case "attach": {
            const attached = await kind.attach(fresh(args.item as Item), args.agent as Agent, args.workspace as PreparedWorkspace);
            const id = `a${nextAttachment++}`;
            attachments.set(id, attached);
            return { ...attached, attachmentId: id };
          }
          case "syncIndexAtHandover": {
            const id = (args.attachment as { attachmentId?: string } | null)?.attachmentId;
            const attached = id === undefined ? undefined : attachments.get(id);
            if (id !== undefined) attachments.delete(id);
            return attached?.sync === undefined ? { notice: null } : attached.sync(signal);
          }
          case "release": {
            const item = fresh(args.item as Item);
            if (args.what === "collected") return kind.release({ what: "collected", item, workspace: args.workspace as PreparedWorkspace });
            return kind.release({ what: "settled", item, step: getStep(db, String(args.stepId))! });
          }
          case "releaseStale": {
            const hasActiveRun = (itemKey: string): boolean => listActiveRuns(db).some((run) => getItem(db, run.itemId)?.key === itemKey);
            await kind.release({ what: "stale", hasActiveRun });
            return null;
          }
          case "referenceCheckout":
            return kind.referenceCheckout!(fresh(args.item as Item), { repository: String(args.repository), branch: String(args.branch) });
        }
        throw new Error(`no kinds.${call.kinds}`);
      }
      if ("items" in call) {
        const args = call.args;
        switch (call.items) {
          case "heldWorktrees":
            return doors.heldWorktrees(args.doomed as Item[]);
          case "removeWorktree":
            return doors.removeWorktree(args.entry as HeldWorktree, args.force === true);
          case "releaseReferenceCheckouts":
            await doors.releaseReferenceCheckouts(args.item as Item);
            return null;
        }
        throw new Error(`no items.${call.items}`);
      }
      if ("channel" in call) {
        if (call.channel === "worktrees:list") return { ok: true, data: await listWorktreesCommand(db, call.payload as never, worktreeRoot) };
        return { ok: true, data: await releaseWorktreeCommand(db, call.payload as never, worktreeRoot) };
      }
      if ("capacityKeyOf" in call) return kind.capacityKeyOf(fresh(call.capacityKeyOf));
      // What the core's `call pack.builtins.run` is answered with, or what it is refused with.
      if ("builtin" in call) {
        return Promise.resolve(builtinRun(call.builtin, signal)).catch((error: unknown) => ({ thrown: error instanceof Error ? error.message : String(error) }));
      }
      if ("sql" in call) {
        db.run(sql.raw(call.sql));
        return null;
      }
      writeFileSync(call.write, call.text);
      return null;
    };

    /** The repository as git reports it, and the rows. */
    const left = (): Record<string, unknown> => {
      const shop = join(root, "shop");
      const gitOut = (args: string[]): string => execFileSync("git", args, { cwd: shop, encoding: "utf8" });
      const queried = Object.fromEntries(Object.entries(QUERIES).map(([name, query]) => [name, db.all(sql.raw(query))]));
      return {
        worktrees: gitOut(["worktree", "list", "--porcelain"]),
        branches: gitOut(["for-each-ref", "--format=%(refname) %(objectname)", "refs/heads"]),
        exclude: readFileSync(join(shop, ".git", "info", "exclude"), "utf8"),
        ...queried,
      };
    };

    const steps: unknown[] = [];
    /**
     * One step: its call as the Rust is asked it (items and agents by id, paths as `$ROOT`), what
     * it answered, the forwards the Rust may ask during it, and what it left.
     */
    const step = async (what: string, call: Call, forwards: Forward[] = []): Promise<unknown> => {
      const answered = await answer(call);
      const asked =
        "kinds" in call || "items" in call
          ? {
              ...call,
              args: Object.fromEntries(
                Object.entries(call.args).flatMap(([name, value]): [string, unknown][] => {
                  if (name === "item" && "kinds" in call) return [["itemId", (value as Item).id]];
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
      const lent = await kind.lend!(fresh(item), who, prepared);
      return {
        method: "lend",
        args: { slug: GIT_WORKTREE_KIND, itemId: item.id, agentId: who.id, workspace: prepared },
        answer: { mcpServers: lent.mcpServers, notices: lent.notices },
      };
    };
    const syncIndex = (item: Item, who: Agent, cwd: string): Forward => ({
      method: "syncIndex",
      args: { slug: GIT_WORKTREE_KIND, itemId: item.id, agentId: who.id, cwd },
      answer: { notice: null },
    });
    const slug = GIT_WORKTREE_KIND;

    await step("which checkout a run on an item is counted against", { capacityKeyOf: first });
    const cut = (await step(
      "a branch cut for the first item, its prefix read from the person's git email",
      { kinds: "prepare", args: { slug, item: first, action: "implement" } },
    )) as { ok: true; workspace: PreparedWorkspace };
    await step("the same item prepared again, reattached", { kinds: "prepare", args: { slug, item: first, action: "implement" } });
    await step("a reply read in the repository as it stands", { kinds: "prepare", args: { slug, item: third, action: INTERPRET_ACTION } });
    await step("the implementer lent the checkout, fenced to its own branch", { kinds: "attach", args: { slug, item: first, agent: agent("implementer"), workspace: cut.workspace } }, [
      await lend(first, agent("implementer"), cut.workspace),
    ]);
    await step("the reviewer lent it, fenced from pushing", { kinds: "attach", args: { slug, item: first, agent: agent("reviewer"), workspace: cut.workspace } }, [
      await lend(first, agent("reviewer"), cut.workspace),
    ]);
    await step("another role lent it, with no fence", { kinds: "attach", args: { slug, item: first, agent: agent("pipeline_architect"), workspace: cut.workspace } }, [
      await lend(first, agent("pipeline_architect"), cut.workspace),
    ]);
    await step("the implementer's attachment synced at handover", { kinds: "syncIndexAtHandover", args: { slug, attachment: { attachmentId: "a1" } } }, [
      syncIndex(first, agent("implementer"), cut.workspace.cwd),
    ]);
    await step("the same attachment again, gone from the table", { kinds: "syncIndexAtHandover", args: { slug, attachment: { attachmentId: "a1" } } });
    await step("an attachment nobody held", { kinds: "syncIndexAtHandover", args: { slug, attachment: null } });
    const secondCut = (await step(
      "a branch cut for the second item",
      { kinds: "prepare", args: { slug, item: second, action: "implement" } },
    )) as { ok: true; workspace: PreparedWorkspace };
    await step("a branch cut for the fourth item", { kinds: "prepare", args: { slug, item: fourth, action: "implement" } });
    await step("uncommitted work left in the second item's checkout", { write: join(secondCut.workspace.cwd, "notes.txt"), text: "unsaved\n" });
    await step("the checkouts two doomed items hold", { items: "heldWorktrees", args: { doomed: [fresh(first), fresh(second)] } });
    await step("every checkout, listed for the settings screen", { channel: "worktrees:list", payload: { repositoryId: null } });
    await step("a reference checkout of another branch", { kinds: "referenceCheckout", args: { slug, item: third, repository: "shop", branch: "release" } });
    await step("the same reference checkout, asked again", { kinds: "referenceCheckout", args: { slug, item: third, repository: "shop", branch: "release" } });
    await step("a branch the repository does not have", { kinds: "referenceCheckout", args: { slug, item: third, repository: "shop", branch: "nope" } });
    await step("a repository the project does not have", { kinds: "referenceCheckout", args: { slug, item: third, repository: "elsewhere", branch: "main" } });
    await step("the second, third and fourth items finished", { sql: `UPDATE items SET step_id = NULL WHERE key IN ('${second.key}', '${third.key}', '${fourth.key}')` });
    await step("the stale sweep", { kinds: "releaseStale", args: { slug } });
    await step("the first item settled, its checkout released", { kinds: "release", args: { slug, what: "settled", item: first, stepId: first.stepId } });
    await step("the second item settled, its checkout kept for the work in it", { kinds: "release", args: { slug, what: "settled", item: second, stepId: first.stepId } });
    await step("a run's output collected", { kinds: "release", args: { slug, what: "collected", item: second, workspace: secondCut.workspace } });
    await step("the second item's checkout released by hand, refused", { channel: "worktrees:release", payload: { itemKey: second.key, repositoryId: null, force: false } });
    await step("released by hand, forced", { channel: "worktrees:release", payload: { itemKey: second.key, repositoryId: null, force: true } });
    await step("the first item prepared once more", { kinds: "prepare", args: { slug, item: first, action: "implement" } });
    const held = (await step("the checkout a doomed item holds", { items: "heldWorktrees", args: { doomed: [fresh(first)] } })) as HeldWorktree[];
    await step("that checkout removed for the delete", { items: "removeWorktree", args: { entry: held[0], force: false } });
    await step("a reference checkout for the first item", { kinds: "referenceCheckout", args: { slug, item: first, repository: "shop", branch: "release" } });
    await step("the first item's reference checkouts released for its delete", { items: "releaseReferenceCheckouts", args: { item: { id: first.id, key: first.key } } });
    await step("every checkout, listed once more", { channel: "worktrees:list", payload: { repositoryId: workspace.id } });

    // The worktree step (rust/W8.md LF-3), as the core asks the pack for it.
    const worktreeStep = (item: { id: string }, runId: string, ensure: unknown = null): Call => ({
      builtin: { action: "create_worktree", itemId: item.id, runId, inputs: null, ensure },
    });
    const runRow = (id: string, item: Item): Call => ({
      sql: `INSERT INTO runs (id, item_id, action, step_id, status, started_at, updated_at) VALUES ('${id}', '${item.id}', 'create_worktree', 'todo', 'running', 1700000000000, 1700000000000)`,
    });
    await step("a run of the worktree step for the first item", runRow(STEP_RUNS[0], first));
    await step("the worktree step cuts the first item's checkout again, and tells the run", worktreeStep(first, STEP_RUNS[0]));
    await step("the worktree step once more, reattached", worktreeStep(first, STEP_RUNS[0]));
    await step("the worktree step for a check's run the core has yet to make", worktreeStep(first, STEP_RUNS[1], { itemId: first.id, action: "create_worktree", status: "running", startedAt: 1_750_000_000_000 }));
    await step("the worktree step for a run with no row", worktreeStep(first, STEP_RUNS[2]));
    await step("the third item's repository gone from EO", { sql: `UPDATE items SET workspace_id = '${GONE_WORKSPACE}' WHERE id = '${third.id}'` });
    await step("a run of the worktree step for the third item", runRow(STEP_RUNS[3], third));
    await step("the worktree step for an item whose repository is gone", worktreeStep(third, STEP_RUNS[3]));
    await step("a folder in the project", {
      sql: `INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES ('${FOLDER_WORKSPACE}', '${projectId}', 'folder', '{"name":"notes","path":"${join(root, "notes")}"}', 9, 1700000000000, 1700000000000)`,
    });
    await step("the fourth item moved onto the folder", { sql: `UPDATE items SET workspace_id = '${FOLDER_WORKSPACE}' WHERE id = '${fourth.id}'` });
    await step("a run of the worktree step for the fourth item", runRow(STEP_RUNS[4], fourth));
    await step("the worktree step for an item on a folder", worktreeStep(fourth, STEP_RUNS[4]));
    await step("the worktree step for an item nobody has", worktreeStep({ id: GONE_ITEM }, STEP_RUNS[5]));

    holdTo(
      "ported-git-kind.json",
      canonical({ env: STORY_ENV, commitEnv: COMMIT_ENV, setup: SETUP, queries: QUERIES, tables: normalised(before), worktreeRoot: "$ROOT/worktrees", steps }, realNow),
    );
  });
});
