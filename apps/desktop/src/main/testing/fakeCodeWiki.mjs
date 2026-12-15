#!/usr/bin/env node
/**
 * A stand-in for the repository indexer's binary (CodeWiki 0.2.1), for the tests that need one
 * run by something other than the developer pack's own suite: the recorder and replay of
 * rust/W8.md P3b (`shell/ported.indexForAgents.test.ts`, apps/shell/tests/ported/index_for_agents.rs)
 * and the scenario harness (`repository-index-built-and-delivered`), where both the TypeScript
 * pack and the Rust pack must run the same thing and be told the same thing. The pack's own
 * suite keeps its own (`codewiki/testShim.ts`), which this follows command for command.
 *
 * Planted as the cached binary by a wrapper that execs it (`plantFakeIndexer` in
 * testing/scenarioRunner.ts, and each test's own), so EO finds a binary in its cache and
 * downloads nothing. No real indexer is ever fetched or run.
 *
 * What it does:
 *
 *   init [--no-index]   creates `<path>/.codewiki/codewiki.db` (a JSON file where the real one
 *                       keeps a database), and installs git hooks where git says they go, as
 *                       upstream does — which is what EO's containment has to catch
 *   index, sync         walk the checkout and write what they found; `sync` prints the summary
 *                       line EO reads the changed-file count from
 *   status              describes the index, or fails where there is none
 *   query, files        answer in the indexer's own fixed-column tables (EO-173); `query`
 *                       matches loosely on purpose, as the real one ranks near misses
 *   serve               the query side as an agent reaches it: line-delimited JSON-RPC on stdio,
 *                       with one tool, `symbols`, which answers where a name is declared from
 *                       the index as it stands at the call
 *
 * Everything it prints is a function of the checkout alone, in sorted order, so two runs over
 * the same tree say the same thing. A file named `.fake-indexer-fails-<command>` at the top of
 * the checkout makes that command fail with what the file holds, so a test can have a build or
 * a sync fall over without reaching into the environment the pack composes.
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { isAbsolute, join, relative } from "node:path";
import process from "node:process";

const MARKER = "# >>> codewiki sync hook >>>";
const HOOK_BLOCK = "#!/bin/sh\n" + MARKER + "\n( codewiki sync & )\n# <<< codewiki sync hook <<<\n";
const FAILS = ".fake-indexer-fails-";

const argv = process.argv.slice(2);
const command = argv[0];
const marker = argv.indexOf("--path");
const root = marker === -1 ? null : argv[marker + 1];

if (command === "--version") {
  process.stdout.write("codewiki 0.2.1\n");
  process.exit(0);
}
if (!root) {
  process.stderr.write("no --path given\n");
  process.exit(2);
}

const indexDir = join(root, ".codewiki");
const dbFile = join(indexDir, "codewiki.db");

// A failure a test asked for, in the test's own words.
if (command !== "serve" && existsSync(join(root, FAILS + command))) {
  process.stderr.write(readFileSync(join(root, FAILS + command), "utf8"));
  process.exit(1);
}

function walk(dir) {
  const found = [];
  for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))) {
    if (entry.name === ".git" || entry.name === ".codewiki" || entry.name.startsWith(FAILS)) continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) found.push(...walk(full));
    else if (entry.isFile()) found.push(full);
  }
  return found;
}

function symbolsIn(text) {
  const found = [];
  const pattern = /\b(?:function|class|const|let|var|interface|type|struct|enum)\s+([A-Za-z_$][A-Za-z0-9_$]*)/g;
  let match = pattern.exec(text);
  while (match !== null) {
    if (found.indexOf(match[1]) === -1) found.push(match[1]);
    match = pattern.exec(text);
  }
  return found;
}

function scan() {
  const files = {};
  const symbols = {};
  for (const file of walk(root)) {
    const body = readFileSync(file);
    const name = relative(root, file);
    files[name] = createHash("sha1").update(body).digest("hex");
    symbols[name] = symbolsIn(body.toString("utf8"));
  }
  return { files, symbols };
}

function readIndex() {
  try {
    return JSON.parse(readFileSync(dbFile, "utf8"));
  } catch {
    return null;
  }
}

function writeIndex(scanned) {
  writeFileSync(dbFile, JSON.stringify(scanned));
}

/** Where git says hooks go, exactly as upstream asks: under EO's containment, that is the decoy. */
function installHooks() {
  let answer;
  try {
    answer = execFileSync("git", ["rev-parse", "--git-path", "hooks"], { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], windowsHide: true }).trim();
  } catch {
    return;
  }
  if (!answer) return;
  const target = isAbsolute(answer) ? answer : join(root, answer);
  mkdirSync(target, { recursive: true });
  for (const name of ["post-commit", "post-merge", "post-checkout"]) {
    const file = join(target, name);
    const base = existsSync(file) ? readFileSync(file, "utf8").trimEnd() + "\n\n" : "";
    writeFileSync(file, base + HOOK_BLOCK);
  }
}

function reportIndexed(files) {
  const count = Object.keys(files).length;
  process.stdout.write("Indexed " + count + " files, " + count * 2 + " nodes, " + count + " edges in 0.0s\n");
}

function noIndex() {
  process.stderr.write("no index found at " + dbFile + "; run `codewiki init` first\n");
  process.exit(1);
}

function requireIndex() {
  const index = readIndex();
  if (index === null) noIndex();
  return index;
}

function column(text, width) {
  const padded = String(text);
  return padded.length >= width ? padded + " " : padded.padEnd(width);
}

if (command === "init") {
  if (existsSync(dbFile)) {
    process.stdout.write("Already initialized at " + root + "\n");
    process.exit(0);
  }
  mkdirSync(indexDir, { recursive: true });
  writeIndex({ files: {}, symbols: {} });
  installHooks();
  if (argv.includes("--no-index")) {
    process.stdout.write("Initialized (--no-index: skipped indexing).\n");
    process.exit(0);
  }
  const scanned = scan();
  writeIndex(scanned);
  reportIndexed(scanned.files);
  process.exit(0);
}

if (command === "index") {
  if (!existsSync(indexDir)) noIndex();
  const scanned = scan();
  writeIndex(scanned);
  reportIndexed(scanned.files);
  process.exit(0);
}

if (command === "status") {
  const count = Object.keys(requireIndex().files).length;
  process.stdout.write("CodeWiki Index Status\n  Root:              " + root + "\n  Nodes:             " + count * 2 + "\n  Edges:             " + count + "\n  Files:             " + count + "\n");
  process.exit(0);
}

if (command === "sync") {
  const index = requireIndex();
  const current = scan();
  let added = 0;
  let modified = 0;
  let removed = 0;
  for (const file of Object.keys(current.files)) {
    if (!(file in index.files)) added += 1;
    else if (index.files[file] !== current.files[file]) modified += 1;
  }
  for (const file of Object.keys(index.files)) if (!(file in current.files)) removed += 1;
  writeIndex(current);
  if (added + modified + removed === 0) process.stdout.write("Nothing to sync — index is up to date.\n");
  else process.stdout.write("Sync complete: " + added + " added, " + modified + " modified, " + removed + " removed (2 ms)\n");
  process.exit(0);
}

if (command === "query") {
  const index = requireIndex();
  const wanted = String(argv[1] || "").toLowerCase();
  const rows = [];
  for (const file of Object.keys(index.symbols)) {
    for (const symbol of index.symbols[file]) {
      if (symbol.toLowerCase().indexOf(wanted) !== -1) rows.push([symbol, join(root, file)]);
    }
  }
  if (rows.length === 0) {
    process.stdout.write("No matches.\n");
    process.exit(0);
  }
  process.stdout.write(column("KIND", 13) + column("LANGUAGE", 13) + column("NAME", 41) + "LOCATION\n");
  process.stdout.write("-".repeat(80) + "\n");
  for (const row of rows) process.stdout.write(column("function", 13) + column("typescript", 13) + column(row[0], 41) + row[1] + ":1\n");
  process.exit(0);
}

if (command === "files") {
  const names = Object.keys(requireIndex().files);
  if (names.length === 0) {
    process.stdout.write("No files indexed.\n");
    process.exit(0);
  }
  process.stdout.write(column("LANGUAGE", 17) + column("SIZE", 5) + column("NODES", 7) + "PATH\n");
  process.stdout.write("-".repeat(60) + "\n");
  for (const name of names) process.stdout.write(column("TypeScript", 17) + column("128", 5) + column("1", 7) + join(root, name) + "\n");
  process.stdout.write("\n" + names.length + " file(s) total.\n");
  process.exit(0);
}

if (command === "serve") {
  // It deliberately does not exit on its own: a server that ended by itself would make "no
  // process was left behind" unfalsifiable. Whoever started it ends it.
  const answer = (request) => {
    if (request.id === undefined) return;
    const reply = (result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result }) + "\n");
    if (request.method === "initialize") return reply({ protocolVersion: "2024-11-05", capabilities: { tools: {} }, serverInfo: { name: "codewiki", version: "0.2.1" } });
    if (request.method === "tools/list") return reply({ tools: [{ name: "symbols", description: "Where a symbol is declared.", inputSchema: { type: "object", properties: { query: { type: "string" } } } }] });
    if (request.method === "tools/call") {
      // Read per call, not once at startup: `--no-watch` means EO's own syncs are the only writes.
      const symbols = (readIndex() || {}).symbols || {};
      const wanted = ((request.params || {}).arguments || {}).query || "";
      const hits = [];
      for (const file of Object.keys(symbols)) for (const symbol of symbols[file]) if (symbol === wanted) hits.push({ symbol, file });
      return reply({ content: [{ type: "text", text: JSON.stringify(hits) }] });
    }
    return reply({});
  };
  let buffered = "";
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (chunk) => {
    buffered += chunk;
    let cut = buffered.indexOf("\n");
    while (cut !== -1) {
      const line = buffered.slice(0, cut).trim();
      buffered = buffered.slice(cut + 1);
      if (line !== "") answer(JSON.parse(line));
      cut = buffered.indexOf("\n");
    }
  });
} else {
  process.stderr.write("unknown command " + command + "\n");
  process.exit(2);
}
