import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/**
 * Where `rust/eo-mcp-supervisor` is — `superviseStdioServer.mjs`, the wrapper that bounds a
 * delivered MCP server's life by the backend that started it (EO-151), ported to Rust
 * (ARCHITECTURE.md §21.11) — or null when EO should run the file under Node as it always has.
 *
 * - `EO_RUST=off`, `EO_RUST_MCP=off`, `EO_RUST_MCP_SUPERVISOR=off` or `eo-mcp-supervisor` in
 *   `EO_RUST_OFF` turn it off, as the same switches turn off the other Rust ports.
 * - `EO_MCP_SUPERVISOR_BINARY` names a binary explicitly.
 * - A packaged build ships it as an extra resource, `app-resources/mcp-supervisor/`, beside the
 *   other files another process executes by path (`resources.ts`).
 * - Unpackaged, it is the release build in the source tree, found by walking up from here: this
 *   module runs from `src/main/mcp` under the tests and from `out/main` under `pnpm dev`.
 *
 * A binary that is not there is not an error: `superviseStdioServer.mjs` wraps the server, as it
 * always has. `superviseStdioServerRust.test.ts` holds the binary to that file, byte for byte and
 * exit code for exit code.
 *
 * `startMain` chooses it once (`useMcpSupervisorBinary`), and `agentMcpLaunch` in
 * `serviceConfig.ts`, the one place both adapters build a delivered stdio server from, launches
 * it in place of the file.
 */
export function rustMcpSupervisorPath(env: NodeJS.ProcessEnv = process.env, resourcesPath: string | undefined = (process as { resourcesPath?: string }).resourcesPath): string | null {
  if (env.EO_RUST === "off" || env.EO_RUST_MCP === "off" || env.EO_RUST_MCP_SUPERVISOR === "off") return null;
  if ((env.EO_RUST_OFF ?? "").split(",").map((name) => name.trim()).includes("eo-mcp-supervisor")) return null;
  // Opt-in on Windows (`EO_RUST_MCP_SUPERVISOR=on`), where the eo server no longer is: its
  // comparison has not run there — the differential test needs a POSIX process table to check a
  // tree against — and what both backends launch must not be the one place they are untested.
  if (process.platform === "win32" && env.EO_RUST_MCP_SUPERVISOR !== "on") return null;

  const binary = process.platform === "win32" ? "eo-mcp-supervisor.exe" : "eo-mcp-supervisor";
  if (env.EO_MCP_SUPERVISOR_BINARY) return existsSync(env.EO_MCP_SUPERVISOR_BINARY) ? env.EO_MCP_SUPERVISOR_BINARY : null;

  if (resourcesPath) {
    const packaged = join(resourcesPath, "app-resources", "mcp-supervisor", binary);
    if (existsSync(packaged)) return packaged;
  }

  let directory = dirname(fileURLToPath(import.meta.url));
  for (let depth = 0; depth < 8; depth++) {
    const built = join(directory, "rust", "eo-mcp-supervisor", "target", "release", binary);
    if (existsSync(built)) return built;
    const parent = dirname(directory);
    if (parent === directory) break;
    directory = parent;
  }
  return null;
}
