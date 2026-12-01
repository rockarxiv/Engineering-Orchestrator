import type { McpStep, Scenario } from "./format.js";
import { deliveryProject, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude");

/** A JSON-RPC request to the external host, in its last session unless `fresh`. */
function rpc(id: number, method: string, params?: unknown, extra: Partial<McpStep> = {}): McpStep {
  return { do: "mcp", host: "external", body: { jsonrpc: "2.0", id, method, ...(params === undefined ? {} : { params }) }, ...extra };
}

const INITIALIZE = { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "scenario client", version: "1.0.0" } };

/**
 * An outside MCP client (rust/CORE.md W4): the server turned on in Settings on a port of the
 * person's choosing, a client connecting with the token, listing the tools and calling them —
 * ones whose channel the Rust core answers (`projects:list`, `items:list`, `items:update`, the
 * key resolved through `items:resolveKey`) and ones the backend still answers (`engine:status`,
 * and `comments:post`, which carries the door's stamps) — the destructive switch opening the
 * list while the client is connected, the port changed so the server rebinds and the old
 * session is gone, and the server turned off.
 */
export const scenario: Scenario = {
  name: "mcp-outside-client",
  description:
    "Settings turns EO's MCP server on; an outside client initializes, lists the tools, calls tools answered by the core and by the backend, sees the destructive switch widen the list, loses its session when the port changes, opens a new one and is turned away when the server is off.",
  liftedFrom: ["mcpHost/index.test.ts", "mcpHost/http.test.ts", "mcpHost/gate.test.ts", "mcpHost/dispatch.test.ts", "mcpHost/itemKeys.test.ts", "ipc/mcpCommands.test.ts"],
  start: START,
  seed: project.seed,
  // On a person's step, so nothing is dispatched while the client works.
  sql: [...project.sql, story(ITEM, "SC-1", "Rate limiting", "ready_to_merge")],
  settings: {},
  keyring: true,
  cli: {},
  steps: [
    { do: "start" },
    { do: "invoke", channel: "mcp:getStatus" },
    { do: "invoke", channel: "mcp:setConfig", payload: { enabled: true, port: 47319 } },
    rpc(1, "initialize", INITIALIZE),
    { do: "mcp", host: "external", body: { jsonrpc: "2.0", method: "notifications/initialized" } },
    rpc(2, "tools/list", undefined, { summary: "toolNames" }),
    rpc(3, "tools/call", { name: "projects_list" }),
    rpc(4, "tools/call", { name: "tickets_list", arguments: { fields: ["key", "title"] } }),
    rpc(5, "tools/call", { name: "engine_status" }),
    rpc(6, "tools/call", { name: "item_update", arguments: { itemId: "SC-1", title: "Rate limiting, per client" } }),
    rpc(7, "tools/call", { name: "comment_post", arguments: { ticketId: "SC-1", body: "Asked from outside." } }),
    rpc(8, "tools/call", { name: "ticket_delete", arguments: { ticketId: "SC-1" } }),
    { do: "invoke", channel: "mcp:setConfig", payload: { dangerousOperations: true } },
    rpc(9, "tools/list", undefined, { summary: "toolNames" }),
    { do: "invoke", channel: "mcp:setConfig", payload: { dangerousOperations: false, port: 47320 } },
    rpc(10, "ping"),
    rpc(11, "initialize", INITIALIZE, { session: false }),
    rpc(12, "ping"),
    { do: "invoke", channel: "mcp:setConfig", payload: { enabled: false } },
    { do: "invoke", channel: "mcp:getStatus" },
  ],
};
