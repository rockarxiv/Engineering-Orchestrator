import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { GIT_WORKTREE_KIND, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { listAgents } from "../db/repos/agentsRepo.js";
import { createRun } from "../db/repos/runsRepo.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks, packRepositoryIntelligenceConfig, packSearchNudge, type EngineOptions } from "../engine.js";
import { repositoryIndexDoors } from "../ipc/repositoryIntelligenceCommands.js";
import { holdTo } from "../testing/portedRecorder.js";
import { packAnswers } from "./coreLoop.js";

/**
 * The repository index as agents are given it (rust/W8.md P3b), recorded for
 * apps/shell/tests/ported/index_for_agents.rs (`ported-index-for-agents.json`): one story told to
 * the TypeScript on a machine whose cache holds an indexer — the index step building a checkout's
 * index (`builtins.run` for `index_repository`), what a dispatch lends an agent of it
 * (`kinds.lend`: the query server wrapped in EO's supervisor, its argv and environment byte for
 * byte, or the sentence saying why there is none), the repair a dispatch makes before it explains
 * (EO-177), the sync where work changes hands (`kinds.syncIndex`, EO-153), and the broad-search
 * nudge asked of the index the server was lent with (`search.nudge`, EO-165, EO-173) in each
 * backend's own spelling of its tools (EO-198), and a person's press on an index
 * (`repositoryIndex.prepare/finish`, EO-154): built, brought up to date, rebuilt, rebuilt after an
 * interruption, and each of them falling over. Each step's answer is recorded beside what it
 * left: the `repository_indexes` rows, the runs' working directories, which checkouts hold an
 * index, and the repository's own hooks directory, which the indexer must never reach.
 *
 * Asked through `packAnswers`, the answers `coreLoop.ts` gives the core while these are Node's —
 * so what is recorded is exactly what the Rust pack replaces.
 *
 * The indexer is `testing/fakeCodeWiki.mjs`, planted where EO caches the real one: nothing is
 * downloaded and no real indexer runs, here or in the replay, which plants the same file. Git is
 * real. Every path under the scratch root is `$ROOT`, and the Node that runs the supervisor's
 * script is `$NODE`. An index's row is made by whichever side runs the story, so its id is each
 * side's own: `$INDEX:<item key>` in a call and in its answer.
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
  { mkdir: "$ROOT/shop/src" },
  { mkdir: "$ROOT/shop/docs" },
  { cwd: "$ROOT/shop", git: ["init", "-q", "-b", "main"] },
  { write: "$ROOT/shop/src/checkout.ts", text: "export function transitionOrder(order: string): string {\n  return order;\n}\n\nexport class QuotaEvent {}\n" },
  { write: "$ROOT/shop/src/basket.ts", text: "export const basketTotal = 0;\n" },
  { write: "$ROOT/shop/docs/notes.md", text: "# notes\n" },
  { cwd: "$ROOT/shop", git: ["add", "-A"] },
  { cwd: "$ROOT/shop", git: ["commit", "-q", "-m", "initial"] },
];

/** A step's call: one of the pack's answers, or something done to the machine between two of them. */
type Call = { pack: string; args: Record<string, unknown> } | { write: string; text: string } | { remove: string } | { mkdir: string } | { sql: string };

/** What the story leaves, read after each step. The rows' ids are each side's own, so a row is named by its item. */
const QUERIES: Record<string, string> = {
  indexes:
    `SELECT i.key AS item, r.provider, r.index_path AS indexPath, r.status, r.indexed_commit_sha AS indexedCommitSha, r.indexed_at AS indexedAt, ` +
    `r.provider_version AS providerVersion, r.error_message AS errorMessage, r.last_sync_duration_ms AS lastSyncDurationMs, ` +
    `r.last_sync_changed_files AS lastSyncChangedFiles, r.last_index_duration_ms AS lastIndexDurationMs, r.index_size_bytes AS indexSizeBytes, r.updated_at AS updatedAt ` +
    `FROM repository_indexes r LEFT JOIN items i ON i.id = r.item_id ORDER BY i.key`,
  runs: `SELECT i.key AS item, r.cwd FROM runs r JOIN items i ON i.id = r.item_id ORDER BY i.key, r.id`,
};

/** Where EO caches the indexer it pins, under its cache root. */
const CACHED_BINARY = join("codewiki@0.2.1", "codewiki");

/** Every table holding a row, as `common::load` takes them. */
function tables(db: Db): Record<string, unknown[]> {
  const names = db.all<{ name: string }>(sql.raw(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '__drizzle%' AND sql NOT LIKE 'CREATE VIRTUAL%' AND name NOT LIKE '%_fts_%' ORDER BY name`));
  const held: Record<string, unknown[]> = {};
  for (const { name } of names) {
    const found = db.all(sql.raw(`SELECT * FROM "${name}" ORDER BY rowid`));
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
      named = `0198c000-0000-7000-8000-${String(seen.size + 1).padStart(12, "0")}`;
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

describe("the repository index as agents are given it, recorded for the Rust pack (rust/W8.md P3b)", () => {
  it("records each answer and what it left, with an indexer in the cache and real git", { timeout: 180_000 }, async () => {
    const realNow = Date.now();
    const root = mkdtempSync("/tmp/eo-ported-agents-");
    scratch.push(root);
    const at = (text: string): string => text.split("$ROOT").join(root);
    const normalised = <T>(value: T): T => JSON.parse(JSON.stringify(value ?? null).split(root).join("$ROOT").split(process.execPath).join("$NODE")) as T;

    for (const step of SETUP) {
      if ("mkdir" in step) mkdirSync(at(step.mkdir), { recursive: true });
      else if ("write" in step) writeFileSync(at(step.write), step.text);
      else execFileSync("git", step.git, { cwd: at(step.cwd), env: { ...process.env, ...Object.fromEntries(Object.entries(STORY_ENV).map(([name, value]) => [name, at(value)])), ...COMMIT_ENV }, stdio: "pipe" });
    }
    for (const [name, value] of Object.entries(STORY_ENV)) process.env[name] = at(value);

    // The indexer, where EO would have cached the one it downloads.
    const worktreeRoot = join(root, "worktrees");
    const intelligenceRoot = join(root, "intelligence");
    const supervisor = join(root, "app", "mcp", "superviseStdioServer.mjs");
    const cached = join(intelligenceRoot, CACHED_BINARY);
    mkdirSync(dirname(cached), { recursive: true });
    const fake = join(dirname(fileURLToPath(import.meta.url)), "..", "testing", "fakeCodeWiki.mjs");
    writeFileSync(cached, `#!/bin/sh\nexec "${process.execPath}" "${fake}" "$@"\n`);
    chmodSync(cached, 0o755);

    vi.useFakeTimers({ toFake: ["Date"], now: 1_750_000_000_000 });
    const { db } = openMigratedTestDb();
    const workspace = attachWorkspace(db, { name: "shop", keyPrefix: "SHOP", repoPath: join(root, "shop"), baseBranch: "main" });
    const projectId = db.all<{ id: Uuid }>(sql.raw(`SELECT id FROM projects`))[0]!.id;
    const story = (title: string): Item => createTestItem(db, { type: "story", title, stepId: "todo", workspaceId: workspace.id, projectId });
    const first = story("Checkout page");
    const second = story("Basket totals");
    const third = story("Coupon codes");
    const feature = createTestItem(db, { type: "feature", title: "The shop", stepId: null, projectId, body: "Big." });
    const implementer = listAgents(db).find((each) => each.role === "implementer")!;
    const reviewer = listAgents(db).find((each) => each.role === "reviewer")!;
    // The index step's runs, as the supervisor made them before it asked.
    const runOf = (item: Item): string => createRun(db, { itemId: item.id, agentId: implementer.id, action: "index_repository" }).id;
    const [firstRun, secondRun, thirdRun] = [runOf(first), runOf(second), runOf(third)];
    packRepositoryIntelligenceConfig.write(db, { enabled: true });
    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);

    // The pack as the composition root installs it (invariant 13), its cache under the scratch root.
    const options: EngineOptions = { db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot, repositoryIntelligenceRoot: intelligenceRoot, mcpServerSupervisorPath: supervisor };
    const { installed } = installPacks(options);
    const ask = packAnswers({
      db,
      packs: [],
      installed,
      options,
      repositoryIntelligenceFingerprint: () => packRepositoryIntelligenceConfig.fingerprint(packRepositoryIntelligenceConfig.read(db)),
      searchNudge: packSearchNudge,
      repositoryIndexDoors: repositoryIndexDoors(db, { root: intelligenceRoot, worktreeRoot }),
    });
    let asked = 0;

    const checkout = (item: Item): string => join(worktreeRoot, item.key);
    /** Each index's row id beside the name the recording knows it by. */
    const indexNames = (): [string, string][] =>
      db.all<{ key: string; id: string }>(sql.raw(`SELECT i.key AS key, r.id AS id FROM repository_indexes r JOIN items i ON i.id = r.item_id`)).map((row) => [`$INDEX:${row.key}`, row.id]);
    const withIds = <T>(value: T): T => JSON.parse(indexNames().reduce((text, [name, id]) => text.split(name).join(id), JSON.stringify(value ?? null))) as T;
    const withNames = <T>(value: T): T => JSON.parse(indexNames().reduce((text, [name, id]) => text.split(id).join(name), JSON.stringify(value ?? null))) as T;
    const answer = async (call: Call): Promise<unknown> => {
      if ("pack" in call) {
        const [kind, method] = call.pack.split(".") as [string, string];
        try {
          return withNames(((await ask({ call: ++asked, kind, method, args: withIds(call.args) })) as { value: unknown }).value);
        } catch (error) {
          return withNames({ thrown: error instanceof Error ? error.message : String(error) });
        }
      }
      if ("write" in call) writeFileSync(call.write, call.text);
      else if ("remove" in call) rmSync(call.remove, { recursive: true, force: true });
      else if ("mkdir" in call) mkdirSync(call.mkdir, { recursive: true });
      else db.run(sql.raw(call.sql));
      return null;
    };

    /** The repository's own hooks: what is there besides git's samples, which must stay nothing. */
    const hooks = (): string[] => {
      const directory = join(root, "shop", ".git", "hooks");
      return existsSync(directory) ? readdirSync(directory).filter((name) => !name.endsWith(".sample")).sort() : [];
    };
    const left = (): Record<string, unknown> => ({
      ...Object.fromEntries(Object.entries(QUERIES).map(([name, query]) => [name, db.all(sql.raw(query))])),
      indexed: [first, second, third].filter((item) => existsSync(join(checkout(item), ".codewiki", "codewiki.db"))).map((item) => item.key),
      hooks: hooks(),
    });

    const steps: unknown[] = [];
    const step = async (what: string, call: Call): Promise<unknown> => {
      const answered = await answer(call);
      steps.push(normalised({ what, call, answer: answered, left: left() }));
      return answered;
    };
    const slug = GIT_WORKTREE_KIND;
    const indexStep = (item: Item, runId: string): Call => ({ pack: "builtins.run", args: { action: "index_repository", itemId: item.id, runId, inputs: null, ensure: null } });
    const lend = (item: Item, agentId: string = implementer.id, cwd = checkout(item)): Call => ({
      pack: "kinds.lend",
      args: { slug, itemId: item.id, agentId, workspace: { cwd, kind: slug, workspaceId: item.workspaceId } },
    });
    const syncIndex = (item: Item, cwd = checkout(item)): Call => ({ pack: "kinds.syncIndex", args: { slug, itemId: item.id, agentId: implementer.id, cwd } });
    const indexOf = (item: Item): string => `(SELECT id FROM repository_indexes WHERE item_id = '${item.id}')`;

    // ── The index step, with the indexer cached ──
    await step("the index step cuts the first ticket's checkout and builds its index", indexStep(first, firstRun));
    await step("the index step again finds the index ready and builds nothing", indexStep(first, firstRun));
    await step("the index step skips a feature, which has no repository", indexStep(feature, firstRun));

    // ── What a dispatch lends, and how the server is started ──
    const lent = (await step("the implementer is lent the index's server, wrapped in EO's supervisor", lend(first))) as { mcpServers: Record<string, unknown>[] };
    const server = lent.mcpServers[0]!;
    await step("the reviewer is lent the same server", lend(first, reviewer.id));
    await step("a feature is lent nothing", lend(feature, implementer.id, join(root, "shop")));

    // ── The nudge, asked of the index the server was lent with ──
    const nudge = (tool: string, input: unknown, spelling: string, lentServer: unknown = server): Call => ({
      pack: "search.nudge",
      args: { server: lentServer, tool, input, root: checkout(first), spelling },
    });
    const bash = (command: string) => ({ command });
    await step("a broad search for a name the index holds, on Claude", nudge("Bash", bash("grep -rn transitionOrder ."), "claude"));
    await step("the same search, on Codex", nudge("Bash", bash("grep -rn transitionOrder ."), "codex"));
    await step("a name the index holds only loosely is not worth a word", nudge("Bash", bash("grep -rn quota ."), "claude"));
    await step("a name the index has never heard of", nudge("Bash", bash("rg absentName"), "claude"));
    await step("one answer outside where the agent is looking is not an answer", nudge("Bash", bash("rg transitionOrder docs"), "codex"));
    await step("one answer inside where the agent is looking is", nudge("Bash", bash("rg transitionOrder src"), "codex"));
    await step("a search that was told where to look is left alone", nudge("Bash", bash("grep -rn transitionOrder src/pages/checkout"), "claude"));
    await step("a search for prose is left alone", nudge("Bash", bash('grep -rn "every agent has always had" .'), "claude"));
    await step("a command that is not a search", nudge("Bash", bash("pnpm test"), "claude"));
    await step("a walk of the tree for a file name, on Claude", nudge("Bash", bash("find . -name '*.ts'"), "claude"));
    await step("the same walk, on Codex", nudge("Bash", bash("find . -name '*.ts'"), "codex"));
    await step("a file name the index holds none of", nudge("Bash", bash("find . -name '*.rb'"), "claude"));
    await step("a bare walk of the tree, on Claude", nudge("Bash", bash("ls -R"), "claude"));
    await step("the same bare walk, on Codex", nudge("Bash", bash("ls -R"), "codex"));
    await step("Claude's own Grep, asking the same question", nudge("Grep", { pattern: "basketTotal" }, "claude"));
    await step("Claude's own Glob", nudge("Glob", { pattern: "**/*.md" }, "claude"));
    await step("a tool that searches nothing", nudge("Read", { file_path: "src/basket.ts" }, "claude"));
    await step("a server that names no tools says nothing", nudge("Bash", bash("grep -rn transitionOrder ."), "claude", { ...server, answers: undefined }));
    await step("a server nobody lent says nothing", nudge("Bash", bash("grep -rn transitionOrder ."), "claude", { ...server, args: ["elsewhere"] }));

    // ── The sync where work changes hands ──
    await step("the implementer adds a file", { write: join(checkout(first), "src", "coupons.ts"), text: "export function applyCoupon(code: string): string {\n  return code;\n}\n" });
    await step("the handover brings the index up to date", syncIndex(first));
    await step("a name declared since the build is now one the index holds", nudge("Bash", bash("grep -rn applyCoupon ."), "claude"));
    await step("a handover with nothing changed syncs all the same", syncIndex(first));
    await step("nothing synced for a feature", syncIndex(feature, join(root, "shop")));
    await step("the indexer is made to fall over on a sync", { write: join(checkout(first), ".fake-indexer-fails-sync"), text: "error: the disk is full\n" });
    await step("a sync that falls over leaves the index stale and says so", syncIndex(first));
    await step("a stale index is not synced again", syncIndex(first));
    await step("the indexer is mended", { remove: join(checkout(first), ".fake-indexer-fails-sync") });

    // ── The repair a dispatch makes before it explains (EO-177) ──
    await step("the stale index is rebuilt at the next dispatch, and its server lent", lend(first));
    await step("the index is marked as another version's", { sql: `UPDATE repository_indexes SET provider_version = '0.1.0' WHERE id = ${indexOf(first)}` });
    await step("an index another version built is rebuilt, and its server lent", lend(first));
    await step("the index's file is deleted from under it", { remove: join(checkout(first), ".codewiki") });
    await step("an index that is no longer there is rebuilt, and its server lent", lend(first));
    await step("the second ticket's checkout is cut", { pack: "kinds.prepare", args: { slug, itemId: second.id, action: "implement" } });
    await step("a ticket never indexed is indexed at its dispatch", lend(second));
    await step("a ticket whose checkout is not on disk is told there is no index", lend(third));

    // ── A build that falls over ──
    await step("the third ticket's checkout, where the indexer will fall over", { mkdir: checkout(third) });
    await step("the indexer is made to fall over on a build", { write: join(checkout(third), ".fake-indexer-fails-index"), text: "error: out of memory at src/checkout.ts:3\n" });
    // More than three entries, written out of order, so the refusal's listing is held to the sorted one.
    for (const name of ["zeta.txt", "beta.txt", "1-notes.txt", "Alpha.md"]) await step(`the third ticket's directory holds ${name}`, { write: join(checkout(third), name), text: "\n" });
    await step("the index step is refused a checkout it cannot prepare, and builds nothing", indexStep(third, thirdRun));
    for (const name of ["zeta.txt", "beta.txt", "1-notes.txt", "Alpha.md"]) await step(`${name} is taken out of the third ticket's directory`, { remove: join(checkout(third), name) });
    await step("a dispatch whose rebuild falls over is told in EO's words", lend(third));
    await step("the index is marked as being built", { sql: `UPDATE repository_indexes SET status = 'indexing', error_message = NULL WHERE id = ${indexOf(third)}` });
    await step("an index mid-build is left alone, and the agent told to expect it", lend(third));
    await step("nothing synced for an index that is not ready", syncIndex(third));
    await step("the index is marked as being brought up to date", { sql: `UPDATE repository_indexes SET status = 'updating' WHERE id = ${indexOf(third)}` });
    await step("an index mid-sync is left alone too", lend(third));
    await step("the index is marked failed with no reason", { sql: `UPDATE repository_indexes SET status = 'failed' WHERE id = ${indexOf(third)}` });
    await step("the indexer is mended again", { remove: join(checkout(third), ".fake-indexer-fails-index") });
    await step("a failed index is rebuilt at the next dispatch", lend(third));

    // ── The index step over an index that is there and cannot be brought up to date ──
    await step("the second ticket's index is marked stale", { sql: `UPDATE repository_indexes SET status = 'stale' WHERE id = ${indexOf(second)}` });
    await step("the indexer is made to fall over on the second ticket's sync", { write: join(checkout(second), ".fake-indexer-fails-sync"), text: "error: the disk is full\n" });
    await step("the index step's build falls over, and it says so and routes on", indexStep(second, secondRun));
    await step("the indexer is mended a third time", { remove: join(checkout(second), ".fake-indexer-fails-sync") });
    await step("the index step brings the failed index back", indexStep(second, secondRun));

    // ── A person's press on an index (EO-154), before the claim and once it is held ──
    const prepare = (item: Item, verb: string): Call => ({ pack: "repositoryIndex.prepare", args: { id: `$INDEX:${item.key}`, verb } });
    const finish = (item: Item, verb: string, refused: string | null = null): Call => ({ pack: "repositoryIndex.finish", args: { id: `$INDEX:${item.key}`, verb, refused } });
    await step("a press to refresh the first ticket's index names the ticket to claim", prepare(first, "update"));
    await step("a second press on it meanwhile is turned away", prepare(first, "update"));
    await step("the press, its claim held, brings the index up to date", finish(first, "update"));
    await step("a press finished without being prepared", finish(first, "update"));
    await step("a press to rebuild the index is prepared", prepare(first, "rebuild"));
    await step("a claim refused ends the press with the claim's own sentence", finish(first, "rebuild", "Something else holds that ticket."));
    await step("the press again, now nothing holds the ticket", prepare(first, "rebuild"));
    await step("the rebuild throws the index away and builds it again", finish(first, "rebuild"));
    await step("the third ticket's index is left saying it is being built", { sql: `UPDATE repository_indexes SET status = 'indexing' WHERE id = ${indexOf(third)}` });
    await step("a press to rebuild an interrupted index is prepared", prepare(third, "rebuild"));
    await step("the interruption is written down and the index rebuilt", finish(third, "rebuild"));
    await step("the indexer is made to fall over on the second ticket's build", { write: join(checkout(second), ".fake-indexer-fails-index"), text: "error: out of memory at src/basket.ts:1\n" });
    await step("a press to rebuild the second ticket's index is prepared", prepare(second, "rebuild"));
    await step("a rebuild that falls over is answered in EO's words, the row saying why", finish(second, "rebuild"));
    await step("what the failed rebuild left of the index is deleted", { remove: join(checkout(second), ".codewiki") });
    await step("a press to build the failed index is prepared", prepare(second, "build"));
    await step("a build that falls over is answered in EO's words too", finish(second, "build"));
    await step("the indexer is mended a fourth time", { remove: join(checkout(second), ".fake-indexer-fails-index") });
    await step("a press to build is prepared once more", prepare(second, "build"));
    await step("the build brings the failed index back", finish(second, "build"));
    await step("a press to build an index that is ready is prepared", prepare(second, "build"));
    await step("a build of a ready index builds nothing and answers the row", finish(second, "build"));
    await step("the indexer is made to fall over on the second ticket's sync again", { write: join(checkout(second), ".fake-indexer-fails-sync"), text: "error: the disk is full\n" });
    await step("a press to refresh the second ticket's index is prepared", prepare(second, "update"));
    await step("a refresh that falls over is answered in EO's words, the index left stale", finish(second, "update"));
    await step("the indexer is mended a last time", { remove: join(checkout(second), ".fake-indexer-fails-sync") });
    await step("the third ticket's checkout is taken away", { remove: checkout(third) });
    await step("a press on an index whose checkout is gone is refused before anything is claimed", prepare(third, "build"));

    // ── The switch off ──
    await step("the switch is turned off", { sql: `UPDATE app_settings SET value = 'false' WHERE key = 'repositoryIntelligence.enabled'` });
    await step("nothing is lent with the feature off", lend(first));
    await step("nothing is synced with the feature off", syncIndex(first));
    await step("the index step is skipped with the feature off", indexStep(first, firstRun));
    await step("a press is refused with the feature off", prepare(first, "update"));

    holdTo(
      "ported-index-for-agents.json",
      canonical(normalised({ env: STORY_ENV, commitEnv: COMMIT_ENV, setup: SETUP, queries: QUERIES, tables: before, worktreeRoot, intelligenceRoot, supervisor, cachedBinary: cached, checkouts: [first.key, second.key, third.key], steps }), realNow),
    );
  });
});
