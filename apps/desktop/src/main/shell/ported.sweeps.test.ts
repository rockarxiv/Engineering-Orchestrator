import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { sweepArchive } from "../archive/sweep.js";
import { openDb, type DbHandle } from "../db/client.js";
import { runMigrations } from "../db/migrate.js";
import { sweepHandledMessages } from "../db/repos/messagesRepo.js";
import { clearTables, holdTo, snapshot } from "../testing/portedRecorder.js";
import { sourceTreeResources } from "../testing/platform.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * The archive sweep and the message sweep, as the TypeScript runs them, for the core's
 * `outbound` subsystem (rust/eo-core/src/core/outbound.rs, rust/CORE.md W2): each case's rows, the
 * sweeps run at a fixed `now`, and every row after. Ids come from one counter
 * (`00000000-0000-7000-8000-<n>`), which the replay mints alike.
 */
const ids = vi.hoisted(() => ({ next: 0 }));
vi.mock("@eo/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@eo/core")>()),
  uuidv7: () => `00000000-0000-7000-8000-${(++ids.next).toString(16).padStart(12, "0")}`,
}));

/** Every table the sweeps read or write. The item types too: the migrations' have ids of their own. */
const TABLES = ["projects", "item_types", "pipelines", "pipeline_steps", "items", "transitions", "comments", "comment_mentions", "messages", "app_settings"];
const NOW = 1_800_000_000_000;
const DAY = 24 * 60 * 60 * 1000;
const PROJECT = "01900000-0000-7000-8000-0000000000a1";
const ARCHIVED_PROJECT = "01900000-0000-7000-8000-0000000000a2";

let scratch = "";
let handle: DbHandle;

beforeAll(() => {
  scratch = mkdtempSync(join(tmpdir(), "eo-ported-sweeps-"));
  handle = openDb(join(scratch, "eo.db"));
  runMigrations(handle.db, sourceTreeResources().migrations);
  handle.db.run(sql`PRAGMA foreign_keys = OFF`);
});

afterAll(() => {
  handle.close();
  removeScratch(scratch);
});

describe("the sweeps the core runs while it owns outbound", () => {
  it("archive and delete as the TypeScript does", () => {
    const db = handle.db;
    const run = (statement: string): void => {
      db.run(sql.raw(statement));
    };
    const base = (): void => {
      run(
        `INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, created_at) VALUES ` +
          `('type-story', NULL, 'developer', 'story', 'Story', 'Stories', 0, 0), ('type-feature', NULL, 'developer', 'feature', 'Feature', 'Features', 1, 0)`,
      );
      run(`INSERT INTO projects (id, name, key_prefix, created_at, updated_at, archived_at) VALUES ('${PROJECT}', 'Live', 'SC', 0, 0, NULL), ('${ARCHIVED_PROJECT}', 'Put away', 'PA', 0, 0, 5)`);
      run(`INSERT INTO pipelines (id, name, project_id, entry_step_id, created_at, updated_at) VALUES ('p', 'Sweep', '${PROJECT}', 'open', 0, 0)`);
      run(
        `INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES ('open', 'p', 0, 'Open', 'user', 0), ('done', 'p', 1, 'Done', 'user', 1), ('shipped', 'p', 2, 'Shipped', 'user', 1)`,
      );
    };
    const item = (id: string, key: string, step: string | null, options: { parent?: string; project?: string; archived?: number } = {}): void => {
      run(
        `INSERT INTO items (id, key, type_id, project_id, parent_id, title, body, pipeline_id, step_id, archived_at, created_at, updated_at) VALUES ` +
          `('${id}', '${key}', '${step === null ? "type-feature" : "type-story"}', '${options.project ?? PROJECT}', ${options.parent === undefined ? "NULL" : `'${options.parent}'`}, '${key}', NULL, 'p', ${step === null ? "NULL" : `'${step}'`}, ${options.archived ?? "NULL"}, 0, 0)`,
      );
    };
    let transition = 0;
    const entered = (itemId: string, step: string, at: number): void => {
      transition += 1;
      run(`INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, ts) VALUES ('t-${transition}', '${itemId}', 'open', '${step}', 'human', ${at})`);
    };
    const setting = (value: unknown): void => {
      run(`INSERT INTO app_settings (key, value, updated_at) VALUES ('project.archiveAfterDays', '${JSON.stringify(value)}', 0)`);
    };
    let message = 0;
    const handled = (recipient: string, handledAt: number | null): void => {
      message += 1;
      run(
        `INSERT INTO messages (id, recipient_id, source, body, created_at, handled_at, handled_how) VALUES ('m-${String(message).padStart(4, "0")}', '${recipient}', 'engine', 'Body ${message}', 0, ${handledAt ?? "NULL"}, ${handledAt === null ? "NULL" : "'dismissed'"})`,
      );
    };

    const states: [string, () => void][] = [
      ["nothing finished", () => item("i1", "SC-1", "open")],
      [
        "finished past the default limit, and not yet",
        () => {
          item("i1", "SC-1", "done");
          entered("i1", "done", NOW - 15 * DAY - 5);
          item("i2", "SC-2", "done");
          entered("i2", "done", NOW - 13 * DAY);
          item("i3", "SC-3", "shipped");
          entered("i3", "done", NOW - 40 * DAY);
          entered("i3", "shipped", NOW - 20 * DAY);
        },
      ],
      [
        "a day's limit, a day ago",
        () => {
          setting({ days: 1 });
          item("i1", "SC-1", "done");
          entered("i1", "done", NOW - DAY);
        },
      ],
      [
        "never archived",
        () => {
          setting({ days: null });
          item("i1", "SC-1", "done");
          entered("i1", "done", NOW - 400 * DAY);
        },
      ],
      [
        "at once, and the limit written as text",
        () => {
          setting({ days: 0 });
          item("i1", "SC-1", "done");
          entered("i1", "done", NOW);
        },
      ],
      [
        "the limit stored as a string",
        () => {
          setting({ days: "3" });
          item("i1", "SC-1", "done");
          entered("i1", "done", NOW - 4 * DAY);
        },
      ],
      ["a setting with no days", () => {
        setting({ weeks: 2 });
        item("i1", "SC-1", "done");
        entered("i1", "done", NOW - 30 * DAY);
      }],
      [
        "a feature whose stories are all finished, and one whose are not",
        () => {
          item("f1", "SC-10", null);
          item("c1", "SC-11", "done", { parent: "f1" });
          entered("c1", "done", NOW - 30 * DAY);
          item("c2", "SC-12", "done", { parent: "f1" });
          entered("c2", "done", NOW - 16 * DAY);
          item("f2", "SC-20", null);
          item("c3", "SC-21", "done", { parent: "f2" });
          entered("c3", "done", NOW - 30 * DAY);
          item("c4", "SC-22", "open", { parent: "f2" });
        },
      ],
      [
        "finished with no transition into its step, on an archived project, and already archived",
        () => {
          item("i1", "SC-1", "done");
          item("i2", "PA-1", "done", { project: ARCHIVED_PROJECT });
          entered("i2", "done", NOW - 20 * DAY);
          item("i3", "SC-3", "done", { archived: 7 });
          entered("i3", "done", NOW - 20 * DAY);
        },
      ],
      [
        "handled messages: past the week, inside it, open, and past a hundred",
        () => {
          handled("person-a", NOW - 8 * DAY);
          handled("person-a", NOW - 7 * DAY);
          handled("person-a", NOW - 6 * DAY);
          handled("person-a", null);
          for (let index = 0; index < 101; index += 1) handled("person-b", NOW - index * 1000);
        },
      ],
    ];

    const cases: unknown[] = [];
    for (const [what, arrange] of states) {
      clearTables(db, TABLES);
      transition = 0;
      message = 0;
      base();
      arrange();
      const tables = snapshot(db, TABLES);
      ids.next = 0;
      // `Date.now()` is `now` throughout, as a sweep reads it once and a note is stamped with it.
      vi.useFakeTimers({ toFake: ["Date"], now: NOW });
      const archive = sweepArchive(db, NOW);
      const messages = sweepHandledMessages(db, NOW);
      vi.useRealTimers();
      cases.push({ what, now: NOW, tables, archive, messages, after: snapshot(db, TABLES) });
    }
    holdTo("ported-sweeps.json", { tables: TABLES, cases });
  });
});
