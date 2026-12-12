#!/usr/bin/env node
// The Node.js EO ships beside the Tauri app, which runs the module host and nothing else
// (rust/CORE.md §6, decision 2): the official nodejs.org release scripts/bundled-node.json pins,
// by version and by the SHA-256 nodejs.org publishes for each platform's archive.
//
//   node scripts/bundled-node.mjs    fetch (or reuse) this machine's pinned Node, check it, print its path
//
// scripts/shell-bundle.mjs calls `bundledNode()` unless EO_BUNDLE_NODE names a binary instead.
//
// The archive is downloaded with curl into apps/shell/target/bundled-node/ and held to the pinned
// checksum before anything reads it; a download that does not match is deleted, never unpacked.
// Only two members are unpacked, into a directory emptied first: the `node` binary (`node.exe` on
// Windows) and Node's LICENSE, which ships beside it. A copy already downloaded is checked again
// and reused, so a second bundle fetches nothing.
//
// It needs curl and tar. On Windows the archive is a .zip, which the tar that ships with Windows
// (%SystemRoot%\System32\tar.exe, bsdtar) reads; a GNU tar earlier on PATH would not.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const cache = join(root, "apps", "shell", "target", "bundled-node");

/** The pin file's key for this machine: `linux-x64`, `darwin-arm64`, `win-x64`, … */
export function platformKey(platform = process.platform, arch = process.arch) {
  return `${platform === "win32" ? "win" : platform}-${arch}`;
}

/** The path inside the archive of `node` and of LICENSE (every archive has one top directory). */
export function members(file) {
  const top = file.replace(/\.(tar\.gz|zip)$/, "");
  return { node: file.endsWith(".zip") ? `${top}/node.exe` : `${top}/bin/node`, license: `${top}/LICENSE` };
}

/** `engines.node`'s lower bound (">=22.15") against a version ("v22.23.5" or "22.23.5"); throws below it. */
export function checkEngines(version, wanted) {
  const floor = /^>=\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?$/.exec(wanted.trim());
  const have = /^v?(\d+)\.(\d+)\.(\d+)/.exec(version.trim());
  if (!floor || !have) throw new Error(`cannot compare node ${version} with engines.node "${wanted}"`);
  const [a, b] = [floor.slice(1).map((part) => Number(part ?? 0)), have.slice(1).map(Number)];
  const below = a[0] > b[0] || (a[0] === b[0] && (a[1] > b[1] || (a[1] === b[1] && a[2] > b[2])));
  if (below) throw new Error(`node ${version} is below package.json's engines.node "${wanted}"`);
}

export const enginesNode = () => JSON.parse(readFileSync(join(root, "package.json"), "utf8")).engines?.node ?? "";
export const readPin = () => JSON.parse(readFileSync(join(root, "scripts", "bundled-node.json"), "utf8"));

const sha256 = (path) => createHash("sha256").update(readFileSync(path)).digest("hex");

/** Runs `node --version` and holds it to engines.node, so the binary must be built for this machine. */
export function checkNode(node) {
  const version = execFileSync(node, ["--version"], { encoding: "utf8" }).trim();
  checkEngines(version, enginesNode());
  return version;
}

/** Fetches (or reuses) this machine's pinned Node; returns its binary, its LICENSE and its version. */
export function bundledNode() {
  const pin = readPin();
  const key = platformKey();
  const archive = pin.archives?.[key];
  if (!archive) throw new Error(`scripts/bundled-node.json pins no Node for ${key}; set EO_BUNDLE_NODE instead`);
  checkEngines(pin.version, enginesNode());

  mkdirSync(cache, { recursive: true });
  const download = join(cache, archive.file);
  if (existsSync(download) && sha256(download) !== archive.sha256) rmSync(download);
  if (!existsSync(download)) {
    const url = `https://nodejs.org/dist/v${pin.version}/${archive.file}`;
    const partial = `${download}.part`;
    rmSync(partial, { force: true });
    console.log(`bundled-node: fetching ${url}`);
    execFileSync("curl", ["--fail", "--location", "--proto", "=https", "--silent", "--show-error", "--output", partial, url], { stdio: "inherit" });
    const got = sha256(partial);
    if (got !== archive.sha256) {
      rmSync(partial);
      throw new Error(`${archive.file} has sha256 ${got}; scripts/bundled-node.json pins ${archive.sha256}`);
    }
    renameSync(partial, download);
  }

  const into = join(cache, `v${pin.version}-${key}`);
  rmSync(into, { recursive: true, force: true });
  mkdirSync(into, { recursive: true });
  const inside = members(archive.file);
  const tar = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
  execFileSync(tar, ["-xf", download, "-C", into, inside.node, inside.license], { stdio: "inherit" });
  const node = join(into, inside.node);
  const version = checkNode(node);
  if (version !== `v${pin.version}`) throw new Error(`${node} says ${version}; scripts/bundled-node.json pins v${pin.version}`);
  return { node, license: join(into, inside.license), version };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  console.log(bundledNode().node);
}
