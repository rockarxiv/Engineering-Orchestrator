import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/**
 * Where `rust/eo-mcp-server` is — `eoServer.mjs`, EO's `eo` MCP service, ported to Rust
 * (ARCHITECTURE.md §21.11) — or null when EO should launch `eoServer.mjs` as it always has.
 *
 * - `EO_RUST=off`, `EO_RUST_MCP=off` or `eo-mcp-server` in `EO_RUST_OFF` turn it off, as the
 *   same switches turn off the WebAssembly ports and the Claude bridge.
 * - `EO_MCP_SERVER_BINARY` names a binary explicitly.
 * - A packaged build ships it as an extra resource, `app-resources/mcp-server/`, beside the other
 *   files another process executes by path (`resources.ts`).
 * - Unpackaged, it is the release build in the source tree, found by walking up from here: this
 *   module runs from `src/main/mcp` under the tests and from `out/main` under `pnpm dev`.
 *
 * A binary that is not there is not an error: `eoServer.mjs` answers, as it always has.
 * `eoServerRust.test.ts` holds the binary to that file, message for message and request for
 * request.
 *
 * `startMain` chooses it once (`useEoMcpServerBinary`), and `eoMcpLaunch` in `serviceConfig.ts`,
 * the one place both adapters build their `eo` server from, launches it in place of the file.
 */
export function rustMcpServerPath(env: NodeJS.ProcessEnv = process.env, resourcesPath: string | undefined = (process as { resourcesPath?: string }).resourcesPath): string | null {
  if (env.EO_RUST === "off" || env.EO_RUST_MCP === "off") return null;
  if ((env.EO_RUST_OFF ?? "").split(",").map((name) => name.trim()).includes("eo-mcp-server")) return null;
  // Opt-in on Windows (`EO_RUST_MCP=on`), as the Claude bridge is: its comparison has not run
  // there yet, and a server both backends launch must not be the one place they are untested.
  if (process.platform === "win32" && env.EO_RUST_MCP !== "on") return null;

  const binary = process.platform === "win32" ? "eo-mcp-server.exe" : "eo-mcp-server";
  if (env.EO_MCP_SERVER_BINARY) return existsSync(env.EO_MCP_SERVER_BINARY) ? env.EO_MCP_SERVER_BINARY : null;

  if (resourcesPath) {
    const packaged = join(resourcesPath, "app-resources", "mcp-server", binary);
    if (existsSync(packaged)) return packaged;
  }

  let directory = dirname(fileURLToPath(import.meta.url));
  for (let depth = 0; depth < 8; depth++) {
    const built = join(directory, "rust", "eo-mcp-server", "target", "release", binary);
    if (existsSync(built)) return built;
    const parent = dirname(directory);
    if (parent === directory) break;
    directory = parent;
  }
  return null;
}
