import { afterEach, describe, expect, it } from "vitest";
import { agentMcpLaunch, eoMcpLaunch, useEoMcpServerBinary, useMcpSupervisorBinary } from "../mcp/serviceConfig.js";
import { asNodeLaunchArgv, asNodeLaunchText, type BinaryLaunches } from "../testing/nodeLaunches.js";

/**
 * `nodeLaunches.ts` undoes the binaries' swap and nothing else: held here to the swap itself
 * (`eoMcpLaunch`, `agentMcpLaunch`), as Claude's `--mcp-config` and Codex's `-c` pairs carry it.
 */
const launches: BinaryLaunches = {
  node: process.execPath,
  eoServer: { binary: "/repo/rust/eo-mcp-server/target/release/eo-mcp-server", script: "/repo/apps/desktop/src/main/mcp/eoServer.mjs" },
  supervisor: { binary: "/repo/rust/eo-mcp-supervisor/target/release/eo-mcp-supervisor", script: "/repo/apps/desktop/src/main/mcp/superviseStdioServer.mjs" },
};

/** What each adapter delivers: the index's server behind the supervisor, then EO's own. */
function servers(): Record<string, { command: string; args: readonly string[]; env?: Record<string, string> }> {
  return {
    repo: agentMcpLaunch({ command: process.execPath, args: [launches.supervisor.script, "/cache/codewiki", "serve", "--mcp"], env: { ELECTRON_RUN_AS_NODE: "1" } }),
    eo: eoMcpLaunch({ serverPath: launches.eoServer.script, dbPath: "/data/eo.db", enableCommentTool: true }),
  };
}

/** Claude's `--mcp-config`, as the provider host writes it. */
const claudeConfig = (delivered: ReturnType<typeof servers>): string =>
  JSON.stringify({ mcpServers: Object.fromEntries(Object.entries(delivered).map(([name, launch]) => [name, { type: "stdio", ...launch, alwaysLoad: true }])) });

/** Codex's `-c` pairs, as the provider host flattens them (`codex/translate.rs`, `toml_value`). */
function codexArgv(delivered: ReturnType<typeof servers>): string[] {
  const value = (entry: unknown): string => (Array.isArray(entry) ? `[${entry.map(value).join(", ")}]` : JSON.stringify(entry));
  const pairs: string[] = [];
  for (const [name, launch] of Object.entries(delivered)) {
    pairs.push(`mcp_servers.${name}.command=${value(launch.command)}`, `mcp_servers.${name}.args=${value(launch.args)}`);
    for (const [key, entry] of Object.entries(launch.env ?? {})) pairs.push(`mcp_servers.${name}.env.${key}=${value(entry)}`);
  }
  return ["app-server", "--stdio", ...pairs.flatMap((pair) => ["-c", pair])];
}

afterEach(() => {
  useEoMcpServerBinary(null);
  useMcpSupervisorBinary(null, launches.supervisor.script);
});

describe("a Node-free launch's servers read as the Node launch's", () => {
  it("undoes the swap both adapters make, for Claude's --mcp-config and Codex's -c pairs", () => {
    const node = servers();
    useEoMcpServerBinary(launches.eoServer.binary);
    useMcpSupervisorBinary(launches.supervisor.binary, launches.supervisor.script);
    const binary = servers();
    expect(binary.eo?.command).toBe(launches.eoServer.binary);
    expect(binary.repo?.command).toBe(launches.supervisor.binary);

    expect(claudeConfig(binary)).not.toBe(claudeConfig(node));
    expect(asNodeLaunchText(claudeConfig(binary), launches)).toBe(claudeConfig(node));
    expect(codexArgv(binary)).not.toEqual(codexArgv(node));
    expect(asNodeLaunchArgv(codexArgv(binary), launches)).toEqual(codexArgv(node));
  });

  it("leaves a launch that is not the swap's as it is, so it still differs from the recording", () => {
    useEoMcpServerBinary(launches.eoServer.binary);
    const config = claudeConfig(servers()).replace('"args":[]', '"args":["--extra"]');
    expect(asNodeLaunchText(config, launches)).toBe(config);
    const argv = ["-c", `mcp_servers.other.command=${JSON.stringify("/usr/bin/other")}`, "-c", "mcp_servers.other.args=[]"];
    expect(asNodeLaunchArgv(argv, launches)).toEqual(argv);
  });
});
