#!/usr/bin/env node
/**
 * Regenerates NOTICE from what the desktop app is actually built from.
 *
 * Hand-maintained attribution files are wrong within a release or two —
 * a dependency is added, nobody remembers, and the file quietly stops
 * describing the thing it is attached to. So this reads the build's real
 * inputs instead, and the lists are whatever really ships:
 *
 *   pnpm --filter @eo/desktop build     # the renderer the shell embeds (out/renderer)
 *   node scripts/third-party-notice.mjs
 *
 * - **The renderer's packages.** The Tauri shell embeds the renderer bundle,
 *   which is unminified and names the file each of its modules came from
 *   (`// ../../node_modules/.pnpm/<store>/node_modules/<package>/…`), so the
 *   packages are read off the bundle itself, with the packages its
 *   stylesheets `@import` (Tailwind, the fonts), which leave no such mark.
 *   Each one's licence is pnpm's own licence data (`pnpm licenses list`).
 * - **The shell's crates.** Every crate `cargo metadata` resolves as a
 *   normal dependency, on any platform, of the shell's package (`eo-shell`
 *   and `eo-core-host`) and of each native program the bundle stages beside
 *   it (`scripts/shell-bundle.mjs`): not build scripts' or procedural
 *   macros' dependencies, which run while compiling and do not ship. Each
 *   crate's licence is its manifest's `license`.
 *
 * Deliberately driven off the build rather than package.json: what is
 * declared and what is compiled in are different questions, and the
 * second one is the one a licence obligation attaches to. Nothing here
 * needs more than Node, pnpm and cargo.
 */
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..");
const desktop = join(repoRoot, "apps/desktop");
const assets = join(desktop, "out/renderer/assets");
/** EO's own licence: a path crate under it is EO's code, not a third party's. */
const OWN_LICENCE = "Apache-2.0";
/** The Rust workspaces a bundle's binaries are built from, and the package each ships (`shell-bundle.mjs`). */
const WORKSPACES = [
  ["apps/shell", "eo-shell"],
  ["rust/eo-provider-host", "eo-provider-host"],
  ["rust/eo-mcp-server", "eo-mcp-server"],
  ["rust/eo-mcp-supervisor", "eo-mcp-supervisor"],
];

if (!existsSync(assets)) {
  console.error(`No renderer build at ${assets}\nBuild one first:\n  pnpm --filter @eo/desktop build`);
  process.exit(1);
}

const unknown = [];

// ─── The renderer's packages ───

/** pnpm's licence data for the desktop package's whole tree: `name@version` → licence. */
const pnpmLicences = new Map();
{
  const listed = JSON.parse(execFileSync("pnpm", ["licenses", "list", "--json"], { cwd: desktop, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 }));
  for (const [licence, entries] of Object.entries(listed)) {
    for (const entry of entries) for (const version of entry.versions) pnpmLicences.set(`${entry.name}@${version}`, licence);
  }
}

/** A package's manifest, from the directory it was installed in. */
function manifestAt(directory) {
  const path = join(directory, "package.json");
  return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : null;
}

/** `name@version` → the package, for every package the renderer bundle carries. */
const bundled = new Map();
function carry(name, directory, why) {
  if (name.startsWith("@eo/")) return;
  const manifest = manifestAt(directory);
  if (manifest === null) {
    unknown.push(`${name} (${why}: no package.json at ${relative(repoRoot, directory)})`);
    return;
  }
  bundled.set(`${name}@${manifest.version}`, { name, version: manifest.version });
}

// Every module of the JavaScript bundle names the file it came from.
const MODULE = /node_modules\/\.pnpm\/([^/\s]+)\/node_modules\/((?:@[^/\s]+\/)?[^/\s]+)\//g;
for (const file of readdirSync(assets).filter((name) => name.endsWith(".js"))) {
  const source = readFileSync(join(assets, file), "utf8");
  for (const [, store, name] of source.matchAll(MODULE)) {
    carry(name, join(repoRoot, "node_modules/.pnpm", store, "node_modules", name), `a module of ${file}`);
  }
}

// The stylesheets' `@import`s of packages, resolved from the stylesheet as Node would find them, or else from the desktop package.
function stylesheets(directory) {
  const found = [];
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    if (entry.name === "node_modules") continue;
    const path = join(directory, entry.name);
    if (entry.isDirectory()) found.push(...stylesheets(path));
    else if (entry.name.endsWith(".css")) found.push(path);
  }
  return found;
}
function installed(name, from) {
  for (let directory = dirname(from); ; directory = dirname(directory)) {
    const candidate = join(directory, "node_modules", name);
    if (existsSync(join(candidate, "package.json"))) return realpathSync(candidate);
    if (directory === dirname(directory)) return null;
  }
}
const IMPORT = /@import\s+(?:url\()?["']([^"'.][^"']*)["']/g;
for (const sheet of [...stylesheets(join(desktop, "src/renderer")), ...stylesheets(join(repoRoot, "packages/ui/src"))]) {
  for (const [, specifier] of readFileSync(sheet, "utf8").matchAll(IMPORT)) {
    const parts = specifier.split("/");
    const name = specifier.startsWith("@") ? parts.slice(0, 2).join("/") : parts[0];
    // The desktop's build compiles every stylesheet, so a package it has installed is found from it too.
    const directory = installed(name, sheet) ?? installed(name, join(desktop, "package.json"));
    if (directory === null) unknown.push(`${name} (imported by ${relative(repoRoot, sheet)}, not installed)`);
    else carry(name, directory, `imported by ${relative(repoRoot, sheet)}`);
  }
}

const packages = [...bundled.values()]
  .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version))
  .map((found) => {
    const licence = pnpmLicences.get(`${found.name}@${found.version}`) ?? null;
    if (licence === null || licence === "Unknown") unknown.push(`${found.name}@${found.version} → ${licence ?? "not in pnpm's licence data"}`);
    return { ...found, licence: licence ?? "UNDECLARED" };
  });

// ─── The shell's crates ───

/** Whether a package is only a procedural macro, which runs while compiling and is not shipped. */
const onlyMacro = (pkg) => pkg.targets.every((target) => target.kind.includes("proc-macro"));

const crates = new Map();
for (const [workspace, root] of WORKSPACES) {
  const directory = join(repoRoot, workspace);
  const metadata = JSON.parse(
    execFileSync("cargo", ["metadata", "--format-version", "1", "--locked"], { cwd: directory, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 }),
  );
  const byId = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const start = metadata.packages.find((pkg) => pkg.name === root && pkg.source === null);
  if (start === undefined) throw new Error(`${workspace} has no package ${root}`);
  const seen = new Set([start.id]);
  const queue = [start.id];
  while (queue.length > 0) {
    const node = nodes.get(queue.shift());
    for (const dep of node?.deps ?? []) {
      // Normal dependencies on any platform; not dev- or build-dependencies.
      if (!dep.dep_kinds.some((kind) => kind.kind === null) || seen.has(dep.pkg)) continue;
      seen.add(dep.pkg);
      const pkg = byId.get(dep.pkg);
      if (onlyMacro(pkg)) continue;
      queue.push(dep.pkg);
      // EO's own crates are path dependencies under its own licence, or none; a path crate under
      // another licence is vendored third-party code (rust/claude-agent-sdk) and is listed.
      if (pkg.source === null && (pkg.license === null || pkg.license === OWN_LICENCE)) continue;
      crates.set(`${pkg.name}@${pkg.version}`, pkg);
    }
  }
}

const rustRows = [...crates.values()]
  .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version, undefined, { numeric: true }))
  .map((pkg) => {
    if (!pkg.license) unknown.push(`${pkg.name}@${pkg.version} (crate) → ${pkg.license_file ? `licence file ${pkg.license_file}` : "no license field"}`);
    return { name: pkg.name, version: pkg.version, licence: pkg.license ?? "UNDECLARED" };
  });

// ─── NOTICE ───

const table = (first, rows) =>
  [`| ${first} | Version | Licence |`, "| --- | --- | --- |", ...rows.map((row) => `| \`${row.name}\` | ${row.version} | ${row.licence} |`)].join("\n");

const header = readFileSync(join(repoRoot, "scripts/notice-header.md"), "utf8").trimEnd();
writeFileSync(
  join(repoRoot, "NOTICE"),
  `${header}

## Bundled components

What the application is built from besides EO's own code.

### The renderer's packages

${packages.length} npm packages are bundled into the window's code.

${table("Package", packages)}

### The shell's crates

${rustRows.length} Rust crates are compiled into the shell and the programs it ships.

${table("Crate", rustRows)}
`,
);

console.log(`NOTICE written: ${packages.length} packages, ${rustRows.length} crates.`);
if (unknown.length > 0) {
  // Loud, and non-zero: an undeclared licence in a product being sold
  // is precisely the thing this script exists to catch.
  console.error(`\nUNDECLARED OR UNCLEAR LICENCES — these need a human:\n  ${unknown.join("\n  ")}`);
  process.exit(2);
}
