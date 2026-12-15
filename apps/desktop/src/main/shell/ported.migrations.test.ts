import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "vitest";
import { openDb, type DbHandle } from "../db/client.js";
import { getSchemaVersion, isNewDatabase, runMigrations } from "../db/migrate.js";
import { sourceTreeResources } from "../testing/platform.js";
import { removeScratch } from "../testing/scratch.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The migrations, as the core migrates where no backend is spawned (rust/W8.md, B1):
 * `apps/shell/tests/ported/migrations.rs` replays every case here through
 * `core::boot::migrate`, and must leave the same file behind, byte for byte as `dump` reads it.
 *
 * A case is a database migrated to one point of the journal (its first `applied` entries), with
 * rows of that schema's where a `seed` says them, then migrated to the end: drizzle's own rows in
 * `__drizzle_migrations` (hash, `created_at`), every table, index, trigger and view, and every
 * row the migrations wrote or carried. The two refusals are migrations added after the journal's
 * end: a statement that fails, and a row left pointing at nothing (the foreign-key check).
 *
 * What a migration mints from the clock or at random (`strftime('%s', 'now')`, `unixepoch`,
 * `randomblob`, `random`) is made the same on both sides by overriding those functions on the
 * connection, as SQLite lets an application do; nothing else is changed.
 */

/** The journal's points a case starts from: empty, the first, either side of the large rebuilds, and the end. */
const POINTS = [0, 1, 16, 28, 50, 68, 72, 98, 120, 150, 168, 181];

/** A moment for `strftime('%s', 'now')` and `unixepoch('subsec')`: 2026-01-01T00:00:00Z. */
const NOW_SECONDS = 1_767_225_600;

/** Rows in the schema as it stood at a point, for the migrations after it to carry. */
const SEEDS: Record<number, string> = {
  16: `
INSERT INTO projects (id, name, key_prefix, repo_path, created_at, updated_at, jira_base_url, jira_project_key)
  VALUES ('p-alpha', 'Alpha', 'AL', '/repos/alpha', 1700000000000, 1700000001000, 'https://jira.example', 'AL');
INSERT INTO projects (id, name, key_prefix, repo_path, base_branch, test_command, created_at, updated_at)
  VALUES ('p-beta', 'Beta', 'BE', '/repos/beta', 'trunk', 'pnpm test', 1700000002000, 1700000003000);
INSERT INTO agents (id, name, role, provider, instructions, config, enabled)
  VALUES ('a-impl', 'Implementer', 'implementer', 'claude', 'Build it.', '{"allowedTools":["Read"]}', 1),
         ('a-rev', 'Reviewer', 'reviewer', 'codex', 'Check it.', '{}', 0);
INSERT INTO tickets (id, key, type, parent_id, title, body, spec, state, priority, branch, created_at, updated_at, project_id, jira_key)
  VALUES ('t-1', 'AL-1', 'feature', NULL, 'Rate limiting', 'The feature.', NULL, 'backlog', 1, NULL, 1700000010000, 1700000011000, 'p-alpha', 'AL-1'),
         ('t-2', 'AL-2', 'story', 't-1', 'Limit the API', 'The story.', '{"acceptance_criteria":["It limits."]}', 'todo', 0, 'eo/AL-2', 1700000012000, 1700000013000, 'p-alpha', NULL),
         ('t-3', 'BE-1', 'bug', NULL, 'It crashes', NULL, NULL, 'todo', 2, NULL, 1700000014000, 1700000015000, 'p-beta', NULL);
INSERT INTO ticket_deps (ticket_id, depends_on_id) VALUES ('t-2', 't-3');
INSERT INTO runs (id, ticket_id, agent_id, action, status, thread_id, worktree_path, attempt, result, tokens_in, tokens_out, cost_cents, started_at, ended_at, provider)
  VALUES ('r-1', 't-2', 'a-impl', 'implement', 'succeeded', 'thread-1', '/repos/alpha/.eo/AL-2', 1, '{"status":"done"}', 10, 20, 3, 1700000020000, 1700000030000, 'claude');
INSERT INTO run_events (run_id, seq, ts, type, payload)
  VALUES ('r-1', 0, 1700000020000, 'started', '{}'), ('r-1', 1, 1700000030000, 'result', '{"status":"done"}');
INSERT INTO comments (id, ticket_id, author_type, author_id, run_id, body, kind, created_at)
  VALUES ('c-1', 't-2', 'agent', 'a-impl', 'r-1', 'Done.', 'note', 1700000030000),
         ('c-2', 't-2', 'human', NULL, NULL, 'Why?', 'question', 1700000031000);
INSERT INTO transitions (id, ticket_id, from_state, to_state, actor, run_id, reason, ts)
  VALUES ('tr-1', 't-2', 'backlog', 'todo', 'engine', NULL, 'refined', 1700000019000);
INSERT INTO app_settings (key, value, updated_at) VALUES ('engine.paused', 'false', 1700000000000);
`,
  120: `
INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('p-gamma', 'Gamma', 'GA', 1750000000000, 1750000001000);
INSERT INTO agents (id, name, role, provider, instructions, config, enabled) VALUES ('a-gamma', 'Builder', 'implementer', 'claude', 'Build.', '{}', 1);
INSERT INTO items (id, key, type_id, parent_id, project_id, title, body, spec, pipeline_id, step_id, priority, created_at, updated_at)
  VALUES ('i-1', 'GA-1', (SELECT id FROM item_types WHERE project_id IS NULL AND slug = 'story'), NULL, 'p-gamma', 'Search', 'Find things.', '{"acceptance_criteria":["It finds."]}', 'default', 'todo', 0, 1750000010000, 1750000011000),
         ('i-2', 'GA-2', (SELECT id FROM item_types WHERE project_id IS NULL AND slug = 'bug'), NULL, 'p-gamma', 'Slow search', NULL, NULL, 'default', 'todo', 1, 1750000012000, 1750000013000);
INSERT INTO runs (id, item_id, agent_id, action, status, provider, cwd, attempt, started_at, ended_at, step_id)
  VALUES ('r-g', 'i-1', 'a-gamma', 'implement', 'failed', 'claude', '/tmp/GA-1', 1, 1750000020000, 1750000030000, 'todo');
INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES ('r-g', 0, 1750000020000, 'started', '{}');
INSERT INTO comments (id, item_id, author_type, author_id, run_id, body, kind, created_at)
  VALUES ('c-g', 'i-1', 'agent', 'a-gamma', 'r-g', 'It failed.', 'note', 1750000030000);
INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, ts) VALUES ('tr-g', 'i-1', 'backlog', 'todo', 'engine', 1750000009000);
`,
};

/** Migrations after the journal's end, each a refusal. */
const REFUSALS = [
  {
    name: "a statement fails",
    tag: "9998_refused",
    sql: "CREATE TABLE `refused_one` (`id` text PRIMARY KEY NOT NULL);\n--> statement-breakpoint\nINSERT INTO `no_such_table` (`id`) VALUES ('x');",
  },
  {
    name: "a row is left pointing at nothing",
    tag: "9999_dangling",
    sql: "INSERT INTO `comments` (`id`, `item_id`, `author_type`, `body`, `created_at`) VALUES ('c-orphan', 'no-such-item', 'human', 'Orphaned.', 1);",
  },
];

interface Journal {
  version: string;
  dialect: string;
  entries: { idx: number; version: string; when: number; tag: string; breakpoints: boolean }[];
}

/**
 * The file, as text: every schema object's `sql` by type and name, then each ordinary table's
 * rows as `INSERT`s of `quote()`d values, ordered by that text. The SQL is the replay's own
 * (`core::boot::migrate::dump`), so the two sides read the file the same way.
 */
function dump(handle: DbHandle): string {
  const client = (handle.db as unknown as { $client: { prepare: (source: string) => { all: () => unknown[]; raw: () => { all: () => unknown[][] } } } }).$client;
  const objects = client.prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name").raw().all() as [string, string, string, string | null][];
  let out = "";
  for (const [type, name, table, sql] of objects) out += `${type} ${name} ON ${table}: ${sql ?? "NULL"}\n`;
  for (const [type, name, , sql] of objects) {
    if (type !== "table" || (sql ?? "").startsWith("CREATE VIRTUAL TABLE")) continue;
    const quoted = name.replaceAll('"', '""');
    const columns = (client.prepare(`SELECT name FROM pragma_table_info('${name.replaceAll("'", "''")}')`).raw().all() as [string][]).map(([column]) => column);
    if (columns.length === 0) continue;
    const values = columns.map((column) => `quote("${column.replaceAll('"', '""')}")`).join(" || ',' || ");
    const lines = client.prepare(`SELECT 'INSERT INTO "${quoted}" VALUES(' || ${values} || ');' AS line FROM "${quoted}" ORDER BY 1`).raw().all() as [string][];
    for (const [line] of lines) out += `${line}\n`;
  }
  return out;
}

/** The clock and the dice, the same on both sides (see the replay's `steady`). */
function steady(handle: DbHandle): void {
  const client = (handle.db as unknown as { $client: { function: (name: string, options: object, fn: (...args: unknown[]) => unknown) => void } }).$client;
  let drawn = 0;
  client.function("strftime", {}, (format: unknown, at: unknown) => {
    if (format !== "%s" || at !== "now") throw new Error(`strftime(${String(format)}, ${String(at)}) is not overridden`);
    return String(NOW_SECONDS);
  });
  client.function("unixepoch", {}, (modifier: unknown) => {
    if (modifier !== "subsec") throw new Error(`unixepoch(${String(modifier)}) is not overridden`);
    return NOW_SECONDS + 0.25;
  });
  client.function("randomblob", {}, (size: unknown) => {
    drawn += 1;
    const bytes = Buffer.alloc(Number(size));
    for (let i = 0; i < bytes.length; i++) bytes[i] = (drawn * 131 + i * 17 + 7) % 256;
    return bytes;
  });
  client.function("random", { safeIntegers: true }, () => {
    drawn += 1;
    return BigInt(drawn) * 1_000_003n;
  });
}

/** A copy of the migrations whose journal stops after `applied` entries, with `extra` after it. */
function folderOf(root: string, name: string, applied: number, extra: { tag: string; sql: string }[] = []): string {
  const source = sourceTreeResources().migrations;
  const folder = join(root, name);
  mkdirSync(join(folder, "meta"), { recursive: true });
  for (const file of readdirSync(source)) if (file.endsWith(".sql")) copyFileSync(join(source, file), join(folder, file));
  const journal = JSON.parse(readFileSync(join(source, "meta", "_journal.json"), "utf8")) as Journal;
  const entries = journal.entries.slice(0, applied);
  const last = journal.entries.at(-1)?.when ?? 0;
  extra.forEach((migration, index) => {
    writeFileSync(join(folder, `${migration.tag}.sql`), migration.sql);
    entries.push({ idx: journal.entries.length + index, version: "6", when: last + 1000 * (index + 1), tag: migration.tag, breakpoints: true });
  });
  writeFileSync(join(folder, "meta", "_journal.json"), JSON.stringify({ ...journal, entries }, null, 2));
  return folder;
}

describe("the migrations, recorded for the core's own migrator (rust/W8.md, B1)", () => {
  it("leaves the same file behind from every point, and refuses the same way", () => {
    const scratch = mkdtempSync(join(tmpdir(), "eo-ported-migrations-"));
    const journal = JSON.parse(readFileSync(join(sourceTreeResources().migrations, "meta", "_journal.json"), "utf8")) as Journal;
    const total = journal.entries.length;
    // Each distinct dump once, by index: from most points the end is the same file.
    const dumps: string[] = [];
    const kept = (text: string): number => {
      const found = dumps.indexOf(text);
      if (found >= 0) return found;
      dumps.push(text);
      return dumps.length - 1;
    };
    try {
      const all = folderOf(scratch, "all", total);
      const cases = POINTS.map((applied) => {
        const handle = openDb(join(scratch, `at-${applied}.db`));
        try {
          steady(handle);
          const born = isNewDatabase(handle.db);
          runMigrations(handle.db, folderOf(scratch, `to-${applied}`, applied));
          const seed = SEEDS[applied] ?? null;
          if (seed !== null) {
            const client = (handle.db as unknown as { $client: { exec: (source: string) => void } }).$client;
            client.exec(seed);
          }
          const at = kept(dump(handle));
          const stillNew = isNewDatabase(handle.db);
          runMigrations(handle.db, all);
          return { applied, tag: journal.entries[applied - 1]?.tag ?? null, seed, born, stillNew, at, migrated: kept(dump(handle)), version: getSchemaVersion(handle.db) };
        } finally {
          handle.close();
        }
      });
      const refusals = REFUSALS.map((refusal, index) => {
        const handle = openDb(join(scratch, `refused-${index}.db`));
        try {
          steady(handle);
          runMigrations(handle.db, all);
          let error: string | null = null;
          try {
            runMigrations(handle.db, folderOf(scratch, `refused-${index}`, total, [refusal]));
          } catch (thrown) {
            error = String(thrown);
          }
          return { ...refusal, error, left: kept(dump(handle)), version: getSchemaVersion(handle.db) };
        } finally {
          handle.close();
        }
      });
      holdTo("ported-migrations.json", { total, now: NOW_SECONDS, cases, refusals, dumps });
    } finally {
      removeScratch(scratch);
    }
  });
});
