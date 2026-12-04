import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { usePromptsDir } from "../roles/prompts.js";
import { sourceTreeResources } from "../testing/platform.js";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `agents:list`, `skills:list`, `skills:versions`, `agentAttachments:list`, `cliTools:list` and
 * `agentCliTools:list`, as the TypeScript backend answers them, for rust/eo-core/src/ported/agents.rs
 * (rust/eo-core/src/ported/PORTING.md).
 *
 * The rest of the group's candidates stay with the backend; agents.rs says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read. */
const TABLES = [
  "agents",
  "skills",
  "skill_versions",
  "run_events",
  "app_settings",
  "mcp_servers",
  "agent_mcp_servers",
  "agent_skills",
  "cli_tools",
  "agent_cli_tools",
];

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const AGENT_A = id(0xa1);
const AGENT_B = id(0xa2);
const AGENT_C = id(0xa3);
const SKILL_A = id(0x51);
const SKILL_B = id(0x52);
const SKILL_C = id(0x53);
const SKILL_D = id(0x54);
const SERVER_A = id(0xe1);
const SERVER_B = id(0xe2);
const SERVER_C = id(0xe3);
const TOOL_A = id(0xc1);
const TOOL_B = id(0xc2);
const TOOL_C = id(0xc3);
const TOOL_D = id(0xc4);
const PROJECT = id(0x99);
const RUN_1 = id(0x101);
const RUN_2 = id(0x102);
const RUN_3 = id(0x103);
const RUN_4 = id(0x104);

/** What every case asks, in this order. */
const ASKED: [string, unknown][] = [
  ["agents:list", undefined],
  ["skills:list", {}],
  ["skills:list", { includeArchived: true }],
  ["skills:list", { includeArchived: false, extra: 1 }],
  ["skills:versions", { id: SKILL_A }],
  ["skills:versions", { id: SKILL_B }],
  ["skills:versions", { id: SKILL_C }],
  ["skills:versions", { id: "no-such-skill" }],
  ["agentAttachments:list", {}],
  ["agentAttachments:list", { agentId: AGENT_A }],
  ["agentAttachments:list", { agentId: AGENT_B }],
  ["agentAttachments:list", { agentId: "nobody" }],
  ["cliTools:list", {}],
  ["cliTools:list", { includeArchived: true }],
  ["agentCliTools:list", {}],
  ["agentCliTools:list", { agentId: AGENT_A }],
  ["agentCliTools:list", { agentId: "nobody" }],
];

/** Payloads each channel's contract refuses, and a few it lets through. */
const PAYLOADS: [string, unknown][] = [
  ["agents:list", { a: 1 }],
  ["agents:list", null],
  ["agents:list", {}],
  ["agents:list", "x"],
  ["skills:list", undefined],
  ["skills:list", null],
  ["skills:list", []],
  ["skills:list", "x"],
  ["skills:list", 5],
  ["skills:list", true],
  ["skills:list", { includeArchived: "yes" }],
  ["skills:list", { includeArchived: null }],
  ["skills:list", { includeArchived: 1 }],
  ["skills:list", { includeArchived: [] }],
  ["skills:list", { includeArchived: {} }],
  ["skills:versions", undefined],
  ["skills:versions", null],
  ["skills:versions", {}],
  ["skills:versions", { id: 5 }],
  ["skills:versions", { id: null }],
  ["skills:versions", { id: "" }],
  ["skills:versions", [SKILL_A]],
  ["agentAttachments:list", undefined],
  ["agentAttachments:list", null],
  ["agentAttachments:list", { agentId: 7 }],
  ["agentAttachments:list", { agentId: null }],
  ["agentAttachments:list", { agentId: "" }],
  ["agentAttachments:list", "agent"],
  ["cliTools:list", undefined],
  ["cliTools:list", null],
  ["cliTools:list", { includeArchived: "true" }],
  ["cliTools:list", { includeArchived: false }],
  ["cliTools:list", 0],
  ["agentCliTools:list", undefined],
  ["agentCliTools:list", null],
  ["agentCliTools:list", { agentId: false }],
  ["agentCliTools:list", { agentId: AGENT_A, other: true }],
  ["agentCliTools:list", []],
];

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

/** Rows, written raw so a case can hold what no writer in EO would. */
function rows(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    agent(
      agentId: string,
      name: string,
      fields: { role?: string; provider?: string; model?: string | null; enabled?: unknown; archivedAt?: unknown; deletedAt?: unknown; projectId?: string | null; config?: string } = {},
    ): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, deleted_at, project_id, updated_at)
        VALUES (${agentId}, ${name}, ${fields.role ?? "implementer"}, ${fields.provider ?? "claude"}, ${fields.model === undefined ? "a-model" : fields.model},
          ${"Do the work."}, ${fields.config ?? "{}"}, ${fields.enabled ?? 1}, ${fields.archivedAt ?? null}, ${fields.deletedAt ?? null}, ${fields.projectId ?? null}, 0)`);
    },
    skill(
      skillId: string,
      slug: string,
      fields: {
        files?: string;
        disableModelInvocation?: unknown;
        enabled?: unknown;
        scope?: string;
        scopeId?: string | null;
        createdAt?: unknown;
        updatedAt?: unknown;
        archivedAt?: unknown;
        createdBy?: string;
        locked?: unknown;
      } = {},
    ): void {
      db.run(sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, project_id, created_at, updated_at, archived_at, created_by, locked)
        VALUES (${skillId}, ${slug}, ${`The ${slug} skill`}, ${`When to use ${slug}.`}, ${`# ${slug}\n\nSteps.`}, ${fields.files ?? "[]"},
          ${fields.disableModelInvocation ?? 0}, ${fields.enabled ?? 1}, ${fields.scope ?? "global"}, ${fields.scopeId ?? null}, ${null},
          ${fields.createdAt ?? 1_000}, ${fields.updatedAt ?? 2_000}, ${fields.archivedAt ?? null}, ${fields.createdBy ?? "person"}, ${fields.locked ?? 0})`);
    },
    version(
      versionId: string,
      skillId: string,
      action: string,
      createdAt: number,
      fields: { authorKind?: string; authorId?: string | null; restoredFrom?: string | null; report?: string | null; files?: string } = {},
    ): void {
      db.run(sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, report, created_at)
        VALUES (${versionId}, ${skillId}, ${action}, ${`Described at ${createdAt}`}, ${`Body at ${createdAt}`}, ${fields.files ?? "[]"},
          ${fields.authorKind ?? "person"}, ${fields.authorId ?? null}, ${fields.restoredFrom ?? null}, ${fields.report ?? null}, ${createdAt})`);
    },
    event(runId: string, seq: number, ts: number, type: string, payload: unknown): void {
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${runId}, ${seq}, ${ts}, ${type}, ${JSON.stringify(payload)})`);
    },
    server(serverId: string, name: string, fields: { archivedAt?: number | null; transport?: string } = {}): void {
      db.run(sql`INSERT INTO mcp_servers (id, name, description, transport, command, args, url, headers, auth_kind, env_names, enabled, created_at, updated_at, archived_at, connector)
        VALUES (${serverId}, ${name}, ${""}, ${fields.transport ?? "stdio"}, ${"run-it"}, ${"[]"}, ${null}, ${"{}"}, ${"header"}, ${"[]"}, 1, 10, 20, ${fields.archivedAt ?? null}, ${null})`);
    },
    tool(toolId: string, name: string, command: string, fields: { description?: string; archivedAt?: unknown; createdAt?: unknown; updatedAt?: unknown } = {}): void {
      db.run(sql`INSERT INTO cli_tools (id, name, command, description, archived_at, created_at, updated_at)
        VALUES (${toolId}, ${name}, ${command}, ${fields.description ?? ""}, ${fields.archivedAt ?? null}, ${fields.createdAt ?? 100}, ${fields.updatedAt ?? 200})`);
    },
    attachServer(agentId: string, serverId: string): void {
      db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agentId}, ${serverId}, 1)`);
    },
    attachSkill(agentId: string, skillId: string): void {
      db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, ${skillId}, 1)`);
    },
    attachTool(agentId: string, toolId: string): void {
      db.run(sql`INSERT INTO agent_cli_tools (agent_id, cli_tool_id, created_at) VALUES (${agentId}, ${toolId}, 1)`);
    },
  };
}

describe("the agent reads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const put = rows(db);
    const delivered = (runId: string, seq: number, ts: number, skillIds: unknown[]): void =>
      put.event(runId, seq, ts, "skills_delivered", { type: "skills_delivered", skillIds, slugs: skillIds.map(String) });
    const loaded = (runId: string, seq: number, ts: number, skillId: unknown): void =>
      put.event(runId, seq, ts, "skill_loaded", { type: "skill_loaded", skillId, slug: String(skillId) });
    const settled = (runId: string, seq: number, ts: number): void => put.event(runId, seq, ts, "skills_settled", { type: "skills_settled" });

    /** Three agent skills given to runs, one loaded, for the stale threshold to judge. */
    const ageing = (): void => {
      put.skill(SKILL_A, "alpha", { createdBy: "agent" });
      put.skill(SKILL_B, "bravo", { createdBy: "agent", locked: 1 });
      put.skill(SKILL_C, "charlie", { createdBy: "person" });
      put.skill(SKILL_D, "delta", { createdBy: "agent" });
      for (const [index, run] of [RUN_1, RUN_2, RUN_3].entries()) {
        delivered(run, 1, 100 + index, [SKILL_A, SKILL_B, SKILL_C, SKILL_D]);
        settled(run, 2, 110 + index);
      }
      loaded(RUN_3, 3, 105, SKILL_D);
    };

    const states: [string, () => void][] = [
      ["an empty installation", () => {}],
      [
        "one of each",
        () => {
          put.agent(AGENT_A, "Implementer");
          put.skill(SKILL_A, "alpha");
          put.version(id(0x701), SKILL_A, "create", 1_000);
          put.server(SERVER_A, "github");
          put.tool(TOOL_A, "GitHub CLI", "gh", { description: "Pull requests." });
          put.attachServer(AGENT_A, SERVER_A);
          put.attachSkill(AGENT_A, SKILL_A);
          put.attachTool(AGENT_A, TOOL_A);
        },
      ],
      [
        "agents of every kind, in the order they were written",
        () => {
          put.agent(AGENT_C, "Zed", { role: "reviewer", provider: "codex", model: null });
          put.agent(AGENT_A, "Archived", { archivedAt: 1_700_000_000_000 });
          put.agent(AGENT_B, "Deleted", { deletedAt: 1_700_000_000_001, archivedAt: 5, enabled: 0 });
          put.agent(id(0xa4), "Project's", { projectId: PROJECT, role: "system", config: '{"sandboxed":true,"allowedTools":["x"]}' });
          put.agent(id(0xa5), "Enabled two", { enabled: 2 });
          put.agent(id(0xa6), "Enabled text one", { enabled: "1" });
          put.agent(id(0xa7), "Enabled yes", { enabled: "yes" });
          put.agent(id(0xa8), "Enabled hex", { enabled: "0x1" });
          put.agent(id(0xa9), "Enabled real", { enabled: 1.0 });
          put.agent(id(0xaa), "Enabled spaced", { enabled: " 1 " });
          put.agent(id(0xab), "Archived real", { archivedAt: 1.5 });
          put.agent(id(0xac), "Config a string", { config: '"text"' });
          put.agent(id(0xad), "Config null", { config: "null" });
          put.agent(id(0xae), "Enabled 1e0", { enabled: "1e0" });
          put.agent(id(0xaf), "Enabled +1.0", { enabled: "+1.0" });
          put.agent(id(0xb0), "Enabled 0b1", { enabled: "0b1" });
          put.agent(id(0xb1), "Enabled empty", { enabled: "" });
          put.agent(id(0xb2), "Enabled Infinity", { enabled: "Infinity" });
          put.agent(id(0xb3), "Enabled null", { enabled: "null" });
          put.agent(id(0xb4), "Ünïcode ✓", { provider: "", model: "" });
        },
      ],
      [
        "skills of every shape",
        () => {
          put.skill(SKILL_D, "delta", {
            files: JSON.stringify([
              { path: "a.md", content: "A" },
              { path: 1, content: "x" },
              null,
              ["path", "content"],
              "string",
              { path: "b.md", content: "B", extra: true },
              { path: "c.md" },
            ]),
          });
          put.skill(SKILL_C, "charlie", { files: '{"path":"a","content":"b"}', scope: "project", scopeId: PROJECT, disableModelInvocation: 1, enabled: 0 });
          put.skill(SKILL_B, "bravo", { files: '"files"', scope: "workspace", scopeId: id(0x77), createdBy: "agent", locked: 1 });
          put.skill(SKILL_A, "alpha", { files: "null", createdBy: "somebody", locked: "1", disableModelInvocation: 2, enabled: "true" });
          put.skill(id(0x55), "Echo", { createdAt: 1.5, updatedAt: 0, createdBy: "Agent" });
          put.skill(id(0x56), "_under", { files: "[]", archivedAt: 0 });
          put.skill(id(0x57), "a-bit-later", { archivedAt: 3_000 });
        },
      ],
      [
        "archived skills, by whom and why",
        () => {
          put.skill(SKILL_A, "alpha", { archivedAt: 5_000, createdBy: "agent" });
          put.version(id(0x701), SKILL_A, "create", 1_000);
          put.version(id(0x702), SKILL_A, "archive", 4_000, { authorKind: "person" });
          put.version(id(0x703), SKILL_A, "archive", 5_000, { authorKind: "eo", report: '{"kind":"unused","runsWithoutLoad":30,"extra":1}' });
          put.version(id(0x704), SKILL_A, "restore", 6_000, { restoredFrom: id(0x701) });
          put.skill(SKILL_B, "bravo", { archivedAt: 5_000 });
          put.version(id(0x712), SKILL_B, "archive", 5_000, { authorKind: "agent", authorId: AGENT_A, report: '{"kind":"consolidation","evidence":[],"itemKeys":[],"diff":null}' });
          put.version(id(0x711), SKILL_B, "archive", 5_000, { authorKind: "run", authorId: RUN_1 });
          put.skill(SKILL_C, "charlie", { archivedAt: 1 });
          put.version(id(0x721), SKILL_C, "edit", 9_000);
          put.skill(SKILL_D, "delta", { archivedAt: 2 });
          put.version(id(0x731), SKILL_D, "archive", 7, { authorKind: "run", authorId: null, report: '{"kind":"unused","runsWithoutLoad":-1}' });
          put.skill(id(0x55), "echo", { archivedAt: 3 });
          put.version(id(0x741), id(0x55), "archive", 7, { authorKind: "consolidation", authorId: id(0x88), report: '{"kind":"unused","runsWithoutLoad":2.0}' });
          put.skill(id(0x56), "foxtrot", { archivedAt: 3 });
          put.version(id(0x751), id(0x56), "archive", 7, { authorKind: "nobody-knows", report: '{"kind":"unused","runsWithoutLoad":2.5}' });
          put.skill(id(0x57), "golf", { archivedAt: 3 });
          put.version(id(0x761), id(0x57), "archive", 7, { authorKind: "agent", authorId: null, report: '{"kind":"unused"}' });
          put.skill(id(0x58), "hotel", { archivedAt: 3 });
          put.version(id(0x771), id(0x58), "archive", 7, { authorKind: "consolidation", report: "null" });
        },
      ],
      [
        "a skill's history, newest first",
        () => {
          put.skill(SKILL_A, "alpha");
          put.version(id(0x701), SKILL_A, "create", 1_000, { files: '[{"path":"x.md","content":"x"},{"path":"y"}]' });
          put.version(id(0x703), SKILL_A, "edit", 2_000, { authorKind: "run", authorId: RUN_1 });
          put.version(id(0x702), SKILL_A, "enable", 2_000, { authorKind: "consolidation", authorId: id(0x88) });
          put.version(id(0x704), SKILL_A, "frobnicate", 3_000, { authorKind: "agent", authorId: AGENT_A });
          put.version(id(0x705), SKILL_A, "restore", 4_000, { authorKind: "eo", restoredFrom: id(0x701) });
          put.version(id(0x706), SKILL_A, "sync", 5_000, { authorKind: "record", files: '{"not":"a list"}' });
          put.version(id(0x707), SKILL_A, "lock", 6_000, { authorKind: "consolidation", authorId: null });
          put.version(id(0x708), SKILL_A, "unlock", 7_000, { authorKind: "Person" });
          put.version(id(0x709), SKILL_A, "disable", 8_000, {
            report: JSON.stringify({
              kind: "consolidation",
              evidence: [
                { entryId: "e1", body: "What was learned.", itemKey: "EO-1", extra: true },
                { entryId: "e2", body: null, itemKey: null },
              ],
              itemKeys: ["EO-1", "EO-2"],
              diff: "--- a\n+++ b\n",
              more: 1,
            }),
          });
          put.version(id(0x70a), SKILL_A, "archive", 9_000, { report: '{"kind":"consolidation","evidence":[{"entryId":"e1"}],"itemKeys":[],"diff":null}' });
          put.version(id(0x70b), SKILL_A, "edit", 10_000, { report: '{"kind":"consolidation","evidence":[],"itemKeys":[]}' });
          put.version(id(0x70c), SKILL_A, "edit", 11_000, { report: '{"kind":"other","runsWithoutLoad":1}' });
          put.version(id(0x70d), SKILL_A, "edit", 12_000, { report: '["unused"]' });
          put.version(id(0x70e), SKILL_A, "edit", 13_000, { report: '{"kind":"unused","runsWithoutLoad":0}' });
          put.version(id(0x70f), SKILL_A, "edit", 14_000, { report: '{"kind":"unused","runsWithoutLoad":"3"}' });
          put.version(id(0x710), SKILL_A, "edit", 15_000, { report: '{"kind":"consolidation","evidence":[{"entryId":"e","body":"b","itemKey":3}],"itemKeys":[],"diff":null}' });
          put.version(id(0x711), SKILL_A, "edit", 16_000, { report: '{"kind":"unused","runsWithoutLoad":9007199254740993}' });
          put.version(id(0x7ff), SKILL_B, "create", 1_000);
          put.skill(SKILL_C, "charlie");
        },
      ],
      ["usage: delivered, loaded, settled, the default threshold", ageing],
      [
        "usage under a stale threshold of two",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: 2, memoryScopeMaxEntries: 1 });
        },
      ],
      [
        "usage under a stale threshold of three",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: 3 });
        },
      ],
      [
        "usage under a stale threshold of four",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: 4 });
        },
      ],
      [
        "a threshold stored as null",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: null });
        },
      ],
      [
        "a threshold stored as text",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: " 2 " });
        },
      ],
      [
        "a threshold stored as words",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: "two" });
        },
      ],
      [
        "a threshold stored as a list of one",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: [3] });
        },
      ],
      [
        "a threshold stored as an empty list",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: [] });
        },
      ],
      [
        "a threshold stored as true",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: true });
        },
      ],
      [
        "a threshold stored as an object",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: {} });
        },
      ],
      [
        "a threshold stored as a fraction",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: 2.5 });
        },
      ],
      [
        "a threshold stored as hex text",
        () => {
          ageing();
          put.setting("engine.guards", { skillStaleAfterRuns: "0x3" });
        },
      ],
      [
        "guards stored as something other than an object",
        () => {
          ageing();
          put.setting("engine.guards", "guards");
        },
      ],
      [
        "guards stored as null",
        () => {
          ageing();
          put.setting("engine.guards", null);
        },
      ],
      [
        "guards stored as a list",
        () => {
          ageing();
          put.setting("engine.guards", [1, 2]);
        },
      ],
      [
        "usage: unsettled runs, restores and odd events",
        () => {
          put.skill(SKILL_A, "alpha", { createdBy: "agent" });
          put.skill(SKILL_B, "bravo", { createdBy: "agent" });
          put.skill(SKILL_C, "charlie", { createdBy: "agent", archivedAt: 9 });
          put.skill(SKILL_D, "delta", { createdBy: "agent" });
          put.setting("engine.guards", { skillStaleAfterRuns: 1 });
          // Run 1: given A and B twice over, settled, loaded A twice.
          delivered(RUN_1, 1, 100, [SKILL_A, SKILL_B]);
          delivered(RUN_1, 2, 101, [SKILL_A]);
          loaded(RUN_1, 3, 102, SKILL_A);
          loaded(RUN_1, 4, 150, SKILL_A);
          settled(RUN_1, 5, 160);
          // Run 2: given A, B, C after A's load; never settled.
          delivered(RUN_2, 1, 200, [SKILL_A, SKILL_B, SKILL_C, 42, null]);
          loaded(RUN_2, 2, 201, 42);
          loaded(RUN_2, 3, 202, null);
          // Run 3: given B, settled, before B's restore; D given and settled.
          delivered(RUN_3, 1, 300, [SKILL_B, SKILL_D]);
          settled(RUN_3, 2, 301);
          // Run 4: given A and D after everything, settled.
          delivered(RUN_4, 1, 400, [SKILL_A, SKILL_D, SKILL_D]);
          settled(RUN_4, 2, 401);
          loaded(RUN_4, 3, 150, SKILL_D);
          put.version(id(0x701), SKILL_B, "restore", 350);
          put.version(id(0x702), SKILL_D, "restore", 500);
          put.version(id(0x703), SKILL_C, "archive", 9, { authorKind: "eo", report: '{"kind":"unused","runsWithoutLoad":1}' });
          put.event(RUN_4, 9, 1, "stdout", { text: "not about skills" });
        },
      ],
      [
        "attachments across agents, servers and skills",
        () => {
          put.agent(AGENT_A, "A");
          put.agent(AGENT_B, "B");
          put.server(SERVER_C, "zulu");
          put.server(SERVER_A, "Alpha", { archivedAt: 5 });
          put.server(SERVER_B, "alpha", { transport: "http" });
          put.skill(SKILL_B, "bravo", { archivedAt: 3 });
          put.skill(SKILL_A, "alpha");
          put.skill(SKILL_C, "Charlie");
          put.attachServer(AGENT_A, SERVER_C);
          put.attachServer(AGENT_A, SERVER_A);
          put.attachServer(AGENT_A, "a-server-that-is-gone");
          put.attachSkill(AGENT_A, SKILL_C);
          put.attachSkill(AGENT_A, SKILL_B);
          put.attachSkill(AGENT_A, SKILL_A);
          put.attachSkill(AGENT_B, SKILL_A);
          put.attachSkill("an-agent-that-is-gone", SKILL_A);
          put.attachServer("Zed", SERVER_B);
          put.attachServer("\u{1F600}", SERVER_B);
          put.attachSkill("\u{FF5E}", SKILL_C);
          put.attachSkill("é", SKILL_C);
          put.attachSkill("only-gone", "a-skill-that-is-gone");
        },
      ],
      [
        "command-line tools, ordered by name then command",
        () => {
          put.agent(AGENT_A, "A");
          put.tool(TOOL_D, "jq", "jq", { archivedAt: 50 });
          put.tool(TOOL_C, "GitHub CLI", "gh2");
          put.tool(TOOL_B, "GitHub CLI", "gh", { description: "The one." });
          put.tool(TOOL_A, "aws", "/usr/local/bin/aws", { createdAt: 1.25, updatedAt: 0 });
          put.tool(id(0xc5), "", "empty-name", { archivedAt: 0 });
          put.tool(id(0xc6), "Ärger", "aerger");
          put.attachTool(AGENT_A, TOOL_D);
          put.attachTool(AGENT_A, TOOL_B);
          put.attachTool(AGENT_A, "a-tool-that-is-gone");
          put.attachTool(AGENT_B, TOOL_C);
          put.attachTool("\u{1F600}", TOOL_A);
          put.attachTool("\u{FF5E}", TOOL_A);
          put.attachTool("B", TOOL_A);
          put.attachTool("a", TOOL_A);
          put.attachTool("gone-only", "nothing");
        },
      ],
    ];

    const cases: RecordedCase[] = [];
    for (const [what, arrange] of states) {
      clearTables(db, TABLES);
      arrange();
      const calls: RecordedCall[] = [];
      for (const [channel, payload] of ASKED) calls.push(await call(backend, channel, payload));
      cases.push({ what, tables: snapshot(db, TABLES), calls });
    }
    clearTables(db, TABLES);
    const refusals: RecordedCall[] = [];
    for (const [channel, payload] of PAYLOADS) refusals.push(await call(backend, channel, payload));
    cases.push({ what: "the contract's refusals, and payloads it lets through", tables: snapshot(db, TABLES), calls: refusals });
    holdTo("ported-agents.json", { cases });
  });
});

/**
 * `agents:listDetailed`, which waited for the registry (rust/eo-core/src/ported/registry.rs): which
 * roles a pack ships, and each one's prompt as read from the prompts directory. The directory is
 * one this test writes, with the files the recording carries (`prompts`), so the replay reads
 * the same words from a directory of its own and a change to a shipped prompt does not change
 * the recording.
 */
const DETAILED_TABLES = ["agents", "pipelines", "pipeline_steps", "pipeline_versions", "items"];

const PROMPTS: Record<string, string> = {
  "system-agent.md": "\n\t# The system agent\u00a0\n\nYou configure EO.\n\n",
  "implementer.md": "\ufeff  Implement the item.\r\n",
  "reviewer.md": "Review the work.",
};

describe("agents:listDetailed, which the shell answers in Rust", () => {
  it("answers as the TypeScript backend answers", async () => {
    await backend.invoke("engine:pause", { cancelRunning: true });
    const db = backend.db;
    const prompts = mkdtempSync(join(tmpdir(), "eo-prompts-"));
    for (const [file, text] of Object.entries(PROMPTS)) writeFileSync(join(prompts, file), text);
    usePromptsDir(prompts);
    try {
      const agent = (agentId: string, role: string, fields: { model?: string | null; config?: string; enabled?: unknown; archivedAt?: number | null; deletedAt?: number | null; projectId?: string | null; instructions?: string } = {}): void => {
        db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, deleted_at, project_id, updated_at)
          VALUES (${agentId}, ${`Agent ${role}`}, ${role}, ${"claude"}, ${fields.model ?? null}, ${fields.instructions ?? "Do the work."}, ${fields.config ?? "{}"}, ${fields.enabled ?? 1},
            ${fields.archivedAt ?? null}, ${fields.deletedAt ?? null}, ${fields.projectId ?? null}, 1)`);
      };
      const pipeline = (pipelineId: string, name: string, position: number, fields: { archivedAt?: number; trialAt?: number; currentVersionId?: string } = {}): void => {
        db.run(sql`INSERT INTO pipelines (id, name, position, archived_at, trial_at, current_version_id, created_at, updated_at)
          VALUES (${pipelineId}, ${name}, ${position}, ${fields.archivedAt ?? null}, ${fields.trialAt ?? null}, ${fields.currentVersionId ?? null}, 1, 1)`);
      };
      const step = (stepId: string, pipelineId: string, position: number, name: string, fields: { type?: string; agentId?: string | null; retired?: number } = {}): void => {
        db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, retired_version)
          VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${fields.type ?? "agent"}, ${fields.agentId ?? null}, ${fields.retired ?? null})`);
      };
      const snapshotStep = (stepId: string, pipelineId: string, name: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
        id: stepId, pipelineId, position: 0, name, type: "agent", agentId: null, entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false, ...fields,
      });
      const version = (versionId: string, pipelineId: string, number: number, steps: unknown[]): void => {
        db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at) VALUES (${versionId}, ${pipelineId}, ${number}, ${JSON.stringify(steps)}, ${"[]"}, ${null}, ${"[]"}, 1)`);
      };
      const item = (itemId: string, pipelineId: string, stepId: string, versionId: string | null): void => {
        db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, pipeline_version_id, created_at, updated_at)
          VALUES (${itemId}, ${`D-${itemId.slice(-3)}`}, ${id(0x7001)}, ${"Work"}, ${pipelineId}, ${stepId}, ${versionId}, 1, 1)`);
      };

      const states: [string, () => void][] = [
        ["no agents", () => {}],
        ["the shipped roles, one somebody made, and the ones that are gone", () => {
          agent(AGENT_A, "system", { model: "opus", config: JSON.stringify({ reuseThreadPerItem: true }), projectId: PROJECT });
          agent(AGENT_B, "implementer", { enabled: 0, archivedAt: 5 });
          agent(AGENT_C, "qa", { instructions: "Check it." });
          agent(id(0xa4), "reviewer", { deletedAt: 9 });
          agent(id(0xa5), "reviewer", { enabled: "1" });
          agent(id(0xa6), "Reviewer");
          agent(id(0xa7), "", { deletedAt: 3, config: "[]" });
        }],
        ["the steps that name each agent", () => {
          agent(AGENT_A, "implementer");
          agent(AGENT_B, "reviewer");
          agent(AGENT_C, "qa");
          pipeline(id(0x801), "Delivery", 2, { currentVersionId: id(0x901) });
          pipeline(id(0x802), "Quality", 1, { archivedAt: 4 });
          pipeline(id(0x803), "Trial", 0, { trialAt: 4 });
          step(id(0x811), id(0x801), 1, "Review", { agentId: AGENT_B });
          step(id(0x812), id(0x801), 0, "Build", { agentId: AGENT_A });
          step(id(0x813), id(0x802), 0, "Check", { agentId: AGENT_C });
          step(id(0x814), id(0x802), 1, "Recheck", { agentId: AGENT_C });
          step(id(0x815), id(0x801), 3, "Retired", { agentId: AGENT_A, retired: 2 });
          step(id(0x816), id(0x801), 4, "Approve", { type: "user", agentId: AGENT_B });
          step(id(0x817), id(0x803), 0, "Trial", { agentId: AGENT_A });
          step(id(0x818), id(0x801), 5, "Ghost", { agentId: id(0xaf) });
          version(id(0x902), id(0x801), 1, [snapshotStep(id(0x812), id(0x801), "Old build", { agentId: AGENT_A }), snapshotStep(id(0x819), id(0x801), "Old check", { agentId: AGENT_C })]);
          version(id(0x903), id(0x802), 7, [snapshotStep(id(0x813), id(0x802), "Older check", { agentId: AGENT_C, type: "user" })]);
          item(id(0x7101), id(0x801), id(0x819), id(0x902));
          item(id(0x7102), id(0x802), id(0x813), id(0x903));
        }],
      ];
      const cases: RecordedCase[] = [];
      for (const [what, arrange] of states) {
        clearTables(db, DETAILED_TABLES);
        arrange();
        cases.push({ what, tables: snapshot(db, DETAILED_TABLES), calls: [await call(backend, "agents:listDetailed")] });
      }
      clearTables(db, DETAILED_TABLES);
      const refusals: RecordedCall[] = [await call(backend, "agents:listDetailed", {}), await call(backend, "agents:listDetailed", null)];
      cases.push({ what: "the contract's refusals", tables: snapshot(db, DETAILED_TABLES), calls: refusals });
      holdTo("ported-agents-detailed.json", { prompts: PROMPTS, cases });
    } finally {
      usePromptsDir(sourceTreeResources().prompts);
      rmSync(prompts, { recursive: true, force: true });
    }
  });
});
