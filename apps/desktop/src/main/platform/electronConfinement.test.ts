import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const mainSrcRoot = join(dirname(fileURLToPath(import.meta.url)), "..");

/**
 * The packages that would make a file need Electron.
 *
 * `electron-updater` as well as `electron`, because it is the same
 * dependency wearing a different name: it reaches into a running Electron
 * app to replace it.
 */
const ELECTRON = ["electron", "electron-updater"];

/**
 * Every way a module dependency is spelled in this codebase — static,
 * type-only, dynamic and CJS. A type-only import counts: it is still a
 * compile-time dependency on a package nothing installs any more.
 */
function importsAny(source: string, packages: readonly string[]): boolean {
  return packages.some((name) => {
    const quoted = `["']${name}["']`;
    return new RegExp(`(?:from|import|require)\\s*\\(?\\s*${quoted}`).test(source);
  });
}

function walkSourceFiles(dir: string): string[] {
  const files: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "node_modules") continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) files.push(...walkSourceFiles(full));
    else if (entry.isFile() && entry.name.endsWith(".ts") && !entry.name.endsWith(".test.ts")) files.push(full);
  }
  return files;
}

/**
 * Nothing in the main process names Electron (rust/W8.md L2).
 *
 * This file used to hold Electron to two allowances, the entry point and
 * `platform/` (EO-318). The desktop app is the Tauri shell now, and the
 * three `Platform`s left are the shell's backend (`platform/shell.ts`), the
 * organisation server's (`platform/server.ts`) and the tests'. None of them
 * may load Electron, and since nothing installs it a file that did would
 * fail only where it is loaded. Test files are left out, as before: a
 * test's `vi.mock("electron", …)` that throws is a guard that nothing below
 * it loads Electron, not an import of it.
 */
describe("architectural invariant: nothing in the main process names Electron", () => {
  it("is imported by no source file", () => {
    const importers = walkSourceFiles(mainSrcRoot)
      .filter((file) => importsAny(readFileSync(file, "utf8"), ELECTRON))
      .map((file) => relative(mainSrcRoot, file))
      .sort();

    expect(importers).toEqual([]);
  });

  it("catches an import however it is spelled", () => {
    // The regex is the whole check, so it gets its own assertions.
    expect(importsAny('import { app } from "electron";', ELECTRON)).toBe(true);
    expect(importsAny('import type { BrowserWindow } from "electron";', ELECTRON)).toBe(true);
    expect(importsAny('const mod = await import("electron-updater");', ELECTRON)).toBe(true);
    expect(importsAny('const { app } = require("electron");', ELECTRON)).toBe(true);
    // And a file that merely talks about it is not an importer.
    expect(importsAny("// what the Electron app did here", ELECTRON)).toBe(false);
    expect(importsAny('import { emitPush } from "./electronish.js";', ELECTRON)).toBe(false);
  });
});
