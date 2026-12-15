import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `guards:set`, as the TypeScript backend makes it: the answer, the rows it leaves and the
 * pushes it sends (none), for rust/eo-core/src/ported/knowledge_writes.rs
 * (rust/eo-core/src/ported/PORTING.md). Every other write of the group stays with the backend,
 * and that file's doc comment says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const TABLES = ["app_settings", "pipeline_steps"];
const NOW = 1_750_000_000_000;
const MAX_SAFE = Number.MAX_SAFE_INTEGER;

/** `DEFAULT_GUARD_CONFIG`, written out so a case states what it sends. */
const GUARDS = {
  globalConcurrency: 1,
  perRepositoryConcurrency: 1,
  perAgentConcurrency: 1,
  perItemAttemptLimit: 3,
  wallClockTimeoutMs: 7_200_000,
  inactivityTimeoutMs: 600_000,
  perItemBudgetCents: null,
  dailyBudgetCents: 5_000,
  interpretReplies: true,
  agentMentionDepth: 3,
  watchRoundTripsPerItem: 5,
  memoryDeliveryChars: 4_000,
  skillStaleAfterRuns: 20,
  skillArchiveAfterRuns: 50,
  skillMaxBodyChars: 8_000,
  trialsFirst: true,
  trialRoundsPerDraft: 8,
  trialBudgetCentsPerDraft: null,
  trialStopOnRepeatedFailure: true,
  runMemoryMaxMb: null,
};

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

describe("the knowledge writes the shell makes in Rust", () => {
  it("write, answer and push as the TypeScript backend does", async () => {
    const db = backend.db;
    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    };
    const raw = (key: string, text: string): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${text}, 0)`);
    };
    let nextStep = 1;
    const step = (pipelineId: string, position: number, name: string, timeoutMs: unknown, json: { inputs?: string; results?: string; brief?: string | null } = {}): void => {
      const id = `00000000-0000-7000-8000-${String(nextStep++).padStart(12, "0")}`;
      db.run(
        sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, timeout_ms, inputs, results, brief) VALUES (${id}, ${pipelineId}, ${position}, ${name}, ${timeoutMs}, ${json.inputs ?? "{}"}, ${json.results ?? "[]"}, ${json.brief ?? null})`,
      );
    };
    const set = (patch: Record<string, unknown> = {}): [string, unknown] => ["guards:set", { ...GUARDS, ...patch }];
    const P1 = "00000000-0000-7000-8000-0000000000a1";
    const P2 = "00000000-0000-7000-8000-0000000000a2";

    const cases: [string, () => void, [string, unknown?][]][] = [
      ["saved over nothing", () => {}, [set()]],
      [
        "saved over a stored config, unknown keys dropped and the schema's order stored",
        () => {
          setting("engine.guards", { ...GUARDS, globalConcurrency: 4, memoryScopeMaxEntries: 30 });
          setting("engine.debugMode", true);
        },
        [["guards:set", { extra: 1, ...Object.fromEntries(Object.entries({ ...GUARDS, perAgentConcurrency: 2 }).reverse()) }]],
      ],
      [
        "every bound, and the nullable ones set",
        () => {},
        [
          set({
            globalConcurrency: 16,
            perRepositoryConcurrency: 16,
            perAgentConcurrency: 16,
            perItemAttemptLimit: 20,
            wallClockTimeoutMs: MAX_SAFE,
            inactivityTimeoutMs: 0,
            perItemBudgetCents: 0,
            dailyBudgetCents: null,
            interpretReplies: false,
            agentMentionDepth: 20,
            watchRoundTripsPerItem: 100,
            memoryDeliveryChars: 40_000,
            skillStaleAfterRuns: 10_000,
            skillArchiveAfterRuns: 10_000,
            skillMaxBodyChars: 1_000_000,
            trialsFirst: false,
            trialRoundsPerDraft: 100,
            trialBudgetCentsPerDraft: 12_345,
            trialStopOnRepeatedFailure: false,
            runMemoryMaxMb: 1_048_576,
          }),
          set({ runMemoryMaxMb: 256, perItemBudgetCents: MAX_SAFE, skillStaleAfterRuns: 1, skillArchiveAfterRuns: 1 }),
        ],
      ],
      [
        "a step at exactly the run timeout, and steps with no limit, are no problem",
        () => {
          step(P1, 0, "Build", 900_000);
          step(P1, 1, "Review", null);
          step(P2, 0, "Lower", 60_000);
          step(P2, 1, "Negative", -5);
          step(P2, 2, "Empty text", "");
        },
        [set({ wallClockTimeoutMs: 900_000 })],
      ],
      [
        "a step asking for longer than a lowered run timeout is refused, naming it",
        () => {
          step(P1, 0, "Merge", 1_200_000);
        },
        [set({ wallClockTimeoutMs: 900_000 })],
      ],
      [
        "every step that asks for longer, by pipeline and then position, each in its unit",
        () => {
          step(P2, 1, "Second pipeline, later", 120_000);
          step(P2, 0, "Second pipeline, first", 61_000);
          step(P1, 3, "A tie, inserted first", 90_500);
          step(P1, 3, "A tie, inserted second", 1_000);
          step(P1, 1, "One minute", 60_000);
          step(P1, 2, "A fraction", 90_000.5);
          step(P1, 0, "Not a number", "abc");
          step(P1, 4, "A number as text", "1500");
          step(P1, 5, "Within", 400);
        },
        [set({ wallClockTimeoutMs: 500 }), set({ wallClockTimeoutMs: 59_000 }), set({ wallClockTimeoutMs: 90_000 }), set({ wallClockTimeoutMs: 1_800_000 })],
      ],
      [
        "the run timeout in seconds and in milliseconds",
        () => {
          step(P1, 0, "Deploy", 7_200_000);
        },
        [set({ wallClockTimeoutMs: 1000 }), set({ wallClockTimeoutMs: 30_000 }), set({ wallClockTimeoutMs: 1 }), set({ wallClockTimeoutMs: 61_234 })],
      ],
      [
        "a step's JSON columns as drizzle reads them",
        () => {
          step(P1, 0, "Briefed", 600_000, { inputs: '{"a":1}', results: '[{"key":"done"}]', brief: '{"text":"x"}' });
          step(P1, 1, "Odd but JSON", 600_000, { inputs: "5", results: '"x"', brief: "null" });
        },
        [set({ wallClockTimeoutMs: 300_000 })],
      ],
      [
        "the archive count below the stale count is refused, with what is stored",
        () => {
          setting("engine.guards", { globalConcurrency: 3, dailyBudgetCents: null, memoryScopeMaxChars: 9, unknown: "kept out" });
        },
        [set({ skillStaleAfterRuns: 30, skillArchiveAfterRuns: 29 })],
      ],
      [
        "a step and the skill counts refused together, steps first",
        () => {
          step(P1, 0, "Watch", 3_600_000);
        },
        [set({ wallClockTimeoutMs: 1_800_000, skillStaleAfterRuns: 10_000, skillArchiveAfterRuns: 1 })],
      ],
      [
        "a refusal over a stored config that is not an object reads the defaults",
        () => {
          setting("engine.guards", [7, 8]);
          step(P1, 0, "Slow", 7_200_000);
        },
        [set({ wallClockTimeoutMs: 60_000 })],
      ],
      [
        "a refusal over a stored string, twice",
        () => {
          raw("engine.guards", '"abc"');
          step(P1, 0, "Slow", 7_200_000);
        },
        [set({ wallClockTimeoutMs: 60_000 }), set({ wallClockTimeoutMs: 120_000 })],
      ],
      [
        "a stored null config",
        () => {
          raw("engine.guards", "null");
          step(P1, 0, "Slow", 7_200_000);
        },
        [set({ wallClockTimeoutMs: 60_000 })],
      ],
      [
        "a refusal over a stored config that fails the schema answers that it does",
        () => {
          setting("engine.guards", { ...GUARDS, globalConcurrency: 99 });
          step(P1, 0, "Slow", 7_200_000);
        },
        [set({ wallClockTimeoutMs: 60_000 })],
      ],
      [
        "a refusal over a stored null where the schema wants a number",
        () => {
          setting("engine.guards", { wallClockTimeoutMs: null });
        },
        [set({ skillArchiveAfterRuns: 1 })],
      ],
      [
        "a retired key that fails nothing, and a saved one that passes, on a refusal",
        () => {
          setting("engine.guards", { memoryScopeMaxEntries: "not a number", runMemoryMaxMb: 512, trialsFirst: false });
        },
        [set({ skillArchiveAfterRuns: 1 })],
      ],
      [
        "saved twice, the second over the first",
        () => {},
        [set({ globalConcurrency: 2 }), set({ globalConcurrency: 3, perItemBudgetCents: 100 })],
      ],
      [
        "a stored config that fails the schema is overwritten by a save",
        () => {
          raw("engine.guards", '{"globalConcurrency":"many"}');
        },
        [set()],
      ],
      [
        "the payload refused",
        () => {},
        [
          ["guards:set"],
          ["guards:set", null],
          ["guards:set", {}],
          ["guards:set", []],
          ["guards:set", "guards"],
          ["guards:set", 5],
          set({ globalConcurrency: 0 }),
          set({ globalConcurrency: -1 }),
          set({ globalConcurrency: 0.5 }),
          set({ globalConcurrency: -0.5 }),
          set({ globalConcurrency: 17 }),
          set({ globalConcurrency: "1" }),
          set({ globalConcurrency: true }),
          set({ globalConcurrency: null }),
          set({ globalConcurrency: [] }),
          set({ globalConcurrency: {} }),
          set({ globalConcurrency: 1e300 }),
          set({ globalConcurrency: -1e300 }),
          set({ globalConcurrency: MAX_SAFE + 1 }),
          set({ globalConcurrency: -(MAX_SAFE + 1) }),
          set({ globalConcurrency: 2 ** 60 }),
          set({ wallClockTimeoutMs: MAX_SAFE + 1 }),
          set({ wallClockTimeoutMs: 0 }),
          set({ wallClockTimeoutMs: null }),
          set({ inactivityTimeoutMs: -1 }),
          set({ inactivityTimeoutMs: null }),
          set({ perItemBudgetCents: -1 }),
          set({ perItemBudgetCents: 0.25 }),
          set({ perItemBudgetCents: "5" }),
          set({ dailyBudgetCents: -(MAX_SAFE + 1) }),
          set({ interpretReplies: 1 }),
          set({ interpretReplies: null }),
          set({ trialsFirst: "true" }),
          set({ agentMentionDepth: 21 }),
          set({ watchRoundTripsPerItem: 101 }),
          set({ memoryDeliveryChars: 40_001 }),
          set({ skillStaleAfterRuns: 10_001 }),
          set({ skillArchiveAfterRuns: 0 }),
          set({ skillMaxBodyChars: 1_000_001 }),
          set({ trialRoundsPerDraft: 0 }),
          set({ trialBudgetCentsPerDraft: -2 }),
          set({ runMemoryMaxMb: 255 }),
          set({ runMemoryMaxMb: 255.5 }),
          set({ runMemoryMaxMb: 1_048_577 }),
          set({ runMemoryMaxMb: false }),
          set({ perItemAttemptLimit: 0.5, inactivityTimeoutMs: -1, trialStopOnRepeatedFailure: "no", runMemoryMaxMb: 1e300 }),
          ["guards:set", { globalConcurrency: 1 }],
        ],
      ],
    ];
    const recorded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of cases) {
      clearTables(db, TABLES);
      nextStep = 1;
      arrange();
      const tables = snapshot(db, TABLES);
      const calls = [];
      for (const [channel, payload] of asks) calls.push(await write(backend, NOW, channel, payload));
      recorded.push({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) });
    }
    holdTo("ported-knowledge-writes.json", { cases: recorded });
  });
});
