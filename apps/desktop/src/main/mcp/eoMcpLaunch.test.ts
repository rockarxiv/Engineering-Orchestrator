import { afterEach, describe, expect, it } from "vitest";
import { eoMcpLaunch, eoMcpStdioConfig, useEoMcpServerBinary, type EoMcpServiceConfig } from "./serviceConfig.js";

/**
 * How both backends launch EO's MCP service (invariant 12): one function, `eoMcpLaunch`, which
 * runs the Rust binary `startMain` chose, or the Node file when it chose none.
 */
const config: EoMcpServiceConfig = {
  serverPath: "/eo/mcp/eoServer.mjs",
  dbPath: "/eo/eo.db",
  enableCommentTool: true,
  enableMemoryNote: true,
  writeBridge: { url: "http://127.0.0.1:1/write", token: "t" },
} as EoMcpServiceConfig;

afterEach(() => useEoMcpServerBinary(null));

describe("eoMcpLaunch", () => {
  it("runs the Node file when no binary was chosen, exactly as eoMcpStdioConfig says", () => {
    expect(eoMcpLaunch(config)).toEqual(eoMcpStdioConfig(config));
  });

  it("runs the chosen binary with the same EO_MCP_ variables and nothing that makes Electron run as Node", () => {
    useEoMcpServerBinary("/eo/bin/eo-mcp-server");
    const node = eoMcpStdioConfig(config);
    const launched = eoMcpLaunch(config);
    expect(launched.command).toBe("/eo/bin/eo-mcp-server");
    expect(launched.args).toEqual([]);
    const { ELECTRON_RUN_AS_NODE: _electron, ...rest } = node.env;
    expect(_electron).toBe("1");
    expect(launched.env).toEqual(rest);
  });
});
