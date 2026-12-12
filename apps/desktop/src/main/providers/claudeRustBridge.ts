import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/**
 * Where `rust/eo-claude-bridge` is, the process that answers the Claude Agent SDK's `query()`
 * on the Rust SDK (`claudeRustSdk.ts`, ARCHITECTURE.md §21.11), or null when EO should use the
 * TypeScript SDK instead.
 *
 * - `EO_RUST=off`, `EO_RUST_SDK=off` or `claude-sdk` in `EO_RUST_OFF` turn it off, as the same
 *   switches turn off the WebAssembly ports.
 * - On Windows it is off unless `EO_RUST_SDK=on`: `claudeRustSdk.test.ts`, which holds the
 *   bridge to the TypeScript SDK, starts its fake CLI through a POSIX shell and so has not run
 *   there, and Windows is where EO's process containment differs most (EO-494, EO-502).
 * - `EO_CLAUDE_BRIDGE` names a binary explicitly.
 * - A packaged build ships it as an extra resource, `app-resources/claude-bridge/`, beside the
 *   other files another process executes by path (`resources.ts`).
 * - Unpackaged, it is the release build in the source tree, found by walking up from here: this
 *   module runs from `src/main/providers` under the tests and from `out/main` under `pnpm dev`.
 *
 * A bridge that is not there is not an error: the TypeScript SDK answers, as it always has.
 */
export function rustClaudeBridgePath(env: NodeJS.ProcessEnv = process.env, resourcesPath: string | undefined = (process as { resourcesPath?: string }).resourcesPath): string | null {
  if (env.EO_RUST === "off" || env.EO_RUST_SDK === "off") return null;
  if ((env.EO_RUST_OFF ?? "").split(",").map((name) => name.trim()).includes("claude-sdk")) return null;
  if (process.platform === "win32" && env.EO_RUST_SDK !== "on") return null;

  const binary = process.platform === "win32" ? "eo-claude-bridge.exe" : "eo-claude-bridge";
  if (env.EO_CLAUDE_BRIDGE) return existsSync(env.EO_CLAUDE_BRIDGE) ? env.EO_CLAUDE_BRIDGE : null;

  if (resourcesPath) {
    const packaged = join(resourcesPath, "app-resources", "claude-bridge", binary);
    if (existsSync(packaged)) return packaged;
  }

  let directory = dirname(fileURLToPath(import.meta.url));
  for (let depth = 0; depth < 8; depth++) {
    const built = join(directory, "rust", "eo-claude-bridge", "target", "release", binary);
    if (existsSync(built)) return built;
    const parent = dirname(directory);
    if (parent === directory) break;
    directory = parent;
  }
  return null;
}
