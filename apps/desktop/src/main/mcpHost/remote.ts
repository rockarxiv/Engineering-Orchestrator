import type { CallToolResult } from "@modelcontextprotocol/sdk/types.js";
import type { IpcChannel, IpcResult, PathsFrom } from "@eo/core";
import type { Db } from "../db/client.js";
import { dispatchIpc } from "../ipc/registry.js";
import { recordToolCall } from "./aliasUse.js";
import type { AdminMcpEndpoint, AdminMcpLease } from "./admin.js";
import type { Dispatch } from "./catalog.js";
import type { McpAudience } from "./gate.js";
import { answerToolCall } from "./server.js";
import { newToken } from "./token.js";

/**
 * This process's half of EO's MCP hosts while the Rust core runs them (rust/CORE.md W4,
 * rust/eo-core/src/core/mcp).
 *
 * The core holds the sockets, the sessions, the gate's switch and the admin host's leases, and
 * answers what a client reads before a tool runs. A tool call it hands here, as the shell's
 * `ask mcpTool`, with what only it knows: which listener the call arrived on, what the client
 * called itself, whether the destructive tools are on, which system agent the turn is and where
 * it may name files from. It is answered by the same `answerToolCall` this directory's own host
 * calls, so every tool's arguments, refusals and answers are the TypeScript's, and put through
 * the SDK's `CallToolResultSchema` as the SDK's `Server` puts them, so what the core sends is what
 * the SDK would have sent.
 *
 * Every channel a tool reaches goes back through the core's router (`core.mcp.dispatch`): one
 * ported to Rust is answered there, as a window's call would be; the core answers `null` for the
 * rest, and this process's registry answers them.
 */
export interface RemoteToolOptions {
  db: Db;
  /** `platform.callCore`. */
  callCore: (method: string, args: unknown) => Promise<unknown>;
  /** The admin host's, as `createAdminMcpHost` is handed them (EO-356, EO-501). */
  refuseCall?: (tool: string, args: unknown) => string | null;
  observeCall?: (tool: string, args: unknown, data: unknown) => void;
}

interface ToolAsk {
  audience: McpAudience;
  client: string | null;
  name: string;
  arguments?: unknown;
  dangerousOperations: boolean;
  actingAgentId: string | null;
  pathsFrom: PathsFrom;
}

function isToolAsk(value: unknown): value is ToolAsk {
  if (value === null || typeof value !== "object") return false;
  const ask = value as Record<string, unknown>;
  return (ask["audience"] === "admin" || ask["audience"] === "external") && typeof ask["name"] === "string";
}

/** The answer to `ask mcpTool`: one `tools/call`, run as the backend's host would run it. */
export function remoteToolAnswer(options: RemoteToolOptions): (args: unknown) => Promise<CallToolResult> {
  const through: Dispatch = async (channel, payload) => {
    const answered = await options.callCore("core.mcp.dispatch", { channel, payload });
    if (answered === null || answered === undefined) return dispatchIpc(channel as IpcChannel, payload);
    return answered as IpcResult<unknown>;
  };
  return async (args) => {
    if (!isToolAsk(args)) throw new Error("The MCP host asked for a tool call this process could not read.");
    // `server.ts`'s `CallToolRequestSchema` handler: written down first, never failing the call (KAN-178).
    if (args.audience === "external" && args.client !== null) {
      try {
        recordToolCall(options.db, args.client, args.name);
      } catch {
        // See server.ts.
      }
    }
    const admin = args.audience === "admin";
    const result = await answerToolCall(
      { name: args.name, ...(args.arguments === undefined ? {} : { arguments: args.arguments }) },
      args.audience,
      args.dangerousOperations,
      admin ? options.refuseCall : undefined,
      admin ? options.observeCall : undefined,
      args.actingAgentId,
      args.pathsFrom,
      through,
    );
    const { CallToolResultSchema } = await import("@modelcontextprotocol/sdk/types.js");
    return CallToolResultSchema.parse(result);
  };
}

/**
 * The answer to `ask mcpDispatch` (rust/W8.md M1c): one channel a tool the core runs reaches, with
 * the stamps its host put on it, where the core's router does not answer it.
 *
 * The core runs the tools itself now, and a channel still in this process is forwarded to it as a
 * window's call — but a window's call has its stamps taken off (`withActingAgent(…, undefined)`),
 * and an agent's press must never be recorded as the person's (invariant 11). So a stamped call
 * comes here instead, and the registry is handed it exactly as `dispatchAs` hands it on.
 */
export function remoteDispatchAnswer(): (args: unknown) => Promise<IpcResult<unknown>> {
  return async (args) => {
    if (args === null || typeof args !== "object" || typeof (args as Record<string, unknown>)["channel"] !== "string") {
      throw new Error("The MCP host asked for a channel this process could not read.");
    }
    const { channel, payload } = args as { channel: string; payload?: unknown };
    return dispatchIpc(channel as IpcChannel, payload);
  };
}

/**
 * The admin host's endpoint while the core runs it: its URL once `core.mcp.adminEndpoint` has
 * answered, and a lease per turn.
 *
 * A lease is made where `adminDispatchFor` asks for one, after the grant is checked there
 * (invariant 11), and both backends ask for it synchronously, so the bearer is drawn here, as
 * `newToken()` draws one, and the core is told before the CLI that will present it is spawned
 * (`core.mcp.adminLease`). The core answers a bearer only while a lease names it, and only a
 * lease made this way does. Letting it go (`core.mcp.adminRelease`) closes the sessions it opened.
 */
export interface RemoteAdminHost {
  /** Asks the core to bind its admin listener, once; resolves with why it did not, or null. */
  start: () => Promise<string | null>;
  endpoint: () => AdminMcpEndpoint | null;
}

export function remoteAdminHost(callCore: (method: string, args: unknown) => Promise<unknown>): RemoteAdminHost {
  let url: string | null = null;
  let started: Promise<string | null> | null = null;
  const tell = (method: string, args: unknown): void => {
    callCore(method, args).catch((error: unknown) => console.warn(`[eo] the Rust core's MCP host did not take ${method}:`, error));
  };
  const lease = (agentId?: string, directory?: string | null): AdminMcpLease => {
    const token = newToken();
    tell("core.mcp.adminLease", { token, ...(agentId === undefined ? {} : { agentId }), ...(directory === undefined ? {} : { directory }) });
    let released = false;
    return {
      token,
      release: () => {
        if (released) return;
        released = true;
        tell("core.mcp.adminRelease", { token });
      },
    };
  };
  return {
    start: () => {
      started ??= callCore("core.mcp.adminEndpoint", {}).then((answer) => {
        const endpoint = (answer ?? {}) as { url?: unknown; problem?: unknown };
        url = typeof endpoint.url === "string" ? endpoint.url : null;
        return typeof endpoint.problem === "string" ? endpoint.problem : url === null ? "the Rust core did not say where it is listening" : null;
      });
      return started;
    },
    endpoint: () => (url === null ? null : { url, lease }),
  };
}
