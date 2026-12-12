import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { usePromptsDir } from "../roles/prompts.js";
import { sourceTreeResources } from "../testing/platform.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `cliTools:save`, `cliTools:archive`, `cliTools:restore`, `agentCliTools:set`,
 * `agentCliTools:assign`, `agentAttachments:set`, `skills:setEnabled`, `skills:archive`,
 * `skills:setLocked` (locking and unlocking, which releases the copies the lock held out),
 * `skills:save`, `roleActions:save`, `roleActions:delete` and `agents:customise`, as the
 * TypeScript backend makes them: the answer, the rows they leave and the pushes they send, for
 * rust/eo-core/src/ported/agents_writes.rs (rust/eo-core/src/ported/PORTING.md, "Writes").
 * `agents:customise` reads the role prompts from a directory of the recording's own (`prompts`).
 *
 * Recorded on a solo desktop, where no published section locks anything: the shell asks the
 * backend for the lock before it reads a payload, and apps/shell's own tests hold that order.
 * A JSON column that does not parse is not recorded either: this backend answers with what
 * `JSON.parse` said, a packaged one and the shell with `Internal error`, and apps/shell's tests
 * hold what such a write leaves.
 *
 * What only ajv can judge — a role action's fields beyond the keywords the core reads — is handed
 * back by the shell, and is held by apps/shell's own tests rather than recorded. A policy's MCP
 * server definitions are recorded, a host UTS 46 decides among them. The rest of the group's write channels stay with
 * the backend; agents_writes.rs says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read or write. */
const TABLES = ["agents", "cli_tools", "agent_cli_tools", "skills", "skill_versions", "mcp_servers", "agent_mcp_servers", "agent_skills"];
const NOW = 1_750_000_000_000;

const AGENT = "01970000-0000-7000-8000-00000000a001";
const OTHER_AGENT = "01970000-0000-7000-8000-00000000a002";
const DELETED_AGENT = "01970000-0000-7000-8000-00000000a003";
const MISSING_AGENT = "01970000-0000-7000-8000-00000000a0ff";
const GH = "01970000-0000-7000-8000-00000000c001";
const JQ = "01970000-0000-7000-8000-00000000c002";
const OLD = "01970000-0000-7000-8000-00000000c003";
const RG = "01970000-0000-7000-8000-00000000c004";
const MISSING_TOOL = "01970000-0000-7000-8000-00000000c0ff";
const GITHUB = "01970000-0000-7000-8000-00000000d001";
const SLACK = "01970000-0000-7000-8000-00000000d002";
const OLD_SERVER = "01970000-0000-7000-8000-00000000d003";
const MISSING_SERVER = "01970000-0000-7000-8000-00000000d0ff";
const REVIEW = "01970000-0000-7000-8000-00000000e001";
const ALPHA = "01970000-0000-7000-8000-00000000e002";
const OLD_SKILL = "01970000-0000-7000-8000-00000000e003";
const MISSING_SKILL = "01970000-0000-7000-8000-00000000e0ff";
const PROJECT = "01970000-0000-7000-8000-00000000f001";
const WORKSPACE = "01970000-0000-7000-8000-00000000f002";

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch while these cases write.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

/** Rows, written raw with fixed ids and times. */
function rows(db: Db) {
  return {
    agent(agentId: string, name: string, fields: { deletedAt?: number | null; archivedAt?: number | null; config?: string; revision?: number } = {}): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, deleted_at, project_id, updated_at, revision)
        VALUES (${agentId}, ${name}, ${"implementer"}, ${"test"}, ${"a-model"}, ${"Do the work."}, ${fields.config ?? "{}"}, ${1}, ${fields.archivedAt ?? null}, ${fields.deletedAt ?? null}, ${null}, 0, ${fields.revision ?? 0})`);
    },
    server(serverId: string, name: string, fields: { archivedAt?: number | null; headers?: string; connector?: string | null } = {}): void {
      db.run(sql`INSERT INTO mcp_servers (id, name, description, transport, command, args, url, headers, auth_kind, bearer_token_env_name, env_names, enabled, created_at, updated_at, archived_at, connector)
        VALUES (${serverId}, ${name}, ${""}, ${"stdio"}, ${name}, ${"[]"}, ${null}, ${fields.headers ?? "{}"}, ${"header"}, ${null}, ${"[]"}, ${1}, ${1_000}, ${2_000}, ${fields.archivedAt ?? null}, ${fields.connector ?? null})`);
    },
    skill(
      skillId: string,
      slug: string,
      fields: {
        description?: string;
        files?: string;
        disableModelInvocation?: number;
        enabled?: number;
        scope?: string;
        scopeId?: string | null;
        createdAt?: unknown;
        archivedAt?: number | null;
        createdBy?: string;
        locked?: number;
      } = {},
    ): void {
      db.run(sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, project_id, created_at, updated_at, local_changed_at, archived_at, created_by, locked)
        VALUES (${skillId}, ${slug}, ${`The ${slug} skill`}, ${fields.description ?? `When to ${slug}.`}, ${`# ${slug}\n\nDo it.`}, ${fields.files ?? "[]"}, ${fields.disableModelInvocation ?? 0}, ${fields.enabled ?? 1},
          ${fields.scope ?? "global"}, ${fields.scopeId ?? null}, ${null}, ${fields.createdAt ?? 1_000}, ${2_000}, ${2_500}, ${fields.archivedAt ?? null}, ${fields.createdBy ?? "person"}, ${fields.locked ?? 0})`);
    },
    version(versionId: string, skillId: string, action: string, createdAt: number): void {
      db.run(sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, report, created_at)
        VALUES (${versionId}, ${skillId}, ${action}, ${"Before."}, ${"Was."}, ${"[]"}, ${"run"}, ${"01970000-0000-7000-8000-0000000000aa"}, ${null}, ${null}, ${createdAt})`);
    },
    attachedServer(agentId: string, serverId: string, createdAt = 3_000): void {
      db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agentId}, ${serverId}, ${createdAt})`);
    },
    attachedSkill(agentId: string, skillId: string, createdAt = 3_000): void {
      db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, ${skillId}, ${createdAt})`);
    },
    tool(toolId: string, name: string, command: string, fields: { description?: string; archivedAt?: number | null; createdAt?: number; updatedAt?: number } = {}): void {
      db.run(sql`INSERT INTO cli_tools (id, name, command, description, archived_at, created_at, updated_at)
        VALUES (${toolId}, ${name}, ${command}, ${fields.description ?? `What ${command} is for.`}, ${fields.archivedAt ?? null}, ${fields.createdAt ?? 1_000}, ${fields.updatedAt ?? 2_000})`);
    },
    attached(agentId: string, toolId: string, createdAt = 3_000): void {
      db.run(sql`INSERT INTO agent_cli_tools (agent_id, cli_tool_id, created_at) VALUES (${agentId}, ${toolId}, ${createdAt})`);
    },
  };
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * A case with the ids its writes minted (`uuidv7()`, random past the frozen clock) renamed, in
 * the order they first appear, to fixed ids of the same shape, so the recording is the same on
 * every run. An id the case arranged or asked with is kept: apps/shell's `replay_writes` matches
 * minted ids by order, exactly as they are renamed here.
 */
function steadied(recorded: RecordedWriteCase): RecordedWriteCase {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const asked of recorded.calls) collect(asked.payload);
  const names = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (!UUID.test(value) || known.has(value)) return value;
      const name = names.get(value) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
      names.set(value, name);
      return name;
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return { ...recorded, calls: recorded.calls.map((asked) => ({ ...asked, result: rename(asked.result), pushes: rename(asked.pushes) as RecordedWriteCase["calls"][number]["pushes"] })), after: rename(recorded.after) as RecordedWriteCase["after"] };
}

describe("the agents writes the shell makes in Rust", () => {
  it("write, answer and push as the TypeScript backend does", async () => {
    const db = backend.db;
    const at = rows(db);
    const catalogue = (): void => {
      at.agent(AGENT, "Implementer");
      at.agent(OTHER_AGENT, "Reviewer");
      at.agent(DELETED_AGENT, "Retired", { deletedAt: 9_000 });
      at.tool(GH, "GitHub CLI", "gh");
      at.tool(JQ, "jq", "jq");
      at.tool(OLD, "Old thing", "old", { archivedAt: 5_000 });
      at.tool(RG, "GitHub CLI", "/usr/bin/rg", { description: "" });
    };
    const long = (unit: string, count: number): string => unit.repeat(count);

    const cases: [string, () => void, [string, unknown?][]][] = [
      // ── cliTools:save ─────────────────────────────────────────────
      ["a first tool, trimmed", () => {}, [["cliTools:save", { name: "  GitHub CLI \u3000", command: "\ufeffgh\t", description: "  For pull requests.\n" }]]],
      ["a tool with no description", () => {}, [["cliTools:save", { name: "jq", command: "jq" }]]],
      ["two tools in a row", () => {}, [["cliTools:save", { name: "b", command: "b" }], ["cliTools:save", { name: "a", command: "a" }]]],
      ["a command a live tool runs", catalogue, [["cliTools:save", { name: "Another", command: " gh " }]]],
      ["a command an archived tool runs", catalogue, [["cliTools:save", { name: "Another", command: "old" }]]],
      ["an edit", catalogue, [["cliTools:save", { id: GH, name: "GitHub", command: "/opt/gh", description: "New words." }]]],
      ["an edit keeping its own command", catalogue, [["cliTools:save", { id: JQ, name: "JSON query", command: "jq" }]]],
      ["an edit of an archived tool", catalogue, [["cliTools:save", { id: OLD, name: "Old thing", command: "older" }]]],
      ["an edit onto another tool's command", catalogue, [["cliTools:save", { id: JQ, name: "jq", command: "gh" }]]],
      ["an edit onto an archived tool's command", catalogue, [["cliTools:save", { id: JQ, name: "jq", command: "old" }]]],
      ["an edit of a tool that is gone", catalogue, [["cliTools:save", { id: MISSING_TOOL, name: "x", command: "x" }]]],
      ["an edit of a tool that is gone, and a bad draft", catalogue, [["cliTools:save", { id: MISSING_TOOL, name: "", command: "x" }]]],
      ["nothing typed", () => {}, [["cliTools:save", { name: " ", command: "\u00a0" }]]],
      [
        "names at and past the limit",
        () => {},
        [
          ["cliTools:save", { name: long("n", 80), command: "n80" }],
          ["cliTools:save", { name: long("n", 81), command: "n81" }],
          ["cliTools:save", { name: long("😀", 40), command: "e40" }],
          ["cliTools:save", { name: long("😀", 41), command: "e41" }],
        ],
      ],
      [
        "descriptions at and past the limit",
        () => {},
        [
          ["cliTools:save", { name: "d500", command: "d500", description: long("d", 500) }],
          ["cliTools:save", { name: "d501", command: "d501", description: long("d", 501) }],
          ["cliTools:save", { name: "e250", command: "e250", description: long("😀", 251) }],
        ],
      ],
      [
        "commands that are not one program",
        () => {},
        [
          ["cliTools:save", { name: "x", command: "gh pr" }],
          ["cliTools:save", { name: "x", command: "gh\u00a0pr" }],
          ["cliTools:save", { name: "x", command: "gh\u2028pr" }],
          ["cliTools:save", { name: "x", command: "gh\u0001" }],
          ["cliTools:save", { name: "x", command: "gh\u007f" }],
          ["cliTools:save", { name: "x", command: "bin/gh" }],
          ["cliTools:save", { name: "x", command: "./gh" }],
          ["cliTools:save", { name: "x", command: "..\\gh" }],
          ["cliTools:save", { name: "x", command: "\\\\server\\gh" }],
          ["cliTools:save", { name: "", command: "a b", description: long("d", 501) }],
        ],
      ],
      [
        "commands that are",
        () => {},
        [
          ["cliTools:save", { name: "x", command: "/usr/local/bin/gh" }],
          ["cliTools:save", { name: "x", command: "C:\\tools\\gh.exe" }],
          ["cliTools:save", { name: "x", command: "c:/tools/rg" }],
          ["cliTools:save", { name: "x", command: "C:gh" }],
          ["cliTools:save", { name: "x", command: "gh\u0085" }],
          ["cliTools:save", { name: "x", command: "1:/x" }],
        ],
      ],
      [
        "the draft refused",
        () => {},
        [
          ["cliTools:save"],
          ["cliTools:save", null],
          ["cliTools:save", []],
          ["cliTools:save", {}],
          ["cliTools:save", { id: 5, name: 1, command: null, description: false }],
          ["cliTools:save", { name: "a", command: "b", description: null }],
          ["cliTools:save", { id: null, name: "a", command: "b" }],
        ],
      ],
      ["an unknown key is dropped", () => {}, [["cliTools:save", { name: "a", command: "a", archivedAt: 1, extra: true }]]],

      // ── cliTools:archive and cliTools:restore ─────────────────────
      ["a live tool archived", catalogue, [["cliTools:archive", { id: GH }]]],
      ["an archived tool archived again", catalogue, [["cliTools:archive", { id: OLD }]]],
      ["archiving a tool that is gone", catalogue, [["cliTools:archive", { id: MISSING_TOOL }]]],
      ["an archived tool restored", catalogue, [["cliTools:restore", { id: OLD }]]],
      ["a live tool restored", catalogue, [["cliTools:restore", { id: GH }]]],
      ["restoring a tool that is gone", catalogue, [["cliTools:restore", { id: MISSING_TOOL }]]],
      ["archived and restored", catalogue, [["cliTools:archive", { id: JQ }], ["cliTools:restore", { id: JQ }]]],
      [
        "archive and restore refused",
        () => {},
        [
          ["cliTools:archive"],
          ["cliTools:archive", null],
          ["cliTools:archive", {}],
          ["cliTools:archive", { id: 1 }],
          ["cliTools:restore"],
          ["cliTools:restore", "x"],
          ["cliTools:restore", {}],
          ["cliTools:restore", { id: null }],
        ],
      ],

      // ── agentCliTools:set ─────────────────────────────────────────
      [
        "ticked on, in catalogue order",
        () => {
          catalogue();
          at.attached(AGENT, JQ);
        },
        [["agentCliTools:set", { agentId: AGENT, cliToolId: RG, attached: true }], ["agentCliTools:set", { agentId: AGENT, cliToolId: GH, attached: true }]],
      ],
      ["ticked on twice keeps the first", () => {
          catalogue();
          at.attached(AGENT, GH, 1);
        }, [["agentCliTools:set", { agentId: AGENT, cliToolId: GH, attached: true }]]],
      ["an archived tool ticked on", catalogue, [["agentCliTools:set", { agentId: AGENT, cliToolId: OLD, attached: true }]]],
      [
        "ticked off",
        () => {
          catalogue();
          at.attached(AGENT, GH);
          at.attached(AGENT, JQ);
          at.attached(OTHER_AGENT, GH);
        },
        [["agentCliTools:set", { agentId: AGENT, cliToolId: GH, attached: false }], ["agentCliTools:set", { agentId: AGENT, cliToolId: GH, attached: false }]],
      ],
      ["a tool that is gone ticked off", () => {
          catalogue();
          at.attached(AGENT, MISSING_TOOL);
        }, [["agentCliTools:set", { agentId: AGENT, cliToolId: MISSING_TOOL, attached: false }]]],
      ["a tool that is gone ticked on", catalogue, [["agentCliTools:set", { agentId: AGENT, cliToolId: MISSING_TOOL, attached: true }]]],
      ["an agent that is gone", catalogue, [["agentCliTools:set", { agentId: MISSING_AGENT, cliToolId: GH, attached: true }], ["agentCliTools:set", { agentId: MISSING_AGENT, cliToolId: GH, attached: false }]]],
      ["a deleted agent's row is still there", catalogue, [["agentCliTools:set", { agentId: DELETED_AGENT, cliToolId: GH, attached: true }]]],
      [
        "the tick refused",
        () => {},
        [
          ["agentCliTools:set"],
          ["agentCliTools:set", null],
          ["agentCliTools:set", {}],
          ["agentCliTools:set", { agentId: AGENT, cliToolId: GH, attached: "yes" }],
          ["agentCliTools:set", { agentId: 1, cliToolId: [], attached: null }],
        ],
      ],

      // ── agentCliTools:assign ──────────────────────────────────────
      ["nothing to do", catalogue, [["agentCliTools:assign", { add: [], agents: [] }]]],
      [
        "added and given, by command and by id",
        () => {
          catalogue();
          at.attached(AGENT, JQ);
        },
        [
          [
            "agentCliTools:assign",
            {
              add: [
                { name: " Ripgrep ", command: " rg ", description: " Search. " },
                { name: "fd", command: "fd", id: "ignored" },
              ],
              agents: [
                { agentId: AGENT, give: [" rg ", GH, "fd"], take: [JQ, OLD] },
                { agentId: OTHER_AGENT, give: ["fd", "fd"], take: [] },
              ],
            },
          ],
        ],
      ],
      ["an add refused leaves nothing", catalogue, [["agentCliTools:assign", { add: [{ name: "ok", command: "ok" }, { name: "  ", command: " a b " }], agents: [] }]]],
      ["two adds of one command", catalogue, [["agentCliTools:assign", { add: [{ name: "One", command: "same" }, { name: " Two ", command: "same" }], agents: [] }]]],
      ["an add onto an archived tool's command", catalogue, [["agentCliTools:assign", { add: [{ name: "New", command: "old" }], agents: [] }]]],
      ["an add onto a live tool's command", catalogue, [["agentCliTools:assign", { add: [{ name: "New", command: "gh", description: long("d", 501) }], agents: [] }]]],
      [
        "an agent that is gone",
        catalogue,
        [["agentCliTools:assign", { add: [{ name: "fd", command: "fd" }], agents: [{ agentId: AGENT, give: [GH], take: [] }, { agentId: MISSING_AGENT, give: ["fd"], take: [] }] }]],
      ],
      ["an agent that is gone, and a tool too", catalogue, [["agentCliTools:assign", { add: [], agents: [{ agentId: MISSING_AGENT, give: [], take: ["nope"] }] }]]],
      ["a deleted agent", catalogue, [["agentCliTools:assign", { add: [], agents: [{ agentId: DELETED_AGENT, give: [], take: [GH] }] }]]],
      ["a tool that is gone", catalogue, [["agentCliTools:assign", { add: [], agents: [{ agentId: AGENT, give: [GH, " nope "], take: [] }] }]]],
      ["a tool taken that is gone", catalogue, [["agentCliTools:assign", { add: [], agents: [{ agentId: AGENT, give: [], take: [MISSING_TOOL] }] }]]],
      ["an existing tool named by its command", catalogue, [["agentCliTools:assign", { add: [], agents: [{ agentId: AGENT, give: ["jq"], take: [] }] }]]],
      ["an archived tool given", catalogue, [["agentCliTools:assign", { add: [], agents: [{ agentId: AGENT, give: [OLD], take: [] }] }]]],
      ["an archived tool taken", () => {
          catalogue();
          at.attached(AGENT, OLD);
        }, [["agentCliTools:assign", { add: [], agents: [{ agentId: AGENT, give: [], take: [OLD] }] }]]],
      ["given and taken in one", catalogue, [["agentCliTools:assign", { add: [], agents: [{ agentId: AGENT, give: [GH], take: [GH] }] }]]],
      [
        "the assignment refused",
        () => {},
        [
          ["agentCliTools:assign"],
          ["agentCliTools:assign", null],
          ["agentCliTools:assign", {}],
          ["agentCliTools:assign", { add: "x", agents: null }],
          ["agentCliTools:assign", { add: [null, {}, { name: 1, command: "c", description: 2 }], agents: [5, { agentId: 1, give: [2, "x", null], take: "x" }, {}] }],
          ["agentCliTools:assign", { add: [], agents: [{ agentId: AGENT, give: [] }] }],
        ],
      ],
    ];

    // The two catalogues and who has what: servers by name (github, slack, then an archived
    // one), skills by slug (alpha, review, then an archived one).
    const tools = (): void => {
      at.agent(AGENT, "Implementer");
      at.agent(OTHER_AGENT, "Reviewer", { revision: 4 });
      at.agent(DELETED_AGENT, "Retired", { deletedAt: 9_000 });
      at.server(SLACK, "slack");
      at.server(GITHUB, "github");
      at.server(OLD_SERVER, "zz-old", { archivedAt: 5_000 });
      at.skill(REVIEW, "review");
      at.skill(ALPHA, "alpha");
      at.skill(OLD_SKILL, "zz-old", { archivedAt: 5_000 });
    };
    const files = JSON.stringify([
      { content: "Check it.", path: "checklist.md" },
      { path: 1, content: "x" },
      "junk",
      ["a", "b"],
      null,
      { path: "notes/b.md", content: "\u0001 \"quoted\" \u2028", extra: true },
    ]);
    const tick = (agentId: string, kind: unknown, id: unknown, attached: unknown): [string, unknown] => ["agentAttachments:set", { agentId, kind, id, attached }];

    cases.push(
      // ── agentAttachments:set ──────────────────────────────────────
      ["a server attached, in catalogue order", () => {
          tools();
          at.attachedServer(AGENT, SLACK);
          at.attachedSkill(AGENT, REVIEW);
        }, [tick(AGENT, "mcpServer", GITHUB, true)]],
      ["skills attached, in catalogue order", () => {
          tools();
          at.attachedSkill(OTHER_AGENT, REVIEW, 1);
        }, [tick(OTHER_AGENT, "skill", OLD_SKILL, true), tick(OTHER_AGENT, "skill", ALPHA, true)]],
      ["attached twice keeps the first", () => {
          tools();
          at.attachedServer(AGENT, GITHUB, 1);
          at.attachedSkill(AGENT, ALPHA, 1);
        }, [tick(AGENT, "mcpServer", GITHUB, true), tick(AGENT, "skill", ALPHA, true)]],
      ["detached, and detached again", () => {
          tools();
          at.attachedServer(AGENT, GITHUB);
          at.attachedServer(AGENT, SLACK);
          at.attachedServer(OTHER_AGENT, GITHUB);
          at.attachedSkill(AGENT, ALPHA);
        }, [tick(AGENT, "mcpServer", GITHUB, false), tick(AGENT, "mcpServer", GITHUB, false), tick(AGENT, "skill", ALPHA, false)]],
      ["archived ones attached", tools, [tick(AGENT, "mcpServer", OLD_SERVER, true), tick(AGENT, "skill", OLD_SKILL, true)]],
      ["what is gone attached", tools, [tick(AGENT, "mcpServer", MISSING_SERVER, true), tick(AGENT, "skill", MISSING_SKILL, true)]],
      ["what is gone detached", () => {
          tools();
          at.attachedServer(AGENT, MISSING_SERVER);
          at.attachedSkill(AGENT, MISSING_SKILL);
        }, [tick(AGENT, "mcpServer", MISSING_SERVER, false), tick(AGENT, "skill", MISSING_SKILL, false)]],
      ["ticking for an agent that is gone", tools, [tick(MISSING_AGENT, "mcpServer", GITHUB, true), tick(MISSING_AGENT, "skill", ALPHA, false)]],
      ["ticking for a deleted agent's row", tools, [tick(DELETED_AGENT, "skill", ALPHA, true)]],
      ["a window's actingAgentId is taken off", tools, [["agentAttachments:set", { agentId: AGENT, kind: "skill", id: ALPHA, attached: true, actingAgentId: AGENT, pathsFrom: "/", actingMcpClient: true }]]],
      [
        "the tick refused",
        () => {},
        [
          ["agentAttachments:set"],
          ["agentAttachments:set", null],
          ["agentAttachments:set", []],
          ["agentAttachments:set", {}],
          tick(AGENT, "cliTool", GITHUB, true),
          tick(AGENT, 5, GITHUB, true),
          ["agentAttachments:set", { agentId: 1, kind: null, id: [], attached: "yes" }],
          ["agentAttachments:set", { agentId: AGENT, id: GITHUB, attached: true }],
        ],
      ],

      // ── skills:setEnabled ─────────────────────────────────────────
      ["a skill switched off", () => {
          tools();
          at.version("01970000-0000-7000-8000-0000000000b1", REVIEW, "create", 100);
        }, [["skills:setEnabled", { id: REVIEW, enabled: false }]]],
      ["a skill switched on, and on again", () => {
          at.skill(REVIEW, "review", { enabled: 0 });
        }, [["skills:setEnabled", { id: REVIEW, enabled: true }], ["skills:setEnabled", { id: REVIEW, enabled: true }]]],
      ["switching a skill that is gone", tools, [["skills:setEnabled", { id: MISSING_SKILL, enabled: true }]]],
      ["a locked skill switched by a window, whatever it says it is", () => {
          at.skill(REVIEW, "review", { locked: 1, createdBy: "agent" });
        }, [["skills:setEnabled", { id: REVIEW, enabled: false, actingAgentId: AGENT }], ["skills:setEnabled", { id: REVIEW, enabled: true, actingAgentId: "x".repeat(200) }]]],
      ["a skill's files narrowed, in its answer and its version", () => {
          at.skill(REVIEW, "review", { files });
        }, [["skills:setEnabled", { id: REVIEW, enabled: false }]]],
      ["files that are JSON but not a list", () => {
          at.skill(REVIEW, "review", { files: '"text"' });
          at.skill(ALPHA, "alpha", { files: "5" });
          at.skill(OLD_SKILL, "zz-old", { files: '{"path":"a","content":"b"}' });
        }, [["skills:setEnabled", { id: REVIEW, enabled: false }], ["skills:setEnabled", { id: ALPHA, enabled: false }], ["skills:setEnabled", { id: OLD_SKILL, enabled: false }]]],
      ["every scope", () => {
          at.skill(REVIEW, "review", { scope: "project", scopeId: PROJECT });
          at.skill(ALPHA, "alpha", { scope: "workspace", scopeId: WORKSPACE });
          at.skill(OLD_SKILL, "zz-old", { scope: "global", scopeId: PROJECT });
        }, [["skills:setEnabled", { id: REVIEW, enabled: false }], ["skills:setEnabled", { id: ALPHA, enabled: false }], ["skills:setEnabled", { id: OLD_SKILL, enabled: false }]]],
      ["scopes the answer cannot carry: written, and answered with an error", () => {
          at.skill(REVIEW, "review", { scope: "project", scopeId: null });
          at.skill(ALPHA, "alpha", { scope: "workspace", scopeId: "" });
          at.skill(OLD_SKILL, "zz-old", { scope: "team", scopeId: PROJECT });
        }, [["skills:setEnabled", { id: REVIEW, enabled: false }], ["skills:setEnabled", { id: ALPHA, enabled: false }], ["skills:setEnabled", { id: OLD_SKILL, enabled: false }]]],
      ["the switches and the owner as stored", () => {
          at.skill(REVIEW, "review", { disableModelInvocation: 1, createdBy: "agent", archivedAt: 7_000 });
          at.skill(ALPHA, "alpha", { disableModelInvocation: 2, createdBy: "robot", locked: 1 });
        }, [["skills:setEnabled", { id: REVIEW, enabled: false }], ["skills:setLocked", { id: ALPHA, locked: true }]]],
      ["a created_at that is not a number", () => {
          at.skill(REVIEW, "review", { createdAt: "yesterday" });
        }, [["skills:setEnabled", { id: REVIEW, enabled: true }]]],
      [
        "the switch refused",
        () => {},
        [
          ["skills:setEnabled"],
          ["skills:setEnabled", null],
          ["skills:setEnabled", "x"],
          ["skills:setEnabled", {}],
          ["skills:setEnabled", { id: REVIEW }],
          ["skills:setEnabled", { id: 1, enabled: "no" }],
        ],
      ],

      // ── skills:archive ────────────────────────────────────────────
      ["a skill archived", tools, [["skills:archive", { id: REVIEW }]]],
      ["an archived skill archived again", tools, [["skills:archive", { id: OLD_SKILL }]]],
      ["archiving a skill that is gone", tools, [["skills:archive", { id: MISSING_SKILL }]]],
      ["archiving a skill whose answer could not carry it", () => {
          at.skill(REVIEW, "review", { scope: "project", scopeId: null, files });
        }, [["skills:archive", { id: REVIEW, actingAgentId: 5 }]]],
      [
        "the archive refused",
        () => {},
        [
          ["skills:archive"],
          ["skills:archive", null],
          ["skills:archive", {}],
          ["skills:archive", { id: 7 }],
        ],
      ],

      // ── skills:setLocked, locking ─────────────────────────────────
      ["a skill locked, and locked again", tools, [["skills:setLocked", { id: ALPHA, locked: true }], ["skills:setLocked", { id: ALPHA, locked: true }]]],
      ["locking a skill that is gone", tools, [["skills:setLocked", { id: MISSING_SKILL, locked: true }]]],
      [
        "the lock refused",
        () => {},
        [
          ["skills:setLocked"],
          ["skills:setLocked", null],
          ["skills:setLocked", {}],
          ["skills:setLocked", { id: ALPHA }],
          ["skills:setLocked", { locked: true }],
          ["skills:setLocked", { id: ALPHA, locked: "false" }],
          ["skills:setLocked", { id: ALPHA, locked: 0 }],
        ],
      ],
    );

    const recorded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of cases) {
      clearTables(db, TABLES);
      arrange();
      const tables = snapshot(db, TABLES);
      const calls = [];
      for (const [channel, payload] of asks) calls.push(await write(backend, NOW, channel, payload));
      recorded.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) }));
    }
    for (const [what, arrange, asks] of moreCases(db)) {
      clearTables(db, MORE_TABLES);
      arrange();
      const tables = snapshot(db, MORE_TABLES);
      const calls = [];
      for (const [channel, payload] of asks) calls.push(await write(backend, NOW, channel, payload));
      recorded.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, MORE_TABLES) }));
    }
    // `agents:customise` reads the role prompts shipped on disk: a directory of the recording's
    // own, whose files the recording carries (`prompts`) for the replay to write and hand in.
    const prompts = mkdtempSync(join(tmpdir(), "eo-prompts-"));
    try {
      for (const [file, text] of Object.entries(PROMPTS)) writeFileSync(join(prompts, file), text);
      usePromptsDir(prompts);
      for (const [what, arrange, asks] of customiseCases(db)) {
        clearTables(db, CUSTOMISE_TABLES);
        arrange();
        const tables = snapshot(db, CUSTOMISE_TABLES);
        const calls = [];
        for (const [channel, payload] of asks) calls.push(await write(backend, NOW, channel, payload));
        recorded.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, CUSTOMISE_TABLES) }));
      }
    } finally {
      usePromptsDir(sourceTreeResources().prompts);
      rmSync(prompts, { recursive: true, force: true });
    }
    holdTo("ported-agents-writes.json", { prompts: PROMPTS, cases: recorded });
  });
});

/**
 * The tables `skills:save`, `skills:setLocked` (unlocking), `roleActions:save` and
 * `roleActions:delete` read or write, which the cases above do not: their own list, so the cases
 * recorded before these were ported stay as they were.
 */
const MORE_TABLES = [
  "skills",
  "skill_versions",
  "held_skill_copies",
  "projects",
  "workspaces",
  "action_definitions",
  "action_settings",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "items",
];

/** A fixed id of the recording's own, `n` at its end. */
function m(n: number): string {
  return `01970000-0000-7000-8000-0000000b${String(n).padStart(4, "0")}`;
}

/** The cases for the channels ported after the first ones, over `MORE_TABLES`. */
function moreCases(db: Db): [string, () => void, [string, unknown?][]][] {
  const skill = (
    id: string,
    slug: string,
    fields: { files?: string; enabled?: number; disableModelInvocation?: number; scope?: string; scopeId?: string | null; projectId?: string | null; archivedAt?: number | null; createdBy?: string; locked?: number; body?: string; name?: string } = {},
  ): void => {
    db.run(sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, project_id, created_at, updated_at, local_changed_at, archived_at, created_by, locked)
      VALUES (${id}, ${slug}, ${fields.name ?? `The ${slug} skill`}, ${`When to ${slug}.`}, ${fields.body ?? `# ${slug}`}, ${fields.files ?? "[]"}, ${fields.disableModelInvocation ?? 0}, ${fields.enabled ?? 1},
        ${fields.scope ?? "global"}, ${fields.scopeId ?? null}, ${fields.projectId ?? null}, 1000, 2000, 2500, ${fields.archivedAt ?? null}, ${fields.createdBy ?? "person"}, ${fields.locked ?? 0})`);
  };
  const project = (id: string, name: string): void => {
    db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${id}, ${name}, ${name.toUpperCase()}, 1, 1)`);
  };
  const workspace = (id: string, projectId: string | null, kind: string, config: string): void => {
    db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${id}, ${projectId}, ${kind}, ${config}, 0, 1, 1)`);
  };
  const held = (skillId: string, copy: unknown, heldAt: number, projectId: string | null = null): void => {
    db.run(sql`INSERT INTO held_skill_copies (skill_id, copy, project_id, problem, held_at, told_at) VALUES (${skillId}, ${typeof copy === "string" ? copy : JSON.stringify(copy)}, ${projectId}, ${"Held."}, ${heldAt}, ${null})`);
  };
  const version = (id: string, skillId: string, action: string, createdAt: number): void => {
    db.run(sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, report, created_at)
      VALUES (${id}, ${skillId}, ${action}, ${"Before."}, ${"Was."}, ${"[]"}, ${"person"}, ${null}, ${null}, ${null}, ${createdAt})`);
  };
  const definition = (id: string, role: string, action: string, results: string, fields = "{}"): void => {
    db.run(sql`INSERT INTO action_definitions (id, role, action, description, results, fields, created_at, updated_at) VALUES (${id}, ${role}, ${action}, ${`What ${role} does.`}, ${results}, ${fields}, 1, 2)`);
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
  const pipelineVersion = (id: string, pipelineId: string, number: number, steps: unknown[]): void => {
    db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at) VALUES (${id}, ${pipelineId}, ${number}, ${JSON.stringify(steps)}, ${"[]"}, ${null}, ${"[]"}, 1)`);
  };
  const item = (id: string, pipelineId: string, stepId: string, versionId: string | null, archivedAt: number | null = null): void => {
    db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, pipeline_version_id, archived_at, created_at, updated_at)
      VALUES (${id}, ${`R-${id.slice(-2)}`}, ${m(999)}, ${"Work"}, ${pipelineId}, ${stepId}, ${versionId}, ${archivedAt}, 1, 1)`);
  };

  const PROJECT = m(1);
  const GONE = m(2);
  const GIT = m(3);
  const FOLDER = m(4);
  const OTHER_KIND = m(6);
  const S1 = m(10);
  const S2 = m(11);
  const S3 = m(12);
  const S4 = m(13);
  const S5 = m(14);
  const S6 = m(15);
  const S7 = m(16);
  const MISSING = m(19);
  const draft = (fields: Record<string, unknown> = {}): Record<string, unknown> => ({ name: "PR review", description: "When a pull request needs reading.", body: "# Review\n\nRead it.", ...fields });
  const copy = (id: string, slug: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
    id, slug, name: `The ${slug} skill`, description: `When to ${slug}.`, body: `# ${slug}`, files: [], disableModelInvocation: false, enabled: true,
    scope: { kind: "global" }, createdAt: 1000, updatedAt: 2000, archivedAt: null, createdBy: "person", locked: false, ...fields,
  });
  const carried = (id: string, skillId: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
    id, skillId, action: "edit", description: "Carried.", body: "Carried body.", files: [{ path: "a.md", content: "A", extra: 1 }], author: { kind: "run", runId: m(90), extra: true },
    restoredFrom: null, report: null, createdAt: 1500, ...fields,
  });
  const RESULTS = JSON.stringify([{ key: "passed", label: "Passed", meaning: "Everything held." }, { key: "failed", label: "Failed", meaning: "" }]);

  return [
    // ── skills:save ───────────────────────────────────────────────
    ["a first skill, trimmed, its slug from its name", () => {}, [["skills:save", draft({ name: "  PR review 　", description: " When a pull request needs reading. ", body: "\n# Review\n", files: [{ path: " checklist.md ", content: " Keep. " }, { path: "notes/b.md", content: "\u0001 \"q\"  " }] })]]],
    ["a slug taken, then the next", () => {
        skill(S1, "pr-review");
        skill(S2, "pr-review-2", { archivedAt: 5 });
      }, [["skills:save", draft()], ["skills:save", draft()]]],
    ["names that slugify oddly", () => {}, [
        ["skills:save", draft({ name: "Résumé  --  REVIEW!!" })],
        ["skills:save", draft({ name: "🎉" })],
        ["skills:save", draft({ name: "!!!" })],
        ["skills:save", draft({ name: `${"a".repeat(70)} tail` })],
        ["skills:save", draft({ name: `${"b".repeat(63)}-c` })],
        ["skills:save", draft({ name: `${"b".repeat(63)}-d` })],
        ["skills:save", draft({ name: "Straße Ⅻ ﬁ İstanbul" })],
      ]],
    ["a slug of a person's choosing", () => skill(S1, "taken"), [
        ["skills:save", draft({ slug: " my-skill " })],
        ["skills:save", draft({ slug: "taken" })],
        ["skills:save", draft({ slug: "   " })],
        ["skills:save", draft({ slug: null, name: "Taken" })],
      ]],
    ["slugs that are not slugs", () => {}, [
        ["skills:save", draft({ slug: "My Skill" })],
        ["skills:save", draft({ slug: "a--b" })],
        ["skills:save", draft({ slug: "-a" })],
        ["skills:save", draft({ slug: "x".repeat(65) })],
        ["skills:save", draft({ slug: "x".repeat(64) })],
        ["skills:save", draft({ slug: "😀".repeat(33) })],
      ]],
    ["everything wrong at once", () => {}, [
        ["skills:save", { name: " ", description: "\t", body: "\n ", slug: "Bad", files: [{ path: " ", content: "" }, { path: "../x", content: "" }, { path: "./a/../b", content: "" }, { path: "SKILL.md", content: "" }, { path: "Skill.MD", content: "" }, { path: "a b", content: "" }, { path: "/abs", content: "" }, { path: "ok.md", content: "1" }, { path: " ok.md", content: "2" }, { path: "ok.md", content: "3" }, { path: "a\\b", content: "" }] }],
        ["skills:save", draft({ files: [{ path: "a//b", content: "" }, { path: "a/", content: "" }, { path: "ä.md", content: "" }] })],
      ]],
    ["an edit keeps what it does not say", () => {
        project(PROJECT, "Alpha");
        skill(S1, "kept", { enabled: 0, disableModelInvocation: 1, scope: "project", scopeId: PROJECT, projectId: PROJECT, createdBy: "agent", locked: 1, files: '[{"path":"old.md","content":"old"}]' });
        version(m(50), S1, "create", 100);
      }, [["skills:save", draft({ id: S1, name: "Kept, renamed", files: [] })]]],
    ["an edit that says everything", () => {
        project(PROJECT, "Alpha");
        skill(S1, "kept", { enabled: 0, scope: "project", scopeId: PROJECT, projectId: PROJECT });
        skill(S2, "other");
      }, [
        ["skills:save", draft({ id: S1, slug: "kept", enabled: true, disableModelInvocation: true, scope: { kind: "global" } })],
        ["skills:save", draft({ id: S1, slug: "renamed" })],
        ["skills:save", draft({ id: S1, slug: "other" })],
        ["skills:save", draft({ id: MISSING })],
        ["skills:save", draft({ id: MISSING, name: "" })],
      ]],
    ["scopes picked", () => {
        project(PROJECT, "Alpha");
        workspace(GIT, PROJECT, "git-worktree", JSON.stringify({ name: "repo", repoPath: "/r", checkTimeoutMinutes: 5, forgeKind: "github", extraWritablePaths: [" /tmp "] }));
        workspace(FOLDER, null, "folder", JSON.stringify({ path: "/f", perItemSubfolder: true }));
        workspace(OTHER_KIND, PROJECT, "scratch", "[1]");
      }, [
        ["skills:save", draft({ name: "One", scope: { kind: "project", projectId: PROJECT } })],
        ["skills:save", draft({ name: "Two", scope: { kind: "project", projectId: GONE } })],
        ["skills:save", draft({ name: "Three", scope: { kind: "workspace", workspaceId: GIT } })],
        ["skills:save", draft({ name: "Four", scope: { kind: "workspace", workspaceId: FOLDER } })],
        ["skills:save", draft({ name: "Five", scope: { kind: "workspace", workspaceId: OTHER_KIND } })],
        ["skills:save", draft({ name: "Six", scope: { kind: "workspace", workspaceId: GONE } })],
        ["skills:save", draft({ name: "", scope: { kind: "workspace", workspaceId: GONE } })],
      ]],
    ["an edit of a skill whose workspace is gone keeps its project", () => {
        skill(S1, "kept", { scope: "workspace", scopeId: GONE, projectId: PROJECT });
        skill(S2, "moved", { scope: "workspace", scopeId: GONE, projectId: PROJECT });
      }, [
        ["skills:save", draft({ id: S1 })],
        ["skills:save", draft({ id: S2, scope: { kind: "workspace", workspaceId: GIT } })],
      ]],
    ["an edit of a skill whose scope this build cannot read", () => {
        skill(S1, "odd", { scope: "team", scopeId: PROJECT });
        skill(S2, "unscoped", { scope: "project", scopeId: null });
      }, [
        ["skills:save", draft({ id: S1 })],
        ["skills:save", draft({ id: S2 })],
        ["skills:save", draft({ id: S2, scope: { kind: "global" } })],
      ]],
    ["a save frees a slug a held copy wanted", () => {
        skill(S1, "wanted", { locked: 1 });
        held(S2, copy(S2, "wanted", { versions: [carried(m(60), S2)] }), 10);
      }, [["skills:save", draft({ id: S1, slug: "freed" })]]],
    ["a refused save releases nothing", () => {
        held(S2, copy(S2, "anything"), 10);
      }, [["skills:save", draft({ name: "" })]]],
    ["a window's actingAgentId is taken off", () => skill(S1, "locked-one", { locked: 1 }), [["skills:save", { ...draft({ id: S1 }), actingAgentId: m(80) }]]],
    ["the draft refused", () => {}, [
        ["skills:save"],
        ["skills:save", null],
        ["skills:save", []],
        ["skills:save", {}],
        ["skills:save", { id: 5, slug: 5, name: 1, description: null, body: [], files: "x", disableModelInvocation: "no", enabled: 1 }],
        ["skills:save", draft({ id: null })],
        ["skills:save", draft({ files: [null, { path: 1 }, { content: "x" }, "f"] })],
        ["skills:save", draft({ files: null })],
        ["skills:save", draft({ scope: "global" })],
        ["skills:save", draft({ scope: null })],
        ["skills:save", draft({ scope: [] })],
        ["skills:save", draft({ scope: {} })],
        ["skills:save", draft({ scope: { kind: "team" } })],
        ["skills:save", draft({ scope: { kind: "project" } })],
        ["skills:save", draft({ scope: { kind: "project", projectId: "" } })],
        ["skills:save", draft({ scope: { kind: "workspace", workspaceId: 5 } })],
        ["skills:save", draft({ name: 5, scope: { kind: 5 }, enabled: null })],
      ]],
    ["unknown keys are dropped", () => {}, [["skills:save", draft({ createdBy: "agent", locked: true, archivedAt: 5, scope: { kind: "global", projectId: PROJECT } })]]],

    // ── skills:setLocked, unlocking ────────────────────────────────
    ["a skill unlocked, with nothing held", () => skill(S1, "alpha", { locked: 1 }), [["skills:setLocked", { id: S1, locked: false }], ["skills:setLocked", { id: S1, locked: false }]]],
    ["unlocking a skill that is gone", () => held(S2, copy(S2, "anything"), 10), [["skills:setLocked", { id: MISSING, locked: false }]]],
    ["an unlock writes the copy its lock held out", () => {
        project(PROJECT, "Alpha");
        skill(S1, "alpha", { locked: 1, body: "Mine.", files: '[{"path":"x.md","content":"x"}]' });
        version(m(50), S1, "create", 100);
        held(
          S1,
          copy(S1, "alpha-renamed", {
            body: "The organisation's.",
            files: [{ path: "y.md", content: "y" }],
            disableModelInvocation: true,
            scope: { kind: "project", projectId: PROJECT },
            createdAt: 500.5,
            updatedAt: 3000,
            archivedAt: 2500,
            createdBy: "agent",
            extra: "dropped",
            versions: [
              carried(m(50), S1),
              carried(m(61), S1, { action: "archive", author: { kind: "eo" }, report: { kind: "unused", runsWithoutLoad: 30, extra: 1 } }),
              carried(m(62), S1, { action: "restore", restoredFrom: m(61), author: { kind: "consolidation", consolidationId: m(91) }, report: { kind: "consolidation", evidence: [{ entryId: m(92), body: null, itemKey: "EO-1", extra: 2 }], itemKeys: ["EO-1"], diff: "@@", extra: 3 } }),
              carried(m(63), S2),
            ],
          }),
          10,
        );
      }, [["skills:setLocked", { id: S1, locked: false }]]],
    ["an unlock whose held copy is the skill as it is", () => {
        skill(S1, "alpha", { locked: 1 });
        held(S1, copy(S1, "alpha", { name: "The alpha skill", body: "# alpha", createdAt: 1, updatedAt: 2 }), 10);
      }, [["skills:setLocked", { id: S1, locked: false }]]],
    ["an unlock releases what else is held, in order", () => {
        project(PROJECT, "Alpha");
        workspace(FOLDER, PROJECT, "folder", JSON.stringify({ path: "/f" }));
        skill(S1, "alpha", { locked: 1 });
        skill(S3, "mine", { locked: 1 });
        skill(S4, "local", { body: "Local." });
        skill(S5, "same", { locked: 1 });
        skill(S6, "differs", { locked: 1 });
        held(S2, copy(S2, "mine"), 1);
        held(m(20), copy(m(20), "local", { scope: { kind: "workspace", workspaceId: FOLDER } }), 2);
        held(m(21), copy(m(21), "given", { scope: { kind: "workspace", workspaceId: FOLDER } }), 3, GONE);
        held(m(22), copy(m(22), "broken", { createdBy: "robot" }), 4);
        held(S5, copy(S5, "same", { name: "The same skill", body: "# same", locked: true, scope: undefined, createdBy: undefined }), 5);
        held(S6, copy(S6, "differs", { name: "The differs skill", body: "Changed.", locked: true }), 6);
        held(m(23), copy(m(23), "workspace-gone", { scope: { kind: "workspace", workspaceId: GONE } }), 6);
        held(S7, { ...copy(S7, "no-versions"), versions: undefined, scope: undefined }, 7);
      }, [["skills:setLocked", { id: S1, locked: false }]]],
    ["held copies that are not copies", () => {
        skill(S1, "alpha", { locked: 1 });
        held(m(30), copy(m(30), "a", { archivedAt: undefined }), 1);
        held(m(31), copy(m(31), "b", { scope: { kind: "project", projectId: "" } }), 2);
        held(m(32), copy(m(32), "c", { versions: [carried(m(70), m(32), { action: "rename" })] }), 3);
        held(m(33), copy(m(33), "d", { versions: [carried(m(71), m(33), { author: { kind: "run" } })] }), 4);
        held(m(34), copy(m(34), "e", { versions: [carried(m(72), m(33), { report: { kind: "unused", runsWithoutLoad: 1.5 } })] }), 5);
        held(m(35), copy(m(35), "f", { versions: [carried(m(73), m(33), { restoredFrom: undefined })] }), 6);
        held(m(36), copy(m(36), "g", { files: [{ path: "a" }] }), 7);
        held(m(37), copy(m(37), "h", { locked: "no" }), 8);
        held(m(38), "[1]", 9);
        held(m(39), copy(m(39), "i", { versions: [carried(m(74), m(39), { report: { kind: "unused", runsWithoutLoad: -1 } })] }), 10);
        held(m(40), copy(m(40), "j", { versions: [carried(m(75), m(39), { author: { kind: "agent", agentId: m(81) }, report: { kind: "consolidation", evidence: [], itemKeys: [], diff: null } })] }), 11);
      }, [["skills:setLocked", { id: S1, locked: false }]]],

    // ── roleActions:save ──────────────────────────────────────────
    ["a definition made", () => {}, [
        ["roleActions:save", { role: " qa ", action: "check", description: " Checks the work. ", results: [{ key: "passed_all__x_" }, { key: "failed", label: " Failed ", meaning: " When it did not. " }, { key: "_" }], fields: { properties: { notes: { type: "string", description: "What was looked at." } }, required: ["notes"] } }],
      ]],
    ["a definition made with its learning review off", () => {}, [
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], learningReview: false }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }] }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], learningReview: true }],
      ]],
    ["a definition replaced, its setting kept", () => {
        definition(m(100), "qa", "check", RESULTS);
        learning(m(101), "qa", "check", 0);
        learning(m(102), "qa", "other", 1);
      }, [["roleActions:save", { role: "qa", action: "check", results: [{ key: "ok", label: "Fine" }], fields: { type: "object", additionalProperties: false, "x-note": [1, { b: 2, "1": 3 }] } }]]],
    ["a definition's own review action, against the reviewer's", () => {}, [["roleActions:save", { role: "qa", action: "review", results: [{ key: "approved" }] }]]],
    ["fields with numbers and index-like keys", () => {}, [
        ["roleActions:save", { role: "qa", action: "measure", results: [{ key: "done" }], fields: { properties: { "2": { type: "number", minimum: 0.5, maximum: 1e21, default: 1e-7 }, b: { type: "integer", default: 123456789012345680000 }, "1": { type: "string", examples: ["a", 1.25e-6, 0.000001] } } } }],
      ]],
    ["definitions refused", () => {}, [
        ["roleActions:save", { role: " ", action: "Bad-Action", results: [] }],
        ["roleActions:save", { role: "qa", action: "respond", results: [{ key: "done" }] }],
        ["roleActions:save", { role: "reviewer", action: "review", results: [{ key: "approved" }] }],
        ["roleActions:save", { role: "implementer", action: "review", results: [{ key: "approved" }] }],
        ["roleActions:save", { role: "", action: "review", results: [{ key: "Bad" }, { key: "dup" }, { key: "dup" }, { key: "" }, { key: "x" }, { key: "x" }, { key: "dup" }] }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], fields: { type: "string" } }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], fields: { properties: { result: { type: "string" }, summary: true }, required: ["summary", "extra"] } }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], fields: { required: ["result"] } }],
      ]],
    // ajv's own reading, by the core's judge (W8 LD-3).
    ["fields ajv compiles beyond plain keywords", () => {}, [
        ["roleActions:save", { role: "qa", action: "shape", results: [{ key: "done" }], fields: { properties: { code: { type: "string", pattern: "^[A-Z]{2,}-\\d+$", format: "uri" }, kind: { anyOf: [{ const: "a" }, { type: "integer", multipleOf: 2 }] }, list: { type: "array", items: { $ref: "#/$defs/entry" }, uniqueItems: true } }, $defs: { entry: { type: "object", additionalProperties: false, properties: { n: { type: "number", exclusiveMinimum: 0 } } } }, required: ["code"] } }],
      ]],
    ["fields with dynamic references", () => {
        definition(m(106), "qa", "check", RESULTS, JSON.stringify({ $dynamicAnchor: "check" }));
      }, [
        ["roleActions:save", { role: "qa", action: "audit", results: [], fields: { $dynamicAnchor: "fields" } }],
        ["roleActions:save", { role: "qa", action: "audit", results: [{ key: "done" }], fields: { $dynamicRef: "#fields" } }],
        ["roleActions:save", { role: "qa", action: "tree", results: [{ key: "done" }], fields: { $dynamicAnchor: "node", properties: { kids: { type: "array", items: { $dynamicRef: "#node" } } } } }],
        ["roleActions:save", { role: "qa", action: "tree", results: [{ key: "done" }], fields: { properties: { kids: { $dynamicRef: "node" } } } }],
        ["roleActions:save", { role: " qa ", action: "check", learningReview: false }],
      ]],
    ["fields ajv refuses to compile", () => {}, [
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], fields: { properties: { a: { type: "strin" } } } }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], fields: { properties: { a: { enum: [] }, result: true } } }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], fields: { properties: { a: { $ref: "#/$defs/none" } } } }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }], fields: { type: "array", minItems: -1 } }],
      ]],
    ["learning review settings alone", () => {
        definition(m(100), "qa", "check", RESULTS, JSON.stringify({ properties: { n: { type: "string" } } }));
        definition(m(103), "qa", "empty", "[]");
        definition(m(104), "qa", "assist", RESULTS);
        definition(m(105), "reviewer", "review_plan", RESULTS);
      }, [
        ["roleActions:save", { role: "reviewer", action: "review", learningReview: true }],
        ["roleActions:save", { role: " qa ", action: "check", learningReview: false }],
        ["roleActions:save", { role: "qa", action: "check", learningReview: true }],
        ["roleActions:save", { role: "qa", action: "nothing", learningReview: true }],
        ["roleActions:save", { role: "qa", action: "empty", learningReview: true }],
        ["roleActions:save", { role: "qa", action: "assist", learningReview: true }],
        ["roleActions:save", { role: "designer", action: "review", learningReview: false }],
        ["roleActions:save", { role: "designer", action: "implement", learningReview: false }],
        ["roleActions:save", { role: "designer", action: "intake", learningReview: true }],
        ["roleActions:save", { role: "reviewer", action: "review_plan", learningReview: false }],
      ]],
    ["learning review settings refused", () => {}, [
        ["roleActions:save", { role: " ", action: "A", description: "x", fields: { a: 1 } }],
        ["roleActions:save", { role: "qa", action: "nothing", description: " ", learningReview: true }],
        ["roleActions:save", { role: "qa", action: "nothing" }],
        ["roleActions:save", { role: "qa", action: "check", fields: {}, description: "" }],
      ]],
    ["a stored definition the response cannot carry", () => {
        db.run(sql`INSERT INTO action_definitions (id, role, action, description, results, fields, created_at, updated_at) VALUES (${m(100)}, ${"qa"}, ${"check"}, ${"Odd."}, ${RESULTS}, ${"[1]"}, ${"yesterday"}, 2)`);
      }, [
        ["roleActions:save", { role: "qa", action: "check", learningReview: true }],
        ["roleActions:save", { role: "qa", action: "check", results: [{ key: "done" }] }],
      ]],
    ["the save refused", () => {}, [
        ["roleActions:save"],
        ["roleActions:save", null],
        ["roleActions:save", {}],
        ["roleActions:save", { role: 1, action: null, description: 5, results: "x", fields: [], learningReview: "yes" }],
        ["roleActions:save", { role: "qa", action: "check", results: [5, { key: 1, label: null, meaning: 2 }, {}] }],
        ["roleActions:save", { role: "qa", action: "check", results: null, fields: null }],
        ["roleActions:save", { role: "qa", action: "check", fields: "x" }],
      ]],

    // ── roleActions:delete ────────────────────────────────────────
    ["a definition deleted, with its setting", () => {
        definition(m(100), "qa", "check", RESULTS);
        definition(m(103), "qa", "other", RESULTS);
        learning(m(101), "qa", "check", 0);
        learning(m(102), "qa", "other", 1);
        agent(m(110), "qa");
        pipeline(m(120), "Quality", 0);
        step(m(130), m(120), 0, "Other", { agentId: m(110), entryAction: "other" });
      }, [["roleActions:delete", { role: "qa", action: "check" }], ["roleActions:delete", { role: "qa", action: "check" }]]],
    ["deleting what no role defines", () => {}, [["roleActions:delete", { role: "reviewer", action: "review" }], ["roleActions:delete", { role: " qa", action: "check" }]]],
    ["a definition steps still use", () => {
        definition(m(100), "qa", "check", RESULTS);
        agent(m(110), "reviewer");
        agent(m(111), "qa");
        pipeline(m(120), "Delivery", 2, { currentVersionId: m(140) });
        pipeline(m(121), "Quality", 1);
        pipeline(m(122), "Old", 0, { archivedAt: 5 });
        pipeline(m(123), "Trial", 0, { trialAt: 5 });
        step(m(130), m(120), 1, "Review", { agentId: m(110), entryAction: "review" });
        step(m(131), m(121), 0, "Check", { agentId: m(111), entryAction: "check" });
        step(m(132), m(121), 1, "Retired", { agentId: m(111), entryAction: "check", retired: 1 });
        step(m(133), m(121), 2, "Human", { type: "user", agentId: m(111), entryAction: "check" });
        step(m(134), m(122), 0, "Archived", { agentId: m(111), entryAction: "check" });
        step(m(135), m(123), 0, "Trial", { agentId: m(111), entryAction: "check" });
        step(m(136), m(121), 3, "Check again", { agentId: m(111), entryAction: "check" });
        pipelineVersion(m(141), m(120), 1, [snapshotStep(m(150), m(120), "Gone check", { agentId: m(111), entryAction: "check" }), snapshotStep(m(151), m(120), "Done", { isTerminal: true })]);
        pipelineVersion(m(142), m(121), 3, [snapshotStep(m(131), m(121), "Check", { agentId: m(111), entryAction: "check" }), snapshotStep(m(152), m(121), "Old check", { agentId: m(111), entryAction: "check" })]);
        item(m(160), m(120), m(150), m(141));
        item(m(161), m(120), m(150), m(141));
        item(m(162), m(121), m(152), m(142));
      }, [["roleActions:delete", { role: "qa", action: "check" }]]],
    ["a definition only an older version uses", () => {
        definition(m(100), "qa", "check", RESULTS);
        agent(m(111), "qa");
        pipeline(m(120), "Delivery", 0);
        pipelineVersion(m(141), m(120), 2, [snapshotStep(m(150), m(120), "Gone check", { agentId: m(111), entryAction: "check" })]);
        item(m(160), m(120), m(150), m(141));
      }, [["roleActions:delete", { role: "qa", action: "check" }]]],
    ["the delete refused", () => {}, [
        ["roleActions:delete"],
        ["roleActions:delete", null],
        ["roleActions:delete", {}],
        ["roleActions:delete", { role: 1, action: [] }],
      ]],
  ];
}

/** The role prompts the recording ships: trimmed when read, as `loadRolePrompt` reads them. */
const PROMPTS: Record<string, string> = {
  "implementer.md": "  You implement the work.\n\nReport what you did.\n",
  "reviewer.md": "You review the work.",
  "system-agent.md": "You are the assistant.\n",
};

/** What `agents:customise` reads or writes. */
const CUSTOMISE_TABLES = [
  "app_settings",
  "agents",
  "projects",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "items",
  "mcp_servers",
  "skills",
  "agent_mcp_servers",
  "agent_skills",
];

/** `agents:customise`'s cases, over `CUSTOMISE_TABLES`. */
function customiseCases(db: Db): [string, () => void, [string, unknown?][]][] {
  const agent = (
    id: string,
    name: string,
    fields: { role?: string; provider?: string; model?: string | null; instructions?: string; config?: string; enabled?: number; archivedAt?: number | null; deletedAt?: number | null; projectId?: string | null } = {},
  ): void => {
    db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, enabled, archived_at, deleted_at, project_id, updated_at, revision)
      VALUES (${id}, ${name}, ${fields.role ?? "implementer"}, ${fields.provider ?? "test"}, ${fields.model === undefined ? "a-model" : fields.model}, ${fields.instructions ?? "Do the work."}, ${null},
        ${fields.config ?? "{}"}, ${fields.enabled ?? 1}, ${fields.archivedAt ?? null}, ${fields.deletedAt ?? null}, ${fields.projectId ?? null}, 0, 0)`);
  };
  const project = (id: string, name: string): void => {
    db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${id}, ${name}, ${name.toUpperCase()}, 1, 1)`);
  };
  const pipeline = (id: string, name: string, position: number, projectId: string | null, fields: { archivedAt?: number; trialAt?: number } = {}): void => {
    db.run(sql`INSERT INTO pipelines (id, name, position, project_id, archived_at, trial_at, created_at, updated_at)
      VALUES (${id}, ${name}, ${position}, ${projectId}, ${fields.archivedAt ?? null}, ${fields.trialAt ?? null}, 1, 1)`);
  };
  const step = (id: string, pipelineId: string, position: number, name: string, agentId: string | null, type = "agent"): void => {
    db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal)
      VALUES (${id}, ${pipelineId}, ${position}, ${name}, ${type}, ${agentId}, ${"implement"}, 0)`);
  };
  const version = (id: string, pipelineId: string, number: number, steps: unknown[]): void => {
    db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at) VALUES (${id}, ${pipelineId}, ${number}, ${JSON.stringify(steps)}, ${"[]"}, ${null}, ${"[]"}, 1)`);
  };
  const item = (id: string, pipelineId: string, stepId: string, versionId: string): void => {
    db.run(sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, pipeline_version_id, created_at, updated_at)
      VALUES (${id}, ${`C-${id.slice(-2)}`}, ${c(999)}, ${"Work"}, ${pipelineId}, ${stepId}, ${versionId}, 1, 1)`);
  };
  const server = (id: string, name: string, archivedAt: number | null = null): void => {
    db.run(sql`INSERT INTO mcp_servers (id, name, description, transport, command, args, url, headers, auth_kind, bearer_token_env_name, env_names, enabled, created_at, updated_at, archived_at, connector)
      VALUES (${id}, ${name}, ${""}, ${"stdio"}, ${name}, ${"[]"}, ${null}, ${"{}"}, ${"header"}, ${null}, ${"[]"}, ${1}, ${1_000}, ${2_000}, ${archivedAt}, ${null})`);
  };
  const skill = (id: string, slug: string, archivedAt: number | null = null): void => {
    db.run(sql`INSERT INTO skills (id, slug, name, description, body, files, scope, created_at, updated_at, archived_at)
      VALUES (${id}, ${slug}, ${slug}, ${"When."}, ${"Do it."}, ${"[]"}, ${"global"}, 1000, 2000, ${archivedAt})`);
  };
  const tool = (table: "agent_mcp_servers" | "agent_skills", agentId: string, id: string): void => {
    if (table === "agent_mcp_servers") db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agentId}, ${id}, 3000)`);
    else db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, ${id}, 3000)`);
  };
  const policy = (value: unknown): void => {
    db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${"policy.published"}, ${typeof value === "string" ? value : JSON.stringify(value)}, 0)`);
  };
  const snapshotStep = (id: string, pipelineId: string, name: string, agentId: string): Record<string, unknown> => ({
    id, pipelineId, position: 0, name, type: "agent", agentId, entryAction: "implement", instructionsSummary: null, isTerminal: false, planMode: false,
  });

  const IMPL = c(1);
  const OTHER = c(2);
  const P = c(10);
  const Q = c(11);
  const MISSING = c(19);
  const copy = (agentId = IMPL, projectId = P): [string, unknown] => ["agents:customise", { agentId, projectId }];
  const world = (): void => {
    project(P, "Alpha");
    project(Q, "Beta");
    pipeline(c(20), "Delivery", 0, P);
    pipeline(c(21), "Elsewhere", 1, Q);
    pipeline(c(22), "Shared", 2, null);
    pipeline(c(23), "Old", 3, P, { archivedAt: 5 });
    pipeline(c(24), "Trial", 4, P, { trialAt: 5 });
    step(c(30), c(20), 0, "Build", IMPL);
    step(c(31), c(20), 1, "Check", OTHER);
    step(c(32), c(21), 0, "Build there", IMPL);
    step(c(33), c(22), 0, "Build anywhere", IMPL);
    step(c(34), c(23), 0, "Build long ago", IMPL);
    step(c(35), c(24), 0, "Build on trial", IMPL);
    step(c(36), c(20), 2, "Person", IMPL, "user");
    version(c(40), c(20), 1, [snapshotStep(c(50), c(20), "Gone build", IMPL)]);
    item(c(60), c(20), c(50), c(40));
  };

  return [
    ["a global agent copied for a project, with its tools and its steps", () => {
        world();
        agent(IMPL, "Implementer", { instructions: "\nYou implement the work.\n\nReport what you did.  ", config: JSON.stringify({ allowedTools: ["Read", 5], effort: "high", "2": [1.5e-7], "1": { b: 1, a: 2 } }) });
        agent(OTHER, "Reviewer", { role: "reviewer" });
        server(c(70), "zeta");
        server(c(71), "alpha", 5);
        server(c(72), "unattached");
        skill(c(80), "review");
        skill(c(81), "archived", 5);
        tool("agent_mcp_servers", IMPL, c(70));
        tool("agent_mcp_servers", IMPL, c(71));
        tool("agent_mcp_servers", IMPL, MISSING);
        tool("agent_skills", IMPL, c(81));
        tool("agent_skills", IMPL, c(80));
        tool("agent_skills", OTHER, c(80));
      }, [copy(), copy()]],
    ["copies whose configs grant memory differently", () => {
        project(P, "Alpha");
        agent(c(1), "Granted", { config: JSON.stringify({ allowedTools: ["memory_note"] }) });
        agent(c(2), "Qualified", { config: JSON.stringify({ allowedTools: ["mcp__eo__memory_note"], z: 1 }) });
        agent(c(3), "Not a list", { config: JSON.stringify({ allowedTools: "Read" }) });
        agent(c(4), "Null list", { config: JSON.stringify({ allowedTools: null, x: true }) });
        agent(c(5), "A list config", { config: "[1,2]", role: "reviewer", instructions: "You review the work." });
        agent(c(6), "A text config", { config: '"ab"', role: "designer", model: null, enabled: 0 });
        agent(c(7), "A null config", { config: "null", provider: "" });
      }, [copy(c(1)), copy(c(2)), copy(c(3)), copy(c(4)), copy(c(5)), copy(c(6)), copy(c(7))]],
    ["what is not copied", () => {
        project(P, "Alpha");
        agent(c(1), "Deleted", { deletedAt: 5, archivedAt: 5 });
        agent(c(2), "Archived", { archivedAt: 5, projectId: P });
        agent(c(3), "Owned", { projectId: Q });
        agent(c(4), "Assistant", { role: "system" });
        agent(c(5), "Fine");
      }, [copy(MISSING), copy(c(1)), copy(c(2)), copy(c(3)), copy(c(4)), copy(c(5), MISSING), copy(c(4), MISSING)]],
    ["the organisation's backends", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex"], publishedAt: 5, publishedBy: "ada" });
        agent(c(1), "On test");
        agent(c(2), "On nothing", { provider: "" });
        agent(c(3), "On codex", { provider: "codex" });
      }, [copy(c(1)), copy(c(2)), copy(c(3))]],
    ["an organisation that allows two, or none", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex", "claude", "other"], mcpServers: [] });
        agent(c(1), "On test");
      }, [copy(c(1)), copy(c(1), P)]],
    ["an organisation that allows none", () => {
        project(P, "Alpha");
        policy({ allowedBackends: [] });
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["policies this build reads as none", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex"], perPersonDailyBudgetCents: 1.5 });
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["policies with a list that is not one", () => {
        project(P, "Alpha");
        policy({ allowedBackends: "codex", secretNames: ["A"], mcpServers: [], publishedBy: null });
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["policies whose MCP servers do not read", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex"], mcpServers: "none" });
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["an organisation that publishes servers", () => {
        project(P, "Alpha");
        policy({
          allowedBackends: ["codex"],
          mcpServers: [
            { id: "srv-1", name: "Docs", config: { transport: "stdio", command: "docs-mcp", args: ["--quiet"] } },
            { id: "srv-2", name: "Search", description: "Finds things", envNames: ["TOKEN"], config: { transport: "http", url: " https://search.example.com/mcp ", headers: {}, auth: { kind: "none" } } },
          ],
        });
        agent(c(1), "On test");
        agent(c(2), "On codex", { provider: "codex" });
      }, [copy(c(1)), copy(c(2))]],
    ["published servers this build reads as none", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex"], mcpServers: [{ id: "srv-1", name: "Docs", config: { transport: "http", url: "not a url", headers: {}, auth: { kind: "none" } } }] });
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["published servers whose host UTS 46 decides", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex"], mcpServers: [{ id: "srv-1", name: "Docs", config: { transport: "http", url: "https://bücher.example/mcp", headers: {}, auth: { kind: "none" } } }] });
        agent(c(1), "On test");
        agent(c(2), "On codex", { provider: "codex" });
      }, [copy(c(1)), copy(c(2))]],
    ["published servers whose host UTS 46 refuses", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex"], mcpServers: [{ id: "srv-1", name: "Docs", config: { transport: "http", url: "https://a\u200db.example/mcp", headers: {}, auth: { kind: "none" } } }] });
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["a published server that is not one", () => {
        project(P, "Alpha");
        policy({ allowedBackends: ["codex"], mcpServers: [{ id: "srv-1", config: { transport: "stdio", command: "x", args: [] } }] });
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["a policy that is not an object", () => {
        project(P, "Alpha");
        policy([1]);
        agent(c(1), "On test");
      }, [copy(c(1))]],
    ["the copy refused", () => {}, [
        ["agents:customise"],
        ["agents:customise", null],
        ["agents:customise", {}],
        ["agents:customise", { agentId: 1, projectId: [] }],
        ["agents:customise", { agentId: IMPL }],
      ]],
  ];
}

/** A fixed id of `agents:customise`'s cases, `n` at its end. */
function c(n: number): string {
  return `01970000-0000-7000-8000-0000000c${String(n).padStart(4, "0")}`;
}
