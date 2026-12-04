import { mkdtempSync, readdirSync, readFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { bridgePushChannels, emitPush } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { createManagedDirectory } from "../managed/directory.js";
import { forgetOrganisationState } from "../policy/forget.js";
import type { SecretStore } from "../secrets/store.js";
import type { RunningServer } from "../server/start.js";
import { fakePlatform, sourceTreeResources } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C1 (rust/W8.md): identity, session and policy, recorded channel by channel for
 * `rust/eo-core/src/core/channels/identity` and replayed by `apps/shell/tests/ported/identity.rs`.
 *
 * Two cases on one desktop backend (`registerAllHandlers` on a migrated database, each request
 * through `dispatchIpc`, the clock stopped at each call's `now`): a solo desktop, where every
 * channel answers from its own tables, and a desktop signed in to a real headless record server
 * (`server/start.ts`, its own module graph, its first administrator written into its database),
 * where the list's writes and the policy go to the record over HTTP. Every exchange the desktop
 * makes is written down — the request as `fetch` was handed it, and the reply's status and text
 * — and the Rust replay serves those replies from a loopback server and holds each request it
 * receives to the recorded one.
 *
 * What is random is made a sequence: `mintSecret` and `hashPassword`'s salt (on both ends, each
 * its own, so the record's answers are the same on every run) and the machine's name. The values
 * the desktop's own handlers took are recorded with the call, and the replay hands them to the
 * Rust in the same order. Each call records its answer, its pushes, its exchanges and the files
 * under `managed/` and `organisation-secrets/` after it; each case, the rows the channels wrote.
 * Ids either end minted are renamed by order of first appearance.
 */

const hooks = vi.hoisted(() => ({
  /** How deep in a record server's answer the process is: its secrets are not the desktop's. */
  serving: 0,
  desktopMints: 0,
  serverMints: 0,
  desktopSalts: 0,
  serverSalts: 0,
  minted: [] as string[],
  salted: [] as string[],
}));

vi.mock("../identity/secrets.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../identity/secrets.js")>();
  const { createHash: hash, scryptSync: scrypt } = await import("node:crypto");
  const nth = (label: string, n: number, bytes: number): Buffer => hash("sha256").update(`${label}-${String(n)}`).digest().subarray(0, bytes);
  return {
    ...actual,
    mintSecret: (): string => {
      if (hooks.serving > 0) return nth("server-mint", (hooks.serverMints += 1), 32).toString("base64url");
      const minted = nth("desktop-mint", (hooks.desktopMints += 1), 32).toString("base64url");
      hooks.minted.push(minted);
      return minted;
    },
    hashPassword: (password: string): string => {
      const salt = hooks.serving > 0 ? nth("server-salt", (hooks.serverSalts += 1), 16) : nth("desktop-salt", (hooks.desktopSalts += 1), 16);
      if (hooks.serving === 0) hooks.salted.push(salt.toString("base64url"));
      const key = scrypt(password, salt, 64, { N: 16384, r: 8, p: 1, maxmem: 64 * 1024 * 1024 });
      return `scrypt$${salt.toString("base64url")}$${key.toString("base64url")}`;
    },
  };
});

/** What this machine calls itself, in the recording and in the replay. */
const MACHINE = "recorded-machine";

vi.mock("../managed/serverClient.js", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../managed/serverClient.js")>();
  return { ...actual, thisMachineName: () => "recorded-machine" };
});

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

/** The record's address in the recording; the Rust replay serves it on a loopback port of its own. */
const RECORDED = "http://127.0.0.1:4555";
/** Where a payload names the record server, replaced with its address as the call is made. */
const RECORD = "{{record}}";

const OPERATOR_TOKEN = "identity-recording-operator-token";
const ADA = id(0xad);
const ADA_EMAIL = "ada@example.com";
const ADA_PASSWORD = "scenario-password";
/** `hashPassword("scenario-password")` over a fixed salt (`testing/scenarios/org.ts`). */
const PASSWORD_HASH = "scrypt$c2NlbmFyaW8tc2FsdC0wMQ$UwkCvPjkZZHRWWe6z8iVqAeEKktSsqXtHkWYOPlvS1pTIpLccZsdNT0pHV7O_ayVXQ8EkEp-sSeHJIRXsx5F6g";

const ITEM = id(0x1001);
const ITEM_FREE = id(0x1002);

/** The ids the cases name themselves, which are never renamed. */
const CONSTANTS = [ITEM, ITEM_FREE, LOCAL_PERSON_ID, ADA, MACHINE];

/** The tables these channels read and write. */
const TABLES = ["people", "groups", "group_members", "devices", "pipeline_steps", "published_sections", "app_settings", "items"];

const CHANNELS: IpcChannel[] = [
  "session:status",
  "session:signIn",
  "session:signOut",
  "sync:status",
  "people:list",
  "people:me",
  "people:invite",
  "people:setAdmin",
  "auth:acceptInvitation",
  "auth:signIn",
  "devices:list",
  "devices:revoke",
  "groups:save",
  "groups:delete",
  "steps:setOwner",
  "items:authority",
  "policy:get",
  "policy:save",
  "policy:setSecret",
  "policy:clearSecret",
];

type Answers = unknown[];
type Payload = unknown | ((answers: Answers) => unknown);
interface Call {
  channel: IpcChannel;
  payload?: Payload;
  now?: number;
}
interface Case {
  what: string;
  calls: Call[];
}

/** A field of an earlier answer, by index and path. */
const from =
  (index: number, ...path: (string | number)[]) =>
  (answers: Answers): unknown =>
    path.reduce<unknown>((at, key) => (at as Record<string | number, unknown> | null | undefined)?.[key], answers[index]);

/** The invitation code out of an answer's `invitePath`. */
const codeOf = (index: number) => (answers: Answers): string => decodeURIComponent(String(from(index, "invitePath")(answers)).split("/").pop() ?? "");

const at = (minutes: number): number => NOW + minutes * 60_000;

const SOLO: Case = {
  what: "a solo desktop answers its own list, its own sign-ins and its own policy",
  calls: [
    /* 0 */ { channel: "session:status" },
    /* 1 */ { channel: "sync:status" },
    /* 2 */ { channel: "people:list" },
    /* 3 */ { channel: "people:me" },
    /* 4 */ { channel: "people:me", payload: { actingDeviceId: null } },
    /* 5 */ { channel: "people:me", payload: { actingDeviceId: "no-such-device" } },
    /* 6 */ { channel: "people:invite", payload: { email: "  Bea@Example.com ", name: " Bea ", isAdmin: false }, now: at(1) },
    /* 7 */ { channel: "people:invite", payload: { email: "bea@example.com", isAdmin: true }, now: at(2) },
    /* 8 */ { channel: "people:invite", payload: { email: "nobody" } },
    /* 9 */ { channel: "people:invite", payload: { email: "   " } },
    /* 10 */ { channel: "people:invite", payload: { email: "cy@example.com" }, now: at(3) },
    /* 11 */ { channel: "auth:acceptInvitation", payload: { code: "not-a-code", password: "correct horse battery" } },
    /* 12 */ { channel: "auth:acceptInvitation", payload: { code: "c", password: "short" } },
    /* 13 */ { channel: "auth:acceptInvitation", payload: (answers: Answers) => ({ code: codeOf(7)(answers), password: "correct horse battery", name: " Beatrice " }), now: at(4) },
    /* 14 */ { channel: "auth:acceptInvitation", payload: (answers: Answers) => ({ code: codeOf(7)(answers), password: "correct horse battery" }) },
    /* 15 */ { channel: "auth:acceptInvitation", payload: (answers: Answers) => ({ code: codeOf(10)(answers), password: "another long password" }), now: at(3) + 8 * 24 * 60 * 60_000 },
    /* 16 */ { channel: "auth:signIn", payload: { email: "BEA@example.com", password: "wrong password!", deviceName: "Bea's laptop" } },
    /* 17 */ { channel: "auth:signIn", payload: { email: "cy@example.com", password: "another long password", deviceName: "Cy's laptop" } },
    /* 18 */ { channel: "auth:signIn", payload: { email: "BEA@example.com", password: "correct horse battery", deviceName: "  Bea's laptop ", runsWork: true }, now: at(5) },
    /* 19 */ { channel: "auth:signIn", payload: (answers: Answers) => ({ email: "bea@example.com", password: "correct horse battery", deviceName: "Bea's other name", deviceId: from(18, "session", "deviceId")(answers) }), now: at(6) },
    /* 20 */ { channel: "auth:signIn", payload: { email: "bea@example.com", password: "correct horse battery", deviceName: "Bea's tablet", deviceId: "someone-elses" }, now: at(7) },
    /* 21 */ { channel: "auth:signIn", payload: { email: "bea@example.com", password: "x", deviceName: "" } },
    /* 22 */ { channel: "devices:list" },
    /* 23 */ { channel: "devices:revoke", payload: (answers: Answers) => ({ deviceId: from(20, "session", "deviceId")(answers) }), now: at(8) },
    /* 24 */ { channel: "devices:revoke", payload: (answers: Answers) => ({ deviceId: from(20, "session", "deviceId")(answers) }), now: at(9) },
    /* 25 */ { channel: "devices:revoke", payload: { deviceId: "no-such-device" } },
    /* 26 */ { channel: "people:me", payload: (answers: Answers) => ({ actingDeviceId: from(18, "session", "deviceId")(answers) }) },
    /* 27 */ { channel: "people:setAdmin", payload: (answers: Answers) => ({ personId: from(13, "accepted", "personId")(answers), isAdmin: false }) },
    /* 28 */ { channel: "people:setAdmin", payload: (answers: Answers) => ({ personId: from(13, "accepted", "personId")(answers), isAdmin: true }) },
    /* 29 */ { channel: "people:setAdmin", payload: { personId: "no-such-person", isAdmin: true } },
    /* 30 */ { channel: "people:setAdmin", payload: { personId: LOCAL_PERSON_ID } },
    /* 31 */ { channel: "groups:save", payload: (answers: Answers) => ({ name: " Support ", memberIds: [from(13, "accepted", "personId")(answers), from(13, "accepted", "personId")(answers)] }), now: at(10) },
    /* 32 */ { channel: "groups:save", payload: { name: "support" } },
    /* 33 */ { channel: "groups:save", payload: { name: "Ops", memberIds: ["no-such-person"] } },
    /* 34 */ { channel: "groups:save", payload: { name: "   " } },
    /* 35 */ { channel: "groups:save", payload: (answers: Answers) => ({ id: from(31, "group", "id")(answers), name: "Support desk", memberIds: [LOCAL_PERSON_ID] }), now: at(11) },
    /* 36 */ { channel: "steps:setOwner", payload: { stepId: "ready_to_merge", personId: LOCAL_PERSON_ID, groupId: "g" } },
    /* 37 */ { channel: "steps:setOwner", payload: { stepId: "todo", personId: LOCAL_PERSON_ID } },
    /* 38 */ { channel: "steps:setOwner", payload: { stepId: "no-such-step" } },
    /* 39 */ { channel: "steps:setOwner", payload: { stepId: "ready_to_merge", personId: "no-such-person" } },
    /* 40 */ { channel: "steps:setOwner", payload: { stepId: "ready_to_merge", groupId: "no-such-group" } },
    /* 41 */ { channel: "steps:setOwner", payload: (answers: Answers) => ({ stepId: "ready_to_merge", groupId: from(31, "group", "id")(answers) }) },
    /* 42 */ { channel: "items:authority", payload: { itemId: ITEM } },
    /* 43 */ { channel: "items:authority", payload: { itemId: ITEM, actingDeviceId: null } },
    /* 44 */ { channel: "items:authority", payload: (answers: Answers) => ({ itemId: ITEM, actingDeviceId: from(18, "session", "deviceId")(answers) }) },
    /* 45 */ { channel: "items:authority", payload: { itemId: ITEM_FREE, actingDeviceId: null } },
    /* 46 */ { channel: "items:authority", payload: { itemId: "no-such-item" } },
    /* 47 */ { channel: "people:list" },
    /* 48 */ { channel: "groups:delete", payload: (answers: Answers) => ({ groupId: from(31, "group", "id")(answers) }) },
    /* 49 */ { channel: "groups:delete", payload: { groupId: "no-such-group" } },
    /* 50 */ { channel: "policy:get" },
    /* 51 */ { channel: "policy:save", payload: { allowedBackends: ["claude"], perPersonDailyBudgetCents: 500, mcpServers: [{ id: "srv-1", name: "Docs", config: { transport: "stdio", command: "docs-mcp", args: ["--quiet"] } }] }, now: at(12) },
    /* 52 */ { channel: "policy:save", payload: { perPersonDailyBudgetCents: -1 } },
    /* 53 */ { channel: "policy:save", payload: { perPersonDailyBudgetCents: 2.5 } },
    /* 54 */ { channel: "policy:setSecret", payload: { name: "DOCS_TOKEN", value: "secret-value" }, now: at(13) },
    /* 55 */ { channel: "policy:setSecret", payload: { name: "1BAD", value: "x" } },
    /* 56 */ { channel: "policy:setSecret", payload: { name: "EMPTY", value: "" } },
    /* 57 */ { channel: "policy:get", payload: { actingDeviceId: null } },
    /* 58 */ { channel: "policy:get" },
    /* 59 */ { channel: "policy:clearSecret", payload: { name: "DOCS_TOKEN" }, now: at(14) },
    /* 60 */ { channel: "policy:clearSecret", payload: { name: "bad-name" } },
    /* 61 */ { channel: "session:signIn", payload: { address: "", email: "x", password: "y" } },
    /* 62 */ { channel: "session:signIn", payload: { address: "not a server", email: "x@example.com", password: "y" } },
    /* 63 */ { channel: "session:signOut" },
    /* 64 */ { channel: "people:list", payload: {} },
    /* 65 */ { channel: "people:me", payload: null },
  ],
};

const SIGNED_IN: Case = {
  what: "a desktop signed in to its organisation asks the record, and forgets it on signing out",
  calls: [
    /* 0 */ { channel: "session:signIn", payload: { address: RECORD, email: ADA_EMAIL, password: "not the password" } },
    /* 1 */ { channel: "session:signIn", payload: { address: RECORD, email: ADA_EMAIL, password: ADA_PASSWORD }, now: at(1) },
    /* 2 */ { channel: "session:status" },
    /* 3 */ { channel: "sync:status" },
    /* 4 */ { channel: "people:list", now: at(2) },
    /* 5 */ { channel: "people:invite", payload: { email: "dee@example.com", name: "Dee" }, now: at(3) },
    /* 6 */ { channel: "people:invite", payload: { email: ADA_EMAIL } },
    /* 7 */ { channel: "people:setAdmin", payload: (answers: Answers) => ({ personId: from(5, "person", "id")(answers), isAdmin: true }), now: at(4) },
    /* 8 */ { channel: "people:setAdmin", payload: { personId: "no-such-person", isAdmin: true } },
    /* 9 */ { channel: "groups:save", payload: { name: "Reviewers", memberIds: [ADA] }, now: at(5) },
    /* 10 */ { channel: "groups:save", payload: { name: "Reviewers" } },
    /* 11 */ { channel: "devices:list" },
    /* 12 */ { channel: "devices:revoke", payload: { deviceId: "no-such-device" } },
    /* 13 */ { channel: "people:list", now: at(6) },
    /* 14 */ { channel: "steps:setOwner", payload: (answers: Answers) => ({ stepId: "ready_to_merge", groupId: from(9, "group", "id")(answers) }), now: at(7) },
    /* 15 */ { channel: "steps:setOwner", payload: (answers: Answers) => ({ stepId: "discussion", personId: from(5, "person", "id")(answers) }), now: at(8) },
    /* 16 */ { channel: "steps:setOwner", payload: { stepId: "architecture", personId: "no-such-person" } },
    /* 17 */ { channel: "steps:setOwner", payload: { stepId: "assist", groupId: "no-such-group" } },
    /* 18 */ { channel: "items:authority", payload: { itemId: ITEM } },
    /* 19 */ { channel: "people:me" },
    /* 20 */ { channel: "policy:get", now: at(9) },
    /* 21 */ { channel: "policy:save", payload: { allowedBackends: ["claude", "codex"], perPersonDailyBudgetCents: 900 }, now: at(10) },
    /* 22 */ { channel: "policy:setSecret", payload: { name: "ORG_TOKEN", value: "org-secret" }, now: at(11) },
    /* 23 */ { channel: "policy:get", now: at(12) },
    /* 24 */ { channel: "policy:clearSecret", payload: { name: "ORG_TOKEN" }, now: at(13) },
    /* 25 */ { channel: "groups:delete", payload: (answers: Answers) => ({ groupId: from(9, "group", "id")(answers) }), now: at(14) },
    /* 26 */ { channel: "groups:delete", payload: { groupId: "no-such-group" } },
    /* 27 */ { channel: "auth:acceptInvitation", payload: { code: "not-a-code", password: "correct horse battery" } },
    /* 28 */ { channel: "session:signIn", payload: { address: RECORD, email: ADA_EMAIL, password: ADA_PASSWORD }, now: at(15) },
    /* 29 */ { channel: "session:signOut", now: at(16) },
    /* 30 */ { channel: "session:status" },
    /* 31 */ { channel: "sync:status" },
    /* 32 */ { channel: "people:list" },
  ],
};

// ---------------------------------------------------------------------------------------------
// The desktop, and the record it signs in to.

/** A keychain that keeps what it is handed as it is, and says it is a real one. */
const passthrough: SecretStore = {
  isEncryptionAvailable: () => true,
  encryptString: (plainText: string) => Buffer.from(plainText),
  decryptString: (encrypted: Buffer) => encrypted.toString(),
  getSelectedStorageBackend: () => "gnome_libsecret",
};

let server: RunningServer;
let serverAddress = "";
let serverDirectory = "";
let releaseServerRegistry: () => void = () => {};
const realFetch = globalThis.fetch;

interface Exchange {
  request: { method: string; url: string; headers: Record<string, string>; body: string };
  response: { status: number; text: string };
}
let exchanges: Exchange[] = [];

/** `fetch`, through to the record server, every exchange written down. */
async function recordingFetch(input: string | URL | Request, init?: RequestInit): Promise<Response> {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  const headers = new Headers(init?.headers);
  const kept: Record<string, string> = {};
  for (const name of ["content-type", "authorization"]) {
    const value = headers.get(name);
    if (value !== null) kept[name] = value;
  }
  const body = typeof init?.body === "string" ? init.body : "";
  hooks.serving += 1;
  try {
    const response = await realFetch(url, init);
    const text = await response.text();
    exchanges.push({ request: { method: init?.method ?? "GET", url, headers: kept, body }, response: { status: response.status, text } });
    return new Response(text, { status: response.status, headers: { "content-type": response.headers.get("content-type") ?? "application/json" } });
  } finally {
    hooks.serving -= 1;
  }
}

async function startRecordServer(): Promise<void> {
  serverDirectory = mkdtempSync(join(tmpdir(), "eo-identity-record-"));
  vi.resetModules();
  const [{ startServer }, registry, { openDb }] = await Promise.all([import("../server/start.js"), import("../ipc/registry.js"), import("../db/client.js")]);
  const started = startServer(
    { host: "127.0.0.1", port: 0, token: OPERATOR_TOKEN, secretKey: Buffer.alloc(32, 7), userDataPath: serverDirectory, rendererDirectory: null, version: "9.9.9" },
    { resources: sourceTreeResources(), exit: () => undefined },
  );
  if (!started.ok) throw new Error(`the record server did not start: ${started.problem}`);
  server = started.server;
  releaseServerRegistry = registry.clearHandlerRegistry;
  for (;;) {
    const address = server.platform.address();
    if (address !== null) {
      serverAddress = `http://${address.host}:${String(address.port)}`;
      break;
    }
    await new Promise((resolve) => setTimeout(resolve, 2));
  }
  // Its first administrator, as an operator's first sign-in would find them.
  const side = openDb(join(serverDirectory, "eo.db"));
  side.db.run(
    sql`INSERT INTO people (id, name, email, created_at, is_admin, accepted_at, credential_kind, password_hash) VALUES (${ADA}, 'Ada', ${ADA_EMAIL}, ${NOW}, 1, ${NOW}, 'password', ${PASSWORD_HASH})`,
  );
  side.close();
}

let handle: DbHandle;
let scratch: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "log").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform({ keychain: passthrough });
  scratch = platform.userDataPath;
  const session = { db: handle.db, directory: join(scratch, "managed"), store: passthrough };
  const organisationSecrets = { directory: join(scratch, "organisation-secrets"), store: passthrough };
  const managed = createManagedDirectory(session, {
    // startMain's `turnedOut`.
    onRevoked: () => {
      forgetOrganisationState(handle.db, organisationSecrets);
      emitPush("config:changed", {});
    },
  });
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, undefined, { platform, session, managed });
  await startRecordServer();
  vi.stubGlobal("fetch", recordingFetch);
});

afterAll(async () => {
  vi.unstubAllGlobals();
  await server.main.stop();
  await server.platform.stopServing();
  server.release();
  releaseServerRegistry();
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
  removeScratch(serverDirectory);
});

// ---------------------------------------------------------------------------------------------
// Recording.

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** Every string in `value`, and every id inside one. */
function collect(value: unknown, into: Set<string>): void {
  if (typeof value === "string") {
    into.add(value);
    for (const inside of value.match(UUIDS) ?? []) into.add(inside);
  } else if (Array.isArray(value)) value.forEach((item) => collect(item, into));
  else if (typeof value === "object" && value !== null) Object.values(value).forEach((item) => collect(item, into));
}

/** The ids a case minted, on either end, renamed by first appearance, so the recording is the same on every run. */
function steadied(known: Set<string>, value: unknown, names: Map<string, string>): unknown {
  const name = (minted: string): string => {
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (inner: unknown): unknown => {
    if (typeof inner === "string") {
      if (known.has(inner)) return inner;
      if (UUID.test(inner)) return name(inner);
      return inner.replace(UUIDS, (inside) => (known.has(inside) ? inside : name(inside)));
    }
    if (Array.isArray(inner)) return inner.map(rename);
    if (typeof inner === "object" && inner !== null) return Object.fromEntries(Object.entries(inner).map(([key, item]) => [key, rename(item)]));
    return inner;
  };
  return rename(value);
}

/** The record server's address, as the recording names it. */
function addressed(value: unknown): unknown {
  return JSON.parse(JSON.stringify(value ?? null).replaceAll(serverAddress, RECORDED)) as unknown;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/** The files a sign-in and the organisation's secrets keep, by path under the data directory. */
function files(): Record<string, string> {
  const kept: Record<string, string> = {};
  for (const directory of ["managed", "organisation-secrets"]) {
    const at = join(scratch, directory);
    if (!existsSync(at)) continue;
    for (const name of readdirSync(at).sort()) kept[`${directory}/${name}`] = readFileSync(join(at, name), "utf8");
  }
  return kept;
}

function arrange(db: Db): void {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of ["group_members", "groups", "devices", "published_sections", "items"]) db.run(sql.raw(`DELETE FROM "${table}"`));
  db.run(sql`DELETE FROM people WHERE id <> ${LOCAL_PERSON_ID}`);
  // What the migrations stamped with the hour they ran, held still.
  db.run(sql`UPDATE people SET created_at = ${NOW}`);
  db.run(sql`UPDATE pipeline_steps SET owner_person_id = NULL, owner_group_id = NULL`);
  db.run(sql`DELETE FROM app_settings WHERE key LIKE 'managed.%' OR key LIKE 'record.%' OR key LIKE 'policy.%' OR key LIKE 'sync.%'`);
  db.run(sql`UPDATE app_settings SET updated_at = ${NOW}`);
  db.run(
    sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, assignee_id, created_at, updated_at) VALUES (${ITEM}, 'EO-1', 'item-type', 'Held at Done', 'default', 'ready_to_merge', ${LOCAL_PERSON_ID}, ${NOW}, ${NOW})`,
  );
  db.run(
    sql`INSERT INTO items (id, key, type_id, title, pipeline_id, step_id, assignee_id, created_at, updated_at) VALUES (${ITEM_FREE}, 'EO-2', 'item-type', 'At To Do', 'default', 'todo', NULL, ${NOW}, ${NOW})`,
  );
  db.run(sql`PRAGMA foreign_keys = ON`);
  removeScratch(join(scratch, "managed"));
  removeScratch(join(scratch, "organisation-secrets"));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  arrange(db);
  const tables = snapshot(db);
  const known = new Set<string>();
  collect(tables, known);
  collect(CHANNELS, known);
  for (const constant of CONSTANTS) known.add(constant);
  const names = new Map<string, string>();

  const pushes: { channel: string; payload: unknown }[] = [];
  const stop = bridgePushChannels({ send: (wireChannel, payload) => pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) });
  const answers: Answers = [];
  const calls: unknown[] = [];
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      const given = typeof call.payload === "function" ? (call.payload as (answers: Answers) => unknown)(answers) : call.payload;
      const payload = given === undefined ? undefined : (JSON.parse(JSON.stringify(given).replaceAll(RECORD, serverAddress)) as unknown);
      pushes.length = 0;
      exchanges = [];
      hooks.minted = [];
      hooks.salted = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc(call.channel, payload === undefined ? undefined : structuredClone(payload));
      } finally {
        vi.useRealTimers();
      }
      const answered = JSON.parse(JSON.stringify(result)) as { ok?: boolean; data?: unknown };
      answers.push(answered.ok === true ? answered.data : answered);
      calls.push(
        steadied(
          known,
          addressed({
            channel: call.channel,
            ...(payload === undefined ? {} : { payload }),
            now,
            minted: hooks.minted,
            salts: hooks.salted,
            result: answered,
            pushes,
            http: exchanges,
            files: files(),
          }),
          names,
        ),
      );
    }
  } finally {
    stop();
  }
  return {
    what: recordedCase.what,
    tables,
    calls,
    after: steadied(known, addressed(snapshot(db)), names),
  };
}

it("records what the identity, session and policy channels answer, write, push and ask of the record, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of [SOLO, SIGNED_IN]) cases.push(await record(handle.db, recordedCase));
  const called = new Set([SOLO, SIGNED_IN].flatMap((recordedCase) => recordedCase.calls.map((call) => call.channel)));
  if ([...called].sort().join() !== [...CHANNELS].sort().join()) throw new Error("every channel this slice ports must be recorded, and only those");
  holdTo("ported-identity.json", { channels: CHANNELS, tables: TABLES, machine: MACHINE, constants: CONSTANTS, cases });
});
