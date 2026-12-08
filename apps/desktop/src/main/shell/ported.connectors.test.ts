import { createHash } from "node:crypto";
import { chmodSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import type { OsCryptKeys } from "../secrets/osCrypt.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite } from "../testing/portedRecorder.js";

/**
 * The MCP server catalogue and the connectors around it, as the TypeScript backend answers them,
 * for rust/eo-core/src/ported/connectors.rs (rust/eo-core/src/ported/PORTING.md): `mcpServers:list`,
 * `connectors:list`, `mcpServers:save`, `mcpServers:setEnabled`, `mcpServers:archive`,
 * `connectors:connectToken` and `connectors:disconnect` — the answer, the pushes, the rows, and
 * every file under userData they read or leave.
 *
 * The keychain is the case's, as in ported.secrets.test.ts: the recorder's hello is linux's
 * `basic_text`, which Electron reports unavailable, and a case may stand in another keychain the
 * shell could have found by swapping the keys `osCrypt.ts` is built with. Every case records the
 * keychain it ran under, and the replay builds its store from the same keys.
 *
 * And whether this desktop is signed in to an organisation is the call's. `isTheRecord()` in
 * `handlers.ts` is `resources.managed.client() === null`, the sign-in held in the backend's
 * memory; a call marked `signedIn` runs with a client there (`createManagedDirectory` stood in),
 * which is also what makes `isReplica(db)` answer true (`remote.linked()` is `transport() !==
 * null`, and the transport is the same `managed.client()`). The replay answers the shell's
 * `isReplica` question from the same mark.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const keychain = vi.hoisted(() => ({ current: null as OsCryptKeys | null }));
const signedIn = vi.hoisted(() => ({ current: false }));

vi.mock("../secrets/osCrypt.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../secrets/osCrypt.js")>();
  return {
    ...original,
    createOsCryptStore: (given: OsCryptKeys) =>
      original.createOsCryptStore({
        get scheme() {
          return (keychain.current ?? given).scheme;
        },
        get v10() {
          return (keychain.current ?? given).v10;
        },
        get v11() {
          return (keychain.current ?? given).v11;
        },
        get backend() {
          return (keychain.current ?? given).backend;
        },
        get available() {
          return (keychain.current ?? given).available;
        },
      }),
  };
});

vi.mock("../managed/directory.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../managed/directory.js")>();
  return {
    ...original,
    createManagedDirectory: (...args: Parameters<typeof original.createManagedDirectory>) => {
      const real = original.createManagedDirectory(...args);
      return {
        // A client nothing calls: these channels ask only whether there is one.
        client: () => (signedIn.current ? (Object.freeze({}) as ReturnType<typeof real.client>) : real.client()),
      };
    },
  };
});

const { createOsCryptStore, darwinKey, linuxBasicKey, linuxKeyringKey } = await vi.importActual<typeof import("../secrets/osCrypt.js")>("../secrets/osCrypt.js");

/** Every table these channels read. */
const TABLES = ["app_settings", "mcp_servers", "agents", "agent_mcp_servers", "skills", "agent_skills"];
const NOW = 1_760_000_000_000;
/** The directories under userData these channels read or keep files in. */
const ROOTS = ["module-secrets", "organisation-secrets", "mcp-server-secrets"];

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const GITHUB = id(0x61);
const LINEAR = id(0x62);
const SLACK = id(0x63);
const OLD = id(0x64);
const OFF = id(0x65);
const ZENDESK = id(0x66);
const NOTION = id(0x67);
const REPO_ROW = id(0x68);
const PAIR = id(0x69);
const PLAIN = id(0x6a);
const BAD_SERVER = "not/an id";
const GONE = id(0x99);
const ORG_ONLY = id(0x9a);

const IMPLEMENTER = id(0x71);
const IMPLEMENTER_OFF = id(0x72);
const IMPLEMENTER_OLD = id(0x73);
const REVIEWER = id(0x74);
const SECOND_IMPLEMENTER = id(0x75);

const KEYCHAINS: Record<string, OsCryptKeys> = {
  recorder: { scheme: "linux", v10: linuxBasicKey(), v11: null, backend: "basic_text", available: false },
  keyring: { scheme: "linux", v10: linuxBasicKey(), v11: linuxKeyringKey("ported keyring password"), backend: "gnome_libsecret", available: true },
  plainText: { scheme: "linux", v10: linuxBasicKey(), v11: null, backend: "basic_text", available: true },
  noKeys: { scheme: "linux", v10: null, v11: null, backend: "kwallet5", available: true },
  darwin: { scheme: "darwin", v10: darwinKey("ported keychain password"), v11: null, backend: "keychain", available: true },
};

const asHello = (keys: OsCryptKeys): Record<string, unknown> => ({
  scheme: keys.scheme,
  v10: keys.v10 === null ? null : keys.v10.toString("base64"),
  v11: keys.v11 === null ? null : keys.v11.toString("base64"),
  backend: keys.backend,
  available: keys.available,
});

/** What `keys` writes for `plain`: linux and darwin's formats are deterministic. */
const encrypted = (keys: OsCryptKeys, plain: string): Buffer => createOsCryptStore({ ...keys, available: true }).encryptString(plain);

type Entry = { path: string; dir: true } | { path: string; base64: string; mode: number };

const file = (path: string, content: Buffer | string, mode = 0o600): Entry => ({
  path,
  base64: (typeof content === "string" ? Buffer.from(content, "utf8") : content).toString("base64"),
  mode,
});
const dir = (path: string): Entry => ({ path, dir: true });
const json = (value: unknown): string => JSON.stringify(value);

function listFiles(userData: string): Entry[] {
  const out: Entry[] = [];
  const walk = (relative: string): void => {
    const absolute = join(userData, relative);
    const stat = lstatSync(absolute);
    if (stat.isDirectory()) {
      out.push({ path: relative, dir: true });
      for (const name of readdirSync(absolute).sort()) walk(`${relative}/${name}`);
    } else out.push({ path: relative, base64: readFileSync(absolute).toString("base64"), mode: stat.mode & 0o777 });
  };
  for (const root of ROOTS) if (existsSync(join(userData, root))) walk(root);
  return out.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

function arrange(userData: string, entries: Entry[]): void {
  for (const root of ROOTS) rmSync(join(userData, root), { recursive: true, force: true });
  for (const entry of entries) {
    const absolute = join(userData, entry.path);
    if ("dir" in entry) mkdirSync(absolute, { recursive: true });
    else {
      mkdirSync(dirname(absolute), { recursive: true });
      writeFileSync(absolute, Buffer.from(entry.base64, "base64"));
      chmodSync(absolute, entry.mode);
    }
  }
}

interface ServerFields {
  description?: unknown;
  transport?: unknown;
  command?: unknown;
  args?: unknown;
  url?: unknown;
  headers?: unknown;
  authKind?: unknown;
  bearer?: unknown;
  envNames?: unknown;
  enabled?: unknown;
  createdAt?: unknown;
  updatedAt?: unknown;
  archivedAt?: unknown;
  connector?: unknown;
}

/** Rows, written raw with fixed ids and times. */
function rows(db: Db) {
  return {
    server(serverId: string, name: unknown, fields: ServerFields = {}): void {
      const has = (key: keyof ServerFields): boolean => key in fields;
      db.run(sql`INSERT INTO mcp_servers (id, name, description, transport, command, args, url, headers, auth_kind, bearer_token_env_name, env_names, enabled, created_at, updated_at, archived_at, connector)
        VALUES (${serverId}, ${name}, ${has("description") ? fields.description : ""}, ${has("transport") ? fields.transport : "stdio"},
          ${has("command") ? fields.command : "npx"}, ${has("args") ? fields.args : "[]"}, ${has("url") ? fields.url : null}, ${has("headers") ? fields.headers : "{}"},
          ${has("authKind") ? fields.authKind : "header"}, ${has("bearer") ? fields.bearer : null}, ${has("envNames") ? fields.envNames : "[]"},
          ${has("enabled") ? fields.enabled : 1}, ${has("createdAt") ? fields.createdAt : 1_000}, ${has("updatedAt") ? fields.updatedAt : 2_000},
          ${has("archivedAt") ? fields.archivedAt : null}, ${has("connector") ? fields.connector : null})`);
    },
    agent(agentId: string, role: string, fields: { enabled?: number; archivedAt?: number | null; config?: string } = {}): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, archived_at, deleted_at, project_id, updated_at, revision)
        VALUES (${agentId}, ${`Agent ${agentId.slice(-2)}`}, ${role}, ${"claude"}, ${"a-model"}, ${"Work."}, ${fields.config ?? "{}"}, ${fields.enabled ?? 1}, ${fields.archivedAt ?? null}, ${null}, ${null}, 0, 0)`);
    },
    attached(agentId: string, serverId: string): void {
      db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agentId}, ${serverId}, ${3_000})`);
    },
    skill(skillId: string, slug: string): void {
      db.run(sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, project_id, created_at, updated_at, local_changed_at, archived_at, created_by, locked)
        VALUES (${skillId}, ${slug}, ${slug}, ${"When."}, ${"Do."}, ${"[]"}, 0, 1, ${"global"}, ${null}, ${null}, 1000, 2000, 2000, ${null}, ${"person"}, 0)`);
    },
    attachedSkill(agentId: string, skillId: string): void {
      db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, ${skillId}, ${3_000})`);
    },
    policy(value: unknown): void {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${"policy.published"}, ${JSON.stringify(value)}, ${1})`);
    },
  };
}

type Rows = ReturnType<typeof rows>;

/** A call: the channel, its payload (absent is none at all), and whether a client is signed in. */
type Call = [string, unknown?, { signedIn?: true }?];

interface Arranged {
  what: string;
  keychain?: keyof typeof KEYCHAINS;
  rows?: (r: Rows) => void;
  files?: Entry[];
  calls: Call[];
}

const secretFile = (serverId: string, name: string, content: Buffer | string): Entry => file(`mcp-server-secrets/${serverId}/secret-${name}.bin`, content);

const SLACK_SETUP = { label: "Slack", kind: "token", secretNames: ["SLACK_TOKEN"], oauth: null };
const PAIR_SETUP = { label: "Pair", kind: "token", secretNames: ["PAIR_A", "PAIR_B"], oauth: null };
const NOTION_SETUP = {
  label: "Notion",
  kind: "oauth",
  secretNames: ["NOTION_TOKEN"],
  oauth: { authorizeUrl: "https://api.notion.com/v1/oauth/authorize", tokenUrl: "https://api.notion.com/v1/oauth/token", clientId: "eo", scopes: ["read"], tokenSecretName: "NOTION_TOKEN" },
  sideEffects: true,
};
const ZENDESK_SETUP = { label: "zendesk helpdesk", kind: "none", secretNames: [], oauth: null, extra: "dropped" };

/** The catalogue most cases start from. */
function catalogue(r: Rows): void {
  r.server(GITHUB, "github", { command: "npx", args: json(["-y", "@modelcontextprotocol/server-github"]), envNames: json(["GITHUB_TOKEN", "GITHUB_HOST"]), description: "  reads your repositories  " });
  r.server(LINEAR, "linear", {
    transport: "http",
    command: null,
    url: " https://mcp.linear.app/mcp ",
    headers: json({ "X-Team": "eng", "1": "first" }),
    authKind: "bearer",
    bearer: "LINEAR_TOKEN",
    envNames: json(["LINEAR_TOKEN"]),
  });
  r.server(SLACK, "slack", { transport: "sse", command: null, url: "https://slack.example:8443/sse?x=1", authKind: "none", envNames: json(["SLACK_TOKEN"]), connector: json(SLACK_SETUP) });
  r.server(OLD, "old", { archivedAt: 5_000, connector: json({ label: "Old", kind: "token", secretNames: ["OLD_TOKEN"] }) });
  r.server(OFF, "off-server", { enabled: 0, transport: "http", command: null, url: "http://127.0.0.1:3000", authKind: "basic" });
  r.server(ZENDESK, "zendesk", { connector: json(ZENDESK_SETUP), description: "reads and replies to your tickets" });
  r.server(NOTION, "notion", { transport: "http", command: null, url: "https://mcp.notion.com/mcp", envNames: json(["NOTION_TOKEN"]), connector: json(NOTION_SETUP) });
  r.server(REPO_ROW, "repo", { connector: json({ label: "My repo", kind: "token", secretNames: ["REPO_TOKEN"] }) });
  r.server(PAIR, "pair", { envNames: json(["PAIR_A", "PAIR_B"]), connector: json(PAIR_SETUP) });
  r.server(PLAIN, "plain", { connector: json({ label: "Broken", kind: "smoke" }) });
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * A case with the ids its writes minted (`uuidv7()`, random past the frozen clock) renamed, in
 * the order they first appear, to fixed ids of the same shape, so the recording is the same on
 * every run. An id the case arranged or asked with is kept: the replay matches minted ids by
 * order, exactly as they are renamed here.
 */
function steadied<T extends { tables: unknown; calls: { payload?: unknown }[]; after: unknown }>(recorded: T): T {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const asked of recorded.calls) collect(asked.payload);
  const names = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (!UUID.test(value) || known.has(value)) return value;
      const name = names.get(value) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
      names.set(value, name);
      return name;
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  // A payload's strings are all known, so a call is renamed whole.
  return { ...recorded, calls: rename(recorded.calls) as T["calls"], after: rename(recorded.after) as T["after"] };
}

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch while these cases write.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  keychain.current = null;
  signedIn.current = false;
  await backend.stop();
});

describe("the MCP servers and connectors the shell answers in Rust", () => {
  it("answer, write and leave files as the TypeScript backend does", async () => {
    const db = backend.db;
    const userData = backend.hello.userDataPath;
    const r = rows(db);
    const keyring = KEYCHAINS.keyring!;

    const published = {
      allowedBackends: null,
      mcpServers: [
        { id: GITHUB, name: "github", config: { transport: "stdio", command: "npx", args: [] }, envNames: ["GITHUB_TOKEN"] },
        { id: ORG_ONLY, name: "jira", description: "reads Jira", config: { transport: "http", url: "https://jira.example/mcp", headers: {}, auth: { kind: "bearer", tokenEnvName: "JIRA_TOKEN" } } },
        { id: id(0x9b), name: "github-enterprise", config: { transport: "sse", url: "http://10.0.0.1:8080/sse", headers: { A: "b" }, auth: { kind: "none" } } },
      ],
      secretNames: ["JIRA_TOKEN"],
    };

    const cases: Arranged[] = [
      {
        what: "nothing at all, and every refusal of the lists",
        calls: [
          ["mcpServers:list"],
          ["mcpServers:list", {}],
          ["mcpServers:list", { includeArchived: true }],
          ["mcpServers:list", null],
          ["mcpServers:list", []],
          ["mcpServers:list", "x"],
          ["mcpServers:list", { includeArchived: 1 }],
          ["mcpServers:list", { includeArchived: null }],
          ["connectors:list"],
          ["connectors:list", {}],
          ["connectors:list", { role: null }],
          ["connectors:list", { role: "implementer" }],
          ["connectors:list", null],
          ["connectors:list", { role: 5 }],
          ["connectors:list", [1]],
        ],
      },
      {
        what: "a catalogue under a keyring: secrets set, unreadable and stray, organisation secrets, variables",
        keychain: "keyring",
        rows: (r) => {
          catalogue(r);
          r.agent(IMPLEMENTER, "implementer");
          r.attached(IMPLEMENTER, SLACK);
        },
        files: [
          secretFile(GITHUB, "GITHUB_TOKEN", encrypted(keyring, "ghp_secret")),
          secretFile(GITHUB, "GITHUB_HOST", Buffer.from("v11 not a ciphertext")),
          secretFile(GITHUB, "UNDECLARED", encrypted(keyring, "x")),
          secretFile(GITHUB, "1BAD", encrypted(keyring, "x")),
          file(`mcp-server-secrets/${GITHUB}/notes.txt`, "nothing"),
          secretFile(SLACK, "SLACK_TOKEN", encrypted(keyring, "xoxb")),
          secretFile(PAIR, "PAIR_A", encrypted(keyring, "a")),
          secretFile(NOTION, "NOTION_TOKEN", Buffer.from("garbage")),
          file("organisation-secrets/secret-ORG_TOKEN.bin", encrypted(keyring, "org")),
          file("organisation-secrets/secret-A_ORG.bin", encrypted(keyring, "org")),
          file("organisation-secrets/secret-BROKEN.bin", Buffer.from("v11 not a ciphertext")),
          file("organisation-secrets/other.txt", "x"),
          file("module-secrets/variable-SHARED.json", json({ value: "x" })),
          file("module-secrets/variable-ANOTHER.json", json({ value: "y", other: 1 })),
          file("module-secrets/variable-EMPTY.json", json({ value: "" })),
          file("module-secrets/variable-NUMBER.json", json({ value: 5 })),
          file("module-secrets/variable-BROKEN.json", "{"),
          file("module-secrets/variable-PATH.json", json({ value: "/bin" })),
          file("module-secrets/variable-eo_own.json", json({ value: "x" })),
          file("module-secrets/variable-Anthropic_Api_Key.json", json({ value: "x" })),
          file("module-secrets/variable-9LIVES.json", json({ value: "x" })),
          file("module-secrets/variable-__proto__.json", json({ value: "x" })),
          file("module-secrets/secret-NOT_A_VARIABLE.bin", encrypted(keyring, "x")),
          file(`module-secrets/steps/${createHash("sha256").update("step").digest("hex")}/variable-STEP_ONLY.json`, json({ value: "x" })),
        ],
        calls: [
          ["mcpServers:list", {}],
          ["mcpServers:list", { includeArchived: true }],
          ["mcpServers:list", { includeArchived: false, extra: 1 }],
          ["connectors:list", {}],
          ["connectors:list", { role: "implementer" }],
          ["connectors:list", { role: "reviewer" }],
        ],
      },
      {
        what: "the same catalogue with no keychain",
        rows: catalogue,
        files: [secretFile(GITHUB, "GITHUB_TOKEN", encrypted(keyring, "ghp_secret")), file("organisation-secrets/secret-ORG_TOKEN.bin", encrypted(keyring, "org"))],
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "a weak keychain",
        keychain: "plainText",
        rows: catalogue,
        files: [secretFile(SLACK, "SLACK_TOKEN", encrypted(KEYCHAINS.plainText!, "xoxb"))],
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "a keychain with no keys",
        keychain: "noKeys",
        rows: catalogue,
        files: [secretFile(SLACK, "SLACK_TOKEN", Buffer.from("plain, with no version prefix"))],
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "the macOS Keychain",
        keychain: "darwin",
        rows: catalogue,
        files: [secretFile(SLACK, "SLACK_TOKEN", encrypted(KEYCHAINS.darwin!, "xoxb"))],
        calls: [
          ["mcpServers:list", { includeArchived: true }],
          ["connectors:list", { role: null }],
        ],
      },
      {
        what: "who reaches a connector: the agents staffing a role, dispatchable ones only",
        keychain: "keyring",
        rows: (r) => {
          catalogue(r);
          r.agent(IMPLEMENTER, "implementer");
          r.agent(SECOND_IMPLEMENTER, "implementer");
          r.agent(IMPLEMENTER_OFF, "implementer", { enabled: 0 });
          r.agent(IMPLEMENTER_OLD, "implementer", { archivedAt: 9 });
          r.agent(REVIEWER, "reviewer");
          r.attached(IMPLEMENTER, SLACK);
          r.attached(SECOND_IMPLEMENTER, PAIR);
          r.attached(SECOND_IMPLEMENTER, OLD);
          r.attached(SECOND_IMPLEMENTER, GITHUB);
          r.attached(IMPLEMENTER_OFF, NOTION);
          r.attached(IMPLEMENTER_OLD, ZENDESK);
          r.attached(REVIEWER, ZENDESK);
          r.attached(REVIEWER, REPO_ROW);
          r.attached(IMPLEMENTER, GONE);
          r.skill(id(0x81), "a-skill");
          r.attachedSkill(IMPLEMENTER, id(0x81));
        },
        calls: [
          ["connectors:list", { role: "implementer" }],
          ["connectors:list", { role: "reviewer" }],
          ["connectors:list", { role: "nobody" }],
          ["connectors:list", { role: "" }],
        ],
      },
      {
        what: "labels in the order a person reads them, and capabilities in theirs",
        keychain: "keyring",
        rows: (r) => {
          const setup = (label: string) => json({ label, kind: "none" });
          r.server(id(0xa1), "b-one", { connector: setup("beta"), description: "" });
          r.server(id(0xa2), "b-two", { connector: setup("Beta"), description: "   " });
          r.server(id(0xa3), "alpha", { connector: setup("alpha") });
          r.server(id(0xa4), "under", { connector: setup("_under") });
          r.server(id(0xa5), "ten", { connector: setup("10 things") });
          r.server(id(0xa6), "two", { connector: setup("2 things") });
          r.server(id(0xa7), "zeta", { connector: setup("Zeta") });
          r.server(id(0xa8), "same-a", { connector: setup("Same") });
          r.server(id(0xa9), "same-b", { connector: setup("Same") });
          r.server(id(0xaa), "eo", { connector: setup("EO itself"), description: "" });
          r.server(id(0xab), "eo_admin", { connector: setup("Admin") });
          r.server(id(0xac), "off", { connector: setup("Off"), enabled: 0 });
        },
        calls: [["connectors:list", {}]],
      },
      {
        what: "a row named for a prototype property, with no words of its own",
        rows: (r) => r.server(id(0xb1), "constructor", { connector: json({ label: "Ctor", kind: "none" }) }),
        calls: [
          ["connectors:list", {}],
          ["mcpServers:list", {}],
        ],
      },
      {
        what: "a row named for a prototype property, described",
        rows: (r) => r.server(id(0xb1), "constructor", { connector: json({ label: "Ctor", kind: "none" }), description: "builds" }),
        calls: [["connectors:list", {}]],
      },
      {
        what: "rows the response schema refuses: a declared server with no command",
        rows: (r) => {
          r.server(GITHUB, "github");
          r.server(id(0xc1), "declared", { command: null, enabled: 0 });
        },
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "rows the response schema refuses: a URL that is no URL",
        rows: (r) => r.server(id(0xc2), "nourl", { transport: "http", command: null, url: "not a url" }),
        calls: [["mcpServers:list", {}]],
      },
      {
        what: "rows the response schema refuses: no URL at all, on an unknown transport",
        rows: (r) => r.server(id(0xc3), "weird", { transport: "websocket", command: null, url: null }),
        calls: [["mcpServers:list", {}]],
      },
      {
        what: "rows the response schema refuses: a port too big",
        rows: (r) => r.server(id(0xc3), "port", { transport: "sse", command: null, url: "https://example.com:70000/sse" }),
        calls: [["mcpServers:list", {}]],
      },
      {
        what: "rows the response schema refuses: args that are not a list",
        rows: (r) => r.server(id(0xc4), "args", { args: json({ a: 1 }) }),
        calls: [
          ["mcpServers:list", {}],
          ["mcpServers:list", { includeArchived: true }],
        ],
      },
      {
        what: "rows the response schema refuses: a header that is not text",
        rows: (r) => {
          r.server(id(0xc5), "headers", { transport: "http", command: null, url: "https://h.example", headers: json({ A: 1 }) });
        },
        calls: [["mcpServers:list", {}]],
      },
      {
        what: "rows the response schema refuses: a name stored as a number",
        rows: (r) => r.server(id(0xc6), 42),
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "rows the response schema refuses: a created time stored as text, an archived one only when listed",
        rows: (r) => r.server(id(0xc7), "text-time", { createdAt: "abc", archivedAt: 5 }),
        calls: [
          ["mcpServers:list", {}],
          ["mcpServers:list", { includeArchived: true }],
        ],
      },
      {
        what: "rows read as a hand-edited database leaves them",
        rows: (r) => {
          r.server(id(0xd1), "nulls", { args: "null", envNames: "null", headers: "null", connector: "null" });
          r.server(id(0xd2), "bearer-nameless", { transport: "http", command: null, url: "http://localhost:3000/mcp", authKind: "bearer", bearer: null });
          r.server(id(0xd3), "enabled-two", { enabled: 2 });
          r.server(id(0xd4), "enabled-text", { enabled: "1" });
          r.server(id(0xd5), "Upper", {});
          r.server(id(0xd6), "_lead", {});
          r.server(id(0xd7), "opaque", { transport: "http", command: null, url: "mailto:someone@example.com" });
          r.server(id(0xd8), "connector-parts", {
            connector: json({ label: "Parts", kind: "oauth", oauth: { authorizeUrl: "a", tokenUrl: "b", clientId: "c", tokenSecretName: "T", more: 1 }, sideEffects: false }),
          });
          r.server(id(0xd9), "connector-bad-oauth", { connector: json({ label: "Bad", kind: "oauth", oauth: { authorizeUrl: 1 } }) });
          r.server(id(0xda), "connector-array", { connector: json([1]) });
          r.server(id(0xdb), "ipv4", { transport: "sse", command: null, url: "http://192.168.1.20:/sse" });
          r.server(id(0xdc), "float-times", { createdAt: 1.5, updatedAt: 2.25, archivedAt: null });
        },
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "rows whose URL's host UTS 46 decides",
        rows: (r) => {
          r.server(id(0xe1), "idn", { transport: "http", command: null, url: "https://bücher.example/mcp" });
          r.server(id(0xe2), "punycode", { transport: "sse", command: null, url: "http://xn--bcher-kva.example/sse" });
          r.server(id(0xe3), "ascii-punycode", { transport: "sse", command: null, url: "http://xn--abc-.example/sse" });
          r.server(id(0xe4), "bad-punycode", { transport: "http", command: null, url: "https://xn--zz.example/mcp" });
          r.server(id(0xe5), "joiner", { transport: "http", command: null, url: "https://a\u200db.example/mcp" });
        },
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
          ["mcpServers:setEnabled", { id: id(0xe1), enabled: false }],
          ["mcpServers:setEnabled", { id: id(0xe4), enabled: false }],
        ],
      },
      {
        what: "a policy whose server's host UTS 46 decides",
        rows: (r) => {
          r.server(GITHUB, "github");
          r.policy({ ...published, mcpServers: [{ ...published.mcpServers[1], config: { transport: "http", url: "https://bücher.example/mcp", headers: {}, auth: { kind: "none" } } }] });
        },
        calls: [
          ["mcpServers:list", {}],
          ["mcpServers:list", {}, { signedIn: true }],
        ],
      },
      {
        what: "a policy whose server's host UTS 46 refuses",
        rows: (r) => {
          r.server(GITHUB, "github");
          r.policy({ ...published, mcpServers: [{ ...published.mcpServers[1], config: { transport: "http", url: "https://xn--zz.example/mcp", headers: {}, auth: { kind: "none" } } }] });
        },
        calls: [["mcpServers:list", {}]],
      },
      {
        what: "the organisation's policy: published rows, one not installed, and its secret names",
        keychain: "keyring",
        rows: (r) => {
          catalogue(r);
          r.server(id(0x9c), "github-enterprise", {});
          r.policy(published);
        },
        files: [file("organisation-secrets/secret-JIRA_TOKEN.bin", encrypted(keyring, "jira"))],
        calls: [
          ["mcpServers:list", {}],
          ["mcpServers:list", {}, { signedIn: true }],
        ],
      },
      {
        what: "policies the schema does not read, each answered as no policy",
        rows: (r) => {
          r.server(GITHUB, "github");
          r.policy({ ...published, mcpServers: [{ ...published.mcpServers[1], config: { transport: "http", url: "not a url", headers: {}, auth: { kind: "none" } } }] });
        },
        calls: [["mcpServers:list", {}]],
      },
      ...[
        ["allowedBackends", { allowedBackends: 5 }],
        ["a budget with a fraction", { perPersonDailyBudgetCents: 1.5 }],
        ["a negative budget", { perPersonDailyBudgetCents: -1 }],
        ["secret names that are not text", { secretNames: [1] }],
        ["a published time as text", { publishedAt: "now" }],
        ["a publisher as a number", { publishedBy: 1 }],
        ["a server with no id", { mcpServers: [{ name: "x", config: { transport: "stdio", command: "x", args: [] } }] }],
        ["a server on no transport", { mcpServers: [{ id: GITHUB, name: "x", config: { transport: "ws" } }] }],
        ["a stdio server with an empty command", { mcpServers: [{ id: GITHUB, name: "x", config: { transport: "stdio", command: "", args: [] } }] }],
        ["a remote server with no auth", { mcpServers: [{ id: GITHUB, name: "x", config: { transport: "http", url: "https://x.example", headers: {} } }] }],
        ["a remote server with an unknown auth", { mcpServers: [{ id: GITHUB, name: "x", config: { transport: "http", url: "https://x.example", headers: {}, auth: { kind: "basic" } } }] }],
        ["a bearer with no name", { mcpServers: [{ id: GITHUB, name: "x", config: { transport: "http", url: "https://x.example", headers: {}, auth: { kind: "bearer" } } }] }],
        ["headers in a list", { mcpServers: [{ id: GITHUB, name: "x", config: { transport: "http", url: "https://x.example", headers: [], auth: { kind: "none" } } }] }],
        ["env names that are not text", { mcpServers: [{ id: GITHUB, name: "x", config: { transport: "stdio", command: "x", args: [] }, envNames: [1] }] }],
        ["a list", [1, 2]],
        ["a string", "policy"],
      ].map(
        ([what, policy]): Arranged => ({
          what: `a policy the schema refuses: ${String(what)}`,
          rows: (r) => {
            r.server(GITHUB, "github");
            r.policy(Array.isArray(policy) || typeof policy === "string" ? policy : { ...published, ...(policy as object) });
          },
          calls: [["mcpServers:list", {}]],
        }),
      ),
      {
        what: "a policy stored as JSON null, and one that publishes nothing",
        rows: (r) => {
          r.server(GITHUB, "github");
          r.policy(null);
        },
        calls: [["mcpServers:list", {}, { signedIn: true }]],
      },
      {
        what: "an organisation secret whose file name is no name",
        keychain: "keyring",
        rows: (r) => r.server(GITHUB, "github"),
        files: [file("organisation-secrets/secret-1A.bin", encrypted(keyring, "x"))],
        calls: [
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "saving new servers of every transport",
        keychain: "keyring",
        rows: (r) => r.server(GITHUB, "github"),
        files: [secretFile(GITHUB, "GITHUB_TOKEN", encrypted(keyring, "t"))],
        calls: [
          ["mcpServers:save", { name: " github-two ", transport: "stdio", command: "  npx ", args: ["-y", "pkg"], envNames: ["GITHUB_TOKEN"] }],
          [
            "mcpServers:save",
            {
              name: "linear",
              description: "  reads Linear  ",
              transport: "http",
              url: " https://mcp.linear.app/mcp ",
              headers: { "X-Team": "eng", "2": "two", "1": "one" },
              authKind: "bearer",
              bearerTokenEnvName: " LINEAR_TOKEN ",
              envNames: ["OTHER"],
              enabled: false,
              extra: "dropped",
            },
          ],
          [
            "mcpServers:save",
            { name: "slack", transport: "sse", url: "http://localhost:3000/sse", authKind: "none", connector: { label: "Slack", kind: "token", secretNames: ["SLACK_TOKEN", "SLACK_TEAM"], extra: 1 } },
          ],
          [
            "mcpServers:save",
            {
              name: "notion",
              transport: "http",
              url: "https://mcp.notion.com/mcp",
              connector: {
                label: "Notion",
                kind: "oauth",
                secretNames: ["NOTION_TOKEN"],
                oauth: { authorizeUrl: "https://n.example/authorize", tokenUrl: "https://n.example/token", clientId: "eo", tokenSecretName: "NOTION_TOKEN" },
                sideEffects: true,
              },
            },
          ],
          ["mcpServers:save", { name: "headerless", transport: "http", url: "https://h.example" }],
          ["mcpServers:save", { name: "idn", transport: "http", url: "https://BÜCHER.example/mcp" }],
          ["mcpServers:save", { name: "ascii-punycode", transport: "sse", url: "http://xn--abc-.example/sse" }],
          ["mcpServers:save", { name: "nullable", transport: "stdio", command: "x", url: null, bearerTokenEnvName: null, connector: null, description: "" }],
          ["mcpServers:list", { includeArchived: true }],
        ],
      },
      {
        what: "editing a server: what is left out is kept, null clears a connector",
        keychain: "keyring",
        rows: catalogue,
        files: [secretFile(SLACK, "SLACK_TOKEN", encrypted(keyring, "xoxb"))],
        calls: [
          ["mcpServers:save", { id: SLACK, name: "slack", transport: "stdio", command: "slack-mcp" }],
          ["mcpServers:save", { id: GITHUB, name: "github", transport: "stdio", command: "gh-mcp", description: "new words", enabled: false, envNames: ["GITHUB_TOKEN"] }],
          ["mcpServers:save", { id: SLACK, name: "slack-renamed", transport: "http", url: "https://slack.example/mcp", connector: null }],
          ["mcpServers:save", { id: OFF, name: "off-server", transport: "http", url: "http://127.0.0.1:3000", authKind: "bearer", bearerTokenEnvName: "OFF_TOKEN" }],
          ["mcpServers:save", { id: OLD, name: "old", transport: "stdio", command: "old" }],
          ["mcpServers:save", { id: GONE, name: "gone", transport: "stdio", command: "x" }],
          ["mcpServers:save", { id: LINEAR, name: "github", transport: "stdio", command: "x" }],
          ["mcpServers:save", { name: "linear", transport: "stdio", command: "x" }],
          ["mcpServers:save", { id: LINEAR, name: "linear", transport: "stdio", command: "x" }],
        ],
      },
      {
        what: "every sentence a draft is refused with",
        rows: catalogue,
        calls: [
          ["mcpServers:save", { name: "  ", transport: "stdio" }],
          ["mcpServers:save", { name: "EO", transport: "stdio", command: "x" }],
          ["mcpServers:save", { name: " Repo ", transport: "stdio", command: "x" }],
          ["mcpServers:save", { name: "eo_admin", transport: "stdio", command: "x" }],
          ["mcpServers:save", { name: "My Server", transport: "stdio", command: "x", envNames: ["1A", "A", "A", "B-C"] }],
          ["mcpServers:save", { name: "-lead", transport: "http" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "example.com" }],
          ["mcpServers:save", { name: "x", transport: "sse", url: "ftp://example.com" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "https://" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "HTTPS:///path" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "https://xn--zz.example/mcp" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "https://a\u200db.example/mcp" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "https://ok.example", headers: { "Bad Header": "x", "Good-One": "y", "a:b": "z" } }],
          ["mcpServers:save", { name: "x", transport: "http", url: "https://ok.example", authKind: "bearer" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "https://ok.example", authKind: "bearer", bearerTokenEnvName: "  " }],
          ["mcpServers:save", { name: "x", transport: "http", url: "https://ok.example", authKind: "bearer", bearerTokenEnvName: "9LIVES" }],
          ["mcpServers:save", { name: "x", transport: "http", url: "nope", authKind: "bearer", bearerTokenEnvName: "TOKEN" }],
          ["mcpServers:save", { name: "x", transport: "stdio", command: "x", connector: { label: " ", kind: "token" } }],
          ["mcpServers:save", { name: "x", transport: "stdio", command: "x", connector: { label: "T", kind: "token", secretNames: ["A", "A", "1B"] } }],
          ["mcpServers:save", { name: "x", transport: "stdio", command: "x", connector: { label: "N", kind: "none", secretNames: ["A", "B"] } }],
          ["mcpServers:save", { name: "x", transport: "stdio", command: "x", connector: { label: "O", kind: "oauth", secretNames: ["T"] } }],
          [
            "mcpServers:save",
            {
              name: "x",
              transport: "stdio",
              command: "x",
              connector: { label: "O", kind: "oauth", secretNames: ["T", "W"], oauth: { authorizeUrl: "", tokenUrl: "ftp://x", clientId: " ", tokenSecretName: "Z" } },
            },
          ],
          [
            "mcpServers:save",
            {
              name: "x",
              transport: "stdio",
              command: "x",
              connector: { label: "O", kind: "oauth", secretNames: ["T"], oauth: { authorizeUrl: "nohost", tokenUrl: "https://?q", clientId: "c", tokenSecretName: "T" } },
            },
          ],
          ["mcpServers:save", { name: "x", transport: "stdio", command: "", connector: { label: "C", kind: "token", secretNames: ["FROM_CONNECTOR"] }, envNames: ["A"] }],
          ["mcpServers:save", { name: "constructor", transport: "stdio", command: "x" }],
          ["mcpServers:save", { name: " Constructor ", transport: "http", url: "nope" }],
          ["mcpServers:save", { name: "__proto__", transport: "stdio", command: "x" }],
          ["mcpServers:save", { name: "tostring", transport: "stdio", command: "x" }],
        ],
      },
      {
        what: "a URL the draft passes and the response schema refuses: written, announced, and answered as an error",
        rows: catalogue,
        calls: [
          ["mcpServers:save", { name: "badport", transport: "http", url: "https://example.com:99999/mcp" }],
          ["mcpServers:save", { name: "wordport", transport: "sse", url: "http://example.com:http/sse" }],
        ],
      },
      {
        what: "every refusal of the save's payload",
        rows: catalogue,
        calls: [
          ["mcpServers:save"],
          ["mcpServers:save", null],
          ["mcpServers:save", []],
          ["mcpServers:save", {}],
          ["mcpServers:save", { name: 1, transport: "ws" }],
          ["mcpServers:save", { id: 5, name: "x", description: 1, transport: "stdio", command: 1, args: "x", url: 2, headers: [], authKind: "basic", bearerTokenEnvName: 3, envNames: "A", enabled: "yes", connector: 5 }],
          ["mcpServers:save", { name: "x", transport: "stdio", args: [1, "a", null], headers: { a: 1, b: "c" }, envNames: [true] }],
          ["mcpServers:save", { name: "x", transport: "stdio", command: null, args: null, url: null, headers: null, authKind: null, envNames: null, enabled: null }],
          ["mcpServers:save", { name: "x", transport: "stdio", connector: {} }],
          ["mcpServers:save", { name: "x", transport: "stdio", connector: { label: 1, kind: "magic", secretNames: [1], oauth: 1, sideEffects: "no" } }],
          ["mcpServers:save", { name: "x", transport: "stdio", connector: { label: "L", kind: "oauth", oauth: {} } }],
          ["mcpServers:save", { name: "x", transport: "stdio", connector: { label: "L", kind: "oauth", oauth: { authorizeUrl: "a", tokenUrl: "b", clientId: "c", scopes: [1], tokenSecretName: 2 } } }],
          ["mcpServers:save", { name: "x", transport: "stdio", connector: [] }],
        ],
      },
      {
        what: "switching servers on and off",
        keychain: "keyring",
        rows: catalogue,
        files: [secretFile(GITHUB, "GITHUB_TOKEN", encrypted(keyring, "t"))],
        calls: [
          ["mcpServers:setEnabled", { id: GITHUB, enabled: false }],
          ["mcpServers:setEnabled", { id: OFF, enabled: true }],
          ["mcpServers:setEnabled", { id: OLD, enabled: true }],
          ["mcpServers:setEnabled", { id: GONE, enabled: true }],
          ["mcpServers:setEnabled", { id: GITHUB, enabled: false }, { signedIn: true }],
          ["mcpServers:setEnabled"],
          ["mcpServers:setEnabled", null],
          ["mcpServers:setEnabled", {}],
          ["mcpServers:setEnabled", { id: 1, enabled: "yes" }],
          ["mcpServers:setEnabled", { id: GITHUB }],
        ],
      },
      {
        what: "switching a server the response schema refuses",
        rows: (r) => r.server(id(0xc1), "declared", { command: null, enabled: 0 }),
        calls: [["mcpServers:setEnabled", { id: id(0xc1), enabled: true }]],
      },
      {
        what: "archiving servers",
        rows: catalogue,
        calls: [
          ["mcpServers:archive", { id: GITHUB }],
          ["mcpServers:archive", { id: GITHUB }],
          ["mcpServers:archive", { id: GONE }],
          ["mcpServers:archive", { id: LINEAR }, { signedIn: true }],
          ["mcpServers:archive"],
          ["mcpServers:archive", null],
          ["mcpServers:archive", {}],
          ["mcpServers:archive", { id: 5 }],
        ],
      },
      {
        what: "what the organisation published, signed in and not",
        rows: (r) => {
          catalogue(r);
          r.policy(published);
        },
        calls: [
          ["mcpServers:save", { id: GITHUB, name: "github", transport: "stdio", command: "other" }, { signedIn: true }],
          ["mcpServers:save", { id: ORG_ONLY, name: "jira-copy", transport: "stdio", command: "x" }, { signedIn: true }],
          ["mcpServers:save", { id: LINEAR, name: "linear", transport: "stdio", command: "x" }, { signedIn: true }],
          ["mcpServers:save", { name: "new-one", transport: "stdio", command: "x" }, { signedIn: true }],
          ["mcpServers:archive", { id: GITHUB }, { signedIn: true }],
          ["mcpServers:archive", { id: ORG_ONLY }, { signedIn: true }],
          ["mcpServers:setEnabled", { id: GITHUB, enabled: false }, { signedIn: true }],
          ["mcpServers:save", { id: GITHUB, name: "github", transport: "stdio", command: "mine" }],
          ["mcpServers:archive", { id: GITHUB }],
        ],
      },
      {
        what: "connecting by pasting values under a keyring",
        keychain: "keyring",
        rows: catalogue,
        files: [secretFile(PAIR, "PAIR_B", encrypted(keyring, "kept b")), secretFile(SLACK, "OTHER", encrypted(keyring, "other"))],
        calls: [
          ["connectors:connectToken", { serverId: SLACK, values: { SLACK_TOKEN: "xoxb-1" } }],
          ["connectors:connectToken", { serverId: SLACK, values: { SLACK_TOKEN: "xoxb-2 ✓ 🔑" } }],
          ["connectors:connectToken", { serverId: PAIR, values: { PAIR_A: "a" } }],
          ["connectors:connectToken", { serverId: PAIR, values: {} }],
          ["connectors:connectToken", { serverId: SLACK, values: { NOPE: "x", ALSO: "y", SLACK_TOKEN: "z" } }],
          ["connectors:connectToken", { serverId: GONE, values: { A: "x" } }],
          ["connectors:connectToken", { serverId: GITHUB, values: { A: "x" } }],
          ["connectors:connectToken", { serverId: NOTION, values: { NOTION_TOKEN: "x" } }],
          ["connectors:connectToken", { serverId: ZENDESK, values: {} }],
          ["connectors:connectToken", { serverId: REPO_ROW, values: { REPO_TOKEN: "x" } }],
          ["connectors:connectToken", { serverId: PLAIN, values: {} }],
          ["connectors:connectToken", { serverId: OLD, values: { OLD_TOKEN: "x" } }],
          ["connectors:list", {}],
          ["mcpServers:list", {}],
          ["connectors:disconnect", { serverId: SLACK }],
          ["connectors:disconnect", { serverId: PAIR }],
          ["connectors:disconnect", { serverId: GITHUB }],
          ["connectors:disconnect", { serverId: GONE }],
          ["connectors:disconnect", { serverId: REPO_ROW }],
          ["connectors:disconnect", { serverId: ZENDESK }],
          ["connectors:list", {}],
        ],
      },
      {
        what: "a sign-in refused before a browser opens: no keychain to keep its token in",
        rows: catalogue,
        calls: [
          ["connectors:connectOAuth", { serverId: NOTION }],
          ["connectors:connectOAuth", { serverId: GONE }],
          ["connectors:connectOAuth", {}],
          ["connectors:connectOAuth", { serverId: 5 }],
        ],
      },
      {
        what: "a sign-in refused before a browser opens: not a connector, not one signed in to, or one asking for more",
        keychain: "keyring",
        rows: (r) => {
          catalogue(r);
          r.server(id(0xe1), "notion-twice", { connector: json({ ...NOTION_SETUP, label: "Twice", secretNames: ["NOTION_TOKEN", "WORKSPACE", "REGION"] }) });
        },
        calls: [
          ["connectors:connectOAuth", { serverId: GONE }],
          ["connectors:connectOAuth", { serverId: GITHUB }],
          ["connectors:connectOAuth", { serverId: SLACK }],
          ["connectors:connectOAuth", { serverId: PLAIN }],
          ["connectors:connectOAuth", { serverId: ZENDESK }],
          ["connectors:connectOAuth", { serverId: id(0xe1) }],
        ],
      },
      {
        what: "a pair needing both values, the other one missing",
        keychain: "keyring",
        rows: catalogue,
        calls: [
          ["connectors:connectToken", { serverId: PAIR, values: { PAIR_A: "a" } }],
          ["connectors:connectToken", { serverId: PAIR, values: { PAIR_B: "b", PAIR_A: "a" } }],
        ],
      },
      {
        what: "a second value that cannot be written: the first put back as it was",
        keychain: "keyring",
        rows: catalogue,
        files: [secretFile(PAIR, "PAIR_A", encrypted(keyring, "old a")), dir(`mcp-server-secrets/${PAIR}/secret-PAIR_B.bin`)],
        calls: [
          ["connectors:connectToken", { serverId: PAIR, values: { PAIR_A: "new a", PAIR_B: "b" } }],
          ["mcpServers:list", {}],
        ],
      },
      {
        what: "a second value that cannot be written: the first cleared, having been absent",
        keychain: "keyring",
        rows: catalogue,
        files: [dir(`mcp-server-secrets/${PAIR}/secret-PAIR_B.bin`), secretFile(PAIR, "PAIR_A", Buffer.from("v11 unreadable"))],
        calls: [["connectors:connectToken", { serverId: PAIR, values: { PAIR_B: "b", PAIR_A: "new a" } }]],
      },
      {
        what: "a server directory that cannot be made",
        keychain: "keyring",
        rows: catalogue,
        files: [file(`mcp-server-secrets/${SLACK}`, "a file where the directory goes")],
        calls: [
          ["connectors:connectToken", { serverId: SLACK, values: { SLACK_TOKEN: "x" } }],
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "connecting with no keychain",
        rows: catalogue,
        calls: [["connectors:connectToken", { serverId: SLACK, values: { SLACK_TOKEN: "x" } }]],
      },
      {
        what: "connecting under a weak keychain",
        keychain: "plainText",
        rows: catalogue,
        calls: [["connectors:connectToken", { serverId: SLACK, values: { SLACK_TOKEN: "x" } }]],
      },
      {
        what: "connecting under a keychain with no keys",
        keychain: "noKeys",
        rows: catalogue,
        calls: [["connectors:connectToken", { serverId: SLACK, values: { SLACK_TOKEN: "x" } }]],
      },
      {
        what: "connecting under the macOS Keychain",
        keychain: "darwin",
        rows: catalogue,
        calls: [
          ["connectors:connectToken", { serverId: SLACK, values: { SLACK_TOKEN: "mac" } }],
          ["connectors:list", {}],
        ],
      },
      {
        what: "a server whose id cannot be a directory",
        keychain: "keyring",
        rows: (r) => {
          r.server(BAD_SERVER, "odd", { connector: json(SLACK_SETUP) });
          r.server(id(0xe1), "odd-empty", { connector: json({ label: "Empty", kind: "token", secretNames: [] }) });
        },
        calls: [
          ["connectors:connectToken", { serverId: BAD_SERVER, values: { SLACK_TOKEN: "x" } }],
          ["connectors:connectToken", { serverId: id(0xe1), values: {} }],
          ["connectors:disconnect", { serverId: BAD_SERVER }],
          ["mcpServers:list", {}],
          ["connectors:list", {}],
        ],
      },
      {
        what: "every refusal of the connector writes",
        keychain: "keyring",
        rows: catalogue,
        calls: [
          ["connectors:connectToken"],
          ["connectors:connectToken", null],
          ["connectors:connectToken", {}],
          ["connectors:connectToken", { serverId: 1, values: [] }],
          ["connectors:connectToken", { serverId: SLACK, values: { "1A": "x", "a-b": "", OK: "", B: 5, "7": "y" } }],
          ["connectors:connectToken", { serverId: SLACK, values: null }],
          ["connectors:disconnect"],
          ["connectors:disconnect", {}],
          ["connectors:disconnect", { serverId: null }],
          ["connectors:disconnect", "x"],
        ],
      },
    ];

    const recorded: unknown[] = [];
    for (const arranged of cases) {
      const keys = KEYCHAINS[arranged.keychain ?? "recorder"]!;
      clearTables(db, TABLES);
      arranged.rows?.(r);
      arrange(userData, arranged.files ?? []);
      keychain.current = keys;
      const tables = snapshot(db, TABLES);
      const files = listFiles(userData);
      const calls: (RecordedWrite & { signedIn?: true })[] = [];
      try {
        for (const [channel, payload, options] of arranged.calls) {
          signedIn.current = options?.signedIn === true;
          try {
            const made = await write(backend, NOW, channel, payload);
            calls.push(options?.signedIn === true ? { ...made, signedIn: true } : made);
          } finally {
            signedIn.current = false;
          }
        }
      } finally {
        keychain.current = null;
      }
      recorded.push(steadied({
        what: arranged.what,
        now: NOW,
        keychain: asHello(keys),
        tables,
        files,
        calls,
        after: snapshot(db, TABLES),
        filesAfter: listFiles(userData),
      }));
    }
    arrange(userData, []);
    holdTo("ported-connectors.json", { cases: recorded });
  });
});
