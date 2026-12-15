import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, steadyIds, write, type PortedBackend, type RecordedWrite, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * W8 C3 (rust/W8.md, `jira-pull-kick`): the Jira half of `items:update` (`applyJiraEdit`,
 * `linkJiraKey`, `setJiraSync`) as `updateItemText` answers it, for the developer pack's
 * contribution to the core's edit (`rust/eo-pack-developer/src/jira/edit.rs`, through
 * `Pack::item_update`, run by `rust/eo-core/src/ported/items_writes.rs`).
 *
 * Each case is the rows an edit finds and the edits made, with the clock stopped: the answer, the
 * pushes, the effects (EO's notes on the item, `commentPosted`), the rows after, and whether the
 * edit asked the pull to drain now (`requestJiraPullDrain`, recorded by a stand-in, so nothing
 * here reaches Jira). The engine's own `items:changed` for a posted note is its listener's, which
 * the backend runs when it applies the effect, and is taken out (`ported.itemsWrites.test.ts`
 * says why). The replay is `apps/shell/tests/ported/items_update_jira.rs`, which renames the ids
 * an edit mints on both sides in order of first appearance.
 */
const kicks = vi.hoisted(() => ({ made: 0 }));

vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

vi.mock("../packs/developer/jira/pullSchedule.js", async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  requestJiraPullDrain: () => {
    kicks.made += 1;
  },
}));

const TABLES = ["app_settings", "people", "projects", "workspaces", "item_types", "items", "item_extensions", "comments", "comment_mentions", "outbox"];
const WRITTEN = ["items", "item_extensions", "comments", "comment_mentions", "outbox"];
/** 2025-06-15T15:06:40Z. */
const NOW = 1_750_000_000_000;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const LOCAL_PERSON_ID = "01a0a0af-6d78-73d8-9954-953391d30f68";
const PROJECT = id(0x91);
const WORKSPACE = id(0x81);
const STORY = id(0x71);
const FEATURE = id(0x72);
const ITEM = (n: number): string => id(0x1000 + n);
const ITEM_GONE = id(0x1fff);

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch the items these cases arrange.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

/** The write without the engine's `items:changed` for the notes it posted (see the top). */
function withoutListenersPush(made: RecordedWrite): RecordedWrite {
  const posted = made.effects.some((effect) => typeof effect === "object" && effect !== null && (effect as { kind?: unknown }).kind === "commentPosted");
  if (!posted) return made;
  const itemId = (made.payload as { itemId: string }).itemId;
  const pushes = [...made.pushes];
  const at = pushes.findIndex((push) => push.channel === "items:changed" && JSON.stringify(push.payload) === JSON.stringify({ itemId }));
  expect(at, `the engine announced ${itemId}`).toBeGreaterThanOrEqual(0);
  pushes.splice(at, 1);
  return { ...made, pushes };
}

describe("items:update's Jira half", () => {
  it("links, refuses, switches and says so as the TypeScript backend does", async () => {
    const db = backend.db;
    const type = (typeId: string, slug: string, container: number): void => {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${typeId}, ${PROJECT}, 'developer', ${slug}, ${slug}, ${`${slug}s`}, ${container}, '[]', '{}', 1)`,
      );
    };
    const item = (n: number, fields: { typeId?: string; parentId?: string | null; archivedAt?: number | null; jira?: unknown } = {}): void => {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, workspace_id, parent_id, spec, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${fields.typeId ?? STORY}, ${`Item ${n}`}, ${PROJECT}, ${WORKSPACE}, ${fields.parentId ?? null}, '{}', ${fields.archivedAt ?? null}, 20, 20)`,
      );
      if (fields.jira !== undefined) {
        db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, 'jira', ${JSON.stringify(fields.jira)}, 20)`);
      }
    };
    // Queued far ahead, so the backend's drain never reaches them while a case runs.
    const queued = (n: number, itemN: number, channel: string): void => {
      db.run(
        sql`INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, created_at)
            VALUES (${id(0x5000 + n)}, ${ITEM(itemN)}, ${WORKSPACE}, ${channel}, 'comment', '{"body":"x"}', 0, 9000000000000000, 30)`,
      );
    };
    const desk = (): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES ('engine.guards.dailyBudgetDefaultAnnounced', 'true', 0)`);
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'you', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', ${null}, 1, 1)`);
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`,
      );
      type(STORY, "story", 0);
      type(FEATURE, "feature", 1);
      item(1);
      item(2, { jira: { key: "KAN-2", id: "10002", sync: true, pullPending: false } });
      item(3, { typeId: FEATURE, jira: { key: "KAN-3", id: "10003", sync: true, pullPending: false } });
      item(4, { parentId: ITEM(3) });
      item(5, { parentId: ITEM(3), archivedAt: 500, jira: { key: null, id: null, sync: false, pullPending: false } });
      item(6, { parentId: ITEM(3), jira: { key: "KAN-6", id: null, sync: true, pullPending: false } });
      item(7, { jira: { key: null, id: null, sync: false, pullPending: false } });
      item(8, { typeId: FEATURE });
      queued(1, 2, "jira");
      queued(2, 2, "jira");
      queued(3, 2, "forge");
      queued(4, 6, "jira");
    };

    const cases: { what: string; calls: unknown[] }[] = [
      {
        what: "a key attached, sent again, and moved with the title",
        calls: [
          { itemId: ITEM(1), jiraKey: "  kan-7 " },
          { itemId: ITEM(1), jiraKey: "KAN-7" },
          { itemId: ITEM(1), jiraKey: "KAN-8", title: "Renamed" },
        ],
      },
      {
        what: "the keys refused, and an item that is gone",
        calls: [
          { itemId: ITEM(1), jiraKey: "KAN-2" },
          { itemId: ITEM(1), jiraKey: "  not a key ", title: "Not written" },
          { itemId: ITEM(1), jiraKey: "K-1" },
          { itemId: ITEM_GONE, jiraKey: "KAN-1" },
        ],
      },
      { what: "a key taken off, its queued pushes with it", calls: [{ itemId: ITEM(2), jiraKey: null }] },
      { what: "a key attached with the sync switched off in one edit", calls: [{ itemId: ITEM(1), jiraKey: "KAN-9", jiraSync: false }] },
      {
        what: "a feature switched off, again, and back on",
        calls: [
          { itemId: ITEM(3), jiraSync: false },
          { itemId: ITEM(3), jiraSync: false },
          { itemId: ITEM(3), jiraSync: true },
        ],
      },
      {
        what: "stories switched, one with no key and one already on",
        calls: [
          { itemId: ITEM(7), jiraSync: true },
          { itemId: ITEM(1), jiraSync: true },
          { itemId: ITEM(2), jiraSync: false, priority: 3 },
        ],
      },
      { what: "a feature with no stories under it", calls: [{ itemId: ITEM(8), jiraSync: false }] },
    ];

    const recorded: (RecordedWriteCase & { kicks: number[] })[] = [];
    for (const { what, calls } of cases) {
      await new Promise((resolve) => setTimeout(resolve, 50));
      db.run(sql`PRAGMA foreign_keys = OFF`);
      clearTables(db, TABLES);
      desk();
      db.run(sql`PRAGMA foreign_keys = ON`);
      const tables = snapshot(db, TABLES);
      const made: RecordedWrite[] = [];
      const kicked: number[] = [];
      for (const payload of calls) {
        // The engine announces a posted note's item at most once per 150ms window.
        await new Promise((resolve) => setTimeout(resolve, 400));
        kicks.made = 0;
        made.push(withoutListenersPush(await write(backend, NOW, "items:update", payload)));
        kicked.push(kicks.made);
      }
      recorded.push({ what, now: NOW, tables, calls: made, after: snapshot(db, WRITTEN), kicks: kicked });
    }
    holdTo("ported-items-update-jira.json", { cases: steadyIds(recorded, (value) => value.startsWith("01900000-") || value === LOCAL_PERSON_ID) });
  }, 120_000);
});
