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
// (apps/desktop/electron-builder.yml, `extraResources`), which is where `eo_core::resources` and
// the TypeScript's `resources.ts` read it from:
//
//   migrations/ prompts/ gallery/                  read at runtime (tauri.bundle.conf.json)
//   modules/moduleHost.mjs, mcp/eoServer.mjs        the module host, and what it imports
//   mcp/superviseStdioServer.mjs                    the fallback where eo-mcp-supervisor is off
//   providers/codexSearchHookCommand.mjs            the backend's, until the shell stops starting one
//   node/node                                       the Node beside the app (rust/CORE.md §6,
//                                                   decision 2): it runs moduleHost.mjs, nothing else
//   provider-host/eo-provider-host                  staged here, release builds for this machine
//   codex-hook/eo-codex-hook
//   mcp-server/eo-mcp-server
//   mcp-supervisor/eo-mcp-supervisor
//
// **Which Node.** How the bundled Node is fetched and pinned is not decided yet (rust/W8.md N1
// names the bundled Node, not its source), so this script does not fetch one: EO_BUNDLE_NODE names
// the `node` binary to ship, and the script refuses without it. It must satisfy package.json's
// `engines.node`, which the script checks by running it (so it must be built for this machine).
//
// It needs cargo and the tauri CLI (`cargo tauri`). The renderer is embedded from
// apps/desktop/out/renderer, which `pnpm --filter @eo/desktop build` makes.
import { execFileSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const shell = join(root, "apps", "shell");
const staging = join(shell, "target", "bundle-resources", "app-resources");
const windows = process.platform === "win32";
const exe = (name) => (windows ? `${name}.exe` : name);

const run = (command, args, cwd) => execFileSync(command, args, { cwd, stdio: "inherit" });

/** `engines.node`'s lower bound (">=22.15"), held against the Node about to be shipped. */
function checkNode(node) {
  const wanted = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).engines?.node ?? "";
  const floor = /^>=\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?$/.exec(wanted.trim());
  const version = execFileSync(node, ["--version"], { encoding: "utf8" }).trim();
  const have = /^v(\d+)\.(\d+)\.(\d+)/.exec(version);
  if (!floor || !have) throw new Error(`cannot compare ${node}'s ${version} with engines.node "${wanted}"`);
  const [a, b] = [floor.slice(1).map((part) => Number(part ?? 0)), have.slice(1).map(Number)];
  const below = a[0] > b[0] || (a[0] === b[0] && (a[1] > b[1] || (a[1] === b[1] && a[2] > b[2])));
  if (below) throw new Error(`${node} is ${version}; package.json asks for node ${wanted}`);
  return version;
}

const node = process.env.EO_BUNDLE_NODE;
if (!node || !existsSync(node)) {
  console.error(
    "shell-bundle: set EO_BUNDLE_NODE to the node binary to ship beside the app. How the bundled Node " +
      "is fetched and pinned is not decided (rust/W8.md N1), so this script does not choose one.",
  );
  process.exit(2);
}
const nodeVersion = checkNode(node);

// The native programs, release builds for this machine, each in its own workspace.
const crates = [
  ["eo-provider-host", ["eo-provider-host", "eo-codex-hook"]],
  ["eo-mcp-server", ["eo-mcp-server"]],
  ["eo-mcp-supervisor", ["eo-mcp-supervisor"]],
];
for (const [crate] of crates) run("cargo", ["build", "--release", "--locked"], join(root, "rust", crate));

rmSync(staging, { recursive: true, force: true });
const place = (from, directory, name) => {
  const into = join(staging, directory);
  mkdirSync(into, { recursive: true });
  copyFileSync(from, join(into, name));
  if (!windows) chmodSync(join(into, name), 0o755);
  console.log(`shell-bundle: ${join("app-resources", directory, name)}`);
};
place(node, "node", exe("node"));
const directoryOf = { "eo-provider-host": "provider-host", "eo-codex-hook": "codex-hook", "eo-mcp-server": "mcp-server", "eo-mcp-supervisor": "mcp-supervisor" };
for (const [crate, binaries] of crates) {
  for (const binary of binaries) place(join(root, "rust", crate, "target", "release", exe(binary)), directoryOf[binary], exe(binary));
}
console.log(`shell-bundle: node ${nodeVersion}`);

run("cargo", ["tauri", "build", "--config", "tauri.bundle.conf.json", ...process.argv.slice(2)], shell);
