import { request as httpRequest } from "node:http";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { linuxBasicKey, linuxKeyringKey } from "../secrets/osCrypt.js";
import { createAdminMcpHost, type AdminMcpHost, type AdminMcpLease } from "../mcpHost/admin.js";
import { remoteToolAnswer } from "../mcpHost/remote.js";
import { holdTo, startPortedBackend, type PortedBackend } from "../testing/portedRecorder.js";
import type { ShellHello } from "./link.js";

/**
 * EO's two MCP hosts as the TypeScript serves them, for the Rust core's (rust/eo-core/src/core/mcp,
 * rust/CORE.md W4): the `mcp:*` channels the router answers, and a client's HTTP traffic with
 * both listeners, request by request, with each answer's status, the headers a client reads and
 * its body (a server-sent event's data, parsed). apps/shell's `tests/ported/mcp.rs` replays them
 * against the core.
 *
 * A `tools/call` the core hands the backend to run (`ask mcpTool`, `mcpHost/remote.ts`): the
 * recording says what the core must ask and what the backend answers, and this file checks that
 * `remoteToolAnswer`, given that ask, answers exactly what the TypeScript host sent the client.
 * The tools called are ones whose answer does not depend on the run (a guide, refusals), so the
 * file is the same every time it is recorded. Ports, bearers and session ids are recorded as
 * `<port>`, `<token>`, `<admin:A>` and `<session#n>`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const KEYCHAIN: ShellHello["keychain"] = {
  scheme: "linux",
  v10: linuxBasicKey().toString("base64"),
  v11: linuxKeyringKey("ported mcp keyring").toString("base64"),
  backend: "gnome_libsecret",
  available: true,
};

type Host = "external" | "admin";

interface Exchange {
  request: { host: Host; method: string; path: string; headers: Record<string, string>; body?: string };
  status: number;
  headers: Record<string, string>;
  body?: string;
  events?: unknown[];
  asks?: { args: unknown; result: unknown }[];
}

type Step =
  | { channel: string; payload?: unknown; result: unknown }
  | { lease: string; agentId?: string; directory?: string | null }
  | { release: string }
  | Exchange;

let backend: PortedBackend;
let admin: AdminMcpHost;
const steps: Step[] = [];
const leases = new Map<string, AdminMcpLease>();
const sessions = new Map<string, string>();
let externalPort = 0;
let token = "";
/** Tokens a regeneration replaced, oldest first: `<token-before#n>`. */
const before: string[] = [];
let lastSession = "";

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend({ keychain: KEYCHAIN });
  await backend.invoke("engine:pause", { cancelRunning: true });
  admin = createAdminMcpHost({ db: backend.db, version: backend.hello.version });
  await admin.start();
});

afterAll(async () => {
  await admin.stop();
  await backend.invoke("mcp:setConfig", { enabled: false });
  await backend.stop();
});

const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;

/** Ports, bearers and session ids as the recording names them. */
function normal(value: unknown): unknown {
  if (typeof value === "string") {
    let out = value;
    if (token !== "") out = out.split(token).join("<token>");
    for (const [index, old] of before.entries()) out = out.split(old).join(`<token-before#${index + 1}>`);
    for (const [name, lease] of leases) out = out.split(lease.token).join(`<admin:${name}>`);
    const adminPort = Number(new URL(admin.endpoint()?.url ?? "http://127.0.0.1:1/").port);
    out = out.replace(/127\.0\.0\.1:(\d+)|localhost:(\d+)/g, (whole, a: string | undefined, b: string | undefined) => {
      const port = Number(a ?? b);
      const label = port === externalPort ? "<port>" : port === adminPort ? "<admin-port>" : String(port);
      return whole.replace(String(port), label);
    });
    out = out.replace(UUID, (id) => {
      for (const [name, real] of sessions) if (real === id) return name;
      return id;
    });
    return out;
  }
  if (typeof value === "number" && value === externalPort && externalPort !== 0) return "<port>";
  if (Array.isArray(value)) return value.map(normal);
  if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, normal(entry)]));
  return value;
}

async function channel(name: string, payload?: unknown): Promise<unknown> {
  const result = (await backend.invoke(name, payload)) as { ok: boolean; data?: { listeningPort?: number | null; token?: string | null } };
  if (result.ok && result.data) {
    if (typeof result.data.listeningPort === "number") externalPort = result.data.listeningPort;
    if (typeof result.data.token === "string") {
      if (token !== "" && token !== result.data.token) before.push(token);
      token = result.data.token;
    }
  }
  steps.push({ channel: name, ...(payload === undefined ? {} : { payload }), result: normal(result) });
  return result;
}

function portOf(host: Host): number {
  return host === "external" ? externalPort : Number(new URL(admin.endpoint()?.url ?? "").port);
}

interface Sent {
  method?: string;
  path?: string;
  headers?: Record<string, string>;
  body?: unknown;
  /** Read the head only and hang up, for a stream that does not end. */
  headOnly?: boolean;
  /** The bearer: the outside client's, a lease's, a literal, or none. */
  bearer?: string | null;
  session?: string;
  /** The asks the core is to make for this request, built by the caller. */
  asks?: unknown[];
}

const STANDARD = { accept: "application/json, text/event-stream", "content-type": "application/json" };

function bearerFor(host: Host, bearer: string | null | undefined): string | null {
  if (bearer === null) return null;
  if (bearer === undefined) return host === "external" ? token : "";
  return leases.get(bearer)?.token ?? bearer;
}

async function http(host: Host, sent: Sent): Promise<Exchange> {
  const port = portOf(host);
  const headers: Record<string, string> = { host: `127.0.0.1:${port}`, ...(sent.method === "GET" || sent.method === "DELETE" ? {} : STANDARD), ...(sent.headers ?? {}) };
  const bearer = bearerFor(host, sent.bearer);
  if (bearer !== null && bearer !== "") headers.authorization = `Bearer ${bearer}`;
  if (sent.session !== undefined) headers["mcp-session-id"] = sessions.get(sent.session) ?? sent.session;
  const body = sent.body === undefined ? undefined : typeof sent.body === "string" ? sent.body : JSON.stringify(sent.body);
  const method = sent.method ?? "POST";
  const path = sent.path ?? "/mcp";
  const answer = await new Promise<{ status: number; headers: Record<string, string>; text: string }>((resolve, reject) => {
    const req = httpRequest({ host: "127.0.0.1", port, method, path, headers: { ...headers, ...(body === undefined ? {} : { "content-length": String(Buffer.byteLength(body)) }) }, setHost: false }, (res) => {
      const picked: Record<string, string> = {};
      for (const name of ["content-type", "cache-control", "mcp-session-id", "www-authenticate"]) {
        const value = res.headers[name];
        if (typeof value === "string") picked[name] = value;
      }
      if (sent.headOnly === true) {
        res.destroy();
        resolve({ status: res.statusCode ?? 0, headers: picked, text: "" });
        return;
      }
      const chunks: Buffer[] = [];
      res.on("data", (chunk: Buffer) => chunks.push(chunk));
      res.on("end", () => resolve({ status: res.statusCode ?? 0, headers: picked, text: Buffer.concat(chunks).toString("utf8") }));
      res.on("error", reject);
    });
    req.on("error", reject);
    if (body !== undefined) req.write(body);
    req.end();
  });
  const opened = answer.headers["mcp-session-id"];
  if (opened !== undefined && ![...sessions.values()].includes(opened)) {
    lastSession = `<session#${sessions.size + 1}>`;
    sessions.set(lastSession, opened);
  }
  const exchange: Exchange = {
    request: { host, method, path, headers: normal(headers) as Record<string, string>, ...(body === undefined ? {} : { body: normal(body) as string }) },
    status: answer.status,
    headers: normal(answer.headers) as Record<string, string>,
  };
  if ((answer.headers["content-type"] ?? "").startsWith("text/event-stream")) {
    exchange.events = sent.headOnly === true ? [] : answer.text
      .split("\n\n")
      .filter((block) => block.startsWith("event: message"))
      .map((block) => normal(JSON.parse(block.split("\n").find((line) => line.startsWith("data: "))!.slice(6))));
  } else if (answer.text !== "" || sent.headOnly !== true) {
    exchange.body = normal(answer.text) as string;
  }
  if (sent.asks !== undefined) {
    // What the core asks the backend for each tool call, answered as this host answered it.
    const results = (exchange.events ?? []).map((event) => (event as { result?: unknown }).result).filter((result) => result !== undefined);
    const calls = sent.asks.map((args, index) => ({ args: normal(args), result: results[results.length - sent.asks!.length + index] }));
    exchange.asks = calls;
    const answerer = remoteToolAnswer({ db: backend.db, callCore: () => Promise.resolve(null) });
    for (const [index, args] of sent.asks.entries()) {
      expect(normal(await answerer(args)), `remoteToolAnswer for ${JSON.stringify(args)}`).toEqual(calls[index]!.result);
    }
  }
  steps.push(exchange);
  return exchange;
}

function initialize(id: number, client = "recorder"): unknown {
  return { jsonrpc: "2.0", id, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: client, version: "1.0.0" } } };
}

function rpc(id: number | string, method: string, params?: unknown): unknown {
  return { jsonrpc: "2.0", id, method, ...(params === undefined ? {} : { params }) };
}

function externalAsk(name: string, args?: unknown, dangerousOperations = false): unknown {
  return { audience: "external", client: "recorder", name, ...(args === undefined ? {} : { arguments: args }), dangerousOperations, actingAgentId: null, pathsFrom: { kind: "anywhere" } };
}

describe("EO's MCP hosts, as a client meets them", () => {
  it("answer as the TypeScript does", { timeout: 120_000 }, async () => {
    // The Settings screen's channels, and the external host turned on.
    await channel("mcp:getStatus");
    await channel("mcp:getStatus", null);
    await channel("mcp:setConfig");
    await channel("mcp:setConfig", { enabled: "yes" });
    await channel("mcp:setConfig", { port: 80 });
    await channel("mcp:setConfig", { port: 1.5, dangerousOperations: 1 });
    await channel("mcp:regenerateToken", {});
    await channel("mcp:setConfig", { enabled: true, port: 0 });
    await channel("mcp:getStatus");

    // What the listener refuses before the protocol sees it.
    await http("external", { bearer: null, body: initialize(1) });
    await http("external", { bearer: "not-the-token", body: initialize(1) });
    await http("external", { path: "/other", body: initialize(1) });
    await http("external", { method: "PUT", body: initialize(1) });
    await http("external", { headers: { host: "evil.example:80" }, body: initialize(1) });
    await http("external", { headers: { origin: "https://evil.example" }, body: initialize(1) });
    await http("external", { body: "{not json" });
    await http("external", { body: rpc(1, "tools/list") });
    await http("external", { method: "GET", headers: { accept: "text/event-stream" } });

    // What the transport refuses on the way to a session.
    await http("external", { headers: { accept: "application/json" }, body: initialize(1) });
    await http("external", { headers: { "content-type": "text/plain" }, body: initialize(1) });
    await http("external", { body: [initialize(1), initialize(2)] });

    // A session, and what it answers.
    await http("external", { body: initialize(1) });
    const one = lastSession;
    await http("external", { session: one, body: { jsonrpc: "2.0", method: "notifications/initialized" } });
    await http("external", { session: one, body: rpc(2, "tools/list") });
    await http("external", { session: one, body: rpc(3, "prompts/list") });
    await http("external", { session: one, body: rpc(4, "prompts/get", { name: "eo_orient" }) });
    await http("external", { session: one, body: rpc(5, "prompts/get", { name: "nope" }) });
    await http("external", { session: one, body: rpc(6, "prompts/get", {}) });
    await http("external", { session: one, body: rpc(7, "ping") });
    await http("external", { session: one, body: rpc(8, "resources/list") });
    await http("external", { session: one, body: rpc(9, "tools/list", { cursor: 5 }) });
    await http("external", { session: one, body: rpc("ten", "tools/call", { name: "eo_guide", arguments: { name: "eo_unblock" } }), asks: [externalAsk("eo_guide", { name: "eo_unblock" })] });
    await http("external", { session: one, body: rpc(11, "tools/call", { name: "no_such_tool" }), asks: [externalAsk("no_such_tool")] });
    await http("external", { session: one, body: rpc(12, "tools/call", { name: "ticket_delete", arguments: { ticketId: "x" } }), asks: [externalAsk("ticket_delete", { ticketId: "x" })] });
    await http("external", { session: one, body: rpc(13, "tools/call", { name: "eo_guide", arguments: { name: "nope" } }), asks: [externalAsk("eo_guide", { name: "nope" })] });
    await http("external", { session: one, body: rpc(14, "tools/call", {}) });
    await http("external", { session: one, body: rpc(15, "tools/call", { name: "eo_guide", arguments: 3 }) });
    await http("external", { session: one, body: rpc(16, "tools/call") });
    await http("external", { session: one, body: [rpc(17, "ping"), rpc(18, "tools/call", { name: "eo_guide" })], asks: [externalAsk("eo_guide")] });
    await http("external", { session: one, body: { jsonrpc: "1.0", id: 19, method: "ping" } });
    await http("external", { session: one, body: rpc(20, "ping"), headers: { "mcp-protocol-version": "1999-01-01" } });
    await http("external", { session: one, body: initialize(21) });
    await http("external", { session: one, headers: { "content-type": "application/json; charset=utf-8" }, body: rpc(22, "ping") });
    await http("external", { session: "not-a-session", body: rpc(23, "ping") });
    await http("external", { session: one, method: "GET" });
    await http("external", { session: one, method: "GET", headers: { accept: "text/event-stream" }, headOnly: true });
    await http("external", { session: one, method: "DELETE" });
    await http("external", { session: one, body: rpc(24, "ping") });

    // The cap: eight sessions, and no ninth.
    for (let index = 0; index < 8; index++) await http("external", { body: initialize(100 + index, `client ${index}`) });
    await http("external", { body: initialize(200) });

    // A new token drops every session; the old one opens nothing.
    const replaced = token;
    await channel("mcp:regenerateToken");
    await http("external", { bearer: replaced, body: initialize(300) });
    await http("external", { body: initialize(301) });
    const two = lastSession;
    await http("external", { session: two, body: rpc(302, "ping") });

    // The gate, opened: the destructive tools are offered, and called.
    await channel("mcp:setConfig", { dangerousOperations: true });
    await http("external", { session: two, body: rpc(303, "tools/list") });
    await http("external", { session: two, body: rpc(304, "tools/call", { name: "ticket_delete", arguments: { ticketId: "no-such-ticket" } }), asks: [externalAsk("ticket_delete", { ticketId: "no-such-ticket" }, true)] });
    await channel("mcp:setConfig", { dangerousOperations: false });

    // The administrative host: a bearer answers only while a lease names it.
    await http("admin", { bearer: "made-up", body: initialize(400) });
    leases.set("A", admin.endpoint()!.lease("agent-a", "/tmp/eo-turn-a"));
    steps.push({ lease: "A", agentId: "agent-a", directory: "/tmp/eo-turn-a" });
    leases.set("B", admin.endpoint()!.lease());
    steps.push({ lease: "B" });
    await http("admin", { bearer: "A", body: initialize(401, "claude-code") });
    const a = lastSession;
    await http("admin", { bearer: "A", session: a, body: rpc(402, "tools/list") });
    const adminAsk = (name: string, args: unknown, agent: string | null, directory: string | null): unknown => ({
      audience: "admin",
      client: "claude-code",
      name,
      arguments: args,
      dangerousOperations: true,
      actingAgentId: agent,
      pathsFrom: { kind: "directory", directory },
    });
    await http("admin", { bearer: "A", session: a, body: rpc(403, "tools/call", { name: "eo_guide", arguments: { name: "eo_orient" } }), asks: [adminAsk("eo_guide", { name: "eo_orient" }, "agent-a", "/tmp/eo-turn-a")] });
    await http("admin", { bearer: "B", body: initialize(404, "claude-code") });
    const b = lastSession;
    await http("admin", { bearer: "B", session: b, body: rpc(405, "tools/call", { name: "eo_guide", arguments: { name: "eo_submit_work" } }), asks: [adminAsk("eo_guide", { name: "eo_submit_work" }, null, null)] });
    // A session opened on one bearer is not another bearer's to use.
    await http("admin", { bearer: "B", session: a, body: rpc(406, "ping") });
    leases.get("A")!.release();
    steps.push({ release: "A" });
    await http("admin", { bearer: "A", session: a, body: rpc(407, "ping") });
    await http("admin", { bearer: "A", body: initialize(408, "claude-code") });
    await http("admin", { bearer: "B", session: b, body: rpc(409, "ping") });
    leases.get("B")!.release();
    steps.push({ release: "B" });
    await http("admin", { bearer: "B", session: b, body: rpc(410, "ping") });

    await channel("mcp:setConfig", { enabled: false });
    await channel("mcp:getStatus");

    holdTo("ported-mcp.json", { keychain: KEYCHAIN, version: backend.hello.version, steps });
  });
});
