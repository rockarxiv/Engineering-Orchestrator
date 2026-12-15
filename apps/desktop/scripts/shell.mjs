#!/usr/bin/env node
// The desktop app, from source: the Tauri shell (apps/shell) with the renderer embedded in it
// (rust/W8.md L2). What `pnpm dev` and `pnpm e2e` run, and what apps/shell/e2e/run.sh does by hand.
//
//   node scripts/shell.mjs build   the renderer and the shell's Node backend (`pnpm build`), then
//                                  the debug shell (`cargo build --bin eo-shell` in apps/shell)
//   node scripts/shell.mjs run     the same, then starts the shell; anything after `run` is the
//                                  shell's own arguments
//
// The renderer is compiled into the shell (tauri.conf.json's `frontendDist`), so a change to it
// needs the shell rebuilt; touching the config is what makes Cargo notice. There is no hot reload:
// run it again. The backend is built too, because a kill switch (`EO_RUST=off`) and a Windows
// launch start it beside the shell (ARCHITECTURE.md §21.2).
import { spawnSync } from "node:child_process";
import { utimesSync } from "node:fs";
import { dirname, join } from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..");
const shell = join(desktop, "..", "shell");
const [mode, ...rest] = process.argv.slice(2);

if (mode !== "build" && mode !== "run") {
  process.stderr.write("usage: node scripts/shell.mjs build | run [shell arguments…]\n");
  process.exit(2);
}

/** Runs a command to completion with this terminal, and stops here if it fails. */
function step(command, args, cwd) {
  const result = spawnSync(command, args, { cwd, stdio: "inherit", shell: process.platform === "win32" && command === "pnpm" });
  if (result.status !== 0) {
    process.stderr.write(`${command} ${args.join(" ")} failed (${result.error?.message ?? result.signal ?? `exit ${result.status}`})\n`);
    process.exit(result.status ?? 1);
  }
}

step("pnpm", ["run", "build"], desktop);
const now = new Date();
utimesSync(join(shell, "tauri.conf.json"), now, now);
step("cargo", ["build", "--bin", "eo-shell"], shell);

if (mode === "run") {
  const binary = join(shell, "target", "debug", process.platform === "win32" ? "eo-shell.exe" : "eo-shell");
  const result = spawnSync(binary, rest, { stdio: "inherit" });
  process.exit(result.status ?? (result.signal === null ? 1 : 0));
}
