import { createCipheriv, createHash } from "node:crypto";
import { chmodSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { OsCryptKeys } from "../secrets/osCrypt.js";
import { clearTables, FIXTURES, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite } from "../testing/portedRecorder.js";

/**
 * The module secrets, environment variables and MCP-server secrets, as the TypeScript backend
 * keeps them: the answer, the rows, and every file under userData they leave, for
 * rust/eo-core/src/ported/secrets.rs (rust/eo-core/src/ported/PORTING.md).
 *
 * The keychain is the case's. The recorder's hello is linux's `basic_text`, which Electron
 * reports unavailable; a case may stand in another keychain the shell could have found — a
 * keyring's `v11`, the macOS Keychain's key, a DPAPI key — by swapping the keys `osCrypt.ts` is
 * built with, as a different `hello.keychain` would. The arithmetic is the real one. Every case
 * records the keychain it ran under, and the replay builds its store from the same keys.
 *
 * And the environment is the case's: a reference resolves against `process.env`, which this
 * test stubs for the variables it names.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const keychain = vi.hoisted(() => ({ current: null as OsCryptKeys | null }));

vi.mock("../secrets/osCrypt.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../secrets/osCrypt.js")>();
  return {
    ...original,
    // The keys read at each call, so a case can stand in its own.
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

const { createOsCryptStore, darwinKey, linuxBasicKey, linuxKeyringKey } = await vi.importActual<typeof import("../secrets/osCrypt.js")>("../secrets/osCrypt.js");

/** Every table these channels read. */
const TABLES = ["pipeline_steps", "mcp_servers"];
const NOW = 1_750_000_000_000;
/** The directories under userData these channels keep files in. */
const ROOTS = ["module-secrets", "organisation-secrets", "mcp-server-secrets"];

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const STEP = id(0x51);
const OTHER_STEP = id(0x52);
const SERVER = id(0x61);
const OTHER_SERVER = id(0x62);
const BAD_SERVER = "not/an id";
const GONE = id(0x99);

const hash = (scope: string): string => createHash("sha256").update(scope).digest("hex");
const STEP_DIR = `module-secrets/steps/${hash(STEP)}`;

const KEYCHAINS: Record<string, OsCryptKeys> = {
  // The recorder's own: linux with no keyring, which Electron reports unavailable.
  recorder: { scheme: "linux", v10: linuxBasicKey(), v11: null, backend: "basic_text", available: false },
  keyring: { scheme: "linux", v10: linuxBasicKey(), v11: linuxKeyringKey("ported keyring password"), backend: "gnome_libsecret", available: true },
  // basic_text reported available: not what the shell sends, but a branch the store has.
  plainText: { scheme: "linux", v10: linuxBasicKey(), v11: null, backend: "basic_text", available: true },
  noKeys: { scheme: "linux", v10: null, v11: null, backend: "kwallet5", available: true },
  darwin: { scheme: "darwin", v10: darwinKey("ported keychain password"), v11: null, backend: "keychain", available: true },
  win32: { scheme: "win32", v10: Buffer.from(Array.from({ length: 32 }, (_, n) => n * 7 + 1)), v11: null, backend: "dpapi", available: true },
};

const asHello = (keys: OsCryptKeys): Record<string, unknown> => ({
  scheme: keys.scheme,
  v10: keys.v10 === null ? null : keys.v10.toString("base64"),
  v11: keys.v11 === null ? null : keys.v11.toString("base64"),
  backend: keys.backend,
  available: keys.available,
});

/**
 * What `keys` would write for `plain`, as a file the case starts with. win32's format draws a
 * fresh nonce for every value; a file a case starts with takes a fixed one, so the recording is
 * the same from run to run.
 */
const encrypted = (keys: OsCryptKeys, plain: string): Buffer => {
  if (keys.scheme !== "win32" || keys.v10 === null) return createOsCryptStore({ ...keys, available: true }).encryptString(plain);
  const nonce = createHash("sha256").update(plain).digest().subarray(0, 12);
  const cipher = createCipheriv("aes-256-gcm", keys.v10, nonce);
  const body = Buffer.concat([cipher.update(plain, "utf8"), cipher.final()]);
  return Buffer.concat([Buffer.from("v10"), nonce, body, cipher.getAuthTag()]);
};

/** The secret a file holds under `keys`, or null for one that is not a ciphertext of theirs. */
const decrypted = (keys: OsCryptKeys, base64: string): string | null => {
  try {
    return createOsCryptStore({ ...keys, available: true }).decryptString(Buffer.from(base64, "base64"));
  } catch {
    return null;
  }
};

type Listed = { path: string; base64?: string; dir?: true; mode?: number };
type Steadied = { what: string; keychain: Record<string, unknown>; filesAfter: Listed[]; [field: string]: unknown };

/**
 * A recording held to the one before it as the replay holds the shell to it: a file the
 * handler wrote with a fresh nonce is the same file when it is the same version holding the
 * same secret, so the bytes already recorded are kept.
 */
function steadied(cases: Steadied[]): void {
  const file = join(FIXTURES, "ported-secrets.json");
  if (!existsSync(file)) return;
  const before = (JSON.parse(readFileSync(file, "utf8")) as { cases: { what: string; filesAfter: Listed[] }[] }).cases;
  for (const recorded of cases) {
    const keys = Object.values(KEYCHAINS).find((candidate) => JSON.stringify(asHello(candidate)) === JSON.stringify(recorded.keychain));
    const earlier = before.find((candidate) => candidate.what === recorded.what);
    if (keys === undefined || earlier === undefined) continue;
    for (const entry of recorded.filesAfter) {
      const old = earlier.filesAfter.find((candidate) => candidate.path === entry.path);
      if (entry.base64 === undefined || old?.base64 === undefined || old.base64 === entry.base64) continue;
      const sameVersion = Buffer.from(old.base64, "base64").subarray(0, 3).equals(Buffer.from(entry.base64, "base64").subarray(0, 3));
      const secret = decrypted(keys, entry.base64);
      if (sameVersion && secret !== null && secret === decrypted(keys, old.base64)) entry.base64 = old.base64;
    }
  }
}

/** A file or a directory under userData. */
type Entry = { path: string; dir: true } | { path: string; base64: string; mode: number };

const file = (path: string, content: Buffer | string, mode = 0o644): Entry => ({
  path,
  base64: (typeof content === "string" ? Buffer.from(content, "utf8") : content).toString("base64"),
  mode,
});
const dir = (path: string): Entry => ({ path, dir: true });
const json = (value: unknown): string => JSON.stringify(value);

interface Arranged {
  what: string;
  keychain?: keyof typeof KEYCHAINS;
  environment?: Record<string, string>;
  rows?: string[];
  files?: Entry[];
  calls: [string, unknown?][];
}

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
});

afterAll(async () => {
  keychain.current = null;
  await backend.stop();
});

/** Every file and directory under the roots, in path order. */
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

describe("the secrets the shell keeps in Rust", () => {
  it("answer, write and leave files as the TypeScript backend does", async () => {
    const db = backend.db;
    const userData = backend.hello.userDataPath;
    const step = (stepId: string): string => `INSERT INTO pipeline_steps (id, pipeline_id, position, name) VALUES ('${stepId}', '${id(0x50)}', 0, 'Deploy')`;
    const server = (serverId: string, name: string): string =>
      `INSERT INTO mcp_servers (id, name, transport, created_at, updated_at) VALUES ('${serverId}', '${name}', 'stdio', 1, 1)`;
    const steps = [step(STEP), step(OTHER_STEP)];
    const servers = [server(SERVER, "github"), server(OTHER_SERVER, "linear"), server(BAD_SERVER, "odd")];
    const keyring = KEYCHAINS.keyring!;
    const darwin = KEYCHAINS.darwin!;
    const win32 = KEYCHAINS.win32!;

    const cases: Arranged[] = [
      {
        what: "nothing stored, and every refusal of the lists",
        rows: steps,
        calls: [
          ["moduleSecrets:list"],
          ["moduleSecrets:list", {}],
          ["moduleSecrets:list", { stepId: null }],
          ["moduleSecrets:list", { stepId: STEP }],
          ["moduleSecrets:list", { stepId: GONE }],
          ["moduleSecrets:list", null],
          ["moduleSecrets:list", []],
          ["moduleSecrets:list", "x"],
          ["moduleSecrets:list", { stepId: 5 }],
          ["moduleSecrets:list", { stepId: false, extra: 1 }],
          ["environmentVariables:list"],
          ["environmentVariables:list", {}],
          ["environmentVariables:list", { stepId: STEP }],
          ["environmentVariables:list", null],
          ["environmentVariables:list", { stepId: [] }],
          ["moduleSecrets:reveal", { name: "FLY_API_TOKEN" }],
          ["moduleSecrets:reveal", { name: "FLY_API_TOKEN", stepId: GONE }],
          ["moduleSecrets:reveal", { name: "FLY_API_TOKEN", stepId: STEP }],
          ["moduleSecrets:reveal"],
          ["moduleSecrets:reveal", {}],
          ["moduleSecrets:reveal", { name: "1A" }],
          ["moduleSecrets:reveal", { name: 1, stepId: 2 }],
        ],
      },
      {
        what: "a keyring: values stored shared and per step, listed and revealed",
        keychain: "keyring",
        rows: steps,
        calls: [
          ["moduleSecrets:set", { name: "FLY_API_TOKEN", value: "shared-token" }],
          ["moduleSecrets:set", { name: "FLY_API_TOKEN", value: "step tøken ✓ 🔑", stepId: STEP }],
          ["moduleSecrets:set", { name: "SLACK_WEBHOOK", value: "https://hooks.example/1", stepId: null }],
          ["moduleSecrets:set", { name: "_under", value: "x".repeat(40) }],
          ["moduleSecrets:list", { stepId: STEP }],
          ["moduleSecrets:list", { stepId: OTHER_STEP }],
          ["moduleSecrets:reveal", { name: "FLY_API_TOKEN" }],
          ["moduleSecrets:reveal", { name: "FLY_API_TOKEN", stepId: STEP }],
          ["moduleSecrets:reveal", { name: "SLACK_WEBHOOK", stepId: STEP }],
          ["moduleSecrets:set", { name: "FLY_API_TOKEN", value: "replaced" }],
          ["moduleSecrets:reveal", { name: "FLY_API_TOKEN" }],
        ],
      },
      {
        what: "the set refusals, in the contract's words and the handler's",
        keychain: "keyring",
        rows: steps,
        calls: [
          ["moduleSecrets:set"],
          ["moduleSecrets:set", null],
          ["moduleSecrets:set", {}],
          ["moduleSecrets:set", { name: "1A", value: "" }],
          ["moduleSecrets:set", { name: "A-B", value: 5, reference: 5, stepId: 5 }],
          ["moduleSecrets:set", { name: "A", reference: null }],
          ["moduleSecrets:set", { name: "A", reference: { variable: "9" } }],
          ["moduleSecrets:set", { name: "A", reference: { variable: 9 } }],
          ["moduleSecrets:set", { name: "A", reference: [] }],
          ["moduleSecrets:set", { name: "A" }],
          ["moduleSecrets:set", { name: "A", value: "v", reference: {} }],
          ["moduleSecrets:set", { name: "A", value: "v", stepId: GONE }],
          ["moduleSecrets:set", { name: "A", stepId: GONE }],
          ["moduleSecrets:set", { name: "A", reference: {}, stepId: GONE }],
        ],
      },
      {
        what: "no keychain: a value is refused, a reference is kept",
        rows: steps,
        files: [file("module-secrets/secret-OLD.bin", encrypted(keyring, "old"))],
        environment: { PORTED_REF_SET: "set" },
        calls: [
          ["moduleSecrets:set", { name: "FLY_API_TOKEN", value: "x" }],
          ["moduleSecrets:set", { name: "FLY_API_TOKEN", reference: {} }],
          ["moduleSecrets:set", { name: "JAVA_HOME", reference: { variable: "PORTED_REF_SET" }, stepId: STEP }],
          ["moduleSecrets:list", { stepId: STEP }],
          ["moduleSecrets:reveal", { name: "FLY_API_TOKEN" }],
          ["moduleSecrets:reveal", { name: "OLD" }],
          ["moduleSecrets:reveal", { name: "JAVA_HOME", stepId: STEP }],
          ["moduleSecrets:set", { name: "OLD", reference: {} }],
          ["moduleSecrets:list", {}],
        ],
      },
      {
        what: "a value and a reference replace each other, and say so",
        keychain: "keyring",
        rows: steps,
        files: [
          file("module-secrets/secret-A.bin", encrypted(keyring, "a"), 0o600),
          file("module-secrets/reference-B.json", json({ variable: "PORTED_REF_SET" }), 0o600),
          file("module-secrets/secret-C.bin", Buffer.from("v11 not a ciphertext")),
          file(`${STEP_DIR}/secret-A.bin`, encrypted(keyring, "step a")),
        ],
        environment: { PORTED_REF_SET: "set" },
        calls: [
          ["moduleSecrets:list", { stepId: STEP }],
          ["moduleSecrets:set", { name: "A", reference: { variable: "PORTED_REF_SET" } }],
          ["moduleSecrets:set", { name: "B", value: "now a value" }],
          ["moduleSecrets:set", { name: "C", reference: {} }],
          ["moduleSecrets:set", { name: "A", reference: {}, stepId: STEP }],
          ["moduleSecrets:set", { name: "A", reference: {}, stepId: STEP }],
          ["moduleSecrets:set", { name: "A", value: "again", stepId: STEP }],
          ["moduleSecrets:list", { stepId: STEP }],
        ],
      },
      {
        what: "references resolve against EO's environment",
        keychain: "keyring",
        rows: steps,
        files: [
          file("module-secrets/reference-SET.json", json({ variable: "PORTED_REF_SET" })),
          file("module-secrets/reference-EMPTY.json", json({ variable: "PORTED_REF_EMPTY" })),
          file("module-secrets/reference-ABSENT.json", json({ variable: "PORTED_REF_ABSENT" })),
          file("module-secrets/reference-toString.json", json({ variable: "toString" })),
          file("module-secrets/reference-PROTO.json", json({ variable: "__proto__" })),
          file("module-secrets/reference-VALUE_OF.json", json({ variable: "valueOf", other: 1 })),
          file(`${STEP_DIR}/reference-SET.json`, json({ variable: "PORTED_REF_ABSENT" })),
          file(`${STEP_DIR}/reference-STEP_ONLY.json`, json({ variable: "PORTED_REF_SET" })),
        ],
        environment: { PORTED_REF_SET: "set", PORTED_REF_EMPTY: "" },
        calls: [
          ["moduleSecrets:list", {}],
          ["moduleSecrets:list", { stepId: STEP }],
          ["moduleSecrets:reveal", { name: "SET" }],
          ["moduleSecrets:reveal", { name: "SET", stepId: STEP }],
        ],
      },
      {
        what: "entries that are there and cannot be read",
        keychain: "keyring",
        rows: steps,
        files: [
          file("module-secrets/reference-BAD_JSON.json", "{"),
          file("module-secrets/reference-NOT_A_NAME.json", json({ variable: "1x" })),
          file("module-secrets/reference-NUMBER.json", json({ variable: 5 })),
          file("module-secrets/reference-ARRAY.json", json(["variable"])),
          file("module-secrets/reference-NULL.json", "null"),
          dir("module-secrets/secret-A_DIRECTORY.bin"),
          file("module-secrets/secret-GARBAGE.bin", Buffer.from([0x76, 0x31, 0x30, 1, 2, 3])),
          file("module-secrets/secret-EMPTY.bin", Buffer.alloc(0)),
          file("module-secrets/secret-UNPREFIXED.bin", "written before encryption"),
          file("module-secrets/secret-OTHER_KEY.bin", encrypted(KEYCHAINS.darwin!, "darwin's")),
          file("module-secrets/secret-V10.bin", encrypted(KEYCHAINS.plainText!, "basic text's")),
          file("module-secrets/secret-a-b.bin", encrypted(keyring, "not a name")),
          file("module-secrets/reference-.json", json({ variable: "X" })),
          file("module-secrets/stray.txt", "nothing"),
        ],
        calls: [
          ["moduleSecrets:list", {}],
          ["moduleSecrets:reveal", { name: "BAD_JSON" }],
          ["moduleSecrets:reveal", { name: "NUMBER" }],
          ["moduleSecrets:reveal", { name: "A_DIRECTORY" }],
          ["moduleSecrets:reveal", { name: "GARBAGE" }],
          ["moduleSecrets:reveal", { name: "EMPTY" }],
          ["moduleSecrets:reveal", { name: "UNPREFIXED" }],
          ["moduleSecrets:reveal", { name: "OTHER_KEY" }],
          ["moduleSecrets:reveal", { name: "V10" }],
          ["environmentVariables:set", { name: "BAD_JSON", value: "v" }],
          ["environmentVariables:set", { name: "GARBAGE", value: "v" }],
        ],
      },
      {
        what: "a keyring's store without its keyring",
        rows: steps,
        files: [file("module-secrets/secret-A.bin", encrypted(keyring, "a")), file("module-secrets/secret-EMPTY.bin", Buffer.alloc(0))],
        calls: [["moduleSecrets:list", {}], ["moduleSecrets:reveal", { name: "A" }], ["moduleSecrets:reveal", { name: "EMPTY" }]],
      },
      {
        what: "a store that is a file",
        keychain: "keyring",
        rows: steps,
        files: [file("module-secrets", "not a directory")],
        calls: [["moduleSecrets:list", {}], ["moduleSecrets:reveal", { name: "A" }], ["environmentVariables:list", {}]],
      },
      {
        what: "the organisation's names",
        keychain: "keyring",
        rows: steps,
        files: [
          file("organisation-secrets/secret-FLY_API_TOKEN.bin", encrypted(keyring, "theirs")),
          file("organisation-secrets/secret-B.bin", encrypted(keyring, "b")),
          file("organisation-secrets/secret-UNREADABLE.bin", Buffer.from("v11xxxxxxxxxxxxxxxx")),
          dir("organisation-secrets/secret-DIRECTORY.bin"),
          file("organisation-secrets/other.bin", "x"),
          file("module-secrets/secret-FLY_API_TOKEN.bin", encrypted(keyring, "mine")),
        ],
        calls: [["moduleSecrets:list", {}], ["moduleSecrets:reveal", { name: "FLY_API_TOKEN" }]],
      },
      {
        what: "an organisation file whose name is no name",
        keychain: "keyring",
        rows: steps,
        files: [file("organisation-secrets/secret-a-b.bin", encrypted(keyring, "x"))],
        calls: [["moduleSecrets:list", {}]],
      },
      {
        what: "the organisation's store without a keychain",
        rows: steps,
        files: [file("organisation-secrets/secret-A.bin", encrypted(keyring, "x")), dir("organisation-secrets/sub")],
        calls: [["moduleSecrets:list", {}]],
      },
      {
        what: "clearing",
        keychain: "keyring",
        rows: steps,
        files: [
          file("module-secrets/secret-A.bin", encrypted(keyring, "a")),
          file("module-secrets/reference-A.json", json({ variable: "A" })),
          file("module-secrets/variable-A.json", json({ value: "kept" })),
          file(`${STEP_DIR}/secret-A.bin`, encrypted(keyring, "step a")),
          file(`${STEP_DIR}/reference-B.json`, json({ variable: "B" })),
        ],
        calls: [
          ["moduleSecrets:clear", { name: "A", stepId: GONE }],
          ["moduleSecrets:clear", { name: "a-b", stepId: GONE }],
          ["moduleSecrets:clear", { name: "A" }],
          ["moduleSecrets:clear", { name: "A", stepId: STEP }],
          ["moduleSecrets:clear", { name: "B", stepId: STEP }],
          ["moduleSecrets:clear", { name: "NEVER", stepId: OTHER_STEP }],
          ["moduleSecrets:clear", { name: "a-b" }],
          ["moduleSecrets:clear", { name: "" }],
          ["moduleSecrets:clear", { name: "say \"hi\"\n\u0001\u007f  ✓", stepId: null }],
          ["moduleSecrets:clear"],
          ["moduleSecrets:clear", {}],
          ["moduleSecrets:clear", { name: 5, stepId: 5 }],
        ],
      },
      {
        what: "environment variables, shared and per step",
        rows: steps,
        files: [
          file("module-secrets/variable-REGION.json", json({ value: "eu" })),
          file("module-secrets/variable-EMPTY.json", json({ value: "" })),
          file("module-secrets/variable-NUMBER.json", json({ value: 5 })),
          file("module-secrets/variable-BROKEN.json", "{"),
          dir("module-secrets/variable-DIRECTORY.json"),
          file("module-secrets/variable-1x.json", json({ value: "no name" })),
          file(`${STEP_DIR}/variable-REGION.json`, json({ value: "us", extra: true })),
          file(`${STEP_DIR}/variable-ONLY_HERE.json`, json({ value: "here" })),
        ],
        calls: [
          ["environmentVariables:list", {}],
          ["environmentVariables:list", { stepId: STEP }],
          ["environmentVariables:list", { stepId: GONE }],
          ["environmentVariables:set", { name: "REGION", value: "ap" }],
          ["environmentVariables:set", { name: "NEW", value: "a value with \"quotes\" and ✓" }],
          ["environmentVariables:set", { name: "NEW", value: "x", stepId: STEP }],
          ["environmentVariables:set", { name: "NEW", value: "x", stepId: GONE }],
          ["environmentVariables:set", { name: "BROKEN", value: "mended" }],
          ["moduleSecrets:set", { name: "DIRECTORY", reference: {} }],
          ["moduleSecrets:set", { name: "REGION", reference: {} }],
          ["moduleSecrets:set", { name: "BROKEN", reference: {} }],
          ["moduleSecrets:set", { name: "ONLY_HERE", reference: {}, stepId: STEP }],
          ["moduleSecrets:set", { name: "ONLY_HERE", reference: {} }],
          ["environmentVariables:list", { stepId: STEP }],
        ],
      },
      {
        what: "the variable refusals",
        keychain: "keyring",
        rows: steps,
        files: [
          file("module-secrets/secret-SECRET.bin", encrypted(keyring, "s")),
          file(`${STEP_DIR}/reference-REF.json`, json({ variable: "X" })),
          file("module-secrets/reference-DANGLING.json", json({ variable: "PORTED_REF_ABSENT" })),
          file("module-secrets/secret-UNREADABLE.bin", "v11"),
        ],
        calls: [
          ["environmentVariables:set", { name: "PATH", value: "/bin" }],
          ["environmentVariables:set", { name: "path", value: "/bin" }],
          ["environmentVariables:set", { name: "Home", value: "/" }],
          ["environmentVariables:set", { name: "EO_TOKEN", value: "x" }],
          ["environmentVariables:set", { name: "eo_", value: "x" }],
          ["environmentVariables:set", { name: "ANTHROPIC_API_KEY", value: "x" }],
          ["environmentVariables:set", { name: "codex_home", value: "x" }],
          ["environmentVariables:set", { name: "CLAUDE_CODE_FORK_SUBAGENT", value: "x" }],
          ["environmentVariables:set", { name: "E", value: "" }],
          ["environmentVariables:set", { name: "N", value: "a\u0000b" }],
          ["environmentVariables:set", { name: "SECRET", value: "x" }],
          ["environmentVariables:set", { name: "REF", value: "x", stepId: STEP }],
          ["environmentVariables:set", { name: "REF", value: "x" }],
          ["environmentVariables:set", { name: "DANGLING", value: "x" }],
          ["environmentVariables:set", { name: "UNREADABLE", value: "x" }],
          ["environmentVariables:set", { name: "PATH", value: "x", stepId: GONE }],
          ["environmentVariables:set"],
          ["environmentVariables:set", null],
          ["environmentVariables:set", {}],
          ["environmentVariables:set", { name: "1", value: 5, stepId: 5 }],
          ["environmentVariables:set", { name: "", value: "" }],
          ["environmentVariables:set", { name: "A", value: null }],
        ],
      },
      {
        what: "clearing variables",
        rows: steps,
        files: [
          file("module-secrets/variable-A.json", json({ value: "a" })),
          file("module-secrets/secret-A.bin", encrypted(keyring, "kept")),
          file(`${STEP_DIR}/variable-A.json`, json({ value: "step" })),
        ],
        calls: [
          ["environmentVariables:clear", { name: "A", stepId: STEP }],
          ["environmentVariables:clear", { name: "A" }],
          ["environmentVariables:clear", { name: "A" }],
          ["environmentVariables:clear", { name: "a-b" }],
          ["environmentVariables:clear", { name: "a-b", stepId: GONE }],
          ["environmentVariables:clear", { name: "" }],
          ["environmentVariables:clear"],
          ["environmentVariables:clear", { name: 1 }],
          ["environmentVariables:clear", { name: "A", stepId: 1 }],
          ["environmentVariables:list", {}],
        ],
      },
      {
        what: "the macOS Keychain's key",
        keychain: "darwin",
        rows: steps,
        files: [file("module-secrets/secret-PRESET.bin", encrypted(darwin, "preset")), file("module-secrets/secret-UNPREFIXED.bin", "plain")],
        calls: [
          ["moduleSecrets:set", { name: "A", value: "darwin ✓" }],
          ["moduleSecrets:reveal", { name: "A" }],
          ["moduleSecrets:reveal", { name: "PRESET" }],
          ["moduleSecrets:reveal", { name: "UNPREFIXED" }],
          ["moduleSecrets:list", {}],
        ],
      },
      {
        what: "Windows' DPAPI key: a fresh nonce for every value",
        keychain: "win32",
        rows: steps,
        files: [
          file("module-secrets/secret-PRESET.bin", encrypted(win32, "preset ✓")),
          file("module-secrets/secret-SHORT.bin", Buffer.concat([Buffer.from("v10"), Buffer.alloc(27)])),
          file("module-secrets/secret-EMPTY_BODY.bin", Buffer.concat([Buffer.from("v10"), Buffer.alloc(28)])),
          file("module-secrets/secret-TAMPERED.bin", Buffer.from(encrypted(win32, "tampered").map((byte, at, all) => (at === all.length - 1 ? byte ^ 1 : byte)))),
          file("module-secrets/secret-V11.bin", Buffer.concat([Buffer.from("v11"), encrypted(win32, "x").subarray(3)])),
        ],
        calls: [
          ["moduleSecrets:set", { name: "A", value: "windows" }],
          ["moduleSecrets:set", { name: "B", value: "w".repeat(100), stepId: STEP }],
          ["moduleSecrets:reveal", { name: "A" }],
          ["moduleSecrets:reveal", { name: "B", stepId: STEP }],
          ["moduleSecrets:reveal", { name: "PRESET" }],
          ["moduleSecrets:reveal", { name: "SHORT" }],
          ["moduleSecrets:reveal", { name: "EMPTY_BODY" }],
          ["moduleSecrets:reveal", { name: "TAMPERED" }],
          ["moduleSecrets:reveal", { name: "V11" }],
          ["moduleSecrets:list", {}],
        ],
      },
      {
        what: "a keychain that says it is available and holds no key",
        keychain: "noKeys",
        rows: [...steps, ...servers],
        files: [file("module-secrets/secret-A.bin", encrypted(keyring, "a"))],
        calls: [
          ["moduleSecrets:set", { name: "B", value: "b" }],
          ["moduleSecrets:reveal", { name: "A" }],
          ["mcpServers:setSecret", { serverId: SERVER, name: "TOKEN", value: "t" }],
        ],
      },
      {
        what: "MCP-server secrets without a keychain",
        rows: servers,
        files: [file(`mcp-server-secrets/${SERVER}/secret-TOKEN.bin`, encrypted(keyring, "t"))],
        calls: [
          ["mcpServers:setSecret", { serverId: SERVER, name: "TOKEN", value: "t" }],
          ["mcpServers:setSecret", { serverId: GONE, name: "TOKEN", value: "t" }],
          ["mcpServers:revealSecret", { serverId: SERVER, name: "TOKEN" }],
          ["mcpServers:revealSecret", { serverId: SERVER, name: "OTHER" }],
          ["mcpServers:clearSecret", { serverId: SERVER, name: "OTHER" }],
          ["mcpServers:setSecret", { serverId: BAD_SERVER, name: "TOKEN", value: "t" }],
        ],
      },
      {
        what: "MCP-server secrets on basic_text, which is too weak to keep one",
        keychain: "plainText",
        rows: servers,
        calls: [
          ["mcpServers:setSecret", { serverId: SERVER, name: "TOKEN", value: "t" }],
          ["mcpServers:setSecret", { serverId: GONE, name: "TOKEN", value: "t" }],
        ],
      },
      {
        what: "MCP-server secrets in a keyring",
        keychain: "keyring",
        rows: servers,
        files: [
          file(`mcp-server-secrets/${OTHER_SERVER}/secret-KEPT.bin`, encrypted(keyring, "kept")),
          file(`mcp-server-secrets/${OTHER_SERVER}/secret-UNREADABLE.bin`, "v11 garbage"),
          dir(`mcp-server-secrets/${OTHER_SERVER}/secret-DIRECTORY.bin`),
        ],
        calls: [
          ["mcpServers:setSecret", { serverId: SERVER, name: "GITHUB_TOKEN", value: "ghp_example" }],
          ["mcpServers:setSecret", { serverId: SERVER, name: "GITHUB_TOKEN", value: "ghp_replaced ✓" }],
          ["mcpServers:revealSecret", { serverId: SERVER, name: "GITHUB_TOKEN" }],
          ["mcpServers:revealSecret", { serverId: OTHER_SERVER, name: "KEPT" }],
          ["mcpServers:revealSecret", { serverId: OTHER_SERVER, name: "UNREADABLE" }],
          ["mcpServers:revealSecret", { serverId: OTHER_SERVER, name: "DIRECTORY" }],
          ["mcpServers:revealSecret", { serverId: OTHER_SERVER, name: "ABSENT" }],
          ["mcpServers:revealSecret", { serverId: GONE, name: "KEPT" }],
          ["mcpServers:clearSecret", { serverId: OTHER_SERVER, name: "KEPT" }],
          ["mcpServers:clearSecret", { serverId: OTHER_SERVER, name: "NEVER" }],
          ["mcpServers:clearSecret", { serverId: GONE, name: "KEPT" }],
          ["mcpServers:revealSecret", { serverId: OTHER_SERVER, name: "KEPT" }],
          ["mcpServers:setSecret", { serverId: BAD_SERVER, name: "TOKEN", value: "t" }],
          ["mcpServers:revealSecret", { serverId: BAD_SERVER, name: "TOKEN" }],
          ["mcpServers:clearSecret", { serverId: BAD_SERVER, name: "TOKEN" }],
        ],
      },
      {
        what: "MCP-server secrets that cannot be written",
        keychain: "keyring",
        rows: servers,
        files: [file(`mcp-server-secrets/${SERVER}`, "a file"), dir(`mcp-server-secrets/${OTHER_SERVER}/secret-TOKEN.bin`)],
        calls: [
          ["mcpServers:setSecret", { serverId: SERVER, name: "TOKEN", value: "t" }],
          ["mcpServers:setSecret", { serverId: OTHER_SERVER, name: "TOKEN", value: "t" }],
          ["mcpServers:revealSecret", { serverId: SERVER, name: "TOKEN" }],
        ],
      },
      {
        what: "MCP-server secrets under the macOS Keychain",
        keychain: "darwin",
        rows: servers,
        calls: [
          ["mcpServers:setSecret", { serverId: SERVER, name: "TOKEN", value: "darwin" }],
          ["mcpServers:revealSecret", { serverId: SERVER, name: "TOKEN" }],
        ],
      },
      {
        what: "MCP-server secrets under DPAPI",
        keychain: "win32",
        rows: servers,
        calls: [
          ["mcpServers:setSecret", { serverId: SERVER, name: "TOKEN", value: "windows" }],
          ["mcpServers:revealSecret", { serverId: SERVER, name: "TOKEN" }],
        ],
      },
      {
        what: "the MCP-server secret refusals",
        keychain: "keyring",
        rows: servers,
        calls: [
          ["mcpServers:setSecret"],
          ["mcpServers:setSecret", null],
          ["mcpServers:setSecret", {}],
          ["mcpServers:setSecret", { serverId: 1, name: "a b", value: "" }],
          ["mcpServers:setSecret", { serverId: SERVER, name: "A", value: 5 }],
          ["mcpServers:clearSecret"],
          ["mcpServers:clearSecret", {}],
          ["mcpServers:clearSecret", { serverId: SERVER, name: "" }],
          ["mcpServers:clearSecret", { serverId: null, name: null }],
          ["mcpServers:revealSecret"],
          ["mcpServers:revealSecret", []],
          ["mcpServers:revealSecret", { serverId: SERVER, name: "9" }],
          ["mcpServers:revealSecret", { serverId: SERVER }],
        ],
      },
    ];

    const recorded: Steadied[] = [];
    for (const arranged of cases) {
      const keys = KEYCHAINS[arranged.keychain ?? "recorder"]!;
      clearTables(db, TABLES);
      for (const row of arranged.rows ?? []) db.run(sql.raw(row));
      arrange(userData, arranged.files ?? []);
      const environment = arranged.environment ?? {};
      for (const [name, value] of Object.entries(environment)) vi.stubEnv(name, value);
      keychain.current = keys;
      const tables = snapshot(db, TABLES);
      const files = listFiles(userData);
      const calls: RecordedWrite[] = [];
      try {
        for (const [channel, payload] of arranged.calls) calls.push(await write(backend, NOW, channel, payload));
      } finally {
        keychain.current = null;
        vi.unstubAllEnvs();
      }
      recorded.push({
        what: arranged.what,
        now: NOW,
        keychain: asHello(keys),
        environment,
        tables,
        files,
        calls,
        after: snapshot(db, TABLES),
        filesAfter: listFiles(userData),
      });
    }
    arrange(userData, []);
    steadied(recorded);
    holdTo("ported-secrets.json", { cases: recorded });
  });
});
