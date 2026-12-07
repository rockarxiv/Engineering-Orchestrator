import { sql } from "drizzle-orm";
import { AssistOutputSchema, DiscussionOutputSchema } from "@eo/core";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `guards:get`, `memory:list` and `memory:search`, as the TypeScript backend answers them, for
 * rust/eo-core/src/ported/knowledge.rs (rust/eo-core/src/ported/PORTING.md). The group's other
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
 * (rust/eo-core/src/ported/registry.rs): the packs' registry, with the active project's item types,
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
      // Beyond the core judge's plain keywords (W8 LF-1): what ajv compiles that the core reads
      // no value against, still listed where it compiles and left out where it throws.
      ["definitions beyond the plain keywords", () => {
        const fields = (properties: Record<string, unknown>, rest: Record<string, unknown> = {}): string => JSON.stringify({ properties, ...rest });
        definition(r(10), "qa", "strict", RESULTS, fields({ notes: { type: "string" } }, { unevaluatedProperties: false }));
        definition(r(11), "qa", "listed", RESULTS, fields({ list: { type: "array", prefixItems: [{ type: "string" }], unevaluatedItems: { type: "number" } } }));
        definition(r(12), "qa", "lookahead", RESULTS, fields({ code: { type: "string", pattern: "^(?=.*\\d)(?!x)[A-Z0-9-]+$" } }));
        definition(r(13), "qa", "letters", RESULTS, fields({ name: { type: "string", pattern: "^\\p{L}[\\p{L}\\p{N} ]*$" } }));
        definition(r(14), "qa", "repeated", RESULTS, fields({ pair: { type: "string", pattern: "^(?<a>x)\\k<a>(y)\\2\\B$" } }));
        definition(r(15), "qa", "builder", RESULTS, fields({ constructor: { type: "string" }, toString: { type: "number" } }));
        definition(r(16), "qa", "loop", RESULTS, fields({ node: { $ref: "#/$defs/node" } }, { $defs: { node: { allOf: [{ $ref: "#/$defs/node" }], type: "object" } } }));
        definition(r(17), "qa", "strict_broken", RESULTS, fields({ n: { enum: [] } }, { unevaluatedProperties: false }));
        definition(r(18), "qa", "lost_reference", RESULTS, fields({ n: { type: "string" } }, { unevaluatedProperties: { $ref: "#/$defs/nowhere" } }));
        definition(r(19), "qa", "keyed", RESULTS, fields({}, { patternProperties: { "^(?!_)\\p{Lu}": { type: "string" } }, unevaluatedProperties: false }));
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

/**
 * `assist:list`, recorded on its own (`ported-knowledge-assist.json`) for the Rust port in
 * knowledge.rs: the chats of the active project in the rail's order, their titles and their
 * marks. A mark turns on whether a run's stored result parses against `AssistOutputSchema` and
 * `DiscussionOutputSchema`, which the Rust judges with validators of its own; those are held
 * to the verdicts the schemas themselves give a corpus of results (`ported-knowledge-assist-corpus.json`):
 * valid replies of every shape, and each mutated at every place — a key dropped, a value of
 * every wrong kind, a string, a list or an object cut short.
 */
const ASSIST_TABLES = ["app_settings", "projects", "item_types", "items", "item_extensions", "comments", "attachments", "jira_comment_links", "runs"];

const AP1 = "01900000-0000-7000-8000-0000000a0001";
const AP2 = "01900000-0000-7000-8000-0000000a0002";
const AP_OLD = "01900000-0000-7000-8000-0000000a0009";
const ATYPE = "01900000-0000-7000-8000-0000000a00f1";
const chatId = (n: number): string => `01900000-0000-7000-8000-0000000c${String(n).padStart(4, "0")}`;
const commentId = (n: number): string => `01900000-0000-7000-8000-0000000d${String(n).padStart(4, "0")}`;
const runId = (n: number): string => `01900000-0000-7000-8000-0000000e${String(n).padStart(4, "0")}`;

/** One of each card a reply may carry, as an agent writes it. */
const VALID_CARDS: Record<string, unknown>[] = [
  { kind: "pipelineExport", pipelineId: "p1" },
  { kind: "pipelineImport", attachmentId: "a1" },
  { kind: "pipelineDelete", pipelineId: "p1" },
  { kind: "pipelineDiscardEdits", pipelineId: "p1" },
  { kind: "pipelineWebhookUnattended", pipelineId: "p1", unattended: true },
  { kind: "stepSecret", stepId: "s1", name: "TOKEN", action: "set" },
  { kind: "stepVariable", stepId: "s1", name: "REGION", action: "clear" },
  {
    kind: "itemTypeCreate",
    projectId: "pr",
    label: "Case",
    plural: "Cases",
    container: false,
    fields: [
      { name: "customer", kind: "string", required: true },
      { name: "tags", kind: "string list", required: false },
    ],
  },
  { kind: "itemTypeUpdate", itemTypeId: "t1", label: null, plural: "Cases", container: null, fields: [{ name: "n", kind: "number", required: false }] },
  { kind: "itemTypeDelete", itemTypeId: "t1" },
  {
    kind: "jobCreate",
    projectId: "pr",
    name: "Nightly",
    trigger: { kind: "schedule", schedule: { kind: "daily", hour: 3, minute: 30 }, timeZone: "UTC", catchUpWithinMinutes: null },
    pipelineId: "p1",
    template: { type: "developer:story", title: "Check", body: null },
    budgetPerOccurrenceCents: null,
    maxItemsPerHour: 5,
    runsOn: "device",
  },
  {
    kind: "jobCreate",
    projectId: "pr",
    name: "Watcher",
    trigger: { kind: "watch", moduleId: "m", inputs: { a: 1, b: "x", c: true }, everyMinutes: 5, waitWhileOpen: false },
    pipelineId: "p1",
    template: { type: "developer:bug", title: "Down", body: "It is down" },
    budgetPerOccurrenceCents: 0,
    maxItemsPerHour: null,
    runsOn: null,
    workspaceId: "w1",
  },
  {
    kind: "jobUpdate",
    jobId: "j1",
    name: null,
    trigger: { kind: "webhook", mapping: { title: "$.subject", spec: { a: "$.b" } } },
    pipelineId: null,
    template: null,
    budgetPerOccurrenceCents: "none",
    maxItemsPerHour: "none",
    runsOn: "server",
    workspaceId: "none",
  },
  {
    kind: "jobUpdate",
    jobId: "j1",
    name: "Weekly",
    trigger: { kind: "schedule", schedule: { kind: "weekly", weekday: 6, hour: 23, minute: 59 }, timeZone: "Europe/Paris", catchUpWithinMinutes: 0 },
    pipelineId: "p2",
    template: { type: "t", title: "T", body: null },
    budgetPerOccurrenceCents: 0,
    maxItemsPerHour: 1,
    runsOn: null,
  },
  {
    kind: "jobUpdate",
    jobId: "j1",
    name: "Cron",
    trigger: { kind: "schedule", schedule: { kind: "cron", expression: "0 9 * * 1" }, timeZone: "UTC", catchUpWithinMinutes: 60 },
    pipelineId: null,
    template: null,
    budgetPerOccurrenceCents: null,
    maxItemsPerHour: null,
    runsOn: null,
    workspaceId: null,
  },
  { kind: "jobUpdate", jobId: "j2", name: null, trigger: { kind: "manual" }, pipelineId: null, template: null, budgetPerOccurrenceCents: null, maxItemsPerHour: null, runsOn: null },
  { kind: "jobDelete", jobId: "j1" },
  { kind: "jobWebhook", jobId: "j1", action: "testEvent" },
  { kind: "jobWebhook", jobId: "j1", action: "regenerateSecret" },
  { kind: "cliToolAdd", name: "jq", command: "jq", description: "" },
  { kind: "cliToolAttach", agentId: "a", cliToolId: "c", attached: false },
  { kind: "cliToolsAssign", add: [{ name: "jq", command: "jq", description: "d" }], agents: [{ agentId: "a", give: ["jq"], take: [] }] },
  {
    kind: "cliToolsAssign",
    add: [],
    agents: [
      { agentId: "a", give: [], take: ["gh"] },
      { agentId: "b", give: ["x"], take: ["y"] },
    ],
  },
  { kind: "pipelineKeepMine", pipelineId: "p1" },
  { kind: "trialPublish" },
];

/** Cards the schema's refinements turn away, every field being of its kind. */
const REFINED_AWAY_CARDS: Record<string, unknown>[] = [
  { kind: "cliToolsAssign", add: [], agents: [] },
  {
    kind: "cliToolsAssign",
    add: [
      { name: "a", command: "jq", description: "" },
      { name: "b", command: " jq ", description: "" },
    ],
    agents: [],
  },
  {
    kind: "cliToolsAssign",
    add: [],
    agents: [
      { agentId: "a", give: ["x"], take: [] },
      { agentId: "a", give: ["y"], take: [] },
    ],
  },
  { kind: "cliToolsAssign", add: [], agents: [{ agentId: "a", give: [], take: [] }] },
  { kind: "cliToolsAssign", add: [], agents: [{ agentId: "a", give: ["x"], take: ["x"] }] },
  { kind: "cliToolsAssign", add: [], agents: [{ agentId: "a", give: ["x", "x"], take: [] }] },
  { kind: "cliToolsAssign", add: [], agents: [{ agentId: "a", give: [], take: ["y", "y"] }] },
  { kind: "somethingElse", pipelineId: "p1" },
  { pipelineId: "p1" },
];

const STORY = {
  title: "Limit the rate",
  body: "Per key",
  acceptance_criteria: ["429 past the limit"],
  depends_on: [0, { story: 0, wait: "reached", step: "Review" }, { story: 1, wait: "none" }],
  touches: ["src/limit.ts"],
  repository: "api",
  base_branch: "main",
  existing_branch: "limit",
  priority: 0,
};

/** One of each work proposal, every optional field given. */
const VALID_PROPOSALS: Record<string, unknown>[] = [
  {
    action: "new_feature",
    pipeline: "Delivery",
    title: "Rate limiting",
    understanding: "Requests are limited per key",
    decisions: [{ topic: "Scope", decision: "Per key" }],
    priority: 1,
    reference: "PROJ-1",
    reviewers: ["octocat"],
    stories: [STORY, { title: "Docs", body: "", acceptance_criteria: ["documented"] }],
  },
  { action: "new_feature", title: "Bare", understanding: "u", stories: [{ title: "t", body: "b", acceptance_criteria: ["a"] }] },
  {
    action: "new_story",
    parent: "EO-1",
    pipeline: " Delivery ",
    title: "A story",
    body: "Body",
    priority: 2,
    reference: "",
    reviewers: [],
    acceptance_criteria: ["works"],
    depends_on: ["EO-2", " EO-3 "],
    touches: ["a/b.ts"],
    repository: "api",
    base_branch: "main",
    existing_branch: "x",
  },
  { action: "new_story", title: "Bare story", body: "", acceptance_criteria: ["ok"] },
  {
    action: "new_bug",
    parent: "AB-12",
    title: "A bug",
    body: "Broken",
    steps_to_reproduce: "Click",
    expected: "Works",
    actual: "Breaks",
    environment: "Prod",
    acceptance_criteria: ["fixed"],
    repository: "api",
  },
  { action: "new_bug", title: "Bare bug", body: "", steps_to_reproduce: "s", expected: "e", actual: "a", environment: "n" },
  { action: "amend", item: "EO-4", why: "Clearer", title: "New title" },
  { action: "amend", item: "EO-4", why: "Clearer", body: "" },
  { action: "amend", item: "EO-4", why: "More", acceptance_criteria: ["one", "two"] },
  { action: "amend", item: "EO-4", why: "Sooner", priority: 2 },
  { action: "reorder", item: "EO-5", add_depends_on: ["EO-6"], why: "First" },
  { action: "reorder", item: "EO-5", remove_depends_on: ["EO-6"], add_depends_on: [], why: "Not needed" },
];

/** Proposals the refinements turn away. */
const REFINED_AWAY_PROPOSALS: Record<string, unknown>[] = [
  { action: "amend", item: "EO-4", why: "Nothing" },
  { action: "reorder", item: "EO-5", why: "Nothing", add_depends_on: [], remove_depends_on: [] },
  { action: "reorder", item: "EO-5", why: "Nothing" },
  { action: "amend", item: "EO-4 ", why: "Trailing space is trimmed", title: "t" },
  { action: "new_story", title: "Key with a space", body: "", acceptance_criteria: ["ok"], depends_on: ["EO -2"] },
  { action: "new_story", title: "Path with a space", body: "", acceptance_criteria: ["ok"], touches: ["a b.ts"] },
  { action: "new_story", title: "A path with a no-break space", body: "", acceptance_criteria: ["ok"], touches: ["a b.ts"] },
  { action: "new_story", title: "Pipeline of spaces", body: "", acceptance_criteria: ["ok"], pipeline: "   " },
];

const QUESTION = { id: "q1", question: "Per key or per account?", options: ["Per key", "Per account"] };
const DRAFT = { rationale: "r", steps: [{ id: "s1", name: "Build", type: "agent", agentId: "a" }], routes: [], entryStepId: "s1" };

/** Every reply the corpus starts from. */
function corpusBases(): unknown[] {
  const reply = (extra: Record<string, unknown>): Record<string, unknown> => ({ message: "Here it is.", ...extra });
  const bases: unknown[] = [];
  for (const card of [...VALID_CARDS, ...REFINED_AWAY_CARDS]) bases.push(reply({ cards: [card] }));
  bases.push(reply({ cards: VALID_CARDS.slice(0, 3) }));
  bases.push(reply({ cards: Array.from({ length: 2 }, (_, n) => ({ kind: "jobDelete", jobId: `j${n}` })) }));
  bases.push(reply({ card: VALID_CARDS[0] }));
  bases.push(reply({ card: null }));
  bases.push(reply({ card: VALID_CARDS[0], cards: [] }));
  bases.push(reply({ card: VALID_CARDS[0], cards: [VALID_CARDS[1], VALID_CARDS[2]] }));
  bases.push(
    reply({ cards: [VALID_CARDS[3]], questions: [], proposals: [], modules: [], actions: [], alternatives: [], change: null, changeProposalId: null, trial: null, extra: { kept: false } }),
  );
  for (const [key, value] of [
    ["questions", [QUESTION]],
    ["proposals", [VALID_PROPOSALS[6]]],
    ["modules", [{ slug: "m" }]],
    ["actions", [{ role: "r", action: "a" }]],
    ["alternatives", [DRAFT]],
    ["change", { moduleId: "m" }],
    ["changeProposalId", "p-1"],
    ["trial", { items: [] }],
    ["draft", DRAFT],
  ] as const) {
    bases.push(reply({ cards: [VALID_CARDS[0]], [key]: value }));
  }
  bases.push(reply({ cards: [{ kind: "pipelineKeepMine", pipelineId: "p1" }], draft: DRAFT }));
  bases.push(reply({ cards: [{ kind: "pipelineKeepMine", pipelineId: "p1" }], draft: DRAFT, alternatives: [DRAFT] }));
  bases.push(reply({ cards: [{ kind: "pipelineKeepMine", pipelineId: "p1" }, VALID_CARDS[0]], draft: DRAFT }));
  for (const proposal of [...VALID_PROPOSALS, ...REFINED_AWAY_PROPOSALS]) bases.push(reply({ proposals: [proposal] }));
  bases.push(reply({ proposals: VALID_PROPOSALS.slice(2, 4) }));
  bases.push(reply({ proposals: [VALID_PROPOSALS[2]], questions: [] }));
  bases.push(reply({ proposals: [VALID_PROPOSALS[2]], questions: [QUESTION] }));
  bases.push(reply({ questions: [QUESTION] }));
  bases.push(reply({ draft: DRAFT }));
  bases.push(reply({}));
  bases.push(null, [], "text", 7, { proposals: [VALID_PROPOSALS[3]] }, { cards: [VALID_CARDS[0]] });
  return bases;
}

/** `value` with what is at `path` given to `change`; `undefined` drops it. */
function changedAt(value: unknown, path: (string | number)[], change: (old: unknown) => unknown): unknown {
  if (path.length === 0) return change(value);
  const [head, ...rest] = path;
  if (Array.isArray(value)) {
    const out = [...value];
    const next = changedAt(out[head as number], rest, change);
    if (next === undefined && rest.length === 0) out.splice(head as number, 1);
    else out[head as number] = next;
    return out;
  }
  const record = value as Record<string, unknown>;
  const next = changedAt(record[head as string], rest, change);
  const out: Record<string, unknown> = {};
  for (const [key, inner] of Object.entries(record)) {
    if (key !== head) out[key] = inner;
    else if (next !== undefined) out[key] = next;
  }
  return out;
}

/**
 * Every place in `value`, to a depth — but not inside a draft, which the validators read only
 * the presence of.
 */
function placesOf(value: unknown, depth = 0): (string | number)[][] {
  if (depth > 6 || typeof value !== "object" || value === null || value === DRAFT) return [];
  const entries: [string | number, unknown][] = Array.isArray(value) ? value.map((inner, index) => [index, inner]) : Object.entries(value);
  return entries.flatMap(([key, inner]) => [[key], ...placesOf(inner, depth + 1).map((rest) => [key, ...rest])]);
}

/** What each place is changed to: dropped, each wrong kind, and cut short. */
const MUTATIONS: ((old: unknown) => unknown)[] = [
  () => undefined,
  () => null,
  (old) => (typeof old === "number" ? -1 : 7),
  (old) => (typeof old === "number" ? 1.5 : true),
  () => "",
  () => " ",
  () => [],
  () => ({}),
  (old) => (typeof old === "string" ? old.slice(0, Math.floor(old.length / 2)) : Array.isArray(old) ? old.slice(0, -1) : typeof old === "object" && old !== null ? Object.fromEntries(Object.entries(old).slice(0, -1)) : old),
  (old) => (typeof old === "string" ? (/-\d+$/.test(old) ? `${old} x` : `${old}-12`) : old),
];

function corpus(): unknown[] {
  const seen = new Set<string>();
  const out: unknown[] = [];
  const add = (value: unknown): void => {
    const text = JSON.stringify(value) ?? "null";
    if (seen.has(text)) return;
    seen.add(text);
    const assist = AssistOutputSchema.safeParse(value);
    const discussion = DiscussionOutputSchema.safeParse(value);
    out.push({
      value,
      assistCards: assist.success ? assist.data.cards.length : null,
      discussionProposals: discussion.success ? discussion.data.proposals.length : null,
    });
  };
  for (const base of corpusBases()) {
    add(base);
    for (const place of placesOf(base)) for (const mutate of MUTATIONS) add(changedAt(base, place, mutate));
  }
  // Twenty cards is as many as one reply may carry.
  for (const count of [19, 20, 21]) add({ message: "Many", cards: Array.from({ length: count }, (_, n) => ({ kind: "jobDelete", jobId: `j${n}` })) });
  return out;
}

describe("the parse verdicts assist:list turns on", () => {
  it("are the schemas' own", () => {
    holdTo("ported-knowledge-assist-corpus.json", { corpus: corpus() });
  });
});

type AssistArrange = ReturnType<typeof assistArrange>;

function assistArrange(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    project(id: string, name: string, createdAt: number, archivedAt: number | null = null): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, archived_at, created_at, updated_at) VALUES (${id}, ${name}, ${name.toUpperCase()}, ${archivedAt}, ${createdAt}, ${createdAt})`);
    },
    type(): void {
      db.run(sql`INSERT INTO item_types (id, pack_slug, slug, label, plural, created_at) VALUES (${ATYPE}, 'core', 'chat', 'Chat', 'Chats', 1)`);
    },
    chat(n: number, projectId: string | null, extra: { archivedAt?: number; createdAt?: unknown; spec?: unknown; stepId?: string; typeId?: string } = {}): string {
      const id = chatId(n);
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, step_id, spec, archived_at, created_at, updated_at)
            VALUES (${id}, ${`ASK-${n}`}, ${extra.typeId ?? ATYPE}, 'Chat', ${projectId}, ${extra.stepId ?? "assist"}, ${extra.spec === undefined ? "{}" : JSON.stringify(extra.spec)}, ${extra.archivedAt ?? null}, ${extra.createdAt ?? n * 10}, ${extra.createdAt ?? n * 10})`,
      );
      return id;
    },
    comment(n: number, chat: string, at: number, extra: { author?: string; run?: string | null; parent?: string | null | undefined; body?: string; kind?: string; options?: string | null } = {}): string {
      const id = commentId(n);
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, run_id, parent_id, body, kind, options, created_at)
            VALUES (${id}, ${chat}, ${extra.author ?? "human"}, ${extra.run ?? null}, ${extra.parent ?? null}, ${extra.body ?? `Comment ${n}`}, ${extra.kind ?? "note"}, ${extra.options ?? null}, ${at})`,
      );
      return id;
    },
    run(n: number, item: string, result: unknown, extra: { action?: string; status?: string } = {}): string {
      const id = runId(n);
      db.run(
        sql`INSERT INTO runs (id, item_id, action, status, result) VALUES (${id}, ${item}, ${extra.action ?? "assist"}, ${extra.status ?? "succeeded"}, ${result === undefined ? null : JSON.stringify(result)})`,
      );
      return id;
    },
  };
}

/** A reply posted the way `postAssistReply` posts it: its message, then each proposal or card comment. */
function reply(a: AssistArrange, chat: string, n: number, at: number, result: unknown, comments: { kind?: string; body?: string; author?: string }[]): { run: string; ids: string[] } {
  const run = a.run(n, chat, result);
  const ids = comments.map((entry, index) => a.comment(n * 10 + index, chat, at + index, { author: entry.author ?? "agent", run, kind: entry.kind ?? "decision", body: entry.body ?? `Part ${index}` }));
  return { run, ids };
}

const WORK = (proposals: unknown[]): Record<string, unknown> => ({ message: "Here.", proposals });
const CARDS = (cards: unknown[]): Record<string, unknown> => ({ message: "Press it.", cards });

type AssistCase = { what: string; arrange: (a: AssistArrange) => void; handedBack?: boolean };

const ASSIST_CASES: AssistCase[] = [
  { what: "no chats", arrange: () => {} },
  {
    what: "the rail: open chats in the person's order, then the earlier ones",
    arrange: (a) => {
      a.project(AP1, "Alpha", 1);
      a.project(AP2, "Beta", 2);
      a.project(AP_OLD, "Old", 3, 9);
      a.type();
      const c1 = a.chat(1, AP1);
      a.comment(1, c1, 110, { body: "Hello there\nsecond line" });
      const c2 = a.chat(2, AP1);
      const c3 = a.chat(3, AP1, { archivedAt: 5 });
      a.comment(3, c3, 50, { body: `${"A long first line ".repeat(6)}   and more` });
      a.chat(4, AP1, { archivedAt: 5 });
      const c5 = a.chat(5, AP1, { archivedAt: 5 });
      a.comment(5, c5, 40, { author: "engine", body: "A brief EO opened the chat with" });
      const c6 = a.chat(6, AP2);
      a.comment(6, c6, 60, { body: "Beta's" });
      const c7 = a.chat(7, AP_OLD);
      a.comment(7, c7, 70, { body: "Shelved" });
      const c8 = a.chat(8, null);
      a.comment(8, c8, 80, { body: "Before any project" });
      const c9 = a.chat(9, AP1, { archivedAt: 5 });
      a.comment(90, c9, 20, { author: "agent", body: "The agent first" });
      a.comment(91, c9, 21, { body: "Then the person" });
      a.comment(92, c9, 22, { body: "A reply", parent: commentId(90) });
      const c10 = a.chat(10, AP1, { archivedAt: 5 });
      a.comment(10, c10, 30, { body: "\n   \n  Title after blanks  \nrest" });
      const c11 = a.chat(11, AP1, { archivedAt: 5 });
      a.comment(11, c11, 30, { body: "" });
      const c12 = a.chat(12, AP1, { archivedAt: 5, spec: { assist: { resumedAt: 5000 } } });
      a.comment(12, c12, 30, { body: "   \n\t" });
      const c13 = a.chat(13, AP1, { archivedAt: 5, spec: { assist: { resumedAt: "soon" } } });
      a.comment(13, c13, 131, { body: "Same time" });
      const c14 = a.chat(14, AP1, { archivedAt: 5 });
      a.comment(14, c14, 131, { body: "Same time, later id" });
      const c15 = a.chat(15, AP1, { createdAt: 900 });
      a.comment(150, c15, 1000, { body: "Replying", parent: commentId(1) });
      a.chat(16, AP1, { typeId: "no-such-type" });
      a.chat(17, AP1, { stepId: "discussion" });
      const c18 = a.chat(18, AP1, { spec: { assist: { resumedAt: 99999 } } });
      a.comment(18, c18, 5, { body: "\u{1F600} smile" });
      a.setting("assist.openOrder", [c2, "gone", 5, c1, c2]);
      a.setting("assist.shownConversationId", { [AP1]: c1, [AP2]: c6, other: 4 });
    },
  },
  {
    what: "the chat on show stored before projects had their own, and a stored order that is not a list",
    arrange: (a) => {
      a.project(AP1, "Alpha", 1);
      a.type();
      a.chat(1, AP1);
      const c2 = a.chat(2, AP1);
      a.chat(3, null);
      a.setting("assist.shownConversationId", c2);
      a.setting("assist.openOrder", { [c2]: 0 });
    },
  },
  {
    what: "the chat on show put away, so the newest open one is",
    arrange: (a) => {
      a.project(AP1, "Alpha", 1);
      a.type();
      a.chat(1, AP1);
      a.chat(2, AP1, { createdAt: 20 });
      const c3 = a.chat(3, AP1, { createdAt: 20 });
      a.chat(4, AP1, { archivedAt: 1 });
      a.setting("assist.shownConversationId", { [AP1]: chatId(4) });
      a.setting("assist.openOrder", [c3]);
    },
  },
  {
    what: "another project active",
    arrange: (a) => {
      a.project(AP1, "Alpha", 1);
      a.project(AP2, "Beta", 2);
      a.type();
      a.chat(1, AP1);
      a.chat(2, AP2);
      a.chat(3, null);
      a.setting("ui.activeProjectId", AP2);
      a.setting("assist.shownConversationId", [chatId(2)]);
    },
  },
  {
    what: "no project at all",
    arrange: (a) => {
      a.type();
      a.chat(1, null);
      const c2 = a.chat(2, null, { archivedAt: 3 });
      a.comment(2, c2, 5, { body: "Put away" });
      a.chat(3, AP1);
    },
  },
  {
    what: "what each chat is doing",
    arrange: (a) => {
      a.project(AP1, "Alpha", 1);
      a.type();
      let n = 0;
      const chat = (): string => a.chat(++n, AP1);
      // Working: a turn runs in it.
      const working = chat();
      a.run(900, working, null, { status: "running" });
      const queued = chat();
      a.run(901, queued, null, { status: "queued" });
      // Questions.
      const asked = chat();
      reply(a, asked, 1, 100, { message: "Which?", questions: [QUESTION] }, [{ kind: "question" }, { kind: "question" }]);
      const answered = chat();
      const answeredReply = reply(a, answered, 2, 100, null, [{ kind: "question" }]);
      a.comment(9020, answered, 200, { parent: answeredReply.ids[0] });
      const half = chat();
      const halfReply = reply(a, half, 3, 100, null, [{ kind: "question" }, { kind: "question" }]);
      a.comment(9030, half, 200, { parent: halfReply.ids[0] });
      const movedOn = chat();
      reply(a, movedOn, 4, 100, null, [{ kind: "question" }]);
      a.comment(9040, movedOn, 200, { body: "Something else entirely" });
      const olderBatch = chat();
      reply(a, olderBatch, 5, 100, null, [{ kind: "question" }]);
      const newer = reply(a, olderBatch, 6, 150, null, [{ kind: "question" }]);
      a.comment(9050, olderBatch, 200, { parent: newer.ids[0] });
      const engineAnswered = chat();
      const byEngine = reply(a, engineAnswered, 7, 100, null, [{ kind: "question" }]);
      a.comment(9070, engineAnswered, 200, { parent: byEngine.ids[0], author: "engine" });
      const humanQuestion = chat();
      reply(a, humanQuestion, 8, 100, null, [{ kind: "question", author: "human" }]);
      // Work proposals.
      const open = chat();
      reply(a, open, 10, 100, WORK([VALID_PROPOSALS[2]]), [{ kind: "note" }, {}]);
      const approved = chat();
      const approvedReply = reply(a, approved, 11, 100, WORK([VALID_PROPOSALS[2]]), [{ kind: "note" }, {}]);
      a.comment(9110, approved, 200, { parent: approvedReply.ids[1], kind: "approval" });
      const failed = chat();
      const failedReply = reply(a, failed, 12, 100, WORK([VALID_PROPOSALS[2], VALID_PROPOSALS[6]]), [{ kind: "note" }, {}, {}]);
      a.comment(9120, failed, 200, { parent: failedReply.ids[1], kind: "rejection" });
      a.comment(9121, failed, 201, { parent: failedReply.ids[2], kind: "approval" });
      const failedUnreadable = chat();
      const unreadable = reply(a, failedUnreadable, 13, 100, WORK([{ action: "new_story", title: "" }]), [{ kind: "note" }, {}]);
      a.comment(9130, failedUnreadable, 200, { parent: unreadable.ids[1], kind: "rejection" });
      const failedAsking = chat();
      const asking = reply(a, failedAsking, 14, 100, { ...WORK([VALID_PROPOSALS[2]]), questions: [QUESTION] }, [{ kind: "note" }, {}]);
      a.comment(9140, failedAsking, 200, { parent: asking.ids[1], kind: "rejection" });
      const refusedSlot = chat();
      // A proposal refused when posted fills its slot: the card after it is the second.
      const slots = reply(a, refusedSlot, 15, 100, WORK([VALID_PROPOSALS[3], VALID_PROPOSALS[6]]), [{ kind: "note" }, { kind: "rejection" }, {}]);
      a.comment(9150, refusedSlot, 200, { parent: slots.ids[2], kind: "rejection" });
      const draftCard = chat();
      const draft = reply(a, draftCard, 16, 100, { message: "A draft", draft: DRAFT }, [{ kind: "note" }, {}]);
      a.comment(9160, draftCard, 200, { parent: draft.ids[1], kind: "rejection" });
      const draftOpen = chat();
      reply(a, draftOpen, 17, 100, { message: "A draft", draft: DRAFT }, [{ kind: "note" }, {}]);
      const wrapped = chat();
      const wrappedReply = reply(a, wrapped, 18, 100, { raw: "...", parsed: WORK([VALID_PROPOSALS[6]]) }, [{ kind: "note" }, {}]);
      a.comment(9180, wrapped, 200, { parent: wrappedReply.ids[1], kind: "rejection" });
      const wrappedNothing = chat();
      const nothing = reply(a, wrappedNothing, 19, 100, { raw: "...", parsed: null }, [{}]);
      a.comment(9190, wrappedNothing, 200, { parent: nothing.ids[0], kind: "rejection" });
      const listResult = chat();
      const listed = reply(a, listResult, 20, 100, [WORK([VALID_PROPOSALS[6]])], [{}]);
      a.comment(9200, listResult, 200, { parent: listed.ids[0], kind: "rejection" });
      const notAssist = chat();
      const implement = a.run(21, notAssist, WORK([VALID_PROPOSALS[2]]), { action: "implement" });
      a.comment(210, notAssist, 100, { author: "agent", run: implement, kind: "decision" });
      const noRun = chat();
      a.comment(220, noRun, 100, { author: "agent", kind: "decision" });
      const goneRun = chat();
      a.comment(230, goneRun, 100, { author: "agent", run: runId(999), kind: "decision" });
      const humanCard = chat();
      const human = reply(a, humanCard, 24, 100, WORK([VALID_PROPOSALS[6]]), [{ author: "human" }]);
      a.comment(9240, humanCard, 200, { parent: human.ids[0], kind: "rejection" });
      // Cards.
      const card = chat();
      reply(a, card, 30, 100, CARDS([VALID_CARDS[0]]), [{ kind: "note" }, {}]);
      const pressed = chat();
      const pressedReply = reply(a, pressed, 31, 100, CARDS([VALID_CARDS[0]]), [{ kind: "note" }, {}]);
      a.comment(9310, pressed, 200, { parent: pressedReply.ids[1], kind: "rejection", body: "Refused" });
      const noted = chat();
      const notedReply = reply(a, noted, 32, 100, CARDS([VALID_CARDS[0]]), [{ kind: "note" }, {}]);
      a.comment(9320, noted, 200, { parent: notedReply.ids[1], kind: "note" });
      const several = chat();
      const severalReply = reply(a, several, 33, 100, CARDS([VALID_CARDS[0], VALID_CARDS[2], VALID_CARDS[5]]), [
        { kind: "note" },
        { body: "**Card 1 of 3.** Export\n\n**Card 3 of 3.** Secret\n\n**Card 2 of 2.** Not this reply's" },
      ]);
      a.comment(9330, several, 200, { parent: severalReply.ids[1], kind: "approval", body: "**Card 1 of 3.** Done" });
      const allPressed = chat();
      const allReply = reply(a, allPressed, 34, 100, CARDS([VALID_CARDS[0], VALID_CARDS[2]]), [{ kind: "note" }, { body: "**Card 1 of 2.** a\n\n**Card 2 of 2.** b" }]);
      a.comment(9340, allPressed, 200, { parent: allReply.ids[1], kind: "approval", body: "**Card 2 of 2.** Done" });
      a.comment(9341, allPressed, 201, { parent: allReply.ids[1], kind: "rejection", body: "**Card 1 of 2.** No" });
      const unheaded = chat();
      const unheadedReply = reply(a, unheaded, 35, 100, CARDS([VALID_CARDS[0], VALID_CARDS[2]]), [{ kind: "note" }, { body: "No headings at all" }]);
      a.comment(9350, unheaded, 200, { parent: unheadedReply.ids[1], kind: "approval" });
      const unheadedOpen = chat();
      reply(a, unheadedOpen, 36, 100, CARDS([VALID_CARDS[0], VALID_CARDS[2]]), [{ kind: "note" }, { body: "**Card 0 of 2.** zero\n\n**Card 3 of 2.** past" }]);
      const badCards = chat();
      const bad = reply(a, badCards, 37, 100, CARDS([REFINED_AWAY_CARDS[0]]), [{ kind: "note" }, {}]);
      a.comment(9370, badCards, 200, { parent: bad.ids[1], kind: "rejection" });
      const notLast = chat();
      const notLastReply = reply(a, notLast, 38, 100, CARDS([VALID_CARDS[0]]), [{}, { kind: "note" }]);
      a.comment(9380, notLast, 200, { parent: notLastReply.ids[0], kind: "rejection" });
      const legacy = chat();
      reply(a, legacy, 39, 100, { message: "Old", card: VALID_CARDS[4] }, [{ kind: "note" }, {}]);
      const legacyNone = chat();
      const legacyNoneReply = reply(a, legacyNone, 40, 100, { message: "Old", card: null }, [{ kind: "note" }, {}]);
      a.comment(9400, legacyNone, 200, { parent: legacyNoneReply.ids[1], kind: "rejection" });
      const engineAfter = chat();
      const engineAfterReply = reply(a, engineAfter, 41, 100, CARDS([VALID_CARDS[0]]), [{ kind: "note" }, {}]);
      a.comment(9410, engineAfter, 150, { author: "engine", run: engineAfterReply.run, kind: "note", body: "Turn stopped." });
      // Put away: nothing in it can be answered.
      const putAway = a.chat(++n, AP1, { archivedAt: 1 });
      a.comment(9500, putAway, 10, { body: "Hi" });
      reply(a, putAway, 50, 100, WORK([VALID_PROPOSALS[2]]), [{}]);
    },
  },
  {
    what: "a time the response schema refuses",
    arrange: (a) => {
      a.type();
      a.chat(1, null, { createdAt: "yesterday" });
    },
  },
  {
    what: "a lone keep-mine card beside a draft, handed back",
    handedBack: true,
    arrange: (a) => {
      a.project(AP1, "Alpha", 1);
      a.type();
      const chat = a.chat(1, AP1);
      reply(a, chat, 1, 100, { ...CARDS([{ kind: "pipelineKeepMine", pipelineId: "p1" }]), draft: DRAFT }, [{ kind: "note" }, {}]);
    },
  },
  {
    what: "a title cut through a character, handed back",
    handedBack: true,
    arrange: (a) => {
      a.project(AP1, "Alpha", 1);
      a.type();
      const chat = a.chat(1, AP1, { archivedAt: 1 });
      a.comment(1, chat, 5, { body: `${"x".repeat(78)}\u{1F600}\u{1F600}\u{1F600}` });
    },
  },
];

describe("assist:list, which the shell answers in Rust", () => {
  it("answers as the TypeScript backend answers", async () => {
    await backend.invoke("engine:pause", { cancelRunning: true });
    const db = backend.db;
    const cases: (RecordedCase & { handedBack?: boolean })[] = [];
    for (const { what, arrange: setUp, handedBack } of ASSIST_CASES) {
      clearTables(db, ASSIST_TABLES);
      setUp(assistArrange(db));
      const asked = await call(backend, "assist:list");
      // What the backend answers a request handed back to it, as JSON text: a title cut through
      // a character holds half of it, which JSON text can carry escaped and a parser cannot read.
      const calls = handedBack === true ? [{ channel: asked.channel, resultText: JSON.stringify(asked.result) }] : [asked];
      cases.push({ what, ...(handedBack === true ? { handedBack } : {}), tables: snapshot(db, ASSIST_TABLES), calls: calls as RecordedCall[] });
    }
    clearTables(db, ASSIST_TABLES);
    const refusals: RecordedCall[] = [];
    for (const payload of [null, {}, [], "x", 0, false]) refusals.push(await call(backend, "assist:list", payload));
    cases.push({ what: "the contract's refusals", tables: snapshot(db, ASSIST_TABLES), calls: refusals });
    holdTo("ported-knowledge-assist.json", { cases });
  });
});
