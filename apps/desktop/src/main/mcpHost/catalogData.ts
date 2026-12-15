import { ADMIN_MCP_SERVER_NAME } from "@eo/core";
import { TOOLS } from "./catalog.js";
import { GUIDES } from "./guides.js";
import { MCP_SERVER_NAME, SERVER_INSTRUCTIONS } from "./server.js";

/**
 * What a client of EO's MCP hosts reads before a tool runs, as data (rust/CORE.md W4).
 *
 * The Rust core's MCP host (rust/eo-core/src/core/mcp) serves `initialize`, `tools/list`,
 * `prompts/list` and `prompts/get` itself, and what it serves has to be exactly what this
 * directory serves: a client sees every byte of a tool's description and its JSON schema, and a
 * model reads them. So it does not rebuild them. It reads this, written out as
 * `rust/eo-core/src/core/mcp/catalog.json` and held to it by `catalogData.test.ts`: every entry
 * `tools/list` can answer with, in `TOOLS`' order, with the three facts the gate and the two
 * audiences decide on (`kind`, `adminOnly`, `personOnly`, `externalOnly`); every guide; the
 * instructions; and the two names the hosts call themselves.
 *
 * And, for the tools the core runs itself (rust/W8.md M1b, `core/mcp/tools.rs`), the two facts of
 * a tool its host reads beside the schema: the list a read tool's answer is narrowed and cut on
 * (`list`), and the channels it may reach (`channels`). Every other call is still answered by
 * `answerToolCall` (server.ts), which the core asks the backend to run (`mcpHost/remote.ts`).
 */
export interface McpCatalogData {
  names: { external: string; admin: string };
  instructions: string;
  tools: {
    /** The entry exactly as `tools/list` answers it. */
    listed: { name: string; description: string; inputSchema: unknown; annotations: Record<string, unknown> };
    kind: string;
    adminOnly: boolean;
    personOnly: boolean;
    externalOnly: boolean;
    /** `ToolSpec.list`, or null. */
    list: string | null;
    /** `ToolSpec.channels`, `items:resolveKey` included where the tool takes an item's id. */
    channels: readonly string[];
  }[];
  guides: { name: string; title: string; description: string; body: string }[];
}

export function mcpCatalogData(): McpCatalogData {
  return {
    names: { external: MCP_SERVER_NAME, admin: ADMIN_MCP_SERVER_NAME },
    instructions: SERVER_INSTRUCTIONS,
    tools: TOOLS.map((tool) => ({
      // Built as `server.ts`'s `ListToolsRequestSchema` handler builds it, field for field.
      listed: { name: tool.name, description: tool.description, inputSchema: tool.inputSchema, annotations: { title: tool.name, ...tool.annotations } },
      kind: tool.kind,
      adminOnly: tool.adminOnly === true,
      personOnly: tool.personOnly === true,
      externalOnly: tool.externalOnly === true,
      list: tool.list ?? null,
      channels: tool.channels,
    })),
    guides: GUIDES.map((guide) => ({ name: guide.name, title: guide.title, description: guide.description, body: guide.body })),
  };
}

/** The file's text: what `catalogData.test.ts` compares and `EO_UPDATE_MCP_CATALOG=1` writes. */
export function mcpCatalogText(): string {
  return `${JSON.stringify(mcpCatalogData(), null, 2)}\n`;
}
