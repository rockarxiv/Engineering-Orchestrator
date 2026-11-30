import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * `cliTools:save`, `cliTools:archive`, `cliTools:restore`, `agentCliTools:set` and
 * `agentCliTools:assign`, as the TypeScript backend makes them: the answer, the rows they leave
 * and the pushes they send, for apps/shell/src/ported/agents_writes.rs
 * (apps/shell/src/ported/PORTING.md, "Writes").
 *
 * The rest of the group's write channels stay with the backend; agents_writes.rs says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read or write. */
const TABLES = ["agents", "cli_tools", "agent_cli_tools"];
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
    agent(agentId: string, name: string, fields: { deletedAt?: number | null; archivedAt?: number | null } = {}): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, deleted_at, project_id, updated_at)
        VALUES (${agentId}, ${name}, ${"implementer"}, ${"test"}, ${"a-model"}, ${"Do the work."}, ${"{}"}, ${1}, ${fields.archivedAt ?? null}, ${fields.deletedAt ?? null}, ${null}, 0)`);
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
