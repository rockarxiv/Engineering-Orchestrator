import { claude } from "./cli.js";
import type { McpStep, Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, IMPLEMENTER, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** A JSON-RPC request to EO's administrative host, with the bearer the CLI `as` was given. */
function rpc(as: string, id: number, method: string, params?: unknown, extra: Partial<McpStep> = {}): McpStep {
  return { do: "mcp", host: "admin", as, body: { jsonrpc: "2.0", id, method, ...(params === undefined ? {} : { params }) }, ...extra };
}

const INITIALIZE = { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "claude-code", version: "2.0.0" } };

/**
 * EO's administrative MCP host and its per-turn leases (rust/CORE.md W4, invariant 11): the
 * agent whose `allowedTools` holds the `eo_admin` grant (the system agent, in an installation;
 * here the implementer is given the grant) is dispatched, and its CLI is handed the server in its
 * `.mcp.json` and a bearer in `EO_ADMIN_TOKEN`. While the turn runs, that bearer opens a session
 * and calls tools (one the core answers, one the backend does); when the turn ends the lease is
 * let go and the same bearer is refused. The reviewer, which holds no grant, is handed neither,
 * and the host refuses a call that carries nothing.
 */
export const scenario: Scenario = {
  name: "mcp-admin-lease",
  description:
    "An agent holding the eo_admin grant is dispatched with a bearer for EO's administrative MCP host; it opens a session and calls tools while its turn runs, the lease ends with the turn and the bearer is refused, and the next agent, without the grant, gets no bearer and is refused.",
  liftedFrom: ["mcpHost/admin.test.ts", "mcpHost/invariants.test.ts", "agentAttachments/adminDelivery.test.ts", "supervisor/toolDirectory.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, `UPDATE agents SET config = json_set(config, '$.allowedTools', json('["mcp__eo_admin"]')) WHERE id = '${IMPLEMENTER}'`, story(ITEM, "SC-1", "Rate limiting")],
  settings: {},
  cli: {
    claude: {
      turns: [{ lines: [claude.init(), claude.text("Looking at the item."), claude.result(IMPLEMENTED)] }, { lines: [claude.init()] }],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    rpc("claude#1", 1, "initialize", INITIALIZE, { session: false }),
    rpc("claude#1", 2, "tools/list", undefined, { summary: "toolNames" }),
    rpc("claude#1", 3, "tools/call", { name: "projects_list" }),
    rpc("claude#1", 4, "tools/call", { name: "engine_status" }),
    { do: "release", cli: "claude#1", n: 1 },
    { do: "release", cli: "claude#1", n: 2 },
    { do: "advance", ms: 1000 },
    rpc("claude#1", 5, "ping"),
    rpc("claude#1", 6, "initialize", INITIALIZE, { session: false }),
    { do: "advance", ms: 30_000 },
    rpc("claude#2", 7, "initialize", INITIALIZE, { session: false }),
  ],
};
