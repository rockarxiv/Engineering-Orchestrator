#!/usr/bin/env node
// Builds rust/eo-mcp-supervisor, the wrapper that bounds a delivered stdio MCP server's life by
// the backend that started it, ported from apps/desktop/src/main/mcp/superviseStdioServer.mjs
// (EO-151, ARCHITECTURE.md §21.11).
//
//   node scripts/rust-mcp-supervisor.mjs              the host build, target/release/, which
//                                                     unpackaged EO (pnpm dev, the tests) finds
//   node scripts/rust-mcp-supervisor.mjs --dist darwin-x64,darwin-arm64
//                                                     one build per platform-arch, into dist/<platform>-<arch>/
//                                                     (the Electron build shipped these as app-resources/mcp-supervisor;
//                                                     the shell's bundle builds its own, scripts/shell-bundle.mjs)
//
// It needs cargo; with --dist it also adds the rustup targets it needs.
// `superviseStdioServerRust.test.ts` holds the build to the file it ports.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const crate = join(root, "rust", "eo-mcp-supervisor");
const binaryName = (os) => (os === "win32" ? "eo-mcp-supervisor.exe" : "eo-mcp-supervisor");

/** Node's `process.platform`-`process.arch` → the Rust target that runs there. */
const TARGETS = {
  "darwin-x64": "x86_64-apple-darwin",
  "darwin-arm64": "aarch64-apple-darwin",
  "win32-x64": "x86_64-pc-windows-msvc",
  "win32-arm64": "aarch64-pc-windows-msvc",
  "linux-x64": "x86_64-unknown-linux-gnu",
  "linux-arm64": "aarch64-unknown-linux-gnu",
};

const run = (command, args) => execFileSync(command, args, { cwd: crate, stdio: "inherit" });

const flag = process.argv.indexOf("--dist");
if (flag === -1) {
  run("cargo", ["build", "--release", "--locked"]);
} else {
  const wanted = (process.argv[flag + 1] ?? "").split(",").filter(Boolean);
  if (wanted.length === 0) throw new Error("--dist needs a list such as darwin-x64,darwin-arm64");
  for (const pair of wanted) {
    const target = TARGETS[pair];
    if (!target) throw new Error(`No Rust target for ${pair}; known: ${Object.keys(TARGETS).join(", ")}`);
    run("rustup", ["target", "add", target]);
    run("cargo", ["build", "--release", "--locked", "--target", target]);
    const os = pair.slice(0, pair.indexOf("-"));
    const into = join(crate, "dist", pair);
    mkdirSync(into, { recursive: true });
    copyFileSync(join(crate, "target", target, "release", binaryName(os)), join(into, binaryName(os)));
    console.log(`${pair}: ${join(into, binaryName(os))}`);
  }
}
