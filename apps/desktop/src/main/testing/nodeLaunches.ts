/**
 * What an agent was handed in a launch with no Node, read as a launch with Node hands it
 * (rust/W8.md L1b), so `rust` is held to the same recording as every other configuration.
 *
 * A Node-free launch names `eo-mcp-server` and `eo-mcp-supervisor` where their builds exist, in
 * place of `node eoServer.mjs` and `node superviseStdioServer.mjs`: the swap both adapters'
 * `agentMcpLaunch` and `eoMcpLaunch` make (`mcp/serviceConfig.ts`, and the provider host's
 * `claude/options.rs` and `codex/options.rs`). The binary reads the same `EO_MCP_*` variables, so
 * the `eo` server's environment is the Node launch's less `ELECTRON_RUN_AS_NODE`; the
 * supervisor's keeps it, and the provider's own command line follows the binary as it followed
 * the script. This undoes exactly that swap and nothing else, for Claude's `--mcp-config` and
 * for Codex's `-c mcp_servers.<name>.*` pairs, so a launch that handed an agent anything more,
 * less or different than the Node launch would (invariant 11) still differs from the recording.
 */
export interface BinaryLaunches {
  /** The Node the launch with Node runs both scripts on (`process.execPath`). */
  node: string;
  /** `eo-mcp-server`, and the `eoServer.mjs` it stands in for. */
  eoServer: { binary: string; script: string };
  /** `eo-mcp-supervisor`, and the `superviseStdioServer.mjs` it stands in for. */
  supervisor: { binary: string; script: string };
}

const quoted = (text: string): string => JSON.stringify(text);

/**
 * A string holding a JSON server map (Claude's `--mcp-config`), each launch of a binary read as
 * the Node launch it stands in for.
 */
export function asNodeLaunchText(text: string, launches: BinaryLaunches): string {
  const node = quoted(launches.node);
  const eo = `"command":${quoted(launches.eoServer.binary)},"args":[],"env":{`;
  const eoScript = quoted(launches.eoServer.script);
  const supervisor = `"command":${quoted(launches.supervisor.binary)},"args":[`;
  const supervisorScript = quoted(launches.supervisor.script);
  return text
    .split(`${eo}}`)
    .join(`"command":${node},"args":[${eoScript}],"env":{"ELECTRON_RUN_AS_NODE":"1"}`)
    .split(eo)
    .join(`"command":${node},"args":[${eoScript}],"env":{"ELECTRON_RUN_AS_NODE":"1",`)
    .split(`${supervisor}]`)
    .join(`"command":${node},"args":[${supervisorScript}]`)
    .split(supervisor)
    .join(`"command":${node},"args":[${supervisorScript},`);
}

const COMMAND = /^mcp_servers\.([^.=]+)\.command=(.*)$/;
const ARGS = /^mcp_servers\.([^.=]+)\.args=\[(.*)$/;

/**
 * A command line holding Codex's `-c mcp_servers.<name>.*` pairs, each launch of a binary read as
 * the Node launch it stands in for: the command, the script first in the arguments, and, for the
 * `eo` server, `ELECTRON_RUN_AS_NODE` where the Node launch's environment starts with it.
 */
export function asNodeLaunchArgv(argv: readonly string[], launches: BinaryLaunches): string[] {
  const scripts = new Map<string, string>();
  const eoServers = new Set<string>();
  const out: string[] = [];
  for (const entry of argv) {
    const command = COMMAND.exec(entry);
    if (command !== null) {
      const [, name = "", value = ""] = command;
      if (value === quoted(launches.eoServer.binary)) {
        scripts.set(name, launches.eoServer.script);
        eoServers.add(name);
        out.push(`mcp_servers.${name}.command=${quoted(launches.node)}`);
        continue;
      }
      if (value === quoted(launches.supervisor.binary)) {
        scripts.set(name, launches.supervisor.script);
        out.push(`mcp_servers.${name}.command=${quoted(launches.node)}`);
        continue;
      }
    }
    const args = ARGS.exec(entry);
    const script = args === null ? undefined : scripts.get(args[1] ?? "");
    if (args !== null && script !== undefined) {
      const [, name = "", rest = ""] = args;
      out.push(`mcp_servers.${name}.args=[${quoted(script)}${rest === "]" ? "]" : `, ${rest}`}`);
      if (eoServers.has(name)) out.push("-c", `mcp_servers.${name}.env.ELECTRON_RUN_AS_NODE="1"`);
      continue;
    }
    out.push(entry);
  }
  return out;
}
