import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer, request as httpRequest, type IncomingMessage, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { type Item, uuidv7 } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { openDb, type DbHandle } from "../db/client.js";
import { runMigrations } from "../db/migrate.js";
import { createTestItem } from "../db/testHelpers.js";
import { rustMcpServerPath } from "./eoServerRust.js";
import { startAgentWriteBridge, type AgentWriteBridge } from "./writeBridge.js";

/**
 * `rust/eo-mcp-server` is `eoServer.mjs`, ported: both Claude and Codex will launch it in that
 * file's place (invariant 12), so it is held to that file, not to a description of it.
 *
 * Each scenario below is an environment the server is started with and a script of JSON-RPC
 * lines. The script is sent to the Node service and to the Rust binary in turn, one line at a
 * time, against the same database and the same main process — the real write bridge
 * (`writeBridge.ts`), behind a recorder that keeps every request it is sent and stands in for a
 * main process that answers badly where a line asks it to. The two must write the same lines,
 * byte for byte, and send the same requests: method, path, every header, body.
 *
 * The scripts cover every tool, every refusal the service words, and the protocol around them:
 * notifications, ids of every JSON type, lines that are not JSON, and a pattern that never
 * finishes. Skipped, saying so, where the binary is not built; failed instead with
 * `EO_REQUIRE_RUST_MCP=1`.
 */

const here = dirname(fileURLToPath(import.meta.url));
const nodeServer = join(here, "eoServer.mjs");
const migrationsFolder = join(here, "..", "db", "migrations");

const binary = rustMcpServerPath();
if (!binary && process.env.EO_REQUIRE_RUST_MCP === "1") {
  throw new Error("EO_REQUIRE_RUST_MCP is set, but rust/eo-mcp-server has not been built: run `node scripts/rust-mcp-server.mjs`.");
}
const why = !binary ? "rust/eo-mcp-server is not built (node scripts/rust-mcp-server.mjs)" : "";

// ── The main process, recorded ────────────────────────────────

interface Recorded {
  method: string;
  url: string;
  headers: string[];
  body: string;
}

/** Answers the recorder makes itself, for a request whose body carries the marker. */
const BAD_ANSWERS: { marker: string; status: number; body: string }[] = [
  { marker: "@@garbage", status: 502, body: "<html>bad gateway</html>" },
  { marker: "@@bom", status: 200, body: `\uFEFF${JSON.stringify({ ok: true, text: "Read past a byte-order mark." })}` },
  { marker: "@@nocode", status: 200, body: JSON.stringify({ ok: false, problem: "Refused without a code." }) },
  { marker: "@@emptycode", status: 409, body: JSON.stringify({ ok: false, code: "", problem: "Refused with an empty code." }) },
  { marker: "@@emptytext", status: 200, body: JSON.stringify({ ok: true, text: "", data: { kept: true } }) },
  { marker: "@@arraydata", status: 200, body: JSON.stringify({ ok: true, text: "Array data.", data: [1, 2] }) },
  { marker: "@@shadow", status: 200, body: '{"ok":true,"text":"Shadowed.","data":{"text":"theirs","b":{"c":[1.5,1e21,-0,1e400]},"2":"two","d":"\\ud800"}}' },
  { marker: "@@notext", status: 200, body: JSON.stringify({ ok: true, data: {} }) },
  { marker: "@@nothing", status: 204, body: "" },
  { marker: "@@truncated", status: 200, body: '{"ok":true,' },
];

async function startRecorder(target: string): Promise<{ url: string; requests: Recorded[]; close: () => Promise<void> }> {
  const requests: Recorded[] = [];
  const server: Server = createServer((request: IncomingMessage, response) => {
    const chunks: Buffer[] = [];
    request.on("data", (chunk: Buffer) => chunks.push(chunk));
    request.on("end", () => {
      const body = Buffer.concat(chunks);
      const pairs: string[] = [];
      for (let index = 0; index + 1 < request.rawHeaders.length; index += 2) pairs.push(`${(request.rawHeaders[index] ?? "").toLowerCase()}: ${request.rawHeaders[index + 1] ?? ""}`);
      requests.push({ method: request.method ?? "", url: request.url ?? "", headers: pairs.sort(), body: body.toString("utf8") });
      const bad = BAD_ANSWERS.find((answer) => body.includes(answer.marker));
      if (bad) {
        response.writeHead(bad.status, { "content-type": "application/json" });
        response.end(bad.body);
        return;
      }
      const upstream = httpRequest(
        `${target}${request.url ?? ""}`,
        { method: request.method, headers: { "content-type": "application/json", authorization: request.headers.authorization ?? "", "content-length": String(body.length) } },
        (answer) => {
          const answered: Buffer[] = [];
          answer.on("data", (chunk: Buffer) => answered.push(chunk));
          answer.on("end", () => {
            response.writeHead(answer.statusCode ?? 500, { "content-type": "application/json" });
            response.end(Buffer.concat(answered));
          });
        },
      );
      upstream.on("error", () => {
        response.writeHead(500);
        response.end();
      });
      upstream.end(body);
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const port = (server.address() as AddressInfo).port;
  return {
    url: `http://127.0.0.1:${String(port)}`,
    requests,
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve());
        server.closeAllConnections();
      }),
  };
}

// ── Driving one server ────────────────────────────────────────

interface Step {
  line: string;
  /** How many lines the server answers this one with. */
  answers: number;
}

interface Transcript {
  lines: string[];
  requests: Recorded[];
}

async function drive(command: string, args: string[], env: Record<string, string>, steps: Step[], recorder: { requests: Recorded[] }): Promise<Transcript> {
  recorder.requests.length = 0;
  const child = spawn(command, args, { env: { PATH: process.env.PATH ?? "", ...env }, stdio: ["pipe", "pipe", "ignore"] });
  const lines: string[] = [];
  let buffer = "";
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (chunk: string) => {
    buffer += chunk;
    let newline = buffer.indexOf("\n");
    while (newline !== -1) {
      lines.push(buffer.slice(0, newline));
      buffer = buffer.slice(newline + 1);
      newline = buffer.indexOf("\n");
    }
  });
  const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
  const waitFor = async (count: number, label: string): Promise<void> => {
    const deadline = Date.now() + 15_000;
    while (lines.length < count) {
      if (Date.now() > deadline) throw new Error(`${command}: ${String(lines.length)}/${String(count)} lines after ${label}`);
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
  };
  let expected = 0;
  try {
    for (const step of steps) {
      child.stdin.write(`${step.line}\n`);
      expected += step.answers;
      await waitFor(expected, step.line.slice(0, 120));
    }
    // A line with no newline is never answered, and the process ends once stdin does.
    child.stdin.end('{"jsonrpc":"2.0","id":"unterminated","method":"ping"}');
    await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 15_000))]);
  } finally {
    child.kill();
  }
  return { lines: buffer === "" ? lines : [...lines, buffer], requests: [...recorder.requests] };
}

// ── Scripts ───────────────────────────────────────────────────

let nextId = 1;
const step = (message: unknown, answers?: number): Step => {
  const line = JSON.stringify(message);
  const hasId = typeof message === "object" && message !== null && "id" in message;
  return { line, answers: answers ?? (hasId ? 1 : 0) };
};
const raw = (line: string, answers: number): Step => ({ line, answers });
const call = (name: unknown, args?: unknown): Step =>
  step({ jsonrpc: "2.0", id: nextId++, method: "tools/call", params: args === undefined ? { name } : { name, arguments: args } });
const handshake = (): Step[] => [
  step({ jsonrpc: "2.0", id: nextId++, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "test", version: "1" } } }),
  step({ jsonrpc: "2.0", method: "notifications/initialized" }),
  step({ jsonrpc: "2.0", id: nextId++, method: "tools/list" }),
];

/** Every refusal of every tool's arguments that does not depend on the environment. */
function argumentRefusals(itemKey: string): Step[] {
  return [
    call("item_detail", {}),
    call("item_detail", { key: "  " }),
    call("item_detail", { key: itemKey, extra: 1 }),
    call("item_detail", [itemKey]),
    call("item_detail", "EO-1"),
    call("ticket_detail", { key: 42 }),
    call("comment_read", { commentId: "" }),
    call("attachment_read", { attachmentId: null }),
    call("comment_search", { key: itemKey }),
    call("comment_search", { key: itemKey, pattern: "" }),
    call("comment_search", { key: " ", pattern: "a" }),
    call("comment_search", { key: itemKey, pattern: 5 }),
    call("comment_search", { key: itemKey, pattern: "a".repeat(201) }),
    call("comment_search", { key: itemKey, pattern: "😀".repeat(101) }),
    call("comment_search", { key: itemKey, pattern: "(" }),
    call("comment_search", { key: itemKey, pattern: "a/(?<x>" }),
    call("comment_search", { key: itemKey, pattern: "[z-a]" }),
    call("comment_search", { key: itemKey, pattern: "(?<a>x)\\k<b>" }),
    call("comment_search", { key: itemKey, pattern: "x{2,1}" }),
    call("comment_search", { key: itemKey, pattern: "\ud800(" }),
  ];
}

/** Names no tool has, and names that are not strings. */
const unknownTools = (): Step[] => [
  call("nope", {}),
  call(42),
  call(1e21),
  call(-0),
  call(null),
  call(true),
  call(["a", ["b", null], {}]),
  call({ valueOf: 1 }),
  // An object with its own `toString` cannot be turned into a string: the handler throws.
  call({ toString: 1 }),
  step({ jsonrpc: "2.0", id: nextId++, method: "tools/call" }),
  step({ jsonrpc: "2.0", id: nextId++, method: "tools/call", params: "item_detail" }),
  step({ jsonrpc: "2.0", id: nextId++, method: "tools/call", params: { name: "item_detail", arguments: null } }),
];

/** The protocol around the tools. */
const protocol = (): Step[] => [
  step({ jsonrpc: "2.0", id: nextId++, method: "ping" }),
  step({ jsonrpc: "2.0", method: "ping" }, 1),
  step({ jsonrpc: "2.0", method: "initialize" }, 1),
  step({ jsonrpc: "2.0", id: "s", method: "initialize", params: { protocolVersion: { odd: [1] } } }),
  step({ jsonrpc: "2.0", id: null, method: "initialize", params: { protocolVersion: null } }),
  step({ jsonrpc: "2.0", id: nextId++, method: "initialize", params: [] }),
  step({ jsonrpc: "2.0", id: nextId++, method: "resources/list" }),
  step({ jsonrpc: "2.0", method: "notifications/cancelled", params: { requestId: 1 } }),
  step({ jsonrpc: "2.0", id: nextId++, method: 7 }),
  step({ jsonrpc: "1.0", id: nextId++, method: "ping" }, 0),
  step({ id: nextId++, method: "ping" }, 0),
  raw('[{"jsonrpc":"2.0","id":1,"method":"ping"}]', 0),
  raw('"just a string"', 0),
  raw("not json at all", 1),
  raw('{"jsonrpc":"2.0","id":1,"method":"ping",}', 1),
  raw("   \t ", 0),
  raw('  {"jsonrpc":"2.0","id":"crlf","method":"ping"}\r', 1),
  raw('\u00a0{"jsonrpc":"2.0","id":"nbsp","method":"ping"}\uFEFF', 1),
  raw('{"jsonrpc":"2.0","id":1.50,"method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":1e21,"method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":-0,"method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":123456789012345678901234567890,"method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":1e999,"method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":{"b":1,"2":[true,false,null],"a":"\\ud83d\\u0001\\"/"},"method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":"dup","id":"second","method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":"esc\\u2028\\u0000","method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":"bad escape \\x","method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":"raw\ttab","method":"ping"}', 1),
  raw('{"jsonrpc":"2.0","id":"ünïcødé 😀","method":"ping"}', 1),
];

// ── The database ──────────────────────────────────────────────

let scratch = "";
let dbPath = "";
let handle: DbHandle;
let bridge: AgentWriteBridge;
let recorder: Awaited<ReturnType<typeof startRecorder>>;
let closedPort = 0;
let item: Item;
let other: Item;
let feature: Item;
let finished: Item;
let crowded: Item;
let odd: Item;
let rootComment = "";
let cycleComment = "";
let busyRoot = "";
const attachments: Record<string, string> = {};
const memories: Record<string, string> = {};
const PROJECT_SCOPE = "0198a000-0000-7000-8000-00000000a001";
const WORKSPACE_SCOPE = "0198a000-0000-7000-8000-00000000a002";
const CONTAINER_SCOPE = "0198a000-0000-7000-8000-00000000a003";
const BASE_TIME = 1_767_225_600_123;

function comment(itemId: string, body: string, options: { kind?: string; author?: string; authorId?: string | null; parentId?: string | null; pinned?: boolean; at?: number } = {}): string {
  const id = uuidv7();
  handle.db.run(sql`INSERT INTO comments (id, item_id, author_type, author_id, body, kind, pinned, created_at, parent_id)
    VALUES (${id}, ${itemId}, ${options.author ?? "human"}, ${options.authorId ?? null}, ${body}, ${options.kind ?? "note"}, ${options.pinned ? 1 : 0}, ${options.at ?? BASE_TIME}, ${options.parentId ?? null})`);
  return id;
}

function attach(itemId: string, commentId: string | null, name: string, mimeType: string, bytes: Buffer | null, managed = true): string {
  const id = uuidv7();
  const path = join(scratch, "files", `${id}-${name}`);
  if (bytes) writeFileSync(path, bytes);
  handle.db.run(sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
    VALUES (${id}, ${itemId}, ${commentId}, ${path}, ${name}, ${mimeType}, ${bytes?.length ?? 7}, ${managed ? 1 : 0}, ${BASE_TIME})`);
  return id;
}

function memory(name: string, scopeKind: string, scopeId: string, body: string, at: number, retired: { at: number; reason: string | null } | null = null): void {
  const id = `0198a000-0000-7000-8000-0000000b${String(Object.keys(memories).length).padStart(4, "0")}`;
  handle.db.run(sql`INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, created_at, updated_at, retired_at, retired_reason)
    VALUES (${id}, ${scopeKind}, ${scopeId}, ${body}, ${"person"}, ${at}, ${at}, ${retired?.at ?? null}, ${retired?.reason ?? null})`);
  memories[name] = id;
}

function arrange(): void {
  mkdirSync(join(scratch, "files"));
  feature = createTestItem(handle.db, { type: "feature", title: "Payments", body: "Why and scope.", stepId: null });
  item = createTestItem(handle.db, {
    type: "story",
    title: "Read attachments — lazily",
    body: "Keep file bytes lazy.\n\n  Indented, with a trailing space. ",
    stepId: "todo",
    parentId: feature.id,
    priority: 2,
    spec: { acceptance_criteria: ["Bytes are read on demand", 7, "No path is ever shown"], other: true },
  });
  other = createTestItem(handle.db, { type: "bug", title: "Settle in UTC", body: "   ", stepId: "review" });
  finished = createTestItem(handle.db, { type: "story", title: "Shipped one", stepId: "ready_to_merge" });
  crowded = createTestItem(handle.db, { type: "story", title: "A long argument", stepId: "todo" });
  odd = createTestItem(handle.db, { type: "story", title: "Odd spec", stepId: "todo" });
  const nullSpec = createTestItem(handle.db, { type: "story", title: "Null spec", stepId: "todo" });
  const badSpec = createTestItem(handle.db, { type: "story", title: "Bad spec", stepId: "todo" });
  handle.db.run(sql`UPDATE items SET spec = ${'{"acceptance_criteria":"not a list"}'}, archived_at = ${BASE_TIME} WHERE id = ${odd.id}`);
  handle.db.run(sql`UPDATE items SET spec = ${"null"} WHERE id = ${nullSpec.id}`);
  handle.db.run(sql`UPDATE items SET spec = ${"{not json"} WHERE id = ${badSpec.id}`);
  handle.db.run(sql`INSERT INTO item_deps (item_id, depends_on_id) VALUES (${item.id}, ${other.id})`);
  handle.db.run(sql`INSERT INTO item_deps (item_id, depends_on_id) VALUES (${finished.id}, ${item.id})`);

  const implementer = handle.db.all<{ id: string }>(sql`SELECT id FROM agents WHERE role = 'implementer'`)[0]?.id ?? null;
  handle.db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, status, result, started_at, ended_at, dry_run)
    VALUES (${uuidv7()}, ${item.id}, ${implementer}, ${"implement"}, ${"succeeded"}, ${JSON.stringify({ raw: "x".repeat(50), parsed: { summary: "Lazy reads", files: ["a.ts"], ratio: 0.1 + 0.2, big: 1e21 } })}, ${BASE_TIME}, ${BASE_TIME + 10}, ${0})`);
  handle.db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, status, result, started_at, ended_at, dry_run)
    VALUES (${uuidv7()}, ${item.id}, ${implementer}, ${"implement"}, ${"running"}, ${null}, ${BASE_TIME}, ${null}, ${0})`);
  handle.db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, status, result, started_at, ended_at, dry_run)
    VALUES (${uuidv7()}, ${finished.id}, ${null}, ${"implement"}, ${"succeeded"}, ${'{"summary":"pre-A-02, held directly","list":[],"object":{}}'}, ${BASE_TIME}, ${BASE_TIME + 1}, ${0})`);
  handle.db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, status, result, started_at, ended_at, dry_run)
    VALUES (${uuidv7()}, ${other.id}, ${null}, ${"implement"}, ${"succeeded"}, ${"{unreadable"}, ${BASE_TIME}, ${BASE_TIME + 1}, ${0})`);

  // A thread: replies at depth, every kind of author, a pin, files on comments and on the item.
  rootComment = comment(item.id, "Which limit?\nThe one in the spec, or the one in the code?", { kind: "question", at: BASE_TIME + 1000 });
  const answer = comment(item.id, "The one in the spec.", { author: "engine", parentId: rootComment, at: BASE_TIME + 2000 });
  comment(item.id, "Then raise it.", { parentId: answer, pinned: true, at: BASE_TIME + 3000 });
  comment(item.id, "**Deploy** (module)\n\nStaging is up.", { author: "module", parentId: rootComment, at: BASE_TIME + 4000 });
  const byAgent = comment(item.id, "Implemented; see the log.", { author: "agent", authorId: implementer, kind: "decision", at: BASE_TIME + 5000 });
  comment(item.id, "From a deleted agent.", { author: "agent", authorId: "0198a000-0000-7000-8000-0000000000ff", at: BASE_TIME + 6000 });
  const filesOnly = comment(item.id, "", { at: BASE_TIME + 7000 });
  comment(item.id, "Same instant, later id.", { at: BASE_TIME + 7000 });
  comment(item.id, "Out of Date's range.", { at: 9e15 });
  attachments["text"] = attach(item.id, byAgent, "log.txt", "text/plain", Buffer.from("line one\nline two ✓\n"));
  attachments["json"] = attach(item.id, filesOnly, "data.json", "application/json", Buffer.from('{"a":1}'));
  attachments["invalid"] = attach(item.id, filesOnly, "bad.txt", "text/markdown", Buffer.from([0x61, 0xff, 0xfe, 0x62, 0xe2, 0x82]));
  attachments["image"] = attach(item.id, null, "pixel.png", "image/png", Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]));
  attachments["binary"] = attach(item.id, null, "blob.bin", "application/octet-stream", Buffer.from([0, 1, 2, 3, 254, 255]), false);
  attachments["missing"] = attach(item.id, byAgent, "gone.txt", "text/plain", null);
  attachments["directory"] = uuidv7();
  handle.db.run(sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
    VALUES (${attachments["directory"]}, ${item.id}, ${null}, ${scratch}, ${"dir"}, ${"text/plain"}, ${0}, ${1}, ${BASE_TIME + 1})`);

  // A cycle, which a walk must not follow forever.
  cycleComment = comment(other.id, "First of a cycle.", { at: BASE_TIME });
  const second = comment(other.id, "Second of a cycle.", { parentId: cycleComment, at: BASE_TIME + 1 });
  handle.db.run(sql`UPDATE comments SET parent_id = ${second} WHERE id = ${cycleComment}`);

  // Enough to cap: more than fifty replies, more than thirty matches, bodies past the search's cap.
  busyRoot = comment(crowded.id, "Root of a busy exchange.", { at: BASE_TIME });
  for (let index = 0; index < 55; index++) comment(crowded.id, `needle reply ${String(index)}`, { parentId: busyRoot, at: BASE_TIME + index + 1 });
  comment(crowded.id, `${"x".repeat(20_005)}needle beyond the cap`, { at: BASE_TIME + 100 });
  comment(crowded.id, `${"y".repeat(100)}needle${"z".repeat(19_990)}`, { at: BASE_TIME + 101 });
  comment(crowded.id, `${"😀".repeat(70)}needle with emoji either side${"😀".repeat(70)}`, { at: BASE_TIME + 102 });
  comment(crowded.id, `${"a".repeat(30)}!`, { at: BASE_TIME + 103 });
  comment(crowded.id, "\u017f and \u212a and \u212b — \u1e9e", { at: BASE_TIME + 104 });

  // Memory: three scopes a turn may read and one it may not.
  memory("project", "project", PROJECT_SCOPE, "Run the tests with pnpm test.\nThen lint.", BASE_TIME);
  memory("long", "project", PROJECT_SCOPE, `${"a".repeat(159)}😀 and on past the listing's line`, BASE_TIME + 1);
  memory("retired", "project", PROJECT_SCOPE, "Superseded fact.", BASE_TIME + 2, { at: BASE_TIME + 3, reason: "superseded" });
  memory("retiredBare", "workspace", WORKSPACE_SCOPE, "Retired without a reason.", BASE_TIME + 4, { at: BASE_TIME + 5, reason: null });
  memory("workspace", "workspace", WORKSPACE_SCOPE, "The fixtures live in test/.", BASE_TIME + 6);
  memory("foreign", "project", "0198a000-0000-7000-8000-00000000ffff", "Another project's.", BASE_TIME + 7);
  memory("far", "project", PROJECT_SCOPE, "Written at the edge of time.", -8.64e15);

  // Configuration: an agent with a model and headed instructions, a disabled one, a pipeline of
  // every kind of step, one that is archived, and a runtime switched off.
  handle.db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, enabled)
    VALUES (${"0198a000-0000-7000-8000-00000000c001"}, ${"Écrivain"}, ${"writer"}, ${"fake"}, ${"big-1"}, ${"<!-- a note -->\n# Heading\n\n  Writes the release notes.  \nMore."}, ${1})`);
  handle.db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, enabled)
    VALUES (${"0198a000-0000-7000-8000-00000000c002"}, ${"Quiet"}, ${"helper"}, ${"fake"}, ${null}, ${"# Only a heading"}, ${0})`);
  handle.db.run(sql`INSERT INTO pipelines (id, name, position, created_at, updated_at, entry_step_id) VALUES (${"extra"}, ${"Extra"}, ${5}, ${BASE_TIME}, ${BASE_TIME}, ${null})`);
  handle.db.run(sql`INSERT INTO pipelines (id, name, position, created_at, updated_at, archived_at) VALUES (${"gone"}, ${"Gone"}, ${6}, ${BASE_TIME}, ${BASE_TIME}, ${BASE_TIME})`);
  handle.db.run(sql`INSERT INTO pipelines (id, name, position, created_at, updated_at) VALUES (${"empty"}, ${"Empty"}, ${7}, ${BASE_TIME}, ${BASE_TIME})`);
  handle.db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, instructions_summary, is_terminal, plan_mode, agent_id)
    VALUES (${"draft"}, ${"extra"}, ${0}, ${"Draft"}, ${"agent"}, ${"write"}, ${"Drafts the notes."}, ${0}, ${1}, ${"0198a000-0000-7000-8000-00000000c001"})`);
  handle.db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal, agent_id)
    VALUES (${"orphan"}, ${"extra"}, ${1}, ${"Orphan"}, ${"agent"}, ${null}, ${0}, ${"0198a000-0000-7000-8000-0000000000ff"})`);
  handle.db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal)
    VALUES (${"shipit"}, ${"extra"}, ${2}, ${"Ship"}, ${"builtin"}, ${null}, ${1})`);
  handle.db.run(sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, target, position)
    VALUES (${uuidv7()}, ${"extra"}, ${"draft"}, ${"done"}, ${"Drafted"}, ${"shipit"}, ${0})`);
  handle.db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${"runtimes.enabled.claude"}, ${"false"}, ${BASE_TIME})`);
  handle.db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${"runtimes.enabled.codex"}, ${"1"}, ${BASE_TIME})`);
}

// ── The scenarios ─────────────────────────────────────────────

interface Scenario {
  name: string;
  env: () => Record<string, string>;
  steps: () => Step[];
}

const SCOPES = (): string =>
  JSON.stringify([
    { kind: "project", id: PROJECT_SCOPE, name: "Payments app" },
    { kind: "workspace", id: WORKSPACE_SCOPE, name: "api — main" },
    { kind: "container", id: CONTAINER_SCOPE, name: "Q3 \ud83d" },
    { kind: "team", id: "x", name: "not a kind" },
    { kind: "project", id: "", name: "no id" },
    "not an object",
  ]);

const address = (writes?: string[], extra: Record<string, unknown> = {}): string => {
  const minted = writes ? bridge.tokenFor(item.id, writes as Parameters<AgentWriteBridge["tokenFor"]>[1]) : bridge.tokenFor(item.id);
  return JSON.stringify({ ...minted, url: `${recorder.url}/agent-write`, ...extra });
};

const scenarios: Scenario[] = [
  {
    name: "a working turn, every tool listed",
    env: () => ({
      EO_MCP_DB_PATH: dbPath,
      EO_MCP_COMMENT_ENABLED: "1",
      EO_MCP_CONFIG_ENABLED: "1",
      EO_MCP_FULL_THREAD_ENABLED: "1",
      EO_MCP_RUNTIME_ROOT: join(scratch, "runtimes"),
      EO_MCP_RUN_ID: "0198a000-0000-7000-8000-00000000d001",
      EO_MCP_RUN_DIRECTORY: scratch,
      EO_MCP_MEMORY_SCOPES: SCOPES(),
      EO_MCP_MEMORY_NOTE_ENABLED: "1",
      EO_MCP_WRITE_BRIDGE: address(),
      EO_MCP_SKILLS: JSON.stringify(["deploy", "", 3]),
    }),
    steps: () => [
      ...handshake(),
      ...protocol(),
      // Reads of items.
      call("item_detail", { key: item.key }),
      call("ticket_detail", { key: `  ${item.key}\n` }),
      call("item_detail", { key: feature.key }),
      call("item_detail", { key: other.key }),
      call("item_detail", { key: finished.key }),
      call("item_detail", { key: odd.key }),
      call("item_detail", { key: "EO-99999" }),
      call("item_detail", { key: "Null spec" }),
      call("thread_read", { key: item.key }),
      call("thread_read", { key: other.key }),
      call("thread_read", { key: "nope" }),
      call("thread_read", { key: "" }),
      // The thread's null and bad specs, found by key.
      ...["Null spec", "Bad spec"].map((title) => step({ jsonrpc: "2.0", id: nextId++, method: "tools/call", params: { name: "item_detail", arguments: { key: `__${title}__` } } })),
      // Exchanges.
      call("comment_read", { commentId: rootComment }),
      call("comment_read", { commentId: ` ${cycleComment} ` }),
      call("comment_read", { commentId: busyRoot }),
      call("comment_read", { commentId: "0198a000-0000-7000-8000-000000000000" }),
      // Searches.
      call("comment_search", { key: item.key, pattern: "spec" }),
      call("comment_search", { key: item.key, pattern: "^$" }),
      call("comment_search", { key: item.key, pattern: "zzz-no-such-thing" }),
      call("comment_search", { key: crowded.key, pattern: "needle" }),
      call("comment_search", { key: crowded.key, pattern: "beyond the cap" }),
      call("comment_search", { key: crowded.key, pattern: "with emoji" }),
      call("comment_search", { key: crowded.key, pattern: "\\bs\\b|k\\b|\u00e5|\u00df" }),
      call("comment_search", { key: crowded.key, pattern: "(?<w>needle) reply 4\\k<w>?" }),
      call("comment_search", { key: crowded.key, pattern: "(a+)+$" }),
      call("comment_search", { key: "EO-404", pattern: "x" }),
      call("comment_search", { key: item.key, pattern: "THEN RAISE|\\u{41}|[\\w-]{3}\\8" }),
      // Files.
      ...Object.keys(attachments).map((name) => call("attachment_read", { attachmentId: attachments[name] })),
      call("attachment_read", { attachmentId: " " }),
      call("attachment_read", { attachmentId: "0198a000-0000-7000-8000-000000000001" }),
      // Memory.
      call("memory_read", {}),
      call("memory_read"),
      call("memory_read", { scope: PROJECT_SCOPE }),
      call("memory_read", { scope: WORKSPACE_SCOPE }),
      call("memory_read", { scope: CONTAINER_SCOPE }),
      call("memory_read", { scope: "x" }),
      call("memory_read", { entryId: memories["project"] }),
      call("memory_read", { entryId: memories["retired"] }),
      call("memory_read", { entryId: memories["retiredBare"] }),
      call("memory_read", { entryId: memories["foreign"] }),
      call("memory_read", { entryId: memories["far"] }),
      call("memory_read", { scope: PROJECT_SCOPE, entryId: memories["project"] }),
      call("memory_read", { scope: " " }),
      call("memory_read", { entryId: 3 }),
      call("memory_read", { other: 1 }),
      call("memory_read", []),
      // Configuration.
      call("pipeline_list", {}),
      call("pipeline_list", { x: 1 }),
      call("pipeline_read", { pipelineId: "default" }),
      call("pipeline_read", { pipelineId: " extra " }),
      call("pipeline_read", { pipelineId: "discussions" }),
      call("pipeline_read", { pipelineId: "empty" }),
      call("pipeline_read", { pipelineId: "nope" }),
      call("pipeline_read", {}),
      call("agents_list", {}),
      call("agents_list", null),
      call("agent_read", { name: "  éCRIVAIN " }),
      call("agent_read", { name: "architect" }),
      call("agent_read", { name: "Nobody" }),
      call("agent_read", { name: 1 }),
      call("runtimes_list", {}),
      call("runtimes_list", { all: true }),
      // Writes, each handed to EO and answered with what EO said.
      call("comment", { body: "Done.", mentions: ["user"], kind: "question", options: ["Yes", "No"], blocking: true }),
      call("comment", { body: "Key order: \ud83d", mentions: [], b: undefined }),
      call("comment", { body: "@@garbage" }),
      call("comment", { body: "@@bom" }),
      call("comment", { body: "@@nocode" }),
      call("comment", { body: "@@emptycode" }),
      call("comment", { body: "@@emptytext" }),
      call("comment", { body: "@@arraydata" }),
      call("comment", { body: "@@shadow" }),
      call("comment", { body: "@@notext" }),
      call("comment", { body: "@@nothing" }),
      call("comment", { body: "@@truncated" }),
      call("comment", { body: "x", kind: "rant" }),
      call("comment", { body: "x", mentions: [1] }),
      call("comment", { body: "x", blocking: "yes" }),
      call("comment", { body: 3 }),
      call("comment", { body: "x", options: "a" }),
      call("attachment_add", { paths: ["log.txt", "screens/a.png"], caption: "The run's output." }),
      call("attachment_add", { paths: [] }),
      call("attachment_add", { paths: [""] }),
      call("attachment_add", { paths: ["a"], caption: 1 }),
      call("attachment_add", { paths: ["a"], other: 1 }),
      call("memory_note", { scope: "project", text: "Tests run with pnpm test.", replaces: [memories["project"]] }),
      call("memory_note", { scope: "project", text: "x", replaces: "nope" }),
      call("memory_note", { scope: "project", text: "x", replaces: [1] }),
      call("memory_note", { scope: "project", text: "x", extra: true }),
      call("memory_note", { scope: 7, text: { numbers: [1e21, 0.1] } }),
      call("repository_checkout", { repository: "api", branch: "release/2.4" }),
      call("repository_checkout", { repository: "api", branch: " " }),
      call("repository_checkout", { repository: "api" }),
      call("skill_read", { slug: "deploy" }),
      call("skill_read", { slug: "" }),
      call("skill_read", { slug: "deploy", extra: 1 }),
      // Listed on a turn that could be reviewed, served on none of its own.
      call("skill_view", { slug: "deploy" }),
      call("skill_create", { slug: "a", description: "b", body: "c" }),
      call("module_change_prepare", {}),
      call("module_change_freeze", { stagingId: "s", summary: "t" }),
      ...argumentRefusals(item.key),
      ...unknownTools(),
      step({ jsonrpc: "2.0", id: nextId++, method: "tools/list" }),
    ],
  },
  {
    name: "a turn with nothing: no database, no bridge, nothing enabled",
    env: () => ({}),
    steps: () => [
      ...handshake(),
      call("item_detail", { key: "EO-1" }),
      call("ticket_detail", { key: "EO-1" }),
      call("thread_read", { key: "EO-1" }),
      call("comment_read", { commentId: "c" }),
      call("comment_search", { key: "EO-1", pattern: "x" }),
      call("comment_search", { key: "EO-1", pattern: "(" }),
      call("attachment_read", { attachmentId: "a" }),
      call("memory_read", {}),
      call("memory_note", { scope: "project", text: "x" }),
      call("comment", { body: "x" }),
      call("attachment_add", { paths: ["a"] }),
      call("repository_checkout", { repository: "a", branch: "b" }),
      call("skill_read", { slug: "a" }),
      call("skill_view", { slug: "a" }),
      call("skill_patch", { slug: "a" }),
      call("module_change_edit", { stagingId: "s", file: "module.js" }),
      ...["pipeline_list", "pipeline_read", "agents_list", "agent_read", "runtimes_list"].map((name) => call(name, {})),
      ...argumentRefusals("EO-1"),
      ...unknownTools(),
    ],
  },
  {
    name: "a learning review: a credential that names its writes, and a database that is not one",
    env: () => ({
      EO_MCP_DB_PATH: join(scratch, "not-a-database.db"),
      EO_MCP_COMMENT_ENABLED: "1",
      EO_MCP_FULL_THREAD_ENABLED: "1",
      EO_MCP_MEMORY_SCOPES: SCOPES(),
      EO_MCP_MEMORY_NOTE_ENABLED: "0",
      EO_MCP_WRITE_BRIDGE: address(["memory_note", "skill_view", "skill_patch", "module_change_edit"], { moduleChanges: true }),
    }),
    steps: () => [
      ...handshake(),
      call("comment", { body: "Not this turn's to post." }),
      call("attachment_add", { paths: ["a"] }),
      call("repository_checkout", { repository: "a", branch: "b" }),
      call("skill_read", { slug: "a" }),
      call("memory_note", { scope: "project", text: "A durable fact." }),
      call("memory_read", {}),
      call("memory_read", { scope: PROJECT_SCOPE }),
      call("memory_read", { entryId: "m" }),
      call("skill_view", { slug: "deploy" }),
      call("skill_view", { slug: "deploy", file: "references/a.md" }),
      call("skill_view", { slug: "deploy", extra: 1 }),
      call("skill_view", { file: "x" }),
      call("skill_view", { slug: 1 }),
      call("skill_patch", { slug: "deploy", edits: [{ old_text: "a", new_text: "b" }, { old_text: "c", new_text: "" }] }),
      call("skill_patch", { slug: "deploy", edits: [{ old_text: "a" }] }),
      call("skill_patch", { slug: "deploy", edits: [{ old_text: "a", new_text: "b", extra: 1 }] }),
      call("skill_patch", { slug: "deploy", edits: "a" }),
      call("skill_patch", { slug: "deploy", description: "When to load it.", old_text: "x", new_text: "y" }),
      call("skill_create", { slug: "a", description: "b", body: "c" }),
      call("skill_file_write", { slug: "a", path: "b", content: "c" }),
      call("skill_file_remove", { slug: "a", path: "b" }),
      call("module_change_edit", { stagingId: "s", file: "module.js", edits: [{ old_text: "a", new_text: "b" }] }),
      call("module_change_edit", { stagingId: "s", file: "module.js", contents: "x" }),
      call("module_change_edit", "s"),
      call("module_change_prepare", { moduleId: "m" }),
      call("module_change_freeze", { stagingId: "s", summary: "t", tests: [{ description: "d", source: "s" }], removeTests: ["x"] }),
      call("item_detail", { key: "EO-1" }),
      call("thread_read", { key: "EO-1" }),
      call("comment_read", { commentId: "c" }),
      call("comment_search", { key: "EO-1", pattern: "x" }),
      call("attachment_read", { attachmentId: "a" }),
      call("pipeline_list", {}),
    ],
  },
  {
    name: "a turn whose module changes are listed and whose configuration has no runtime root",
    env: () => ({
      EO_MCP_DB_PATH: dbPath,
      EO_MCP_CONFIG_ENABLED: "1",
      EO_MCP_RUN_ID: "run",
      EO_MCP_RUN_DIRECTORY: "",
      EO_MCP_MEMORY_SCOPES: JSON.stringify([{ kind: "project", id: PROJECT_SCOPE, name: "Payments app" }]),
      EO_MCP_WRITE_BRIDGE: address(undefined, { moduleChanges: true, extra: "ignored" }),
      EO_MCP_SKILLS: "[]",
    }),
    steps: () => [
      ...handshake(),
      call("runtimes_list", {}),
      call("memory_note", { scope: "project", text: "Listed, because the turn could be reviewed." }),
      call("module_change_prepare", {}),
      call("module_change_prepare", { moduleId: "m", other: 1 }),
      call("module_change_edit", { stagingId: "s", file: "module.js", content: "export default 1;" }),
      call("module_change_freeze", { stagingId: "s", summary: "t", tests: [{ description: "d", file: "tests/a.js" }] }),
      call("module_change_freeze", ["s"]),
      call("skill_view", { slug: "deploy" }),
      call("attachment_add", { paths: ["a"] }),
    ],
  },
  {
    name: "a runtime root that is not a directory",
    env: () => ({ EO_MCP_DB_PATH: dbPath, EO_MCP_CONFIG_ENABLED: "1", EO_MCP_RUNTIME_ROOT: join(scratch, "runtimes", "claude@2.1.0", "x") }),
    steps: () => [...handshake(), call("runtimes_list", {})],
  },
  ...[
    { name: "a bridge nobody listens on", bridge: () => JSON.stringify({ url: `http://127.0.0.1:${String(closedPort)}/agent-write`, token: "t" }) },
    { name: "a bridge over TLS nobody listens on", bridge: () => JSON.stringify({ url: `https://127.0.0.1:${String(closedPort)}/agent-write`, token: "t" }) },
    { name: "a bridge whose address is no URL", bridge: () => JSON.stringify({ url: "not a url", token: "t" }) },
    { name: "a bridge whose address carries credentials", bridge: () => JSON.stringify({ url: `HTTP://u:p@127.0.0.1:${String(closedPort)}`, token: "t" }) },
    { name: "a bridge of another scheme", bridge: () => JSON.stringify({ url: "ftp://127.0.0.1/x", token: "t" }) },
    { name: "a token that is not a header value", bridge: () => JSON.stringify({ url: `${recorder.url}/agent-write`, token: "a\nb\n " }) },
    { name: "a token beyond Latin-1", bridge: () => JSON.stringify({ url: `${recorder.url}/agent-write`, token: "a\ud83d\ude00" }) },
    { name: "a token the bridge did not mint, padded", bridge: () => JSON.stringify({ url: `${recorder.url}/agent-write`, token: "  forged\t" }) },
    { name: "a request to the wrong path", bridge: () => JSON.stringify({ url: `${recorder.url}/elsewhere?x=1#frag`, token: "t" }) },
    { name: "an address with writes that are not all strings", bridge: () => JSON.stringify({ url: `${recorder.url}/agent-write`, token: "t", writes: ["comment", 1] }) },
    { name: "an address that is not JSON", bridge: () => "{url:" },
    { name: "an address with an empty token", bridge: () => JSON.stringify({ url: `${recorder.url}/agent-write`, token: "" }) },
  ].map(
    (variant): Scenario => ({
      name: variant.name,
      env: () => ({ EO_MCP_COMMENT_ENABLED: "1", EO_MCP_WRITE_BRIDGE: variant.bridge(), EO_MCP_MEMORY_SCOPES: "{not json", EO_MCP_SKILLS: '"deploy"' }),
      steps: () => [...handshake(), call("comment", { body: "Hello." }), call("repository_checkout", { repository: "a", branch: "b" }), call("memory_read", {})],
    }),
  ),
];

// ── The comparison ────────────────────────────────────────────

describe.skipIf(why !== "")(`the Rust eo MCP server answers as eoServer.mjs${why ? ` (skipped: ${why})` : ""}`, () => {
  beforeAll(async () => {
    scratch = mkdtempSync(join(tmpdir(), "eo-rust-mcp-"));
    dbPath = join(scratch, "eo.db");
    handle = openDb(dbPath);
    runMigrations(handle.db, migrationsFolder);
    arrange();
    // Item keys a script names by title, for the two items whose spec breaks rendering.
    for (const title of ["Null spec", "Bad spec"]) {
      const key = handle.db.all<{ key: string }>(sql`SELECT key FROM items WHERE title = ${title}`)[0]?.key ?? "";
      keysByTitle[`__${title}__`] = key;
    }
    writeFileSync(join(scratch, "not-a-database.db"), "This is a text file, not SQLite.\n".repeat(200));
    mkdirSync(join(scratch, "runtimes"));
    for (const entry of ["claude@2.1.0", "codex@0.5.0.partial", "unrelated"]) mkdirSync(join(scratch, "runtimes", entry));
    mkdirSync(join(scratch, "runtimes", "claude@2.1.0", "x"));

    bridge = await startAgentWriteBridge(async (itemId, request, writes) => {
      if (request.tool === "repository_checkout") return { ok: false, code: "NO_SUCH_REPOSITORY", problem: "No repository by that name is on this item's project." };
      return { ok: true, text: `EO made the ${request.tool}.`, data: { tool: request.tool, onTheItem: itemId === item.id, writes: writes ?? null, args: request.args } };
    });
    recorder = await startRecorder(new URL(bridge.tokenFor(item.id).url).origin);
    const probe = createServer();
    await new Promise<void>((resolve) => probe.listen(0, "127.0.0.1", resolve));
    closedPort = (probe.address() as AddressInfo).port;
    await new Promise<void>((resolve) => probe.close(() => resolve()));
  });

  afterAll(async () => {
    await recorder.close();
    await bridge.close();
    handle.close();
    rmSync(scratch, { recursive: true, force: true, maxRetries: 20, retryDelay: 150 });
  });

  const keysByTitle: Record<string, string> = {};
  /** A script's stand-in for a key it could not know when it was written. */
  const resolveKeys = (steps: Step[]): Step[] =>
    steps.map((each) => ({ ...each, line: Object.entries(keysByTitle).reduce((line, [stand, key]) => line.split(stand).join(key), each.line) }));

  it.each(scenarios.map((scenario) => [scenario.name, scenario] as const))("%s", async (_name, scenario) => {
    const env = scenario.env();
    const steps = resolveKeys(scenario.steps());
    const fromNode = await drive(process.execPath, [nodeServer], env, steps, recorder);
    const fromRust = await drive(binary ?? "", [], env, steps, recorder);

    // Guards on the script itself: every line answered, and the writes really reached EO.
    expect(fromNode.lines.length).toBe(steps.reduce((total, each) => total + each.answers, 0));
    expect(fromRust.lines).toEqual(fromNode.lines);
    expect(fromRust.requests).toEqual(fromNode.requests);
  }, 120_000);

  it("is switched off by EO_RUST=off, EO_RUST_MCP=off and EO_RUST_OFF, and named by EO_MCP_SERVER_BINARY", () => {
    expect(rustMcpServerPath({ EO_RUST: "off" })).toBeNull();
    expect(rustMcpServerPath({ EO_RUST_MCP: "off" })).toBeNull();
    expect(rustMcpServerPath({ EO_RUST_OFF: "desktop-mcp-rs, eo-mcp-server" })).toBeNull();
    expect(rustMcpServerPath({ EO_RUST_OFF: "desktop-mcp-rs" })).toBe(binary);
    expect(rustMcpServerPath({ EO_MCP_SERVER_BINARY: binary ?? "" })).toBe(binary);
    expect(rustMcpServerPath({ EO_MCP_SERVER_BINARY: join(tmpdir(), "no-such-binary") })).toBeNull();
  });
});
