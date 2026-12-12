import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `debug:getMode`, `firstRun:state` and `firstRun:tourState`, as the TypeScript backend answers
 * them, for rust/eo-core/src/ported/settings.rs (rust/eo-core/src/ported/PORTING.md).
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const CHANNELS = ["debug:getMode", "firstRun:state", "firstRun:tourState"];
/** Every table these channels read. */
const TABLES = ["app_settings", "projects"];

const PROJECT_A = "01900000-0000-7000-8000-00000000000a";
const PROJECT_B = "01900000-0000-7000-8000-00000000000b";

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
});

afterAll(async () => {
  await backend.stop();
});

describe("the settings reads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    };
    const project = (id: string, keyPrefix: string, createdAt: number): void => {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${id}, ${keyPrefix}, ${keyPrefix}, ${createdAt}, ${createdAt})`);
    };
    const states: [string, () => void][] = [
      ["a new installation", () => {}],
      ["debug mode on", () => setting("engine.debugMode", true)],
      ["debug mode stored as something other than true", () => setting("engine.debugMode", "yes")],
      ["first run chose solo", () => setting("firstRun.mode", "solo")],
      ["first run chose organisation", () => setting("firstRun.mode", "organisation")],
      ["a mode this build has no word for", () => setting("firstRun.mode", "bogus")],
      ["a mode stored as a number", () => setting("firstRun.mode", 3)],
      ["the tour seen before first run finished", () => setting("firstRun.tourSeenAt", 1_700_000_000_000)],
      ["first run finished, the tour not seen", () => setting("firstRun.doneAt", 1_700_000_000_001)],
      ["first run finished, the tour seen", () => { setting("firstRun.doneAt", 1); setting("firstRun.tourSeenAt", 2); }],
      ["finished stored as false", () => setting("firstRun.doneAt", false)],
      ["unfinished, with a project", () => project(PROJECT_A, "AAA", 10)],
      ["the only project is the one first run installed", () => { project(PROJECT_A, "AAA", 10); setting("firstRun.projectId", PROJECT_A); }],
      ["the only project is the preview's", () => { project(PROJECT_A, "AAA", 10); setting("gallery.previewProjectId", PROJECT_A); }],
      ["a second project", () => { project(PROJECT_A, "AAA", 10); project(PROJECT_B, "BBB", 20); setting("gallery.previewProjectId", PROJECT_A); }],
      ["installed and preview cover both", () => { project(PROJECT_A, "AAA", 10); project(PROJECT_B, "BBB", 20); setting("gallery.previewProjectId", PROJECT_A); setting("firstRun.projectId", PROJECT_B); }],
      ["the preview names a project that is gone", () => { project(PROJECT_A, "AAA", 10); project(PROJECT_B, "BBB", 20); setting("gallery.previewProjectId", "gone"); setting("firstRun.projectId", PROJECT_B); }],
      ["installed stored as a number", () => { project(PROJECT_A, "AAA", 10); setting("firstRun.projectId", 7); }],
    ];
    const cases: RecordedCase[] = [];
    for (const [what, arrange] of states) {
      clearTables(db, TABLES);
      arrange();
      const calls = [];
      for (const channel of CHANNELS) calls.push(await call(backend, channel));
      cases.push({ what, tables: snapshot(db, TABLES), calls });
    }
    clearTables(db, TABLES);
    const refusals = [];
    for (const channel of CHANNELS) refusals.push(await call(backend, channel, { a: 1 }), await call(backend, channel, null));
    cases.push({ what: "the contract's refusals", tables: snapshot(db, TABLES), calls: refusals });
    holdTo("ported-settings.json", { cases });
  });
});
