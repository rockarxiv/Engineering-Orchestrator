#!/usr/bin/env node
// Builds rust/eo-mcp-supervisor, the wrapper that bounds a delivered stdio MCP server's life by
// the backend that started it, ported from apps/desktop/src/main/mcp/superviseStdioServer.mjs
// (EO-151, ARCHITECTURE.md §21.11).
//
//   node scripts/rust-mcp-supervisor.mjs              the host build, target/release/, which
//                                                     unpackaged EO (pnpm dev, the tests) finds
//   node scripts/rust-mcp-supervisor.mjs --dist mac:x64,mac:arm64
//                                                     one build per electron-builder os:arch, into
//                                                     dist/<os>-<arch>/, for app-resources/mcp-supervisor
//
// It needs cargo; with --dist it also adds the rustup targets it needs.
// `superviseStdioServerRust.test.ts` holds the build to the file it ports.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const crate = join(root, "rust", "eo-mcp-supervisor");
const binaryName = (os) => (os === "win" ? "eo-mcp-supervisor.exe" : "eo-mcp-supervisor");

/** electron-builder's `${os}` and `${arch}` → the Rust target that runs there. */
const TARGETS = {
  "mac:x64": "x86_64-apple-darwin",
  "mac:arm64": "aarch64-apple-darwin",
  "win:x64": "x86_64-pc-windows-msvc",
  "win:arm64": "aarch64-pc-windows-msvc",
  "linux:x64": "x86_64-unknown-linux-gnu",
  "linux:arm64": "aarch64-unknown-linux-gnu",
};

const run = (command, args) => execFileSync(command, args, { cwd: crate, stdio: "inherit" });

const flag = process.argv.indexOf("--dist");
if (flag === -1) {
  run("cargo", ["build", "--release", "--locked"]);
} else {
  const wanted = (process.argv[flag + 1] ?? "").split(",").filter(Boolean);
  if (wanted.length === 0) throw new Error("--dist needs a list such as mac:x64,mac:arm64");
  for (const pair of wanted) {
    const target = TARGETS[pair];
    if (!target) throw new Error(`No Rust target for ${pair}; known: ${Object.keys(TARGETS).join(", ")}`);
    run("rustup", ["target", "add", target]);
    run("cargo", ["build", "--release", "--locked", "--target", target]);
    const [os, arch] = pair.split(":");
    const into = join(crate, "dist", `${os}-${arch}`);
    mkdirSync(into, { recursive: true });
    copyFileSync(join(crate, "target", target, "release", binaryName(os)), join(into, binaryName(os)));
    console.log(`${pair}: ${join(into, binaryName(os))}`);
  }
}
