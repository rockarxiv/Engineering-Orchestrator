import { createHash } from "node:crypto";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { migrateCarriedSchemas } from "../actionDefinitionAdoption.js";
import { openDb, type Db, type DbHandle } from "../db/client.js";
import { runMigrations } from "../db/migrate.js";
import { compareTemplateVersions, loadTemplateHistory, type TemplateHistory, type TemplateVersion } from "../gallery/history.js";
import { backfillPipelineOrigins } from "../gallery/origins.js";
import { splitSharedPipelinesOrHold } from "../gallery/sharedPipelines.js";
import { applyTemplateUpdates } from "../gallery/templateUpdates.js";
import { chooseTemplateAgent, TEMPLATE_AGENT_CHOICE_SOURCE } from "../gallery/updateAgents.js";
import { handleMessageHere, onMessageAnswered } from "../messages/messages.js";
import { sourceTreeResources } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";
import { deliveryProject, ITEM, REVIEWER, story } from "../testing/scenarios/seed.js";

/**
 * The template passes `startMain` runs before the window, for the core's own start where no
 * backend is spawned (rust/W8.md, B2; rust/eo-core/src/core/boot/templates):
 * `apps/shell/tests/ported/templates.rs` replays every case here through
 * `core::boot::templates`, and must leave the same rows behind.
 *
 * A case starts from a freshly migrated database (every row in it recorded as `tables`), then
 * takes its steps in order: statements of SQL, a start's passes over the shipped template history
 * or over the history as an older build shipped it (`through`), and a person answering a message
 * in the Inbox (`handleMessageHere`, which sets off what `startMain` registers with
 * `onMessageAnswered`). After each step, every table's rows as `.dump` writes them
 * (`core::boot::migrate::dump`'s `INSERT`s, `quote()`d by SQLite) are recorded where they changed,
 * with the lines the start logged. FTS5's shadow tables are left out: their pages depend on the
 * order rows were inserted in, which loading a recording cannot repeat.
 *
 * Ids come from one counter (`00000000-0000-7000-8000-<n>`), and the clock is stopped, the same on
 * both sides. And every version of every template the build ships, by the digest its stored copy
 * is keyed by, so the history is read alike before any of it is stored.
 */
const ids = vi.hoisted(() => ({ next: 0 }));
vi.mock("@eo/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@eo/core")>()),
  uuidv7: () => `00000000-0000-7000-8000-${(++ids.next).toString(16).padStart(12, "0")}`,
}));

/** 2026-11-03 09:00 UTC: the day after the scenarios' seed. */
const NOW = Date.UTC(2026, 10, 3, 9, 0, 0);
/** A moment for the migrations' `strftime('%s', 'now')`, as the migrations' recorder stops it. */
const NOW_SECONDS = 1_767_225_600;
const DELIVERY = "software-feature-to-merge";

/** `answer`: the offered answer naming `label`. */
type Step = { sql: string[] } | { run: Record<string, string> | null } | { answer: { label: string } };

interface Case {
  what: string;
  steps: Step[];
}

const seeded = (): string[] => {
  const delivery = deliveryProject("claude");
  const rows = delivery.seed.flatMap(({ table, rows }) =>
    rows.map((row) => {
      const columns = Object.keys(row);
      const values = Object.values(row).map((value) => (typeof value === "string" ? `'${value.replaceAll("'", "''")}'` : String(value)));
      return `INSERT INTO "${table}" (${columns.map((column) => `"${column}"`).join(", ")}) VALUES (${values.join(", ")})`;
    }),
  );
  return [...rows, ...(delivery.sql ?? []), story(ITEM, "SC-1", "First")];
};

const CASES: Case[] = [
  { what: "a new installation", steps: [{ run: null }, { run: null }] },
  {
    what: "the scenarios' Delivery, with a schema an agent still carries",
    steps: [
      {
        sql: [
          ...seeded(),
          `UPDATE agents SET config = json_set(config, '$.schemasByAction', json('{"implement":true}')) WHERE role = 'implementer'`,
          `UPDATE agents SET config = json_set(config, '$.schemasByAction', json('[1]')) WHERE role = 'reviewer'`,
        ],
      },
      { run: null },
      { run: null },
    ],
  },
  { what: "an older template history, then this build's", steps: [{ sql: seeded() }, { run: { [DELIVERY]: "1.3" } }, { run: null }] },
  {
    what: "an update held because it conflicts with the person's change",
    steps: [
      { sql: seeded() },
      { run: { [DELIVERY]: "1.1" } },
      { sql: [`UPDATE pipeline_steps SET results = json_set(results, '$[0].label', 'Ship it') WHERE id = 'ready_to_merge'`] },
      { run: null },
      { run: null },
    ],
  },
  {
    what: "an update waiting for the person to choose an agent, answered in the Inbox",
    steps: [
      {
        sql: [
          ...seeded(),
          // The Reviewer Delivery names retired, and two to choose between for the board the update adds.
          `UPDATE agents SET archived_at = ${NOW - 1000} WHERE id = '${REVIEWER}'`,
          `INSERT INTO agents (id, name, role, provider, instructions, config, enabled) VALUES ('01900000-0000-7000-8000-0000000000e1', 'Critic', 'reviewer', 'claude', 'Check it.', '{}', 1), ('01900000-0000-7000-8000-0000000000e2', 'Checker', 'reviewer', 'claude', 'Check it again.', '{}', 1)`,
        ],
      },
      { run: null },
      { answer: { label: "Checker" } },
      { run: null },
    ],
  },
];

let scratch = "";

beforeAll(() => {
  scratch = mkdtempSync(join(tmpdir(), "eo-ported-templates-"));
});

afterAll(() => {
  vi.useRealTimers();
  removeScratch(scratch);
});

type Client = { prepare: (source: string) => { all: () => unknown[]; raw: () => { all: () => unknown[][] } }; function: (name: string, options: object, fn: (...args: unknown[]) => unknown) => void };

function clientOf(handle: DbHandle): Client {
  return (handle.db as unknown as { $client: Client }).$client;
}

/** The migrations' clock and dice, stopped as `ported.migrations.test.ts` stops them, on the migrating connection only. */
function steady(client: Client): void {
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

/** Every ordinary table but drizzle's journal, SQLite's own and FTS5's shadow tables. */
function tablesOf(client: Client): string[] {
  const objects = client.prepare("SELECT name, sql FROM sqlite_master WHERE type = 'table' ORDER BY name").raw().all() as [string, string | null][];
  const virtual = objects.filter(([, text]) => (text ?? "").startsWith("CREATE VIRTUAL TABLE")).map(([name]) => name);
  return objects
    .map(([name]) => name)
    .filter((name) => !virtual.includes(name) && !virtual.some((table) => name.startsWith(`${table}_`)) && !name.startsWith("sqlite_") && name !== "__drizzle_migrations");
}

/** A table's rows as `.dump` writes them, in the order of that text (`core::boot::migrate::dump`). */
function linesOf(client: Client, table: string): string[] {
  const quoted = table.replaceAll('"', '""');
  const columns = (client.prepare(`SELECT name FROM pragma_table_info('${table.replaceAll("'", "''")}')`).raw().all() as [string][]).map(([column]) => column);
  const values = columns.map((column) => `quote("${column.replaceAll('"', '""')}")`).join(" || ',' || ");
  return (client.prepare(`SELECT 'INSERT INTO "${quoted}" VALUES(' || ${values} || ');' AS line FROM "${quoted}" ORDER BY 1`).raw().all() as [string][]).map(([line]) => line);
}

/** The history as an older build shipped it: each template's versions up to `last`. */
function through(history: TemplateHistory, last: Record<string, string>): TemplateHistory {
  const kept = new Map<string, readonly TemplateVersion[]>();
  for (const [slug, versions] of history) {
    const limit = last[slug];
    const older = versions.filter((version) => limit === undefined || compareTemplateVersions(version.version, limit) <= 0);
    if (older.length > 0) kept.set(slug, older);
  }
  return kept;
}

/** `updateTemplates` as `startMain` logs it. */
function updateTemplates(db: Db, history: TemplateHistory, said: string[]): void {
  for (const update of applyTemplateUpdates(db, history, { isTheRecord: false })) {
    const what =
      update.outcome === "applied"
        ? `updated as v${update.version}`
        : update.outcome === "caught-up"
          ? "already had every change"
          : update.outcome === "waiting"
            ? `waiting for the person to choose the ${update.kinds.join(", ")} agent`
            : "held: it conflicts";
    said.push(`[eo] pipeline ${update.pipelineId}: template ${update.slug} ${update.from} → ${update.to}, ${what}`);
  }
}

/** `startMain`'s template passes, from `migrateCarriedSchemas` to the updates, as it logs them. */
function atStart(db: Db, history: TemplateHistory, said: string[]): void {
  const adopted = migrateCarriedSchemas(db);
  for (const origin of backfillPipelineOrigins(db, history).recorded) said.push(`[eo] pipeline ${origin.pipelineId} comes from template ${origin.slug} ${origin.version}`);
  for (const split of splitSharedPipelinesOrHold(db, { isTheRecord: false })) {
    const copies = split.copies.map((copy) => `${copy.pipelineId} for project ${copy.projectId} (${copy.movedItems} items moved)`).join(", ");
    said.push(`[eo] pipeline ${split.pipelineId} is project ${split.keptBy}'s now${copies === "" ? "" : `; copies: ${copies}`}`);
  }
  updateTemplates(db, history, said);
  if (adopted.defined.length > 0) said.push(`[eo] action definitions written from agent config: ${adopted.defined.map(({ role, action }) => `${role}/${action}`).join(", ")}`);
}

describe("the template passes at start, recorded for the core's own start (rust/W8.md, B2)", () => {
  it("leave the same rows behind, and answer an agent choice the same way", () => {
    const history = loadTemplateHistory(sourceTreeResources().gallery);
    const shipped = [...history.values()].flat().map((version) => ({
      slug: version.slug,
      version: version.version,
      notes: version.notes,
      digest: createHash("sha256").update(JSON.stringify(version.document)).digest("hex"),
    }));
    vi.useFakeTimers({ toFake: ["Date"], now: NOW });
    const cases = CASES.map((recorded, index) => {
      const path = join(scratch, `case-${index}.db`);
      const migrating = openDb(path);
      try {
        steady(clientOf(migrating));
        runMigrations(migrating.db, sourceTreeResources().migrations);
      } finally {
        migrating.close();
      }
      const handle = openDb(path);
      const said: string[] = [];
      const off = onMessageAnswered(TEMPLATE_AGENT_CHOICE_SOURCE, (answeredIn, message) => {
        if (answeredIn === handle.db && chooseTemplateAgent(handle.db, message)) updateTemplates(handle.db, history, said);
      });
      try {
        const client = clientOf(handle);
        const names = tablesOf(client);
        const tables = Object.fromEntries(names.map((table) => [table, handle.db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
        let before = Object.fromEntries(names.map((table) => [table, linesOf(client, table)]));
        ids.next = 0;
        const steps = recorded.steps.map((step) => {
          said.length = 0;
          let answer: { messageId: string; answer: string } | undefined;
          if ("sql" in step) for (const statement of step.sql) handle.db.run(sql.raw(statement));
          if ("run" in step) atStart(handle.db, step.run === null ? history : through(history, step.run), said);
          if ("answer" in step) {
            const [open] = handle.db.all<{ id: string; options: string }>(sql.raw(`SELECT id, options FROM messages WHERE source = '${TEMPLATE_AGENT_CHOICE_SOURCE}' AND handled_at IS NULL ORDER BY id`));
            const offered = (JSON.parse(open?.options ?? "[]") as string[]).find((option) => option.includes(step.answer.label));
            if (open === undefined || offered === undefined) throw new Error(`nothing to answer with ${step.answer.label}: ${open?.options}`);
            answer = { messageId: open.id, answer: offered };
            const handled = handleMessageHere(handle.db, { messageId: open.id, how: "answered", answer: offered });
            if (!handled.ok) throw new Error(handled.problem);
          }
          const after = Object.fromEntries(names.map((table) => [table, linesOf(client, table)]));
          const changed = Object.fromEntries(names.filter((table) => JSON.stringify(after[table]) !== JSON.stringify(before[table])).map((table) => [table, after[table]]));
          before = after;
          return { ...step, ...(answer === undefined ? {} : { answer }), said: [...said], changed };
        });
        return { what: recorded.what, tables, steps };
      } finally {
        off();
        handle.close();
      }
    });
    holdTo("ported-templates.json", { now: NOW, shipped, cases });
  });
});
