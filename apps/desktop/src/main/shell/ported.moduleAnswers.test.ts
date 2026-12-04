import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { CustomModule, Item, ModuleManifest, Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { createProject } from "../db/repos/index.js";
import { needsBeyondGrant, type TrialGrantNeeds } from "../db/repos/moduleTrialGrantsRepo.js";
import { createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { postModuleAttachment, postModuleComment } from "../modules/moduleComments.js";
import { trialGrantRefusal } from "../modules/registry.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * What a module step's run asked the backend until rust/W8.md R3 and the core answers since
 * (`supervisor/module_answers.rs`), for apps/shell/tests/ported/module_answers.rs
 * (`ported-module-answers.json`): what a trial grant leaves out (`needsBeyondGrant`), why an
 * unapproved module may not run on an item (`trialGrantRefusal`, over grant rows), and the comment
 * a module posts and the files it attaches (`postModuleComment`, `postModuleAttachment`), with
 * the comment rows each left.
 */

const MANIFESTS: Record<string, unknown>[] = [
  { needs: { bin: [], env: [], network: false, create: false } },
  { needs: { bin: ["git", "jq"], env: ["TOKEN"], network: true, create: true }, sideEffects: true },
  { needs: { bin: ["git"], env: ["TOKEN", "OTHER"], network: false, create: false }, sideEffects: false },
  { needs: { bin: [], env: [], network: true, create: false } },
];

const GRANTED: TrialGrantNeeds[] = [
  { bin: [], env: [], network: false, sideEffects: false, create: false },
  { bin: ["git"], env: ["TOKEN"], network: true, sideEffects: false, create: false },
  { bin: ["git", "jq"], env: ["TOKEN", "OTHER"], network: true, sideEffects: true, create: true },
];

const MODULE_ID = "0198a000-0000-7000-8000-00000000a001";
const TRIAL = "0198a000-0000-7000-8000-00000000b001";
const OTHER_TRIAL = "0198a000-0000-7000-8000-00000000b002";

/** Grant rows, by what a case holds. */
const GRANT_SETS: { what: string; rows: { trial: string; needs: TrialGrantNeeds; at: number; withdrawn: number | null }[] }[] = [
  { what: "none", rows: [] },
  { what: "this trial, covering", rows: [{ trial: TRIAL, needs: GRANTED[2]!, at: 1, withdrawn: null }] },
  { what: "this trial, narrower", rows: [{ trial: TRIAL, needs: GRANTED[1]!, at: 1, withdrawn: null }] },
  { what: "another trial", rows: [{ trial: OTHER_TRIAL, needs: GRANTED[2]!, at: 1, withdrawn: null }] },
  {
    what: "withdrawn here, then granted elsewhere",
    rows: [
      { trial: TRIAL, needs: GRANTED[0]!, at: 1, withdrawn: 5 },
      { trial: TRIAL, needs: GRANTED[1]!, at: 3, withdrawn: 6 },
      { trial: OTHER_TRIAL, needs: GRANTED[2]!, at: 4, withdrawn: null },
    ],
  },
  {
    what: "withdrawn, then granted again",
    rows: [
      { trial: TRIAL, needs: GRANTED[0]!, at: 1, withdrawn: 2 },
      { trial: TRIAL, needs: GRANTED[2]!, at: 3, withdrawn: null },
    ],
  },
];

const ITEMS = [
  { trialAt: null, pipelineId: TRIAL },
  { trialAt: 10, pipelineId: null },
  { trialAt: 10, pipelineId: TRIAL },
  { trialAt: 10, pipelineId: OTHER_TRIAL },
];

function rows(db: Db, table: string): unknown[] {
  return db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`));
}

/** Every table holding a row, as `common::load` takes them. */
function tables(db: Db): Record<string, unknown[]> {
  const names = db.all<{ name: string }>(sql.raw(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '__drizzle%' AND sql NOT LIKE 'CREATE VIRTUAL%' AND name NOT LIKE '%_fts_%' ORDER BY name`));
  const held: Record<string, unknown[]> = {};
  for (const { name } of names) {
    const found = db.all(sql.raw(`SELECT * FROM "${name}"`));
    if (found.length > 0) held[name] = found;
  }
  return held;
}

const COMMENT_COLUMNS = `SELECT item_id AS itemId, author_type AS authorType, author_id AS authorId, body, run_id AS runId, kind FROM comments ORDER BY rowid`;

/**
 * The recording with every id this run minted (a UUIDv7, which no clock pins) named by the order
 * it is first met, wherever it appears, and every stamp the migrations took from SQLite's own clock
 * (within an hour of `realNow`, which the faked `Date` cannot reach) pinned, so one run's fixture
 * is the next one's; the constants above are kept.
 */
function canonical<T>(value: T, realNow: number): T {
  const seen = new Map<string, string>();
  const text = JSON.stringify(value).replace(/[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}/g, (id) => {
    if (id.startsWith("0198a000-")) return id;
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
afterAll(() => {
  vi.useRealTimers();
  for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true });
});

describe("a module step's answers, recorded for the core (rust/W8.md R3)", () => {
  it("records what a grant leaves out, the refusal, and a module's comments and files", async () => {
    const realNow = Date.now();
    vi.useFakeTimers({ toFake: ["Date"], now: 1_750_000_000_000 });
    const beyond = MANIFESTS.flatMap((manifest) => GRANTED.map((granted) => ({ manifest, granted, beyond: needsBeyondGrant(manifest as unknown as ModuleManifest, granted) })));

    const refusals: unknown[] = [];
    for (const set of GRANT_SETS) {
      const { db } = openMigratedTestDb();
      db.run(sql`PRAGMA foreign_keys = OFF`);
      set.rows.forEach((row, index) => {
        db.run(
          sql`INSERT INTO module_trial_grants (id, module_id, trial_pipeline_id, granted_by, granted_at, needs, withdrawn_at) VALUES (${`0198a000-0000-7000-8000-00000000c00${index}`}, ${MODULE_ID}, ${row.trial}, ${"person"}, ${row.at}, ${JSON.stringify(row.needs)}, ${row.withdrawn})`,
        );
      });
      const grants = rows(db, "module_trial_grants");
      for (const manifest of MANIFESTS) {
        for (const item of ITEMS) {
          const module = { id: MODULE_ID, name: "Deploy check", manifest } as unknown as CustomModule;
          refusals.push({ what: set.what, grants, module, item, refusal: trialGrantRefusal(db, module, item as Pick<Item, "trialAt" | "pipelineId">) });
        }
      }
    }

    // A module's comments and files, on a database with two items.
    const { db } = openMigratedTestDb();
    const project = createProject(db, { name: "Shop", keyPrefix: "SHOP" }).id as Uuid;
    const first = createTestItem(db, { type: "story", title: "The run's item", stepId: "todo", projectId: project });
    const second = createTestItem(db, { type: "story", title: "Another item", stepId: "todo", projectId: project });
    // The run the comments name has no row here: the core's store is handed the same rows, its
    // foreign keys off as these are.
    db.run(sql`PRAGMA foreign_keys = OFF`);
    const before = tables(db);
    const module = { id: MODULE_ID, name: "Release notes", manifest: MANIFESTS[0] } as unknown as CustomModule;
    const runId = "0198a000-0000-7000-8000-00000000d001" as Uuid;
    const comments: unknown[] = [];
    for (const [key, body] of [
      [first.key, "All green."],
      [second.key, "Seen from the other item, @someone."],
      [first.key, ""],
      ["NOPE-9", "Nobody."],
    ] as const) {
      const said = postModuleComment(db, { module, item: first, runId }, { key, body });
      comments.push({ key, body, said });
    }
    const commentRows = db.all(sql.raw(COMMENT_COLUMNS));

    const directory = realpathSync(mkdtempSync(join(tmpdir(), "eo-ported-module-files-")));
    scratch.push(directory);
    writeFileSync(join(directory, "a.txt"), "a\n");
    mkdirSync(join(directory, "sub"));
    writeFileSync(join(directory, "sub", "b.md"), "b\n");
    symlinkSync(join(directory, "a.txt"), join(directory, "linked.txt"));
    const attachments: unknown[] = [];
    for (const paths of [["a.txt"], ["a.txt", "sub/b.md"], ["missing.txt"], ["linked.txt", "../outside.txt", "sub"], ["/etc/hosts"]]) {
      const said = await postModuleAttachment(db, undefined, { module, item: first, runId }, { paths, caption: "Files.", directory });
      attachments.push({ paths, said: typeof said === "string" ? said.replaceAll(directory, "$DIR") : said });
    }

    holdTo(
      "ported-module-answers.json",
      canonical({
        beyond,
        refusals,
        written: { tables: before, item: first, runId, module, comments, commentRows, commentQuery: COMMENT_COLUMNS, attachments },
      }, realNow),
    );
  });
});
