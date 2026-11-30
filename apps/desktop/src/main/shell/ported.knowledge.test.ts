import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `guards:get`, `memory:list` and `memory:search`, as the TypeScript backend answers them, for
 * apps/shell/src/ported/knowledge.rs (apps/shell/src/ported/PORTING.md). The group's other
 * candidates stay with the backend; knowledge.rs says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read. `memories_fts` after `memories`, so a replay loads the index as recorded. */
const TABLES = ["app_settings", "memories", "memories_fts", "run_events", "projects", "workspaces", "items"];

const PA = "01900000-0000-7000-8000-0000000000a1";
const PB = "01900000-0000-7000-8000-0000000000b2";
const WA = "01900000-0000-7000-8000-0000000000c1";
const WB = "01900000-0000-7000-8000-0000000000c2";
const WC = "01900000-0000-7000-8000-0000000000c3";
const IC = "01900000-0000-7000-8000-0000000000d1";
const IS = "01900000-0000-7000-8000-0000000000d2";
const R1 = "01900000-0000-7000-8000-0000000000e1";
const R2 = "01900000-0000-7000-8000-0000000000e2";
const R3 = "01900000-0000-7000-8000-0000000000e3";
const m = (n: number): string => `01900000-0000-7000-8000-0000000001${String(n).padStart(2, "0")}`;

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

interface Memory {
  id: string;
  scopeKind?: string;
  scopeId?: string;
  body: string;
  sourceKind?: string;
  personId?: string | null;
  runId?: string | null;
  itemId?: string | null;
  createdAt: unknown;
  updatedAt?: unknown;
  retiredAt?: number | null;
  retiredReason?: string | null;
  consolidationId?: string | null;
  extracted?: number;
  contradicts?: number;
  projectId?: string | null;
  replacesId?: string | null;
  /** The column's raw text. */
  supersededIds?: string;
}

describe("the knowledge reads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    /** A setting, as the raw JSON text the column holds. */
    const rawSetting = (key: string, text: string): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${text}, 0)`);
    };
    const setting = (key: string, value: unknown): void => rawSetting(key, JSON.stringify(value));
    const project = (id: string, name: string, createdAt: number): void => {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${id}, ${name}, ${"K" + String(createdAt)}, ${createdAt}, ${createdAt})`);
    };
    const workspace = (id: string, projectId: string | null, kind: string, config: unknown, createdAt: number): void => {
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, created_at, updated_at) VALUES (${id}, ${projectId}, ${kind}, ${JSON.stringify(config)}, ${createdAt}, ${createdAt})`,
      );
    };
    const item = (id: string, key: string, title: string): void => {
      db.run(sql`INSERT INTO items (id, key, type_id, title, created_at, updated_at) VALUES (${id}, ${key}, ${"type"}, ${title}, 1, 1)`);
    };
    const memory = (entry: Memory): void => {
      db.run(sql`INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, source_person_id, source_run_id, source_item_id, created_at, updated_at,
        retired_at, retired_reason, consolidation_id, extracted, contradicts_repository_file, project_id, replaces_id, superseded_ids)
        VALUES (${entry.id}, ${entry.scopeKind ?? "project"}, ${entry.scopeId ?? PA}, ${entry.body}, ${entry.sourceKind ?? "person"}, ${entry.personId ?? null},
        ${entry.runId ?? null}, ${entry.itemId ?? null}, ${entry.createdAt}, ${entry.updatedAt ?? entry.createdAt}, ${entry.retiredAt ?? null},
        ${entry.retiredReason ?? null}, ${entry.consolidationId ?? null}, ${entry.extracted ?? 0}, ${entry.contradicts ?? 0}, ${entry.projectId ?? null},
        ${entry.replacesId ?? null}, ${entry.supersededIds ?? "[]"})`);
    };
    let seq = 0;
    const event = (runId: string, type: string, payload: unknown, ts: number): void => {
      seq += 1;
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${runId}, ${seq}, ${ts}, ${type}, ${JSON.stringify(payload)})`);
    };

    /** Projects, workspaces of three kinds, items, entries in every scope and state, and runs given and using them. */
    const world = (): void => {
      project(PA, "Alpha", 10);
      project(PB, "Straße", 20);
      workspace(WA, PA, "git-worktree", { name: "Repo One", repoPath: "/r/one" }, 30);
      workspace(WB, PB, "folder", { path: "/srv/Reports" }, 40);
      workspace(WC, null, "scratch", {}, 50);
      item(IC, "AAA-1", "Container work");
      item(IS, "AAA-2", "Source item");
      memory({ id: m(1), body: "Rerun the flaky Windows tests before merging", personId: "person-1", createdAt: 100, projectId: PA });
      memory({ id: m(2), body: "Windows builds need the long path setting", sourceKind: "run", runId: R1, itemId: IS, createdAt: 200, extracted: 1, projectId: PA });
      memory({ id: m(3), body: "Use pnpm, never npm", createdAt: 200, updatedAt: 300, retiredAt: 300, retiredReason: "retired", projectId: PA });
      memory({ id: m(4), body: "Old wording of a note", createdAt: 150, updatedAt: 250, retiredAt: 250, retiredReason: "edited", projectId: PA });
      memory({ id: m(5), body: "New wording of a note", createdAt: 250, replacesId: m(4), projectId: PA });
      memory({ id: m(6), body: "Consolidated away", createdAt: 120, updatedAt: 260, retiredAt: 260, retiredReason: "consolidated", consolidationId: "c-1", projectId: PA });
      memory({ id: m(7), body: "Folded result about reruns", sourceKind: "run", runId: R2, createdAt: 260, consolidationId: "c-1", contradicts: 1, projectId: PA });
      memory({ id: m(8), scopeKind: "workspace", scopeId: WA, body: "The repository uses rebase merges", sourceKind: "run", runId: R2, createdAt: 300, projectId: PA });
      memory({ id: m(9), scopeKind: "workspace", scopeId: WB, body: "Reports are written to the shared drive", createdAt: 310, projectId: PB });
      memory({ id: m(10), scopeKind: "workspace", scopeId: WC, body: "Scratch notes", createdAt: 320 });
      memory({ id: m(11), scopeKind: "workspace", scopeId: "gone-workspace", body: "A workspace this database lacks", createdAt: 330, projectId: PA });
      memory({ id: m(12), scopeKind: "container", scopeId: IC, body: "École française: résumé of the window work", sourceKind: "run", runId: R1, itemId: IC, createdAt: 340, projectId: PA });
      memory({ id: m(13), scopeKind: "container", scopeId: "gone-item", body: "Container gone", sourceKind: "run", itemId: "gone-item", createdAt: 350, projectId: PB });
      memory({ id: m(14), scopeId: PB, body: "STRASSE names fold", createdAt: 360, updatedAt: 370, retiredAt: 370, retiredReason: "moved_to_skill", projectId: PB });
      memory({ id: m(15), scopeId: PB, body: "Superseding note", sourceKind: "run", runId: R3, createdAt: 380, supersededIds: JSON.stringify([m(3), m(16), "missing"]), projectId: PB });
      memory({ id: m(16), scopeId: PB, body: "Superseded by a note", sourceKind: "run", createdAt: 100, updatedAt: 380, retiredAt: 380, retiredReason: "superseded", projectId: PB });
      memory({ id: m(17), scopeId: "gone-project", body: "Project row gone", createdAt: 390, projectId: "gone-project" });
      memory({ id: m(18), body: "Duplicate body about windows", createdAt: 400, projectId: PA });
      memory({ id: m(19), body: "Duplicate body about windows", createdAt: 400, projectId: PA });
      memory({ id: m(20), body: "Retired at the same moment as another", createdAt: 90, updatedAt: 300, retiredAt: 300, retiredReason: "retired", projectId: PA });
      event(R1, "memory_delivered", { entryIds: [m(1), m(2), m(12)] }, 1000);
      event(R1, "memory_delivered", { entryIds: [m(1)] }, 1001);
      event(R2, "memory_delivered", { entryIds: [m(1), m(8), 5] }, 1002);
      event(R3, "memory_delivered", { selected: true }, 1003);
      event(R3, "memory_used", { entryIds: [m(1)] }, 1004);
      event(R2, "memory_used", { entryIds: [m(1), m(2)] }, 1005);
      event(R2, "stdout", { entryIds: [m(9)] }, 1006);
    };

    const cases: RecordedCase[] = [];
    const record = async (what: string, arrange: () => void, asks: [string, unknown][]): Promise<void> => {
      clearTables(db, TABLES);
      arrange();
      const calls: RecordedCall[] = [];
      for (const [channel, payload] of asks) calls.push(await call(backend, channel, payload));
      cases.push({ what, tables: snapshot(db, TABLES), calls });
    };

    // ── guards:get ──────────────────────────────────────────────────
    const guards = (what: string, arrange: () => void): Promise<void> => record(what, arrange, [["guards:get", undefined]]);
    const GUARDS = "engine.guards";
    await guards("no guardrails saved", () => {});
    await guards("an empty object saved", () => setting(GUARDS, {}));
    await guards("some guardrails saved", () => setting(GUARDS, { globalConcurrency: 4, dailyBudgetCents: null, runMemoryMaxMb: 1024, interpretReplies: false }));
    await guards("every guardrail at its highest", () =>
      setting(GUARDS, {
        globalConcurrency: 16,
        perRepositoryConcurrency: 16,
        perAgentConcurrency: 16,
        perItemAttemptLimit: 20,
        wallClockTimeoutMs: 9_007_199_254_740_991,
        inactivityTimeoutMs: 0,
        perItemBudgetCents: 0,
        dailyBudgetCents: 123_456,
        interpretReplies: false,
        agentMentionDepth: 20,
        watchRoundTripsPerItem: 100,
        memoryDeliveryChars: 40_000,
        skillStaleAfterRuns: 10_000,
        skillArchiveAfterRuns: 10_000,
        skillMaxBodyChars: 1_000_000,
        trialsFirst: false,
        trialRoundsPerDraft: 100,
        trialBudgetCentsPerDraft: 0,
        trialStopOnRepeatedFailure: false,
        runMemoryMaxMb: 1_048_576,
      }),
    );
    await guards("every guardrail at its lowest", () =>
      setting(GUARDS, {
        globalConcurrency: 1,
        perRepositoryConcurrency: 1,
        perAgentConcurrency: 1,
        perItemAttemptLimit: 1,
        wallClockTimeoutMs: 1,
        inactivityTimeoutMs: 0,
        perItemBudgetCents: null,
        dailyBudgetCents: 0,
        agentMentionDepth: 1,
        watchRoundTripsPerItem: 1,
        memoryDeliveryChars: 1,
        skillStaleAfterRuns: 1,
        skillArchiveAfterRuns: 1,
        skillMaxBodyChars: 1,
        trialRoundsPerDraft: 1,
        trialBudgetCentsPerDraft: null,
        runMemoryMaxMb: 256,
      }),
    );
    await guards("retired guardrails, even invalid ones, are ignored", () => setting(GUARDS, { memoryScopeMaxEntries: "junk", memoryScopeMaxChars: -1, perItemAttemptLimit: 5 }));
    await guards("keys EO has no guardrail for are dropped", () => setting(GUARDS, { someday: true, nested: { a: 1 }, globalConcurrency: 2 }));
    await guards("a number written as a decimal", () => rawSetting(GUARDS, '{"globalConcurrency": 2.0, "dailyBudgetCents": 1e3, "wallClockTimeoutMs": 60000.000}'));
    await guards("saved as a number", () => setting(GUARDS, 5));
    await guards("saved as a string", () => setting(GUARDS, "abc"));
    await guards("saved as an array", () => setting(GUARDS, [1, 2]));
    await guards("saved as null", () => setting(GUARDS, null));
    await guards("saved as true", () => setting(GUARDS, true));
    await guards("saved as false", () => setting(GUARDS, false));
    await guards("a concurrency of zero", () => setting(GUARDS, { globalConcurrency: 0 }));
    await guards("a concurrency over the cap", () => setting(GUARDS, { perAgentConcurrency: 17 }));
    await guards("a fractional attempt limit", () => setting(GUARDS, { perItemAttemptLimit: 1.5 }));
    await guards("a concurrency as a string", () => setting(GUARDS, { perRepositoryConcurrency: "2" }));
    await guards("a required guardrail cleared", () => setting(GUARDS, { wallClockTimeoutMs: null }));
    await guards("a negative budget", () => setting(GUARDS, { dailyBudgetCents: -1 }));
    await guards("a fractional budget", () => setting(GUARDS, { trialBudgetCentsPerDraft: 0.5 }));
    await guards("a switch as a string", () => setting(GUARDS, { interpretReplies: "yes" }));
    await guards("a switch as null", () => setting(GUARDS, { trialsFirst: null }));
    await guards("a memory limit under the floor", () => setting(GUARDS, { runMemoryMaxMb: 100 }));
    await guards("a memory limit over the ceiling", () => setting(GUARDS, { runMemoryMaxMb: 1_048_577 }));
    await guards("a negative inactivity timeout", () => setting(GUARDS, { inactivityTimeoutMs: -5 }));
    await guards("a timeout beyond a safe integer", () => rawSetting(GUARDS, '{"wallClockTimeoutMs": 9007199254740993}'));
    await guards("a timeout far beyond a safe integer", () => setting(GUARDS, { wallClockTimeoutMs: 1e300 }));
    await guards("a guardrail as an object", () => setting(GUARDS, { skillMaxBodyChars: { value: 3 } }));
    await guards("a mention depth over the cap", () => setting(GUARDS, { agentMentionDepth: 21, watchRoundTripsPerItem: 101 }));
    await guards("memory delivery over the cap", () => setting(GUARDS, { memoryDeliveryChars: 40_001 }));
    await guards("skill limits over the cap", () => setting(GUARDS, { skillStaleAfterRuns: 10_001 }));
    await guards("trial rounds of zero", () => setting(GUARDS, { trialRoundsPerDraft: 0 }));
    await guards("a guardrail stored as an array", () => setting(GUARDS, { trialStopOnRepeatedFailure: [true] }));

    // ── memory:list and memory:search ───────────────────────────────
    const lists: [string, unknown][] = [
      ["memory:list", { scope: { kind: "project", id: PA } }],
      ["memory:list", { scope: { kind: "project", id: PA }, includeRetired: false }],
      ["memory:list", { scope: { kind: "project", id: PA }, includeRetired: true }],
      ["memory:list", { scope: { kind: "project", id: PB }, includeRetired: true }],
      ["memory:list", { scope: { kind: "workspace", id: WA }, includeRetired: true }],
      ["memory:list", { scope: { kind: "workspace", id: "gone-workspace" } }],
      ["memory:list", { scope: { kind: "container", id: IC }, includeRetired: true }],
      ["memory:list", { scope: { kind: "container", id: "gone-item" } }],
      ["memory:list", { scope: { kind: "project", id: "nobody" }, includeRetired: true }],
      ["memory:list", { scope: { kind: "project", id: PA }, ignored: 1 }],
    ];
    const search = (request: Record<string, unknown>): [string, unknown] => ["memory:search", request];
    const searches: [string, unknown][] = [
      search({}),
      search({ scopeKind: "project" }),
      search({ scopeKind: "workspace" }),
      search({ scopeKind: "container" }),
      search({ scopeId: PA }),
      search({ scopeId: WA }),
      search({ scopeName: "alpha" }),
      search({ scopeName: "  STRASSE  " }),
      search({ scopeName: "repo one" }),
      search({ scopeName: "/SRV/reports" }),
      search({ scopeName: "scratch" }),
      search({ scopeName: "nobody" }),
      search({ scopeName: "Alpha", scopeKind: "workspace" }),
      search({ projectId: PA }),
      search({ projectId: PB }),
      search({ projectId: "gone-project" }),
      search({ sourceKind: "run" }),
      search({ sourceKind: "person" }),
      search({ runId: R1 }),
      search({ itemId: IS }),
      search({ extracted: true }),
      search({ extracted: false, scopeId: PA }),
      search({ state: "active" }),
      search({ state: "retired" }),
      search({ state: "consolidated" }),
      search({ contradictsRepositoryFile: true }),
      search({ contradictsRepositoryFile: false, scopeKind: "workspace" }),
      search({ createdSince: 300 }),
      search({ createdUntil: 200 }),
      search({ updatedSince: 300, updatedUntil: 381 }),
      search({ createdSince: 200, createdUntil: 200 }),
      search({ projectId: PA, state: "active", sourceKind: "run" }),
      search({ query: "windows" }),
      search({ query: "windo" }),
      search({ query: "rerun" }),
      search({ query: "Windws" }),
      search({ query: "ÉCOLE" }),
      search({ query: "ecole" }),
      search({ query: "STRAßE" }),
      search({ query: "zzzz" }),
      search({ query: "the" }),
      search({ query: "reruns windows  merging" }),
      search({ query: "a duplicate body" }),
      search({ query: "windows", scopeKind: "project", state: "active" }),
      search({ query: "note", state: "retired" }),
      search({ query: "note", scopeName: "straße" }),
      search({ query: "  window  " }),
      search({ ignored: true, query: "rebase" }),
    ];
    await record("an empty database", () => {}, [...lists.slice(0, 3), search({}), search({ query: "windows" }), search({ scopeName: "alpha" })]);
    await record("entries in every scope and state", world, [...lists, ...searches]);
    await record("one entry", () => memory({ id: m(1), body: "The only entry", createdAt: 5 }), [lists[0]!, search({}), search({ query: "only" })]);
    await record(
      "a retirement reason this build has no word for",
      () => {
        memory({ id: m(1), body: "Active", createdAt: 5 });
        memory({ id: m(2), body: "Retired oddly", createdAt: 6, retiredAt: 7, retiredReason: "bogus" });
      },
      [lists[0]!, lists[2]!, search({}), search({ state: "active" }), search({ state: "retired" })],
    );
    await record(
      "a scope kind this build has no word for",
      () => {
        memory({ id: m(1), body: "Fine", createdAt: 5 });
        memory({ id: m(2), scopeKind: "team", scopeId: WA, body: "A team's", createdAt: 6 });
      },
      [lists[0]!, search({}), search({ scopeKind: "project" }), search({ scopeId: WA })],
    );
    await record("a creation time stored as text", () => memory({ id: m(1), body: "When?", createdAt: "abc" }), [lists[0]!, search({})]);
    await record("times stored as decimals", () => memory({ id: m(1), body: "Fractional", createdAt: 1.5, updatedAt: 2.25, retiredAt: null }), [lists[0]!, search({}), search({ createdSince: 1 })]);
    await record("superseded ids stored as an object", () => memory({ id: m(1), body: "Odd", createdAt: 5, supersededIds: '{"a":1}' }), [lists[0]!, search({}), search({ query: "odd" })]);
    await record("superseded ids stored as a number", () => memory({ id: m(1), body: "Odd", createdAt: 5, supersededIds: "5" }), [lists[0]!, search({})]);
    await record(
      "flags stored as other numbers, and an unknown source",
      () => {
        memory({ id: m(1), body: "Two", createdAt: 5, sourceKind: "run", extracted: 2, contradicts: 1 });
        memory({ id: m(2), body: "Robot", createdAt: 6, sourceKind: "robot", personId: "p", runId: R1, extracted: 1 });
      },
      [lists[0]!, search({}), search({ extracted: true }), search({ sourceKind: "run" })],
    );
    await record("an empty scope id", () => memory({ id: m(1), scopeId: "", body: "Nowhere", createdAt: 5 }), [search({}), search({ scopeKind: "workspace" })]);
    await record(
      "a git workspace whose name is in another script",
      () => {
        workspace(WA, PA, "git-worktree", { name: "ΟΔΟΣ", repoPath: "/r", baseBranch: "trunk", forgeReviewers: ["a"] }, 1);
        memory({ id: m(1), scopeKind: "workspace", scopeId: WA, body: "Greek", createdAt: 5 });
      },
      [search({ scopeName: "οδος" }), search({ scopeName: "ΟΔΟΣ" }), search({})],
    );

    await record(
      "bodies and queries in other scripts",
      () => {
        memory({ id: m(1), body: "हिन्दी में लिखा नोट", createdAt: 5 });
        memory({ id: m(2), body: "Ⓐⓑⓒ circled letters", createdAt: 6 });
        memory({ id: m(3), body: "x² and ½ and the 4th try", createdAt: 7 });
        memory({ id: m(4), body: "naïve café, ٣٤٥ and 日本語のメモ", createdAt: 8 });
        memory({ id: m(5), body: "🅰🅱🅲 squares and ﬁne ligatures", createdAt: 9 });
      },
      [
        search({ query: "हिन्दी" }),
        search({ query: "लिखा नोट" }),
        search({ query: "abc" }),
        search({ query: "x2 4th" }),
        search({ query: "naïve" }),
        search({ query: "٣٤٥" }),
        search({ query: "日本語" }),
        search({ query: "🅰🅱🅲 squares" }),
        search({ query: "fine" }),
        search({ query: "🅰🅱🅲" }),
        search({ query: "ⒶⒷ" }),
        search({ query: "ि्ी" }),
      ],
    );

    await record("the contract's refusals", () => {}, [
      ["guards:get", null],
      ["guards:get", {}],
      ["guards:get", 1],
      ["memory:list", undefined],
      ["memory:list", null],
      ["memory:list", {}],
      ["memory:list", []],
      ["memory:list", "x"],
      ["memory:list", { scope: "x" }],
      ["memory:list", { scope: [] }],
      ["memory:list", { scope: {} }],
      ["memory:list", { scope: { kind: "project" } }],
      ["memory:list", { scope: { kind: "x", id: "" }, includeRetired: "y" }],
      ["memory:list", { scope: { kind: 3, id: 4 }, includeRetired: null }],
      ["memory:search", undefined],
      ["memory:search", null],
      ["memory:search", []],
      ["memory:search", 7],
      search({ query: "  " }),
      search({ query: "" }),
      search({ query: "a b" }),
      search({ query: "x".repeat(501) }),
      search({ query: " ab ".repeat(200) }),
      search({ query: "\u0085" }),
      search({ query: "﻿" }),
      search({ scopeName: "　" }),
      search({
        query: 3,
        scopeKind: "x",
        scopeId: "",
        scopeName: "  ",
        projectId: "",
        sourceKind: "z",
        runId: "",
        itemId: "",
        extracted: "t",
        state: "q",
        contradictsRepositoryFile: 1,
        createdSince: -1,
        createdUntil: 1.5,
        updatedSince: "1",
        updatedUntil: null,
      }),
      search({ createdSince: -1.5 }),
      search({ createdSince: -1e300 }),
      search({ createdUntil: 1e300 }),
      search({ updatedSince: 9_007_199_254_740_992 }),
      search({ updatedUntil: true }),
      search({ createdSince: [] }),
      search({ createdUntil: {} }),
      search({ scopeKind: null, extracted: null, state: 1 }),
    ]);
    holdTo("ported-knowledge.json", { cases });
  });
});

/**
 * `registry:get`, which waited for the registry the backend builds at start
 * (apps/shell/src/ported/registry.rs): the packs' registry, with the active project's item types,
 * the roles' own definitions, the settings people saved, and the steps that use each action.
 */
const REGISTRY_TABLES = ["app_settings", "projects", "item_types", "action_definitions", "action_settings", "agents", "pipelines", "pipeline_steps", "pipeline_versions", "items"];

const r = (n: number): string => `01900000-0000-7000-8000-0000000002${String(n).padStart(2, "0")}`;

describe("registry:get, which the shell answers in Rust", () => {
  it("answers as the TypeScript backend answers", async () => {
    await backend.invoke("engine:pause", { cancelRunning: true });
    const db = backend.db;
    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    };
    const project = (id: string, prefix: string, createdAt: number): void => {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${id}, ${prefix}, ${prefix}, ${createdAt}, ${createdAt})`);
    };
    const itemType = (id: string, projectId: string | null, packSlug: string, slug: string, createdAt: number, shape: string, overrides = "{}", container = 0): void => {
      db.run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
        VALUES (${id}, ${projectId}, ${packSlug}, ${slug}, ${`${slug[0]!.toUpperCase()}${slug.slice(1)}`}, ${`${slug}s`}, ${container}, ${shape}, ${overrides}, ${createdAt})`);
    };
    const definition = (id: string, role: string, action: string, results: string, fields = "{}", description = `What ${role} does on ${action}.`): void => {
      db.run(sql`INSERT INTO action_definitions (id, role, action, description, results, fields, created_at, updated_at) VALUES (${id}, ${role}, ${action}, ${description}, ${results}, ${fields}, 1, 1)`);
    };
    const learning = (id: string, role: string, action: string, on: number): void => {
      db.run(sql`INSERT INTO action_settings (id, role, action, learning_review, updated_at) VALUES (${id}, ${role}, ${action}, ${on}, 1)`);
    };
    const agent = (id: string, role: string): void => {
      db.run(sql`INSERT INTO agents (id, name, role, provider, instructions) VALUES (${id}, ${`Agent ${role}`}, ${role}, ${"claude"}, ${"Work."})`);
    };
    const pipeline = (id: string, name: string, position: number, fields: { archivedAt?: number; trialAt?: number; currentVersionId?: string } = {}): void => {
      db.run(sql`INSERT INTO pipelines (id, name, position, archived_at, trial_at, current_version_id, created_at, updated_at)
        VALUES (${id}, ${name}, ${position}, ${fields.archivedAt ?? null}, ${fields.trialAt ?? null}, ${fields.currentVersionId ?? null}, 1, 1)`);
    };
    const step = (id: string, pipelineId: string, position: number, name: string, fields: { type?: string; agentId?: string | null; entryAction?: string | null; retired?: number; terminal?: number } = {}): void => {
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, retired_version, is_terminal)
        VALUES (${id}, ${pipelineId}, ${position}, ${name}, ${fields.type ?? "agent"}, ${fields.agentId ?? null}, ${fields.entryAction ?? null}, ${fields.retired ?? null}, ${fields.terminal ?? 0})`);
    };
    const snapshotStep = (id: string, pipelineId: string, name: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
      id, pipelineId, position: 0, name, type: "agent", agentId: null, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false, ...fields,
    });
    const version = (id: string, pipelineId: string, number: number, steps: unknown[]): void => {
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at) VALUES (${id}, ${pipelineId}, ${number}, ${JSON.stringify(steps)}, ${"[]"}, ${null}, ${"[]"}, 1)`);
    };
    const item = (id: string, pipelineId: string, stepId: string, versionId: string | null, archivedAt: number | null = null): void => {
      db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, pipeline_version_id, archived_at, created_at, updated_at)
        VALUES (${id}, ${`R-${id.slice(-2)}`}, ${r(1)}, ${"Work"}, ${pipelineId}, ${stepId}, ${versionId}, ${archivedAt}, 1, 1)`);
    };

    const STORY = JSON.stringify({ type: "object", properties: { acceptance_criteria: { type: "array", items: { type: "string" }, minItems: 1, "x-eo-criteria": true } }, required: ["acceptance_criteria"] });
    const PA = r(80);
    const PB = r(81);
    const RESULTS = JSON.stringify([{ key: "passed", label: "Passed", meaning: "Everything held." }, { key: "failed", label: "Failed", meaning: "" }]);
    const states: [string, () => void][] = [
      ["a new installation", () => {}],
      ["the installation's types, with no project", () => {
        itemType(r(1), null, "developer", "feature", 1, JSON.stringify({ type: "object", properties: {}, required: [] }), JSON.stringify({ refine: { schema: "refine", resultKey: "decomposed", poster: "refine_proposal" } }), 1);
        itemType(r(2), null, "developer", "story", 2, STORY, JSON.stringify({ refine: { schema: "clarify", resultKey: "clarified", poster: "clarification_note" } }));
        itemType(r(3), PA, "developer", "bug", 3, STORY);
      }],
      ["the active project's types, by the setting", () => {
        project(PA, "AAA", 1);
        project(PB, "BBB", 2);
        setting("ui.activeProjectId", PB);
        itemType(r(1), PA, "developer", "story", 1, STORY);
        itemType(r(2), PB, "support", "case", 5, JSON.stringify({ properties: { reply: { type: "string", title: "the reply", "x-extra": [1] } }, "$comment": "kept" }));
        itemType(r(3), PB, "local", "chore", 5, JSON.stringify({ type: "object", properties: { size: { type: "number" } }, required: ["size"], additionalProperties: false }), "null");
        itemType(r(4), PB, "developer", "bug", 4, "{}", JSON.stringify({ refine: { schema: "clarify", resultKey: "clarified", poster: "clarification_note", extra: 1 } }));
        itemType(r(5), null, "developer", "feature", 1, "{}");
      }],
      ["spec shapes and overrides the schemas refuse", () => {
        project(PA, "AAA", 1);
        itemType(r(1), PA, "x", "wrong_type", 1, JSON.stringify({ type: "array" }));
        itemType(r(2), PA, "x", "bad_property", 2, JSON.stringify({ properties: { a: { type: "date" } } }));
        itemType(r(3), PA, "x", "empty_name", 3, JSON.stringify({ properties: { "": { type: "string" } } }));
        itemType(r(4), PA, "x", "blank_required", 4, JSON.stringify({ required: [""] }));
        itemType(r(5), PA, "x", "bad_enum", 5, JSON.stringify({ properties: { a: { type: "string", enum: [] } } }));
        itemType(r(6), PA, "x", "bad_items", 6, JSON.stringify({ properties: { a: { type: "array", items: { type: 1 } } } }));
        itemType(r(7), PA, "x", "empty_title", 7, JSON.stringify({ properties: { a: { type: "string", title: "" } } }));
        itemType(r(8), PA, "x", "bad_flag", 8, JSON.stringify({ properties: { a: { type: "string", "x-eo-added": "yes" } } }));
        itemType(r(9), PA, "x", "an_array", 9, "[]");
        itemType(r(10), PA, "x", "null_shape", 10, "null");
        itemType(r(11), PA, "x", "bad_override", 11, "{}", JSON.stringify({ refine: { schema: "", resultKey: "x", poster: "y" } }));
        itemType(r(12), PA, "x", "override_list", 12, "{}", "[]");
        itemType(r(13), PA, "x", "fine", 13, JSON.stringify({ properties: { a: { type: "boolean", enum: ["x"], description: "A flag.", "x-eo-criteria-offer": false } } }));
      }],
      ["types created together, ordered by slug", () => {
        itemType(r(1), null, "developer", "story", 1, STORY);
        itemType(r(2), null, "developer", "bug", 1, "{}");
        itemType(r(3), null, "alpha", "story", 1, "{}");
      }],
      ["roles' own definitions, and the ones the registry leaves out", () => {
        definition(r(10), "qa", "check", RESULTS, JSON.stringify({ properties: { notes: { type: "string", description: "What was looked at." } }, required: ["notes", "result"] }));
        definition(r(11), "qa", "audit", "[]");
        definition(r(12), "qa", "respond", RESULTS);
        definition(r(13), "reviewer", "review", RESULTS);
        definition(r(14), "implementer", "review", RESULTS, "[1]");
        definition(r(15), "analyst", "summarise", JSON.stringify([{ key: "done", label: "Done", meaning: "", extra: true }]), JSON.stringify({ type: "object", additionalProperties: false, "x-note": 1 }));
        definition(r(16), "qa", "broken", JSON.stringify([{ key: "done", label: "Done" }]));
        definition(r(17), "qa", "odd", JSON.stringify({ key: "done" }));
        definition(r(18), "system", "intake", RESULTS);
        definition(r(19), "system", "triage", RESULTS, JSON.stringify({ properties: { size: { type: ["integer", "null"], minimum: 0, enum: [1, 2, null] }, tags: { type: "array", items: { type: "string", minLength: 1 }, maxItems: 3 } } }));
      }],
      ["what people set on the actions", () => {
        learning(r(20), "reviewer", "review", 1);
        learning(r(21), "implementer", "implement", 0);
        learning(r(22), "qa", "check", 1);
        learning(r(23), "implementer", "assist", 1);
      }],
      ["the steps that use each action", () => {
        definition(r(10), "qa", "check", RESULTS);
        agent(r(30), "reviewer");
        agent(r(31), "qa");
        agent(r(32), "implementer");
        pipeline(r(40), "Delivery", 2, { currentVersionId: r(60) });
        pipeline(r(41), "Quality", 1);
        pipeline(r(42), "Old", 0, { archivedAt: 5 });
        pipeline(r(43), "Trial", 0, { trialAt: 5 });
        step(r(50), r(40), 1, "Review", { agentId: r(30), entryAction: "review" });
        step(r(51), r(40), 0, "Build", { agentId: r(32), entryAction: "implement" });
        step(r(52), r(41), 0, "Check", { agentId: r(31), entryAction: "check" });
        step(r(53), r(41), 1, "Second review", { agentId: r(30), entryAction: "review" });
        step(r(54), r(41), 2, "Retired", { agentId: r(30), entryAction: "review", retired: 1 });
        step(r(55), r(41), 3, "Human", { type: "user", agentId: r(30), entryAction: "review" });
        step(r(56), r(41), 4, "Nobody", { agentId: r(39), entryAction: "review" });
        step(r(57), r(41), 5, "No action", { agentId: r(30) });
        step(r(58), r(42), 0, "Archived", { agentId: r(30), entryAction: "review" });
        step(r(59), r(43), 0, "Trial", { agentId: r(30), entryAction: "review" });
        version(r(61), r(40), 1, [
          snapshotStep(r(50), r(40), "Review", { agentId: r(30), entryAction: "review" }),
          snapshotStep(r(70), r(40), "Gone check", { agentId: r(31), entryAction: "check" }),
          snapshotStep(r(71), r(40), "Done", { isTerminal: true }),
        ]);
        version(r(62), r(40), 3, [snapshotStep(r(72), r(40), "Plan", { agentId: r(32), entryAction: "implement" })]);
        version(r(63), r(40), 2, [snapshotStep(r(73), r(40), "Ended", { agentId: r(32), entryAction: "implement" })]);
        version(r(64), r(40), 4, [{ id: r(74), broken: true }]);
        item(r(90), r(40), r(70), r(61));
        item(r(91), r(40), r(70), r(61));
        item(r(92), r(40), r(71), r(61));
        item(r(93), r(40), r(72), r(62));
        item(r(94), r(40), r(73), r(63), 9);
        item(r(95), r(40), r(51), r(60));
        item(r(96), r(40), r(74), r(64));
        item(r(97), r(40), r(51), r(65));
      }],
    ];
    const cases: RecordedCase[] = [];
    for (const [what, arrange] of states) {
      clearTables(db, REGISTRY_TABLES);
      arrange();
      cases.push({ what, tables: snapshot(db, REGISTRY_TABLES), calls: [await call(backend, "registry:get")] });
    }
    clearTables(db, REGISTRY_TABLES);
    const refusals: RecordedCall[] = [await call(backend, "registry:get", {}), await call(backend, "registry:get", null), await call(backend, "registry:get", 1)];
    cases.push({ what: "the contract's refusals", tables: snapshot(db, REGISTRY_TABLES), calls: refusals });
    holdTo("ported-knowledge-registry.json", { cases });
  });
});
