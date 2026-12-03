import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `sideCalls:setSmallModel`, as the TypeScript backend makes it: the answer, the rows it leaves
 * and the pushes it sends (none), for rust/eo-core/src/ported/operations_writes.rs
 * (rust/eo-core/src/ported/PORTING.md). Every other write of the group stays with the backend, and
 * that file's doc comment says why.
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
  // Nothing may dispatch while these cases run.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

describe("the operations writes the shell makes in Rust", () => {
  it("write, answer and push as the TypeScript backend does", async () => {
    const db = backend.db;
    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    };
    const choose = (backendName: unknown, model: unknown): [string, unknown] => ["sideCalls:setSmallModel", { backend: backendName, model }];
    const cases: [string, () => void, [string, unknown?][]][] = [
      ["Claude's small model chosen", () => {}, [choose("claude", "claude-haiku-4-5")]],
      ["Codex's small model chosen, trimmed", () => {}, [choose("codex", "  gpt-5-mini \t")]],
      [
        "a choice replaced, the other backend's and other settings left alone",
        () => {
          setting("sideCalls.smallModel.claude", "old");
          setting("sideCalls.smallModel.codex", "kept");
          setting("engine.debugMode", true);
        },
        [choose("claude", "claude-sonnet-4-5")],
      ],
      [
        "back to the default removes the setting",
        () => {
          setting("sideCalls.smallModel.claude", "old");
          setting("sideCalls.smallModel.codex", "kept");
        },
        [choose("claude", null)],
      ],
      ["back to the default with nothing chosen", () => {}, [choose("codex", null)]],
      ["chosen and cleared in turn", () => {}, [choose("codex", "a"), choose("codex", null), choose("codex", "b")]],
      [
        "JavaScript's spaces trimmed, a next-line character and the rest kept",
        () => {},
        [choose("claude", "　﻿ model  "), choose("codex", "\u0085"), choose("claude", 'quote " and \u0001 control')],
      ],
      [
        "a backend with no small model is refused in the answer",
        () => setting("sideCalls.smallModel.fake", "x"),
        [choose("fake", "m"), choose("Claude", "m"), choose("", null), choose("claude ", "m"), choose("codex\u0000", null)],
      ],
      [
        "the payload refused",
        () => setting("sideCalls.smallModel.claude", "old"),
        [
          ["sideCalls:setSmallModel"],
          ["sideCalls:setSmallModel", null],
          ["sideCalls:setSmallModel", []],
          ["sideCalls:setSmallModel", "claude"],
          ["sideCalls:setSmallModel", {}],
          ["sideCalls:setSmallModel", { backend: "claude" }],
          ["sideCalls:setSmallModel", { model: "m" }],
          ["sideCalls:setSmallModel", { model: null }],
          choose("claude", ""),
          choose("claude", " \t\n "),
          choose("claude", 1),
          choose("claude", false),
          choose("claude", ["m"]),
          choose("claude", { m: 1 }),
          choose(1, "m"),
          choose(null, null),
          choose(null, ""),
          choose(true, 2),
        ],
      ],
      ["unknown keys are dropped", () => {}, [["sideCalls:setSmallModel", { backend: "codex", model: "m", extra: 1 }]]],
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
    holdTo("ported-operations-writes.json", { cases: recorded });
  });
});
