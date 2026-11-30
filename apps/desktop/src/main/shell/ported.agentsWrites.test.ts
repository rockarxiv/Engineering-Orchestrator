import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `cliTools:save`, `cliTools:archive`, `cliTools:restore`, `agentCliTools:set`,
 * `agentCliTools:assign`, `agentAttachments:set`, `skills:setEnabled`, `skills:archive` and
 * `skills:setLocked` (locking: an unlock is the backend's), as the TypeScript backend makes them:
 * the answer, the rows they leave and the pushes they send, for apps/shell/src/ported/agents_writes.rs
 * (apps/shell/src/ported/PORTING.md, "Writes").
 *
 * Recorded on a solo desktop, where no published section locks anything: the shell asks the
 * backend for the lock before it reads a payload, and apps/shell's own tests hold that order.
 * A JSON column that does not parse is not recorded either: this backend answers with what
 * `JSON.parse` said, a packaged one and the shell with `Internal error`, and apps/shell's tests
 * hold what such a write leaves.
 *
 * The rest of the group's write channels stay with the backend; agents_writes.rs says why.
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
    holdTo("ported-agents-writes.json", { cases: recorded });
  });
});
