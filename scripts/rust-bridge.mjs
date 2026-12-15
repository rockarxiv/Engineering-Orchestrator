#!/usr/bin/env node
// Builds rust/eo-claude-bridge, the process that answers the Claude Agent SDK's `query()` on the
// Rust SDK (apps/desktop/src/main/providers/claudeRustSdk.ts, ARCHITECTURE.md §21.11).
//
//   node scripts/rust-bridge.mjs                      the host build, target/release/, which
//                                                     unpackaged EO (pnpm dev, the tests) finds
//   node scripts/rust-bridge.mjs --dist darwin-x64,darwin-arm64
//                                                     one build per platform-arch, into dist/<platform>-<arch>/
//                                                     (the Electron build shipped these as app-resources/claude-bridge;
//                                                     the shell's bundle builds its own, scripts/shell-bundle.mjs)
//
// It needs cargo; with --dist it also adds the rustup targets it needs.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const crate = join(dirname(fileURLToPath(import.meta.url)), "..", "rust", "eo-claude-bridge");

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
    const binary = os === "win32" ? "eo-claude-bridge.exe" : "eo-claude-bridge";
    const into = join(crate, "dist", pair);
    mkdirSync(into, { recursive: true });
    copyFileSync(join(crate, "target", target, "release", binary), join(into, binary));
    console.log(`${pair}: ${join(into, binary)}`);
  }
}
