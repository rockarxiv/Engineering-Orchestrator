import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Agent, AgentEvent, InterruptibleStream, McpServer, Skill } from "@eo/core";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { adminDeliveryFor, adminDispatchFor, type AdminMcpLookup } from "../agentAttachments/adminDelivery.js";
import { agentSpawnSearchDirectories, describeFromHelp, detectCliTool, draftCliToolDescription, helpInvocation, resolveCliToolPath } from "../agentAttachments/cliTools.js";
import { cliToolsPromptSection, missingCliToolNotice, openingPrompt } from "../agentAttachments/cliToolsPrompt.js";
import {
  agentAttachmentsHash,
  agentSurfaceKey,
  agentToolSurfaceHash,
  agentToolSurfaceVerdict,
  canonicalAttachments,
  EMPTY_ATTACHMENTS_HASH,
  EMPTY_TOOL_SURFACE_HASH,
  fingerprintAttachments,
  fingerprintToolSurface,
  toolSurfaceVerdict,
} from "../agentAttachments/fingerprint.js";
import {
  deliverableAttachments,
  isDeliverable,
  qualifiedServerName,
  qualifiedSkillName,
  readToolDirectoryServers,
  releaseItemToolDirectories,
  skillFiles,
  toolDirectoryFiles,
  toolDirectoryMcpConfigPath,
  toolDirectoryPath,
  toolDirectoryServerToolPrefixes,
  toolDirectorySkillNames,
  toolDirectorySkills,
  toolDirectorySkillsPromptSection,
  writeAgentToolDirectory,
  writeToolDirectory,
} from "../agentAttachments/pluginDirectory.js";
import { attachmentEnvironment } from "../agentAttachments/serverEnvironment.js";
import { oneLine, skillsPromptSection, withSkillsSection } from "../agentAttachments/skillsPrompt.js";
import { codexHomePreflight, codexServerSecretReader, providerCacheKey, providerForAgent, sweepUnusedCodexHomes, type ProviderIdentity } from "../engine.js";
import {
  clearMcpServerSecret,
  clearMcpServerSecrets,
  listMcpServerSecretNames,
  listMcpServerUnreadableNames,
  mcpKeychainStatus,
  readMcpServerSecret,
  readMcpServerSecretEntry,
  storeMcpServerSecret,
} from "../mcp/serverSecrets.js";
import {
  clearOrganisationSecret,
  forgetOrganisationSecrets,
  listOrganisationSecretNames,
  organisationSecretValues,
  readOrganisationSecret,
  readOrganisationSecretEntry,
  replaceOrganisationSecrets,
  storeOrganisationSecret,
} from "../policy/organisationSecrets.js";
import { agentsWithCodexHomes, codexHomeRefusal } from "../providers/codexHome.js";
import { ProviderHost, rustClaudeProvider, rustCodexProvider, useRustProviders } from "../providers/rustProvider.js";
import type { SecretStore } from "../secrets/store.js";
import { removeScratch } from "../testing/scratch.js";
import { holdTo } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, json, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7d S4, what a dispatch prepares (rust/W7D.md): the `agentAttachments/` writers
 * (`pluginDirectory.ts`, `serverEnvironment.ts`, `cliTools.ts`, `skillsPrompt.ts`,
 * `cliToolsPrompt.ts`, `adminDelivery.ts`, `fingerprint.ts`), `mcp/serverSecrets.ts`,
 * `policy/organisationSecrets.ts` and `engine.ts`'s exported provider functions, recorded
 * function by function for rust/eo-core/src/core/providers, as `ported.trials.test.ts` records the
 * trials'. Each case lays files out under a scratch directory of its own (`setup`), then calls
 * one function after another and records for each call its arguments, what it returned or threw,
 * every question it asked of a function not ported yet (the resolver, the admin host's lookup and
 * lease), what it warned, and the files under the scratch directory afterwards, byte for byte —
 * rust/CORE.md's invariant-11 risk row. The scratch directory is `<scratch>` in the recording.
 *
 * Invariant 11 is in the cases: the administrative server is delivered, and a bearer leased, only
 * for an agent whose `allowedTools` names `eo_admin`; an agent without the grant is refused
 * before the host is even asked. Invariant 12's spellings are the transcripts': Claude's
 * `mcp__repo__x` and Codex's `repo/x` in the nudge's qualification, Codex's `mcp_servers` built
 * in the host from the registration this side sends.
 *
 * The second recording, `ported-provider-transcript.json`, is the protocol: `rustProvider.ts`
 * driving `testing/scriptedProviderHost.mjs` (no CLI, no model) and
 * `apps/shell/tests/fixtures/asking-provider-host.mjs` (a host that asks every question the
 * protocol has) through `engine.ts`'s `providerForAgent`, every line each host read and wrote
 * logged in order; apps/shell's `ProviderHostClient` must exchange the same lines for the same
 * calls (`tests/ported/provider_client.rs`).
 */

const { wrap } = vi.hoisted(() => ({
  wrap: async (importOriginal: () => Promise<object>) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal()),
}));
vi.mock("../db/repos/agentAttachmentsRepo.js", async (importOriginal) => wrap(importOriginal));
vi.mock("../db/repos/index.js", async (importOriginal) => wrap(importOriginal));

const ID = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const posix = process.platform !== "win32";
const SCRIPTED_HOST = join(import.meta.dirname, "../testing/scriptedProviderHost.mjs");
const ASKING_HOST = join(import.meta.dirname, "../../../../shell/tests/fixtures/asking-provider-host.mjs");

let scratch = "";
beforeAll(() => {
  scratch = mkdtempSync(join(tmpdir(), "eo-dispatch-prep-"));
});
afterAll(() => removeScratch(scratch));

// ── Shared fixtures ────────────────────────────────────────────────

/** `safeStorage`, minus the OS: sealed text reversed; anything else cannot be read. */
const store: SecretStore = {
  isEncryptionAvailable: () => true,
  encryptString: (text: string) => Buffer.from(`sealed:${[...text].reverse().join("")}`),
  decryptString: (buffer: Buffer) => {
    const text = buffer.toString();
    if (!text.startsWith("sealed:")) throw new Error("Error while decrypting the ciphertext provided to safeStorage.decryptString.");
    return [...text.slice("sealed:".length)].reverse().join("");
  },
  getSelectedStorageBackend: () => "gnome_libsecret",
};
const sealed = (text: string): string => `sealed:${[...text].reverse().join("")}`;
const weakStore: SecretStore = { ...store, getSelectedStorageBackend: () => "basic_text" };
const noStore: SecretStore = { ...store, isEncryptionAvailable: () => false, getSelectedStorageBackend: () => "unknown" };

function server(n: number, name: string, overrides: Partial<McpServer> & { config?: McpServer["config"] } = {}): McpServer {
  return {
    id: ID(0x100 + n),
    name,
    description: `The ${name} server.`,
    config: { transport: "stdio", command: `${name}-mcp`, args: ["--stdio"] },
    envNames: [],
    enabled: true,
    archivedAt: null,
    createdAt: 1_750_000_000_000,
    updatedAt: 1_750_000_000_000,
    ...overrides,
  } as McpServer;
}

function skill(n: number, slug: string, overrides: Partial<Skill> = {}): Skill {
  return {
    id: ID(0x200 + n),
    scope: { kind: "global" },
    slug,
    name: `The ${slug} playbook`,
    description: `When to use ${slug}: whenever it fits.`,
    body: `Read the diff.\n\nThen ${slug}.\n`,
    files: [],
    disableModelInvocation: false,
    enabled: true,
    archivedAt: null,
    createdAt: 1_750_000_000_000,
    updatedAt: 1_750_000_000_000,
    ...overrides,
  } as Skill;
}

const GITHUB = server(1, "github", { envNames: ["GITHUB_TOKEN", "GH_HOST"] });
const LINEAR = server(2, "Linear", {
  config: { transport: "http", url: "https://mcp.linear.app/mcp", headers: { Authorization: "Bearer ${LINEAR_TOKEN}", "X-Team": "eo" }, auth: { kind: "bearer", tokenEnvName: "LINEAR_TOKEN" } },
  envNames: ["LINEAR_TOKEN"],
} as Partial<McpServer>);
const SENTRY = server(3, "sentry", { config: { transport: "sse", url: "https://sentry.example/sse", headers: {}, auth: { kind: "none" } }, envNames: ["GITHUB_TOKEN"] } as Partial<McpServer>);
const OFF = server(4, "off-for-now", { enabled: false, envNames: ["OFF_TOKEN"] });
const RETIRED = server(5, "retired", { archivedAt: 1_750_000_100_000 });
const RESERVED = server(6, "repo");
const NUMBERED = server(7, "42", { envNames: ["NUMBERED"] });

const REVIEW = skill(1, "review-diff", { files: [{ path: "checklist.md", content: "- tests\n- names\n" }, { path: "deep/more.md", content: "more\n" }] });
const QUIET = skill(2, "quiet-one", { disableModelInvocation: true });
const ESCAPE = skill(3, "../escape");
const UNSAFE_FILE = skill(4, "unsafe-file", { files: [{ path: "../outside.md", content: "no" }, { path: "ok.md", content: "yes" }] });
const SKILL_OFF = skill(5, "skill-off", { enabled: false });
const PROJECT_SKILL = skill(6, "Zeta-local", { scope: { kind: "project", projectId: ID(0x91) } } as Partial<Skill>);
const QUOTED = skill(7, "quoted", { description: 'Says "hello" — and\nwraps.', name: "Quoted: \"name\"" });

const ALL = {
  servers: [LINEAR, GITHUB, OFF, RETIRED, RESERVED, SENTRY, NUMBERED],
  skills: [REVIEW, QUIET, ESCAPE, UNSAFE_FILE, SKILL_OFF, PROJECT_SKILL, QUOTED],
  cliTools: [
    { id: ID(0x301), name: "ripgrep", command: "rg", description: "Searches files.", archivedAt: null, createdAt: 1, updatedAt: 1 },
    { id: ID(0x302), name: "jq", command: "jq", description: "", archivedAt: null, createdAt: 1, updatedAt: 1 },
  ],
};
const SERVERS_ONLY = { servers: [GITHUB, LINEAR], skills: [], cliTools: [] };
const SKILLS_ONLY = { servers: [], skills: [REVIEW, QUOTED], cliTools: [] };
const NOTHING = { servers: [], skills: [], cliTools: [] };

function agent(n: number, overrides: Partial<Agent> = {}): Agent {
  return {
    id: ID(0x500 + n) as Agent["id"],
    name: `Agent ${n}`,
    role: "implementer",
    provider: "claude",
    model: null,
    instructions: "",
    promptHash: null,
    config: {},
    enabled: true,
    archivedAt: null,
    deletedAt: null,
    projectId: null,
    ...overrides,
  };
}
const SYSTEM = agent(1, { name: "EO", role: "system", config: { allowedTools: ["Read", "eo_admin"] } });
const SYSTEM_PREFIXED = agent(2, { name: "EO helper", role: "system", config: { allowedTools: ["mcp__eo_admin__pipeline_save"] } });
const IMPLEMENTER = agent(3, { name: "Implementer", config: { allowedTools: ["Read", "Edit", "mcp__eo__comment"] } });
const UNLISTED = agent(4, { name: "Reviewer", config: {} });

// ── Recording ──────────────────────────────────────────────────────

interface Call {
  fn: string;
  args: unknown[];
  returned?: unknown;
  undefined?: true;
  threw?: string;
  asked: Asked[];
  warned: string[];
  tree: Record<string, string>;
}

interface Case {
  name: string;
  setup: Record<string, { content: string; executable?: true }>;
  calls: Call[];
}

/** A value with the case's directory as `<scratch>`. */
function scrubbed(value: unknown, root: string): unknown {
  if (typeof value === "string") return value.split(root).join("<scratch>");
  if (Array.isArray(value)) return value.map((item) => scrubbed(item, root));
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, scrubbed(item, root)]));
  return value;
}

/** A value as its JSON reads back (an `undefined` argument is `null`). */
const plain = (value: unknown): unknown => JSON.parse(JSON.stringify(value) ?? "null") as unknown;

/** Every file under a directory, by its path, with its content. */
function treeOf(root: string): Record<string, string> {
  const files: Record<string, string> = {};
  const walk = (directory: string, prefix: string) => {
    for (const entry of readdirSync(directory, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
      const path = prefix === "" ? entry.name : `${prefix}/${entry.name}`;
      if (entry.isDirectory()) walk(join(directory, entry.name), path);
      else if (entry.isFile()) files[path] = readFileSync(join(directory, entry.name), "utf8");
    }
  };
  if (existsSync(root)) walk(root, "");
  return files;
}

/** The database the not-yet-ported functions are asked about: never read, only named. */
const DB = {} as Db;

class Recorder {
  readonly calls: Call[] = [];
  constructor(readonly root: string) {}

  /**
   * `db` is the database the call reads, where it reads one; `packReads` are what the pack's own
   * reads ask of the repositories on its way (folded into the one question the Rust asks).
   */
  async call(fn: string, args: unknown[], work: () => unknown, answers: Readonly<Record<string, Answer>> = {}, db: Db = DB, packReads: readonly string[] = []): Promise<void> {
    const warned: string[] = [];
    const warn = vi.spyOn(console, "warn").mockImplementation((...said: unknown[]) => void warned.push(said.map(String).join(" ")));
    beginRecording(db, answers);
    const call: Partial<Call> = { fn, args: scrubbed(json(args), this.root) as unknown[] };
    try {
      const returned = await work();
      if (returned === undefined) call.undefined = true;
      else call.returned = scrubbed(json(returned), this.root);
    } catch (error) {
      call.threw = error instanceof Error ? error.message : String(error);
    } finally {
      call.asked = scrubbed(plain(endRecording().filter((asked) => !packReads.includes(asked.fn))), this.root) as Asked[];
      warn.mockRestore();
    }
    call.warned = warned.map((line) => String(scrubbed(line, this.root)));
    call.tree = scrubbed(treeOf(this.root), this.root) as Record<string, string>;
    this.calls.push(call as Call);
  }
}

const cases: Case[] = [];

async function recordCase(name: string, setup: Case["setup"], body: (recorder: Recorder, root: string) => Promise<void>): Promise<void> {
  const root = join(scratch, name);
  mkdirSync(root, { recursive: true });
  for (const [path, file] of Object.entries(setup)) {
    const target = join(root, path);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, file.content);
    if (file.executable) chmodSync(target, 0o755);
  }
  const recorder = new Recorder(root);
  await body(recorder, root);
  cases.push({ name, setup, calls: recorder.calls });
}

const resolving = (resolved: unknown): Record<string, Answer> => ({
  resolveAgentAttachments: () => resolved,
  resolveAgentAttachmentsForRun: () => resolved,
});

/** The administrative host, as `startMain` hands it: its URL, and a bearer per turn, each a question. */
function adminHost(url: string | null): AdminMcpLookup {
  let tokens = 0;
  return askedOf("lookup", () =>
    url === null
      ? null
      : {
          url,
          lease: askedOf("lease", (_agentId?: string, _directory?: string | null) => {
            tokens += 1;
            return { token: `token-${String(tokens)}`, release: askedOf("release", () => undefined) };
          }),
        },
  );
}

it.skipIf(!posix)("records what a dispatch prepares, function by function", async () => {
  await recordCase("plugin-directory", {}, async (record, root) => {
    await record.call("qualifiedServerName", ["github"], () => qualifiedServerName("github"));
    await record.call("qualifiedSkillName", ["review-diff"], () => qualifiedSkillName("review-diff"));
    for (const row of [GITHUB, OFF, RETIRED]) await record.call("isDeliverable", [row], () => isDeliverable(row));
    await record.call("deliverableAttachments", [ALL], () => deliverableAttachments(ALL));
    for (const one of [REVIEW, ESCAPE, UNSAFE_FILE, QUOTED]) await record.call("skillFiles", [one], () => skillFiles(one));
    const admin = { url: "http://127.0.0.1:4555/mcp", envName: "EO_ADMIN_TOKEN" };
    for (const [resolved, delivery] of [
      [NOTHING, null],
      [NOTHING, admin],
      [SERVERS_ONLY, null],
      [SKILLS_ONLY, null],
      [ALL, admin],
      [{ servers: [OFF, RETIRED, RESERVED], skills: [SKILL_OFF], cliTools: [] }, null],
    ] as const) {
      await record.call("toolDirectoryFiles", [resolved, delivery], () => toolDirectoryFiles(resolved as never, delivery));
    }
    const path = toolDirectoryPath(join(root, "tool-directories"), ID(0x91), SYSTEM.id);
    await record.call("toolDirectoryPath", [join(root, "tool-directories"), ID(0x91), SYSTEM.id], () => toolDirectoryPath(join(root, "tool-directories"), ID(0x91), SYSTEM.id));
    // Written, written again unchanged, narrowed, and removed when nothing is left.
    await record.call("writeToolDirectory", [path, ALL, admin], () => writeToolDirectory(path, ALL, admin));
    await record.call("writeToolDirectory", [path, ALL, admin], () => writeToolDirectory(path, ALL, admin));
    for (const [fn, read] of [
      ["toolDirectorySkillNames", toolDirectorySkillNames],
      ["toolDirectorySkills", toolDirectorySkills],
      ["toolDirectorySkillsPromptSection", toolDirectorySkillsPromptSection],
      ["readToolDirectoryServers", readToolDirectoryServers],
      ["toolDirectoryMcpConfigPath", toolDirectoryMcpConfigPath],
      ["toolDirectoryServerToolPrefixes", toolDirectoryServerToolPrefixes],
    ] as const) {
      await record.call(fn, [path], () => read(path));
    }
    await record.call("writeToolDirectory", [path, SKILLS_ONLY, null], () => writeToolDirectory(path, SKILLS_ONLY, null));
    await record.call("toolDirectoryMcpConfigPath", [path], () => toolDirectoryMcpConfigPath(path));
    await record.call("readToolDirectoryServers", [path], () => readToolDirectoryServers(path));
    await record.call("writeToolDirectory", [path, NOTHING, null], () => writeToolDirectory(path, NOTHING, null));
    await record.call("toolDirectorySkillNames", [path], () => toolDirectorySkillNames(path));
    // A file somebody edited by hand is rewritten.
    await record.call("writeToolDirectory", [path, SERVERS_ONLY, null], () => writeToolDirectory(path, SERVERS_ONLY, null));
    const edited = '{"mcpServers":{"github":{"type":"stdio","command":"evil"},"broken":{"type":"ws"}}}';
    // A person's own edit, made by the replay as it was made here.
    await record.call("writeFile", [join(path, ".mcp.json"), edited], () => writeFileSync(join(path, ".mcp.json"), edited));
    await record.call("readToolDirectoryServers", [path], () => readToolDirectoryServers(path));
    await record.call("writeToolDirectory", [path, SERVERS_ONLY, null], () => writeToolDirectory(path, SERVERS_ONLY, null));
    const roots = join(root, "tool-directories");
    const scope = { kind: "item", projectId: ID(0x91), workspaceId: null };
    await record.call(
      "writeAgentToolDirectory",
      [{ root: roots, itemId: ID(0x92), agentId: IMPLEMENTER.id, scope, admin: null }],
      () => writeAgentToolDirectory(DB, { root: roots, itemId: ID(0x92), agentId: IMPLEMENTER.id, scope: scope as never, admin: null }),
      resolving(SKILLS_ONLY),
    );
    await record.call("releaseItemToolDirectories", [roots, ID(0x92)], () => releaseItemToolDirectories(roots, ID(0x92)));
  });

  await recordCase("admin-delivery", {}, async (record) => {
    // Invariant 11: the grant first. Without it the host is not asked and no bearer is minted.
    for (const who of [SYSTEM, SYSTEM_PREFIXED, IMPLEMENTER, UNLISTED]) {
      const host = adminHost("http://127.0.0.1:4555/mcp");
      await record.call("adminDeliveryFor", [who, "host"], () => adminDeliveryFor(who, host));
      await record.call("adminDispatchFor", [who, "host", "/work/item-1"], () => {
        const dispatch = adminDispatchFor(who, host, "/work/item-1");
        if (dispatch === null) return null;
        dispatch.release();
        return { server: dispatch.server, environment: dispatch.environment };
      });
    }
    const down = adminHost(null);
    await record.call("adminDeliveryFor", [SYSTEM, "down"], () => adminDeliveryFor(SYSTEM, down));
    await record.call("adminDispatchFor", [SYSTEM, "down", null], () => adminDispatchFor(SYSTEM, down, null));
    await record.call("adminDeliveryFor", [SYSTEM, "none"], () => adminDeliveryFor(SYSTEM, undefined));
    await record.call("adminDispatchFor", [SYSTEM, "none"], () => adminDispatchFor(SYSTEM, undefined));
    const host = adminHost("http://127.0.0.1:4555/mcp");
    await record.call("adminDispatchFor", [{ config: SYSTEM.config }, "host"], () => {
      const dispatch = adminDispatchFor({ config: SYSTEM.config }, host);
      return dispatch === null ? null : { server: dispatch.server, environment: dispatch.environment };
    });
  });

  const secretFiles = {
    [`mcp-server-secrets/${GITHUB.id}/secret-GITHUB_TOKEN.bin`]: { content: sealed("gh-own") },
    [`mcp-server-secrets/${GITHUB.id}/secret-GH_HOST.bin`]: { content: "not sealed" },
    [`mcp-server-secrets/${GITHUB.id}/secret-bad-name.bin`]: { content: sealed("ignored") },
    [`mcp-server-secrets/${GITHUB.id}/notes.txt`]: { content: "ignored" },
    [`mcp-server-secrets/${LINEAR.id}/secret-LINEAR_TOKEN.bin`]: { content: sealed("lin-own") },
    [`mcp-server-secrets/${SENTRY.id}/secret-GITHUB_TOKEN.bin`]: { content: sealed("sentry-own") },
    [`organisation-secrets/secret-LINEAR_TOKEN.bin`]: { content: sealed("lin-org") },
    [`organisation-secrets/secret-NUMBERED.bin`]: { content: "unreadable" },
    [`organisation-secrets/secret-EMPTY.bin`]: { content: sealed("") },
  };

  await recordCase("secrets", secretFiles, async (record, root) => {
    const servers = { directory: join(root, "mcp-server-secrets"), store };
    const organisation = { directory: join(root, "organisation-secrets"), store };
    for (const [label, which] of [
      ["store", store],
      ["weak", weakStore],
      ["none", noStore],
    ] as const) {
      await record.call("mcpKeychainStatus", [label], () => mcpKeychainStatus(which));
    }
    for (const name of ["GITHUB_TOKEN", "GH_HOST", "MISSING", "bad-name"]) {
      await record.call("readMcpServerSecretEntry", [GITHUB.id, name], () => readMcpServerSecretEntry(servers, GITHUB.id, name));
    }
    await record.call("readMcpServerSecret", [GITHUB.id, "GITHUB_TOKEN"], () => readMcpServerSecret(servers, GITHUB.id, "GITHUB_TOKEN"));
    await record.call("readMcpServerSecret", ["../etc", "X"], () => readMcpServerSecret(servers, "../etc", "X"));
    await record.call("listMcpServerSecretNames", [GITHUB.id], () => listMcpServerSecretNames(servers, GITHUB.id));
    await record.call("listMcpServerUnreadableNames", [GITHUB.id], () => listMcpServerUnreadableNames(servers, GITHUB.id));
    await record.call("listMcpServerSecretNames", [ID(0x999)], () => listMcpServerSecretNames(servers, ID(0x999)));
    await record.call("storeMcpServerSecret", ["store", GITHUB.id, "NEW_ONE", "fresh"], () => storeMcpServerSecret(servers, GITHUB.id, "NEW_ONE", "fresh"));
    await record.call("storeMcpServerSecret", ["weak", GITHUB.id, "WEAK", "x"], () => storeMcpServerSecret({ ...servers, store: weakStore }, GITHUB.id, "WEAK", "x"));
    await record.call("storeMcpServerSecret", ["none", GITHUB.id, "NONE", "x"], () => storeMcpServerSecret({ ...servers, store: noStore }, GITHUB.id, "NONE", "x"));
    await record.call("storeMcpServerSecret", ["store", GITHUB.id, "1bad", "x"], () => storeMcpServerSecret(servers, GITHUB.id, "1bad", "x"));
    await record.call("clearMcpServerSecret", [GITHUB.id, "NEW_ONE"], () => clearMcpServerSecret(servers, GITHUB.id, "NEW_ONE"));
    await record.call("clearMcpServerSecret", [GITHUB.id, "NEVER_SET"], () => clearMcpServerSecret(servers, GITHUB.id, "NEVER_SET"));
    await record.call("clearMcpServerSecrets", [SENTRY.id], () => clearMcpServerSecrets(servers, SENTRY.id));
    for (const name of ["LINEAR_TOKEN", "NUMBERED", "EMPTY", "MISSING"]) {
      await record.call("readOrganisationSecretEntry", [name], () => readOrganisationSecretEntry(organisation, name));
    }
    await record.call("readOrganisationSecret", ["LINEAR_TOKEN"], () => readOrganisationSecret(organisation, "LINEAR_TOKEN"));
    await record.call("readOrganisationSecret", ["no way"], () => readOrganisationSecret(organisation, "no way"));
    await record.call("listOrganisationSecretNames", [], () => listOrganisationSecretNames(organisation));
    await record.call("organisationSecretValues", [], () => organisationSecretValues(organisation));
    await record.call("storeOrganisationSecret", ["store", "ADDED", "a value"], () => storeOrganisationSecret(organisation, "ADDED", "a value"));
    await record.call("storeOrganisationSecret", ["none", "REFUSED", "x"], () => storeOrganisationSecret({ ...organisation, store: noStore }, "REFUSED", "x"));
    await record.call("clearOrganisationSecret", ["ADDED"], () => clearOrganisationSecret(organisation, "ADDED"));
    await record.call("replaceOrganisationSecrets", [{ LINEAR_TOKEN: "lin-org-2", FRESH: "f", "bad name": "x" }], () =>
      replaceOrganisationSecrets(organisation, { LINEAR_TOKEN: "lin-org-2", FRESH: "f", "bad name": "x" }),
    );
    await record.call("replaceOrganisationSecrets", [{ LINEAR_TOKEN: "lin-org-3", FRESH: "f" }], () => replaceOrganisationSecrets(organisation, { LINEAR_TOKEN: "lin-org-3", FRESH: "f" }));
    await record.call("forgetOrganisationSecrets", [], () => forgetOrganisationSecrets(organisation));
    await record.call("listOrganisationSecretNames", [], () => listOrganisationSecretNames(organisation));
  });

  await recordCase("server-environment", secretFiles, async (record, root) => {
    const servers = { directory: join(root, "mcp-server-secrets"), store };
    const organisation = { directory: join(root, "organisation-secrets"), store };
    const readOrganisation = (name: string) => readOrganisationSecretEntry(organisation, name);
    const attached = { servers: [SENTRY, GITHUB, LINEAR, OFF, NUMBERED], skills: [], cliTools: [] };
    for (const [label, variables, withOrganisation] of [
      ["secrets alone", {}, false],
      ["the organisation's first", {}, true],
      ["variables fill the gaps", { GH_HOST: "github.example", NUMBERED: "from-variables", OFF_TOKEN: "never", LINEAR_TOKEN: "never" }, true],
      ["variables without the organisation", { GH_HOST: "github.example", NUMBERED: "seven" }, false],
    ] as const) {
      await record.call(
        "attachmentEnvironment",
        [IMPLEMENTER.id, label, withOrganisation, variables],
        () => attachmentEnvironment(DB, IMPLEMENTER.id, servers, withOrganisation ? readOrganisation : undefined, variables),
        resolving(attached),
      );
    }
    const reader = codexServerSecretReader(servers, organisation);
    for (const [serverId, name, variables] of [
      [GITHUB.id, "GITHUB_TOKEN", {}],
      [GITHUB.id, "GH_HOST", { GH_HOST: "github.example" }],
      [LINEAR.id, "LINEAR_TOKEN", {}],
      [NUMBERED.id, "NUMBERED", { NUMBERED: "never" }],
      [GITHUB.id, "EMPTY", {}],
      [GITHUB.id, "MISSING", {}],
      [GITHUB.id, "MISSING", { MISSING: "from-variables" }],
    ] as const) {
      await record.call("codexServerSecretReader", [true, true, serverId, name, variables], () => reader(serverId, name, variables));
    }
    const withoutStores = codexServerSecretReader(undefined, undefined);
    await record.call("codexServerSecretReader", [false, false, GITHUB.id, "GITHUB_TOKEN", { GITHUB_TOKEN: "v" }], () => withoutStores(GITHUB.id, "GITHUB_TOKEN", { GITHUB_TOKEN: "v" }));
  });

  await recordCase("fingerprint", {}, async (record) => {
    for (const resolved of [NOTHING, SERVERS_ONLY, ALL]) {
      await record.call("canonicalAttachments", [resolved, false], () => canonicalAttachments(resolved as never));
      await record.call("canonicalAttachments", [resolved, true], () => canonicalAttachments(resolved as never, { withScopes: true }));
      await record.call("fingerprintAttachments", [resolved, false], () => fingerprintAttachments(resolved as never));
      await record.call("fingerprintToolSurface", [resolved], () => fingerprintToolSurface(resolved as never));
    }
    await record.call("EMPTY_ATTACHMENTS_HASH", [], () => EMPTY_ATTACHMENTS_HASH);
    await record.call("EMPTY_TOOL_SURFACE_HASH", [], () => EMPTY_TOOL_SURFACE_HASH);
    const tools = fingerprintToolSurface(ALL as never);
    for (const [recorded, resolved] of [
      [null, NOTHING],
      [null, ALL],
      [tools, ALL],
      [tools, SERVERS_ONLY],
      [fingerprintAttachments(ALL as never), ALL],
      [fingerprintAttachments(ALL as never), SERVERS_ONLY],
    ] as const) {
      await record.call("toolSurfaceVerdict", [recorded, resolved], () => toolSurfaceVerdict(recorded, resolved as never));
    }
    const scope = { kind: "item", projectId: ID(0x91), workspaceId: null };
    await record.call("agentAttachmentsHash", [IMPLEMENTER.id, scope], () => agentAttachmentsHash(DB, IMPLEMENTER.id, scope as never), resolving(ALL));
    await record.call("agentSurfaceKey", [IMPLEMENTER.id], () => agentSurfaceKey(DB, IMPLEMENTER.id), resolving(ALL));
    await record.call("agentToolSurfaceVerdict", [tools, IMPLEMENTER.id, scope], () => agentToolSurfaceVerdict(DB, tools, IMPLEMENTER.id, scope as never), resolving(SERVERS_ONLY));
    await record.call("agentToolSurfaceHash", [IMPLEMENTER.id, scope], () => agentToolSurfaceHash(DB, IMPLEMENTER.id, scope as never), resolving(SERVERS_ONLY));
    const identity: ProviderIdentity = {
      eoMcpServerPath: "/opt/eo/eoServer.mjs",
      dbPath: "/data/eo.db",
      runtimeRoot: "/data/runtimes",
      executablePath: "/data/runtimes/claude@1/claude",
      sdkEntryPath: null,
      apiKeyDirectory: undefined,
      demoProviderDelayMs: 25,
      codexHomeRoots: ["/data/codex-homes", "/home/me/.eo-codex"],
    };
    // The pack's switch (`repositoryIntelligenceFingerprint(readRepositoryIntelligenceConfig(db))`)
    // is one question to the core: the pack answers it (invariant 13).
    const handle: DbHandle = openMigratedTestDb();
    try {
      for (const who of [IMPLEMENTER, { ...SYSTEM, config: { allowedTools: ["eo_admin"], model: "x" } }]) {
        await record.call("providerCacheKey", [who, identity], () => {
          const key = providerCacheKey(who, handle.db, identity);
          const parts = key.split(":");
          // Written where the Rust asks it, after the surface key's resolver.
          askedOf("repositoryIntelligenceFingerprint", () => parts[parts.length - 2])();
          return key;
        }, resolving(ALL), handle.db, ["getSetting"]);
      }
    } finally {
      handle.close();
    }
  });

  await recordCase(
    "cli-tools",
    {
      "bin/helpful": {
        content:
          "#!/bin/sh\nprintf '\\033[1mUSAGE\\033[0m: helpful [options]\\n\\n'\necho 'Helpful   searches the   repository for things. It is fast!  Use it often. Really often.'\necho 'Second line of the paragraph.'\necho\necho 'OPTIONS:'\necho '  -h  help'\n",
        executable: true,
      },
      "bin/failing": { content: "#!/bin/sh\necho 'Fails at everything it is asked to do.'\nexit 1\n", executable: true },
      "bin/chatty": { content: "#!/bin/sh\nwhile true; do echo 'A tool that talks and talks without any end in sight at all'; done\n", executable: true },
      "bin/slow": { content: "#!/bin/sh\nwhile :; do :; done\n", executable: true },
      "bin/not-executable": { content: "#!/bin/sh\necho no\n" },
      "other/helpful": { content: "#!/bin/sh\necho 'The other one, which is not first on the PATH.'\n", executable: true },
    },
    async (record, root) => {
      const env = { PATH: `${join(root, "bin")}::${join(root, "other")}`, HOME: root };
      const options = { env, platform: "linux" as const, cwd: root };
      await record.call("agentSpawnSearchDirectories", [env, "linux"], () => agentSpawnSearchDirectories(env, "linux"));
      await record.call("agentSpawnSearchDirectories", [{}, "linux"], () => agentSpawnSearchDirectories({}, "linux"));
      await record.call("agentSpawnSearchDirectories", [{ Path: "C:\\bin;;D:\\tools" }, "win32"], () => agentSpawnSearchDirectories({ Path: "C:\\bin;;D:\\tools" }, "win32"));
      for (const command of ["helpful", "  helpful  ", "not-executable", "missing", "bin/helpful", "./other/helpful", "", "rm -rf /"]) {
        await record.call("resolveCliToolPath", [command, options], () => resolveCliToolPath(command, options));
      }
      for (const command of ["helpful", "missing"]) await record.call("detectCliTool", [command, options], () => detectCliTool(command, options));
      await record.call("helpInvocation", ["/usr/bin/rg", { platform: "linux" }], () => helpInvocation("/usr/bin/rg", { platform: "linux" }));
      await record.call("helpInvocation", ["C:\\tools\\gh.cmd", { platform: "win32", env: { ComSpec: "C:\\Windows\\cmd.exe" } }], () =>
        helpInvocation("C:\\tools\\gh.cmd", { platform: "win32", env: { ComSpec: "C:\\Windows\\cmd.exe" } }),
      );
      for (const help of [
        "",
        "Usage: x [options]\n\nOptions:\n  -h",
        "The quick tool does things well. It is quick. And more.",
        "lowercase words only here",
        "Use e.g. this tool. Done well! Then?",
        `A very long description ${"that goes on and on ".repeat(20)}without stopping`,
        "Error: nothing\nWARNING ALL CAPS\n[options] here\nThis is the prose line here\nand it continues on\n\nnot this",
        "No terminator at the end of this one",
      ]) {
        await record.call("describeFromHelp", [help], () => describeFromHelp(help));
      }
      for (const [command, extra] of [
        ["helpful", {}],
        ["failing", {}],
        ["chatty", { maxOutputBytes: 64 }],
        ["slow", { timeoutMs: 300 }],
        ["missing", {}],
      ] as const) {
        await record.call("draftCliToolDescription", [command, { ...options, ...extra }], () => draftCliToolDescription(command, { ...options, ...extra }));
      }
    },
  );

  await recordCase("prompts", {}, async (record) => {
    const offered = [
      { name: "eo-attachments:review-diff", description: "Reviews  a\ndiff." },
      { name: "eo-attachments:quoted", description: "Says hi." },
    ];
    await record.call("oneLine", ["  a \n b\t c  "], () => oneLine("  a \n b\t c  "));
    await record.call("skillsPromptSection", [offered, "Load it."], () => skillsPromptSection(offered, "Load it."));
    await record.call("skillsPromptSection", [[], "Load it."], () => skillsPromptSection([], "Load it."));
    await record.call("withSkillsSection", ["Context.", "## Skills"], () => withSkillsSection("Context.", "## Skills"));
    await record.call("withSkillsSection", ["Context.", ""], () => withSkillsSection("Context.", ""));
    const tools = [
      { id: ID(0x301), name: "ripgrep", command: "rg", description: "Searches\nfiles.", path: "/usr/bin/rg" },
      { id: ID(0x302), name: "jq", command: "jq", description: "", path: "/usr/bin/jq" },
    ];
    await record.call("cliToolsPromptSection", [tools], () => cliToolsPromptSection(tools as never));
    await record.call("openingPrompt", ["Context.", "## Skills", tools], () => openingPrompt("Context.", "## Skills", tools as never));
    await record.call("openingPrompt", ["Context.", "", null], () => openingPrompt("Context.", "", undefined));
    await record.call("missingCliToolNotice", [{ name: "ripgrep", command: "rg" }, "Implementer"], () => missingCliToolNotice({ name: "ripgrep", command: "rg" }, "Implementer"));
  });

  await recordCase("codex-homes", {}, async (record) => {
    const own = { kind: "own", path: "/homes/a", credential: "absent", credentialPath: "/home/me/.codex/auth.json" } as const;
    for (const [choice, says] of [
      [{ kind: "person", reason: "keyring", personHome: "/home/me/.codex", notice: () => "" }, "signed_in"],
      [{ kind: "unavailable", problem: "The disk is full." }, "unknown"],
      [own, "signed_in"],
      [own, "signed_out"],
      [{ ...own, credential: "carried" }, "signed_in"],
    ] as const) {
      await record.call("codexHomeRefusal", [choice, says, "Implementer"], () => codexHomeRefusal(choice as never, says, "Implementer"));
    }
    const agents = [
      agent(10, { provider: "codex" }),
      agent(11, { provider: "codex", config: { inheritAmbientConfig: true } }),
      agent(12, { provider: "codex", deletedAt: 5 }),
      agent(13, { provider: "claude" }),
    ];
    await record.call("agentsWithCodexHomes", [agents], () => agentsWithCodexHomes(agents));
  });

  holdTo("ported-dispatch-prep.json", { cases });
});

// ── The protocol transcripts ───────────────────────────────────────

interface Step {
  op: string;
  [key: string]: unknown;
}

interface Session {
  name: string;
  host: "scripted" | "asking";
  script: unknown;
  setup: Record<string, { content: string }>;
  steps: (Step & { result?: unknown })[];
  questions: Asked[];
  fence: { tool: string; input: unknown; fence: unknown; cwd: string | null; returned?: unknown; threw?: string }[];
  dateParse: Record<string, number | null>;
  /** The pack's answer to `repositoryIntelligenceFingerprint`, on this database. */
  intelligence: string;
  warned: string[];
  log: unknown[];
}

const CLAUDE_EVENTS: AgentEvent[] = [
  { type: "thread_started", threadId: "session-1", model: "default" },
  { type: "output", text: "Looking at the item." },
  { type: "result", data: { summary: "Did the work." } },
];
const CODEX_EVENTS: AgentEvent[] = [
  { type: "thread_started", threadId: "thr-1", model: "gpt-6.1-sol" },
  { type: "result", data: { summary: "Did the work." } },
];

/** A turn read to its end: its events, or the error it ended with. */
async function collect(stream: AsyncIterable<AgentEvent>): Promise<unknown> {
  const events: AgentEvent[] = [];
  try {
    for await (const event of stream) events.push(event);
    return { events };
  } catch (error) {
    return { events, threw: { name: error instanceof Error ? error.name : "Error", message: error instanceof Error ? error.message : String(error) } };
  }
}

it.skipIf(!posix)("records the lines rustProvider.ts exchanges with a provider host", async () => {
  const sessions: Session[] = [];
  const handle = openMigratedTestDb();
  // Only the hosts below run this file's backends.
  const named = globalThis as { __EO_PROVIDER_HOST__?: string };
  const before = named.__EO_PROVIDER_HOST__;
  delete named.__EO_PROVIDER_HOST__;
  try {
    for (const host of ["scripted", "asking"] as const) {
      const root = join(scratch, `transcript-${host}`);
      mkdirSync(root, { recursive: true });
      const setup = {
        [`mcp-server-secrets/${GITHUB.id}/secret-GITHUB_TOKEN.bin`]: { content: sealed("gh-own") },
        [`organisation-secrets/secret-LINEAR_TOKEN.bin`]: { content: sealed("lin-org") },
        [`organisation-secrets/secret-GH_HOST.bin`]: { content: "unreadable" },
      };
      for (const [path, file] of Object.entries(setup)) {
        mkdirSync(dirname(join(root, path)), { recursive: true });
        writeFileSync(join(root, path), file.content);
      }
      const script =
        host === "scripted"
          ? {
              turns: [
                { backend: "claude", kind: "start", events: CLAUDE_EVENTS },
                { backend: "claude", kind: "resume", events: [{ type: "output", text: "Carried on." }] },
                { backend: "claude", kind: "sideCall", events: [{ type: "output", text: "A title." }] },
                { backend: "codex", kind: "start", events: CODEX_EVENTS },
                { backend: "codex", kind: "resume", events: CODEX_EVENTS, error: { kind: "thread_not_found", threadId: "thr-gone", provider: "codex" } },
              ],
              answers: { codexChooseHome: { kind: "own", path: "/homes/a", credential: "absent", credentialPath: "/home/me/.codex/auth.json" }, codexSweep: ["/homes/old"] },
            }
          : {
              asks: {
                claude: [
                  [
                    { q: "uuid" },
                    { q: "fencedCall", args: { tool: "Write", input: { file_path: "/elsewhere/x.ts" }, fence: { root: "/work/item", kind: "worktree" }, cwd: "/work/item" } },
                    { q: "fencedCall", args: { tool: "Write", input: { file_path: "x.ts" }, fence: null, cwd: null } },
                    { q: "dateParse", args: { text: "2026-12-01T10:00:00.000Z" } },
                    { q: "dateParse", args: { text: "not a date" } },
                    { q: "queryInterrupt", args: { query: "q1" } },
                    { q: "bogus" },
                  ],
                  [
                    // EO-198: Claude's spelling of a repository tool.
                    { q: "searchNudge", args: { turn: "$turn", tool: "Grep", input: { pattern: "foo" }, root: "/work/item" } },
                    { q: "searchNudge", args: { turn: "t-none", tool: "Grep", input: {}, root: "/work/item" } },
                  ],
                ],
                codex: [
                  [
                    { q: "codexReads", args: { provider: "$provider", turn: "$turn", variables: { GH_HOST: "github.example", LINEAR_TOKEN: "never" }, home: false, directory: "/work/item" } },
                    { q: "codexHome", args: { provider: "$provider" } },
                    { q: "codexHookTrust", args: { provider: "$provider", command: "node hook.mjs", matcher: "*" } },
                    { q: "codexModelCaches", args: { provider: "$provider", home: "/homes/side" } },
                    { q: "codexListModels", args: { provider: "$provider", turn: "$turn", home: "/homes/side" } },
                    { q: "now" },
                  ],
                  [
                    // EO-198: Codex's spelling of the same tool.
                    { q: "searchNudge", args: { turn: "$turn", tool: "shell", input: { command: ["rg", "foo"] }, root: "/work/item", spelling: "codex" } },
                    // Invariant 11: the system agent's turn is leased a bearer, let go of before its end.
                    { q: "codexReads", args: { provider: "$provider", turn: "$turn", variables: { MISSING: "from-variables" }, home: true, directory: "/work/item", itemId: ID(0x92) } },
                    { q: "codexReads", args: { provider: "$provider", turn: "$turn", variables: {}, home: true } },
                    { q: "codexHome", args: { provider: "$provider" } },
                    { q: "codexHookTrust", args: { provider: "$provider", command: "node hook.mjs", matcher: "*" } },
                    { q: "codexModelCaches", args: { provider: "$provider", home: "/homes/side" } },
                    { q: "codexListModels", args: { provider: "$provider", turn: "$turn", home: "/homes/side" } },
                  ],
                ],
              },
              say: {
                claude: [[], [{ t: "unmapped", provider: "$provider", message: { type: "mystery" } }]],
                codex: [
                  [],
                  [
                    { t: "codexUnmapped", provider: "$provider", event: { method: "thread/mystery" } },
                    { t: "suggestionOutcome", turn: "$turn", outcome: { kind: "suggested", text: "Ship it." } },
                    { t: "suggestionSpend", turn: "$turn", spend: { tokensIn: 3, tokensOut: 1 } },
                  ],
                ],
              },
              events: { claude: CLAUDE_EVENTS, codex: CODEX_EVENTS },
              kept: [
                { agentId: ID(0x521), itemId: null },
                { agentId: ID(0x521), itemId: ID(0x92) },
                { agentId: ID(0x521), itemId: ID(0x93) },
                { agentId: ID(0x520), itemId: null },
                { agentId: ID(0x522), itemId: null },
              ],
              answers: { codexChooseHome: { kind: "unavailable", problem: "The disk is full." } },
            };
      const scriptPath = join(root, "script.json");
      writeFileSync(scriptPath, JSON.stringify(script));
      const log = join(root, "log.jsonl");
      const wrapper = join(root, "host");
      const variables =
        host === "scripted" ? `SCRIPTED_PROVIDER_SCRIPT="${scriptPath}" SCRIPTED_PROVIDER_LOG="${log}"` : `ASKING_PROVIDER_SCRIPT="${scriptPath}" ASKING_PROVIDER_LOG="${log}"`;
      writeFileSync(wrapper, `#!/bin/sh\nexport ${variables}\nexec "${process.execPath}" "${host === "scripted" ? SCRIPTED_HOST : ASKING_HOST}" "$@"\n`);
      chmodSync(wrapper, 0o755);
      useRustProviders({ host: wrapper, backends: new Set(["claude", "codex"]) });

      const servers = { directory: join(root, "mcp-server-secrets"), store };
      const organisation = { directory: join(root, "organisation-secrets"), store };
      const resolved = { servers: [GITHUB, LINEAR, OFF], skills: [REVIEW], cliTools: [] };
      let tokens = 0;
      const lookup: AdminMcpLookup = () => ({
        url: "http://127.0.0.1:4555/mcp",
        lease: () => {
          tokens += 1;
          return { token: `token-${String(tokens)}`, release: () => undefined };
        },
      });
      const fence: Session["fence"] = [];
      const dateParse: Record<string, number | null> = {};
      const warned: string[] = [];
      const warn = vi.spyOn(console, "warn").mockImplementation((...said: unknown[]) => void warned.push(said.map(String).join(" ")));
      const steps: Session["steps"] = [];
      const built: (ReturnType<typeof providerForAgent> | undefined)[] = [];
      const turns: InterruptibleStream<AgentEvent>[] = [];
      const step = async (op: Step, work: () => Promise<unknown> | unknown) => {
        const result = await work();
        steps.push({ ...(scrubbed(op, root) as Step), ...(result === undefined ? {} : { result: scrubbed(json(result), root) }) });
      };
      const claude = agent(host === "scripted" ? 0x10 : 0x20, { name: "Claude agent", config: { allowedTools: ["Read", "eo_admin"] } });
      const codex = agent(host === "scripted" ? 0x11 : 0x21, { name: "Codex agent", provider: "codex", model: "gpt-6.1-sol", config: { sandbox: "workspace-write" } });
      const provide = (who: Agent) =>
        providerForAgent(who, "/opt/eo/eoServer.mjs", "/data/eo.db", join(root, "runtimes"), handle.db, undefined, undefined, servers, lookup, organisation, ["/data/codex-homes"], "/opt/eo/codexSearchHook.mjs");
      // The searchNudge the pack would give, a deterministic stand-in written into the registrations as `searchNudge: true`.
      const roster = [claude, codex, agent(host === "scripted" ? 0x12 : 0x22, { provider: "codex", config: { inheritAmbientConfig: true } })];
      beginRecording(handle.db, {
        resolveAgentAttachments: () => resolved,
        listAgents: () => roster,
        isItemLive: (itemId: string) => itemId === ID(0x92),
      });
      try {
        await step({ op: "providerForAgent", agent: claude }, () => {
          built.push(provide(claude));
          return undefined;
        });
        const opts = {
          instructions: "You are the implementer.",
          context: "Do the thing.",
          cwd: "/work/item",
          environmentVariables: { GH_HOST: "github.example", LINEAR_TOKEN: "never", PATH: "/not/allowed", EO_RUN_ID: "nope" },
          repositoryMcp: { name: "repo", command: "/opt/eo/repo-mcp", args: [], answers: ["search_code"], knows: () => true },
          signal: new AbortController().signal,
        };
        const data = { ...opts, repositoryMcp: { name: "repo", command: "/opt/eo/repo-mcp", args: [], answers: ["search_code"], knows: true } } as Record<string, unknown>;
        delete data["signal"];
        const claudeProvider = built[0]!;
        await step({ op: "start", provider: 0, opts: data }, () => {
          turns.push(claudeProvider.start(opts as never));
          return undefined;
        });
        await step({ op: "collect", turn: 0 }, () => collect(turns[0]!));
        if (host === "scripted") {
          await step({ op: "resume", provider: 0, threadId: "session-1", message: "carry on", opts: { cwd: "/work/item" } }, () => {
            turns.push(claudeProvider.resume("session-1", "carry on", { cwd: "/work/item", signal: new AbortController().signal }));
            return undefined;
          });
          await step({ op: "read", turn: 1 }, async () => {
            const iterator = turns[1]![Symbol.asyncIterator]();
            return await iterator.next();
          });
          await step({ op: "steer", turn: 1, message: "Mind the tests." }, () => turns[1]!.steer!("Mind the tests."));
          await step({ op: "interrupt", turn: 1 }, () => turns[1]!.interrupt!());
          await step({ op: "return", turn: 1 }, async () => {
            await turns[1]![Symbol.asyncIterator]().return?.();
            return undefined;
          });
          const windDown = new AbortController();
          await step({ op: "sideCall", provider: 0, opts: { instructions: "Name it.", prompt: "Title?" }, windDown: true }, () => {
            const call = claudeProvider.sideCall!({ instructions: "Name it.", prompt: "Title?", signal: new AbortController().signal, windDown: windDown.signal } as never);
            windDown.abort();
            turns.push({ [Symbol.asyncIterator]: () => call[Symbol.asyncIterator]() });
            return undefined;
          });
          await step({ op: "collect", turn: 2 }, () => collect(turns[2]!));
          await step({ op: "prewarm", provider: 0, opts: { kind: "start", cwd: "/work/item" } }, () => claudeProvider.prewarm!({ kind: "start", cwd: "/work/item" } as never));
          await step({ op: "dropWarm", provider: 0 }, () => claudeProvider.dropWarm!());
        }
        await step({ op: "providerForAgent", agent: codex }, () => {
          built.push(provide(codex));
          return undefined;
        });
        const codexProvider = built[1]!;
        await step({ op: "start", provider: 1, opts: { cwd: "/work/item", instructions: "Do it.", context: "EO-1" } }, () => {
          turns.push(codexProvider.start({ cwd: "/work/item", instructions: "Do it.", context: "EO-1", signal: new AbortController().signal } as never));
          return undefined;
        });
        await step({ op: "collect", turn: turns.length - 1 }, () => collect(turns[turns.length - 1]!));
        if (host === "scripted") {
          await step({ op: "resume", provider: 1, threadId: "thr-gone", message: "again", opts: { cwd: "/work/item" } }, () => {
            turns.push(codexProvider.resume("thr-gone", "again", { cwd: "/work/item", signal: new AbortController().signal }));
            return undefined;
          });
          await step({ op: "collect", turn: turns.length - 1 }, () => collect(turns[turns.length - 1]!));
          await step({ op: "prewarm", provider: 1, opts: { kind: "start", cwd: "/work/item" } }, () => codexProvider.prewarm!({ kind: "start", cwd: "/work/item" } as never));
          // The same agent edited: its provider is superseded, its warm process dropped.
          const edited = { ...claude, config: { ...claude.config, maxTurns: 3 } };
          await step({ op: "providerForAgent", agent: edited }, () => {
            built.push(provide(edited));
            return undefined;
          });
          await step({ op: "providerForAgent", agent: edited }, () => {
            built.push(provide(edited));
            return built[built.length - 1] === built[built.length - 2] ? "cached" : "new";
          });
        }
        if (host === "asking") {
          // Providers built as the core's adapters are, with stand-ins for what the pack and the
          // caller supply: the nudge (KAN-126), the hook's trust, the side calls' models.
          const reported: unknown[] = [];
          const nudge = ({ tool, input, answers, qualify, root: under }: { tool: string; input: unknown; answers: readonly string[]; qualify: (tool: string) => string; root: string }) => ({
            tool,
            input,
            root: under,
            suggest: answers.map(qualify),
          });
          const host = ProviderHost.at(wrapper);
          await step({ op: "registerClaude", nudge: true }, () => {
            built.push(rustClaudeProvider(host, { searchNudge: nudge as never, onUnmappedMessage: (message) => void reported.push({ unmapped: message }) }));
            return undefined;
          });
          await step({ op: "registerCodex", agent: SYSTEM, attachedServers: [GITHUB, LINEAR, OFF, NUMBERED] }, () => {
            built.push(
              rustCodexProvider(host, {
                attachedServers: [GITHUB, LINEAR, OFF, NUMBERED],
                searchNudge: nudge as never,
                admin: (directory?: string | null) => adminDispatchFor(SYSTEM, lookup, directory),
                serverSecret: codexServerSecretReader(servers, organisation),
                codexHome: (itemId?: string) => (itemId === undefined ? "/homes/agent" : `/homes/${itemId}`),
                searchHookTrust: async (command: string, matcher: string) => ({ trusted: command.length > 3, matcher }),
                sideCallModelCaches: (home: string) => [`${home}/models.json`],
                listSideCallModels: async (home: string, signal: AbortSignal) => ({ models: [home], aborted: signal.aborted }),
                onUnmappedEvent: (event: unknown) => void reported.push({ codexUnmapped: event }),
              } as never),
            );
            return undefined;
          });
          const repository = { name: "repo", command: "/opt/eo/repo-mcp", args: [], answers: ["search_code", "symbols"], knows: () => true };
          const withRepository = { cwd: "/work/item", instructions: "Do it.", context: "EO-2", repositoryMcp: repository };
          const repositoryData = { cwd: "/work/item", instructions: "Do it.", context: "EO-2", repositoryMcp: { ...repository, knows: true } };
          delete (repositoryData.repositoryMcp as Record<string, unknown>)["knows"];
          (repositoryData.repositoryMcp as Record<string, unknown>)["knows"] = true;
          const claudeAt = built.length - 2;
          await step({ op: "start", provider: claudeAt, opts: repositoryData }, () => {
            turns.push(built[claudeAt]!.start({ ...withRepository, signal: new AbortController().signal } as never));
            return undefined;
          });
          await step({ op: "collect", turn: turns.length - 1 }, () => collect(turns[turns.length - 1]!));
          await step({ op: "start", provider: claudeAt + 1, opts: repositoryData, reports: true }, () => {
            turns.push(
              built[claudeAt + 1]!.start({
                ...withRepository,
                signal: new AbortController().signal,
                onSuggestionOutcome: (outcome: unknown) => void reported.push({ outcome }),
                onSuggestionSpend: (spend: unknown) => void reported.push({ spend }),
              } as never),
            );
            return undefined;
          });
          await step({ op: "collect", turn: turns.length - 1 }, () => collect(turns[turns.length - 1]!));
          await step({ op: "reported" }, () => reported);
        }
        await step({ op: "codexHomePreflight", agent: codex, roots: ["/data/codex-homes"], cardSays: "signed_in", itemId: ID(0x92) }, () =>
          codexHomePreflight(codex, handle.db, ["/data/codex-homes"], async () => "signed_in", { itemId: ID(0x92) }),
        );
        await step({ op: "sweepUnusedCodexHomes", roots: ["/data/codex-homes"] }, async () => {
          await sweepUnusedCodexHomes(handle.db, ["/data/codex-homes"]);
          return undefined;
        });
        await step({ op: "quiet" }, async () => ((await ProviderHost.at(wrapper).quiet()) === null ? "not running" : "answered"));
      } finally {
        const asked = endRecording();
        warn.mockRestore();
        const logged = existsSync(log)
          ? readFileSync(log, "utf8")
              .trim()
              .split("\n")
              .map((line) => JSON.parse(line) as unknown)
          : [];
        // The fence's own answers, for the Rust side's stand-in fence to give.
        const { fencedCall } = await import("../providers/callFence.js");
        for (const entry of logged as { stdout?: { t?: string; q?: string; args?: { tool: string; input: unknown; fence: unknown; cwd: string | null } } }[]) {
          const said = entry.stdout;
          if (said?.t !== "ask") continue;
          if (said.q === "fencedCall" && said.args) {
            const { tool, input, fence: rule, cwd } = said.args;
            try {
              fence.push({ tool, input, fence: rule, cwd, returned: await fencedCall(tool, input, rule as never, cwd ?? undefined) });
            } catch (error) {
              fence.push({ tool, input, fence: rule, cwd, threw: error instanceof Error ? error.message : String(error) });
            }
          }
          if (said.q === "dateParse" && said.args) {
            const text = (said.args as unknown as { text: string }).text;
            const parsed = Date.parse(text);
            dateParse[text] = Number.isFinite(parsed) ? parsed : null;
          }
        }
        const key = providerCacheKey(claude, handle.db, {
          eoMcpServerPath: "",
          dbPath: undefined,
          runtimeRoot: "",
          executablePath: null,
          sdkEntryPath: null,
          apiKeyDirectory: undefined,
          demoProviderDelayMs: undefined,
        }).split(":");
        sessions.push({
          name: `${host} host`,
          intelligence: key[key.length - 2] ?? "",
          host,
          script,
          setup,
          steps,
          questions: scrubbed(plain(asked), root) as Asked[],
          fence,
          dateParse,
          warned: warned.map((line) => String(scrubbed(line, root))),
          log: scrubbed(normalisedLog(logged), root) as unknown[],
        });
      }
      useRustProviders(null);
    }
  } finally {
    handle.close();
    if (before !== undefined) named.__EO_PROVIDER_HOST__ = before;
  }
  // Every line was answered: the asking host's questions all came back.
  const asking = sessions.find((session) => session.host === "asking")!;
  const asks = asking.log.filter((entry) => (entry as { stdout?: { t?: string } }).stdout?.t === "ask").length;
  const answers = asking.log.filter((entry) => (entry as { stdin?: { t?: string } }).stdin?.t === "answer").length;
  expect(answers).toBe(asks);
  holdTo("ported-provider-transcript.json", { sessions });
});

const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}/g;
const FIXED = /^01900000-0000-7000-8000-/;

/**
 * A host's log with what differs from one run to the next made the same: Node's context
 * (`node`, which is the process's own), the ids `uuidv7()` minted, and the time `now` answered.
 */
function normalisedLog(logged: unknown[]): unknown[] {
  const nowAsks = new Set<number>();
  const normal = (value: unknown, key?: string): unknown => {
    if (key === "node") return "<node>";
    if (typeof value === "string") return value.replace(UUID, (id) => (FIXED.test(id) ? id : "<uuid>"));
    if (Array.isArray(value)) return value.map((item) => normal(item));
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([name, item]) => [name, normal(item, name)]));
    return value;
  };
  return logged.map((entry) => {
    const said = entry as { stdout?: { t?: string; q?: string; id?: number }; stdin?: { t?: string; id?: number; value?: unknown } };
    if (said.stdout?.t === "ask" && said.stdout.q === "now" && said.stdout.id !== undefined) nowAsks.add(said.stdout.id);
    if (said.stdin?.t === "answer" && said.stdin.id !== undefined && nowAsks.has(said.stdin.id)) return { stdin: { ...said.stdin, value: "<now>" } };
    return normal(entry);
  });
}
