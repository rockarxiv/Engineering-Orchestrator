#!/usr/bin/env node
// Builds rust/eo-process, apps/desktop/src/main/process/** ported (rust/CORE.md, W0), and the
// binary its differential test drives.
//
//   node scripts/rust-process.mjs                     the host build of eo-process-cli (the `cli`
//                                                     feature), target/release/, which
//                                                     `processRust.test.ts` finds
//   node scripts/rust-process.mjs --check             the library's own gate on this host and on
//                                                     macOS and Windows: rustfmt, clippy with
//                                                     warnings denied, and the crate's tests on
//                                                     the host
//
// It needs cargo; --check also needs the x86_64-apple-darwin and x86_64-pc-windows-msvc rustup
// targets, which it adds. `processRust.test.ts` holds the build to the TypeScript it ports.
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const crate = join(root, "rust", "eo-process");

const run = (command, args) => execFileSync(command, args, { cwd: crate, stdio: "inherit" });

if (process.argv.includes("--check")) {
  run("cargo", ["fmt", "--check"]);
  run("cargo", ["clippy", "--locked", "--all-targets", "--all-features", "--", "-D", "warnings"]);
  for (const target of ["x86_64-apple-darwin", "x86_64-pc-windows-msvc"]) {
    run("rustup", ["target", "add", target]);
    run("cargo", ["clippy", "--locked", "--target", target, "--all-targets", "--all-features", "--", "-D", "warnings"]);
  }
  run("cargo", ["test", "--locked"]);
} else {
  run("cargo", ["build", "--release", "--locked", "--features", "cli", "--bin", "eo-process-cli"]);
}
