#!/usr/bin/env node
// Packages the Tauri shell (apps/shell) with what the core reads and starts at runtime (rust/W8.md
// N1): `cargo tauri build` over apps/shell/tauri.bundle.conf.json, after staging the native
// programs that config ships from apps/shell/target/bundle-resources/.
//
//   node scripts/shell-bundle.mjs                       a release bundle of every kind for this OS
//   node scripts/shell-bundle.mjs --debug --bundles deb  anything after the script's name goes to
//                                                       `cargo tauri build` as it is
//
// The bundle's resource directory holds `app-resources/`, laid out as the Electron build's
// `extraResources` were (until rust/W8.md L2), which is where `eo_core::resources` and the
// TypeScript's `resources.ts` read it from:
//
//   migrations/ prompts/ gallery/                  read at runtime (tauri.bundle.conf.json)
//   modules/moduleHost.mjs, mcp/eoServer.mjs        the module host, and what it imports
//   mcp/superviseStdioServer.mjs                    the fallback where eo-mcp-supervisor is off
//   providers/codexSearchHookCommand.mjs            the backend's, until the shell stops starting one
//   node/node, node/LICENSE                         the Node beside the app (rust/CORE.md §6,
//                                                   decision 2): it runs moduleHost.mjs, nothing else
//   provider-host/eo-provider-host                  staged here, release builds for this machine
//   codex-hook/eo-codex-hook
//   mcp-server/eo-mcp-server
//   mcp-supervisor/eo-mcp-supervisor
//
// **Which Node.** The official nodejs.org release that scripts/bundled-node.json pins, fetched and
// held to its published SHA-256 by scripts/bundled-node.mjs, with Node's LICENSE beside it as
// `node/LICENSE`. EO_BUNDLE_NODE names another `node` binary instead (no LICENSE is staged then);
// either way it must satisfy package.json's `engines.node`, which is checked by running it, so it
// must be built for this machine.
//
// It needs cargo, the tauri CLI (`cargo tauri`), and curl and tar for the Node. The renderer is
// embedded from apps/desktop/out/renderer, which `pnpm --filter @eo/desktop build` makes.
import { execFileSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { bundledNode, checkNode } from "./bundled-node.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const shell = join(root, "apps", "shell");
const staging = join(shell, "target", "bundle-resources", "app-resources");
const windows = process.platform === "win32";
const exe = (name) => (windows ? `${name}.exe` : name);

const run = (command, args, cwd) => execFileSync(command, args, { cwd, stdio: "inherit" });

const override = process.env.EO_BUNDLE_NODE;
if (override !== undefined && !existsSync(override)) {
  console.error(`shell-bundle: EO_BUNDLE_NODE names ${override}, which does not exist`);
  process.exit(2);
}
const bundled = override === undefined ? bundledNode() : { node: override, license: undefined, version: checkNode(override) };

// The native programs, release builds for this machine, each in its own workspace.
const crates = [
  ["eo-provider-host", ["eo-provider-host", "eo-codex-hook"]],
  ["eo-mcp-server", ["eo-mcp-server"]],
  ["eo-mcp-supervisor", ["eo-mcp-supervisor"]],
];
for (const [crate] of crates) run("cargo", ["build", "--release", "--locked"], join(root, "rust", crate));

rmSync(staging, { recursive: true, force: true });
const place = (from, directory, name, executable = true) => {
  const into = join(staging, directory);
  mkdirSync(into, { recursive: true });
  copyFileSync(from, join(into, name));
  if (executable && !windows) chmodSync(join(into, name), 0o755);
  console.log(`shell-bundle: ${join("app-resources", directory, name)}`);
};
place(bundled.node, "node", exe("node"));
if (bundled.license) place(bundled.license, "node", "LICENSE", false);
const directoryOf = { "eo-provider-host": "provider-host", "eo-codex-hook": "codex-hook", "eo-mcp-server": "mcp-server", "eo-mcp-supervisor": "mcp-supervisor" };
for (const [crate, binaries] of crates) {
  for (const binary of binaries) place(join(root, "rust", crate, "target", "release", exe(binary)), directoryOf[binary], exe(binary));
}
console.log(`shell-bundle: node ${bundled.version}${override === undefined ? " (nodejs.org, pinned)" : ` (EO_BUNDLE_NODE)`}`);

run("cargo", ["tauri", "build", "--config", "tauri.bundle.conf.json", ...process.argv.slice(2)], shell);
