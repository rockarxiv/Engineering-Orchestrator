import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { GIT_WORKTREE_KIND, type Agent, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { getItem, listAgents } from "../db/repos/index.js";
import { attachWorkspace, createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks, packRepositoryIntelligenceConfig } from "../engine.js";
import { handleIpcRequest } from "../ipc/handleRequest.js";
import { repositoryIndexDoors, repositoryIntelligenceStatusCommand } from "../ipc/repositoryIntelligenceCommands.js";
import { moduleStepAnswers } from "./coreModuleSteps.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The repository index (rust/W8.md P3a), recorded for apps/shell/tests/ported/repository_index.rs
 * (`ported-repository-index.json`): one story told to the TypeScript on a machine with no
 * CodeWiki binary in EO's cache — the switch read, written and fingerprinted
 * (`pack.intelligenceFingerprint`), `repositoryIntelligence:getConfig/setConfig` through the
 * contract's envelope, what the git kind's `lend` and `syncIndex` decide about an index, the index
 * step's skips (`builtins.run` for `index_repository`), and the indexer's half of a person's press
 * (`repositoryIndex.prepare/finish`) — each step's answer beside the rows it left
 * (`repository_indexes` and the switch's settings).
 *
 * Three machines in turn: the feature off; on, on a machine upstream publishes a build for but
 * EO has not fetched one onto; and on a machine upstream publishes nothing for (`process.platform`
 * redefined here, `binary::pretend_machine` in the replay). What needs the binary — fetching it,
 * running it, delivering its query server — is P3b's and Node's, and is not in this story: the
 * Rust hands those calls to Node's pack whole, and nothing here would be the Rust's to answer.
 * Every path under the scratch root is `$ROOT`.
 */

/** A step's call. */
type Call =
  | { fingerprint: true }
  | { channel: "repositoryIntelligence:getConfig" | "repositoryIntelligence:setConfig"; payload?: unknown }
  | { lend: { itemId: string; agentId: string; cwd: string } }
  | { syncIndex: { itemId: string; agentId: string; cwd: string } }
  | { indexStep: { itemId: string } }
  | { prepare: string }
  | { finish: { id: string; refused: string | null } }
  | { machine: { platform: string; arch: string } }
  | { sql: string };

/** What the story leaves, read after each step. */
const QUERIES: Record<string, string> = {
  indexes: `SELECT * FROM repository_indexes ORDER BY id`,
  settings: `SELECT key, value FROM app_settings WHERE key LIKE 'repositoryIntelligence.%' ORDER BY key`,
};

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

const scratch: string[] = [];
const platform = Object.getOwnPropertyDescriptor(process, "platform")!;
afterAll(() => {
  vi.useRealTimers();
  Object.defineProperty(process, "platform", platform);
  for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true });
});

describe("the repository index, recorded for the Rust pack (rust/W8.md P3a)", () => {
  it("records each answer and what it left, with no binary on the machine", { timeout: 60_000 }, async () => {
    const realNow = Date.now();
    const root = mkdtempSync("/tmp/eo-ported-index-");
    scratch.push(root);
    const normalised = <T>(value: T): T => JSON.parse(JSON.stringify(value ?? null).split(root).join("$ROOT")) as T;

    vi.useFakeTimers({ toFake: ["Date"], now: 1_750_000_000_000 });
    const { db } = openMigratedTestDb();
    const workspace = attachWorkspace(db, { name: "shop", keyPrefix: "SHOP", repoPath: join(root, "shop"), baseBranch: "main" });
    const projectId = db.all<{ id: Uuid }>(sql.raw(`SELECT id FROM projects`))[0]!.id;
    const story = (title: string): Item => createTestItem(db, { type: "story", title, stepId: "todo", workspaceId: workspace.id, projectId });
    const first = story("Checkout page");
    const second = story("Basket totals");
    const third = story("Coupon codes");
    const fourth = story("Gift cards");
    const fifth = story("Wish lists");
    const feature = createTestItem(db, { type: "feature", title: "The shop", stepId: null, projectId, body: "Big." });
    const implementer = listAgents(db).find((each) => each.role === "implementer")!;

    const worktreeRoot = join(root, "worktrees");
    const intelligenceRoot = join(root, "intelligence");
    // Every checkout but the second item's is on disk.
    for (const item of [first, third, fourth, fifth]) mkdirSync(join(worktreeRoot, item.key), { recursive: true });
    const checkout = (item: Item): string => join(worktreeRoot, item.key);

    // EO's notes, as earlier builds left them: a ready index, one never built, a baseline, one
    // that failed, and one never built whose checkout is there.
    const note = (id: string, item: Item | null, status: string, extra = ""): void => {
      const path = item === null ? join(root, "shop", ".codewiki") : join(checkout(item), ".codewiki");
      db.run(
        sql.raw(
          `INSERT INTO repository_indexes (id, workspace_id, item_id, provider, index_path, status, updated_at${extra === "" ? "" : ", indexed_commit_sha, indexed_at, provider_version, error_message"}) ` +
            `VALUES ('${id}', '${workspace.id}', ${item === null ? "NULL" : `'${item.id}'`}, 'codewiki', '${path}', '${status}', 1749990000000${extra})`,
        ),
      );
    };
    note("0198a000-0000-7000-8000-00000000000a", first, "ready", ", 'f00dfeedf00dfeedf00dfeedf00dfeedf00dfeed', 1749990000000, '0.2.1', NULL");
    note("0198a000-0000-7000-8000-00000000000b", second, "not_indexed");
    note("0198a000-0000-7000-8000-00000000000c", null, "not_indexed");
    note("0198a000-0000-7000-8000-00000000000d", fourth, "failed", ", NULL, NULL, NULL, 'CodeWiki stopped halfway.'");
    note("0198a000-0000-7000-8000-00000000000e", fifth, "not_indexed");
    const [ready, unbuilt, baseline, failed, fresh] = ["a", "b", "c", "d", "e"].map((last) => `0198a000-0000-7000-8000-00000000000${last}`) as [string, string, string, string, string];
    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);

    // The pack as the composition root installs it (invariant 13), its cache under the scratch root.
    const { installed } = installPacks({ db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot, repositoryIntelligenceRoot: intelligenceRoot });
    const kind = installed.kinds.get(GIT_WORKTREE_KIND)!;
    const builtins = moduleStepAnswers({ db, installed });
    const doors = repositoryIndexDoors(db, { root: intelligenceRoot, worktreeRoot });
    const switchOf = packRepositoryIntelligenceConfig;
    const signal = new AbortController().signal;
    const itemOf = (id: string): Item => getItem(db, id as Uuid)!;
    const agentOf = (id: string): Agent => listAgents(db).find((each) => each.id === id)!;

    /** `coreLoop.ts`'s answers to the core, over the pack and the doors. */
    const answer = async (call: Call): Promise<unknown> => {
      if ("fingerprint" in call) return switchOf.fingerprint(switchOf.read(db));
      if ("channel" in call) {
        if (call.channel === "repositoryIntelligence:getConfig") {
          return handleIpcRequest(call.channel, call.payload, () => repositoryIntelligenceStatusCommand(db, worktreeRoot), { exposeErrorDetails: false });
        }
        return handleIpcRequest(
          call.channel,
          call.payload,
          (payload) => {
            switchOf.write(db, payload);
            return repositoryIntelligenceStatusCommand(db, worktreeRoot);
          },
          { exposeErrorDetails: false },
        );
      }
      if ("lend" in call) {
        const item = itemOf(call.lend.itemId);
        const lent = await kind.lend!(item, agentOf(call.lend.agentId), { cwd: call.lend.cwd, kind: GIT_WORKTREE_KIND, workspaceId: item.workspaceId });
        return { mcpServers: lent.mcpServers, notices: lent.notices };
      }
      if ("syncIndex" in call) {
        const item = itemOf(call.syncIndex.itemId);
        return kind.syncIndex!(item, agentOf(call.syncIndex.agentId), { cwd: call.syncIndex.cwd, kind: GIT_WORKTREE_KIND, workspaceId: item.workspaceId }, signal);
      }
      if ("indexStep" in call) {
        return builtins["builtins.run"]!({ action: "index_repository", itemId: call.indexStep.itemId, runId: "0198a000-0000-7000-8000-0000000000ff", inputs: null, ensure: null }, signal);
      }
      if ("prepare" in call) return doors.prepare(call.prepare, "build");
      if ("finish" in call) {
        try {
          return await doors.finish(call.finish.id, "build", call.finish.refused);
        } catch (error) {
          return { thrown: error instanceof Error ? error.message : String(error) };
        }
      }
      if ("machine" in call) {
        Object.defineProperty(process, "platform", { ...platform, value: call.machine.platform });
        return null;
      }
      db.run(sql.raw(call.sql));
      return null;
    };

    const left = (): Record<string, unknown> => Object.fromEntries(Object.entries(QUERIES).map(([name, query]) => [name, db.all(sql.raw(query))]));

    const steps: unknown[] = [];
    const step = async (what: string, call: Call): Promise<void> => {
      const answered = await answer(call);
      steps.push(normalised({ what, call, answer: answered, left: left() }));
    };
    const turn = (item: Item, cwd = checkout(item)) => ({ itemId: item.id, agentId: implementer.id, cwd });
    const getConfig = "repositoryIntelligence:getConfig" as const;
    const setConfig = "repositoryIntelligence:setConfig" as const;

    // ── The feature off, as it ships ──
    await step("the switch fingerprinted, off", { fingerprint: true });
    await step("the settings screen asks, with no payload", { channel: getConfig });
    await step("the settings screen asks with a payload it takes none of", { channel: getConfig, payload: { repositoryId: null } });
    await step("a switch that is not a boolean, refused", { channel: setConfig, payload: { enabled: "yes" } });
    await step("an empty provider and a stray field, refused", { channel: setConfig, payload: { provider: "", enabled: 1 } });
    await step("a patch that is not an object, refused", { channel: setConfig, payload: "on" });
    await step("an empty patch, which writes nothing", { channel: setConfig, payload: {} });
    await step("the implementer lent nothing, the feature off", { lend: turn(first) });
    await step("nothing synced at handover, the feature off", { syncIndex: turn(first) });
    await step("the index step skipped, the feature off", { indexStep: { itemId: first.id } });
    await step("a press on a ready index, the switch off", { prepare: ready });
    await step("a press on an index EO has no note of", { prepare: "0198a000-0000-7000-8000-0000000000aa" });
    await step("a press on an index whose checkout is gone", { prepare: unbuilt });
    await step("a press on a baseline, which has no checkout", { prepare: baseline });
    await step("a claim refused for a press never prepared", { finish: { id: ready, refused: "Something else holds that ticket." } });
    await step("a press finished without being prepared", { finish: { id: ready, refused: null } });

    // ── On, on a machine EO has not fetched the binary onto ──
    await step("the switch turned on", { channel: setConfig, payload: { enabled: true } });
    await step("the switch fingerprinted, on", { fingerprint: true });
    await step("the index step skipped for a feature, which has no repository", { indexStep: { itemId: feature.id } });
    await step("a feature lent nothing", { lend: { itemId: feature.id, agentId: implementer.id, cwd: join(root, "shop") } });
    await step("an item with no index lent no server, and told why", { lend: turn(third) });
    await step("the ready index lent no server, and moved to stale", { lend: turn(first) });
    await step("the stale index not synced at handover", { syncIndex: turn(first) });
    await step("a failed index lent no server", { lend: turn(fourth) });
    await step("the settings screen asks again", { channel: getConfig });

    // ── A provider this build does not have ──
    await step("the provider set to one this build lacks", { channel: setConfig, payload: { provider: "other" } });
    await step("the switch fingerprinted with it", { fingerprint: true });
    await step("lent nothing, the provider unknown", { lend: turn(first) });
    await step("nothing synced, the provider unknown", { syncIndex: turn(first) });
    await step("the index step skipped, the provider unknown", { indexStep: { itemId: first.id } });
    await step("a press refused as switched off, the provider unknown", { prepare: failed });
    await step("the provider set back", { channel: setConfig, payload: { provider: "codewiki" } });

    // ── On a machine upstream publishes no build for ──
    await step("a machine upstream publishes nothing for", { machine: { platform: "freebsd", arch: process.arch } });
    await step("the failed index lent no server, and told the machine cannot index", { lend: turn(fourth) });
    await step("a press on the failed index, its reason refreshed", { prepare: failed });
    await step("a press on an index never built, written failed", { prepare: fresh });
    await step("a press on the stale index, which cannot be written failed", { prepare: ready });
    await step("the first index ready again", { sql: `UPDATE repository_indexes SET status = 'ready' WHERE id = '${ready}'` });
    await step("a press on the ready index, which cannot be written failed", { prepare: ready });
    await step("the ready index not synced, moved to stale", { syncIndex: turn(first) });
    await step("a press on the index whose checkout is gone, refused first", { prepare: unbuilt });
    await step("the settings screen asks once more", { channel: getConfig });
    await step("the switch turned off", { channel: setConfig, payload: { enabled: false } });
    await step("the switch fingerprinted, off again", { fingerprint: true });

    holdTo(
      "ported-repository-index.json",
      canonical(normalised({ tables: before, queries: QUERIES, worktreeRoot, intelligenceRoot, steps }), realNow),
    );
  });
});
