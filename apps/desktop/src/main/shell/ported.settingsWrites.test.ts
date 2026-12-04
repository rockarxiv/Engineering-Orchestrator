import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `debug:setMode`, `firstRun:setMode`, `firstRun:tourSeen` and `firstRun:finish` (W8 C3), as the TypeScript backend makes
 * them: the answer, the rows they leave and the pushes they send, for
 * rust/eo-core/src/ported/settings.rs's writes (rust/eo-core/src/ported/PORTING.md).
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const TABLES = ["app_settings"];
const NOW = 1_750_000_000_000;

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

describe("the settings writes the shell makes in Rust", () => {
  it("write, answer and push as the TypeScript backend does", async () => {
    const db = backend.db;
    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    };
    const cases: [string, () => void, [string, unknown?][]][] = [
      ["debug mode turned on", () => {}, [["debug:setMode", { enabled: true }]]],
      ["debug mode turned off again", () => setting("engine.debugMode", true), [["debug:setMode", { enabled: false }]]],
      ["debug mode refused", () => {}, [["debug:setMode"], ["debug:setMode", null], ["debug:setMode", {}], ["debug:setMode", { enabled: 1 }], ["debug:setMode", { enabled: "true" }]]],
      ["solo, no address", () => {}, [["firstRun:setMode", { mode: "solo" }]]],
      ["organisation with an address to trim", () => {}, [["firstRun:setMode", { mode: "organisation", address: "  https://eo.example 　" }]]],
      ["an address of nothing but spaces is not kept", () => setting("firstRun.address", "old"), [["firstRun:setMode", { mode: "solo", address: " \t﻿ " }]]],
      ["a next-line character is not JavaScript space", () => {}, [["firstRun:setMode", { mode: "solo", address: "\u0085" }]]],
      ["the mode refused", () => {}, [["firstRun:setMode"], ["firstRun:setMode", null], ["firstRun:setMode", {}], ["firstRun:setMode", { mode: "x" }], ["firstRun:setMode", { mode: "solo", address: 1 }], ["firstRun:setMode", { mode: "x", address: null }]]],
      ["the tour seen for the first time", () => {}, [["firstRun:tourSeen"]]],
      ["the tour seen again keeps the first time", () => setting("firstRun.tourSeenAt", 5), [["firstRun:tourSeen"]]],
      ["the tour refused", () => {}, [["firstRun:tourSeen", { a: 1 }], ["firstRun:tourSeen", null]]],
      ["first run finished", () => {}, [["firstRun:finish"]]],
      ["first run finished again keeps the first time", () => setting("firstRun.doneAt", 5), [["firstRun:finish"], ["firstRun:finish"]]],
      ["a stored null is finished now", () => setting("firstRun.doneAt", null), [["firstRun:finish"]]],
      ["finishing refused", () => {}, [["firstRun:finish", {}], ["firstRun:finish", null]]],
    ];
    const recorded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of cases) {
      clearTables(db, TABLES);
      arrange();
      const tables = snapshot(db, TABLES);
      const calls = [];
      for (const [channel, payload] of asks) calls.push(await write(backend, NOW, channel, payload));
      recorded.push({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) });
    }
    holdTo("ported-settings-writes.json", { cases: recorded });
  });
});
