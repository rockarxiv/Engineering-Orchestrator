import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { OsCryptKeys } from "../secrets/osCrypt.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite } from "../testing/portedRecorder.js";

/**
 * Workspaces and repositories as the TypeScript backend lists, attaches and changes them, for
 * rust/eo-core/src/ported/workspaces.rs (rust/eo-core/src/ported/PORTING.md): the answer, the
 * pushes, and the rows each call leaves.
 *
 * These channels ask the disk. Every case runs against one arranged tree under a temporary
 * directory: two repositories made by `git init` (no template, a fixed config), a checkout's
 * subdirectory, a worktree-style `.git` file that points at one of them and one that points
 * nowhere, plain directories and a file. The tree is recorded (`disk`) and the replay makes it
 * again before each case. The directory's own path differs from run to run and between the two
 * sides, so it is written `<root>` in the recording: in the rows a case starts from, in what it
 * asks, and in what comes back.
 *
 * The Jira token is the case's: a file under `<userData>/credentials` and the keychain it is
 * read with, as the secrets recorder stands in a keychain (ported.secrets.test.ts).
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

const { createOsCryptStore, linuxBasicKey, linuxKeyringKey } = await vi.importActual<typeof import("../secrets/osCrypt.js")>("../secrets/osCrypt.js");

/** Every table these channels read or write. */
const TABLES = [
  "app_settings",
  "projects",
  "workspaces",
  "item_types",
  "items",
  "item_extensions",
  "memories",
  "skills",
  "pipelines",
  "pipeline_steps",
  "connector_bindings",
  "jira_connections",
];
const NOW = 1_750_000_000_000;
const ROOT = "<root>";

const KEYCHAINS: Record<string, OsCryptKeys> = {
  // The recorder's own: linux with no keyring, which Electron reports unavailable.
  recorder: { scheme: "linux", v10: linuxBasicKey(), v11: null, backend: "basic_text", available: false },
  keyring: { scheme: "linux", v10: linuxBasicKey(), v11: linuxKeyringKey("ported keyring password"), backend: "gnome_libsecret", available: true },
};

const asHello = (keys: OsCryptKeys): Record<string, unknown> => ({
  scheme: keys.scheme,
  v10: keys.v10 === null ? null : keys.v10.toString("base64"),
  v11: keys.v11 === null ? null : keys.v11.toString("base64"),
  backend: keys.backend,
  available: keys.available,
});

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const P1 = id(0x91);
const P2 = id(0x92);
const P_ARCHIVED = id(0x93);
const P_MOVING = id(0x94);
const P_MANAGED = id(0x95);
const P_PREVIEW = id(0x96);
const P_GONE = id(0x9f);
const W = (n: number): string => id(0xa00 + n);
const W_GONE = id(0xaff);
const T = (n: number): string => id(0x700 + n);
const ITEM = (n: number): string => id(0x1000 + n);
const PIPE = (n: number): string => id(0x800 + n);
const STEP = (n: number): string => id(0x2000 + n);
const J1 = id(0x601);
const J2 = id(0x602);
const J3 = id(0x603);
const J4 = id(0x604);
const J_ODD = "not/a plain id";

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;

/** A file or a directory, relative to the directory it is under. */
type Entry = { path: string; dir: true } | { path: string; base64: string; mode: number };

/** Every file and directory under `root`, in path order. */
function listFiles(root: string): Entry[] {
  const out: Entry[] = [];
  const walk = (relative: string): void => {
    const absolute = join(root, relative);
    const stat = lstatSync(absolute);
    if (stat.isDirectory()) {
      out.push({ path: relative, dir: true });
      for (const name of readdirSync(absolute).sort()) walk(`${relative}/${name}`);
    } else out.push({ path: relative, base64: readFileSync(absolute).toString("base64"), mode: stat.mode & 0o777 });
  };
  for (const name of readdirSync(root).sort()) walk(name);
  return out.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

function arrange(root: string, entries: Entry[]): void {
  rmSync(root, { recursive: true, force: true });
  mkdirSync(root, { recursive: true });
  for (const entry of entries) {
    const absolute = join(root, entry.path);
    if ("dir" in entry) mkdirSync(absolute, { recursive: true });
    else {
      mkdirSync(dirname(absolute), { recursive: true });
      writeFileSync(absolute, Buffer.from(entry.base64, "base64"));
      chmodSync(absolute, entry.mode);
    }
  }
}

/** The fixed `.git/config` both repositories are given after `git init`. */
const GIT_CONFIG = "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n\tlogallrefupdates = true\n";

/** The tree every case runs against. */
function makeDisk(root: string): void {
  for (const repo of ["repo", "repo2"]) {
    const at = join(root, repo);
    mkdirSync(at, { recursive: true });
    execFileSync("git", ["init", "-q", "--template=", "-b", "main"], { cwd: at });
    writeFileSync(join(at, ".git", "config"), GIT_CONFIG);
    writeFileSync(join(at, "README"), `${repo}\n`);
  }
  mkdirSync(join(root, "repo", "sub"));
  writeFileSync(join(root, "repo", "sub", "notes.txt"), "inside a checkout\n");
  mkdirSync(join(root, "plain"));
  writeFileSync(join(root, "plain", "notes.txt"), "not a checkout\n");
  writeFileSync(join(root, "file.txt"), "a file\n");
  mkdirSync(join(root, "linked"));
  writeFileSync(join(root, "linked", ".git"), "gitdir: ../repo/.git\n");
  mkdirSync(join(root, "broken"));
  writeFileSync(join(root, "broken", ".git"), "gitdir: ../nowhere\n");
  mkdirSync(join(root, "drive", "reports"), { recursive: true });
}

let backend: PortedBackend;
let root: string;
let diskEntries: Entry[];

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch the items these cases arrange.
  await backend.invoke("engine:pause", { cancelRunning: true });
  // The stale-worktree sweep startup runs seeds the branch prefix once, after asking git for the
  // global user.email (`branchPrefix`). Waited out here, so it cannot land in a case's rows.
  const seeded = (): boolean => backend.db.get(sql`SELECT 1 AS seeded FROM app_settings WHERE key = 'workspace.branchPrefix'`) !== undefined;
  for (let waited = 0; !seeded() && waited < 10_000; waited += 50) await new Promise((resolve) => setTimeout(resolve, 50));
  root = mkdtempSync(join(tmpdir(), "eo-ported-workspaces-"));
  makeDisk(root);
  diskEntries = listFiles(root);
});

afterAll(async () => {
  keychain.current = null;
  await backend.stop();
  rmSync(root, { recursive: true, force: true });
});

/** A path under the arranged tree, as the backend is asked it. */
const at = (relative: string): string => `${root}/${relative}`;

/** `value` with the tree's real path written `<root>`, for the recording. */
function placeheld<T>(value: T): T {
  const swap = (item: unknown): unknown => {
    if (typeof item === "string") return item.split(root).join(ROOT);
    if (Array.isArray(item)) return item.map(swap);
    if (typeof item === "object" && item !== null) return Object.fromEntries(Object.entries(item).map(([key, inner]) => [key, swap(inner)]));
    return item;
  };
  return swap(value) as T;
}

interface Recorded {
  what: string;
  now: number;
  keychain: Record<string, unknown>;
  credentials: Entry[];
  tables: Record<string, unknown[]>;
  calls: RecordedWrite[];
  after: Record<string, unknown[]>;
}

/**
 * A case with the ids its writes minted (`uuidv7()`) renamed, in the order they first appear,
 * to fixed ids of the same shape, so the recording is the same on every run. An id the case
 * arranged or asked with is kept, and so is one written inside a value it arranged (a binding's
 * JSON). Ids are renamed inside a value too: the window's project is a setting, stored as JSON
 * text. apps/shell/tests/ported/workspaces.rs renames them the same way on both sides.
 */
function steadied(recorded: Recorded): Recorded {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") {
      known.add(value);
      for (const found of value.match(UUIDS) ?? []) known.add(found);
    } else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const asked of recorded.calls) collect(asked.payload);
  const names = new Map<string, string>();
  const named = (found: string): string => {
    if (known.has(found)) return found;
    const name = names.get(found) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(found, name);
    return name;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, named);
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    ...recorded,
    calls: recorded.calls.map((asked) => ({ ...asked, result: rename(asked.result), pushes: rename(asked.pushes) as RecordedWrite["pushes"] })),
    after: rename(recorded.after) as Recorded["after"],
  };
}

type Ask = [string, unknown?];
type Case = { what: string; arrange: () => void; asks: Ask[]; keychain?: keyof typeof KEYCHAINS; credentials?: Entry[] };
/** A channel and the payloads its contract refuses, asked of `world`. */
type Refusals = [string, unknown[]];

const refusals = (channel: string, payloads: unknown[]): Ask[] => payloads.map((payload) => [channel, payload]);

describe("the workspaces and repositories the shell answers in Rust", () => {
  it("answer, write and push as the TypeScript backend does", async () => {
    const db = backend.db;
    const userData = backend.hello.userDataPath;
    const credentialsDir = join(userData, "credentials");

    const setting = (key: string, value: unknown): void => {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    };
    const project = (projectId: string, name: string, prefix: string, createdAt: number, extra: { managedAt?: number; adoptingAt?: number; archivedAt?: number } = {}): void => {
      db.run(
        sql`INSERT INTO projects (id, name, key_prefix, managed_at, adopting_at, archived_at, created_at, updated_at)
            VALUES (${projectId}, ${name}, ${prefix}, ${extra.managedAt ?? null}, ${extra.adoptingAt ?? null}, ${extra.archivedAt ?? null}, ${createdAt}, ${createdAt})`,
      );
    };
    const workspace = (workspaceId: string, projectId: string | null, kind: string, config: unknown, position: number, createdAt: number): void => {
      const text = typeof config === "string" ? config : JSON.stringify(config);
      db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${workspaceId}, ${projectId}, ${kind}, ${text}, ${position}, ${createdAt}, ${createdAt})`);
    };
    const git = (workspaceId: string, projectId: string | null, name: string, repoPath: string, position: number, createdAt: number, extra: Record<string, unknown> = {}): void =>
      workspace(workspaceId, projectId, "git-worktree", { name, repoPath, ...extra }, position, createdAt);
    const type = (typeId: string, projectId: string | null, pack: string, slug: string, createdAt: number, shape = '{"type":"object","properties":{"title":{"type":"string"}},"required":[]}', overrides = "{}"): void => {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${typeId}, ${projectId}, ${pack}, ${slug}, ${slug.toUpperCase()}, ${`${slug}s`}, ${slug === "feature" ? 1 : 0}, ${shape}, ${overrides}, ${createdAt})`,
      );
    };
    const item = (n: number, typeId: string, projectId: string | null, workspaceId: string | null, extra: { archivedAt?: number; pipelineId?: string; spec?: string } = {}): void => {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, workspace_id, pipeline_id, spec, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`K-${n}`}, ${typeId}, ${`Item ${n}`}, ${projectId}, ${workspaceId}, ${extra.pipelineId ?? null}, ${extra.spec ?? "{}"}, ${extra.archivedAt ?? null}, 20, 20)`,
      );
    };
    const extension = (n: number): void => {
      db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, 'developer', '{"branch":"b"}', 20)`);
    };
    const pipeline = (pipelineId: string, name: string, position: number, extra: { projectId?: string; archivedAt?: number; trialAt?: number } = {}): void => {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, position, archived_at, trial_at, created_at, updated_at)
            VALUES (${pipelineId}, ${extra.projectId ?? null}, ${name}, ${position}, ${extra.archivedAt ?? null}, ${extra.trialAt ?? null}, 1, 1)`,
      );
    };
    const step = (n: number, pipelineId: string, offBoard: boolean): void => {
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, off_board) VALUES (${STEP(n)}, ${pipelineId}, ${n}, ${`Step ${n}`}, ${offBoard ? 1 : 0})`);
    };
    const site = (siteId: string, name: string, flavour: string, email: string | null): void => {
      db.run(sql`INSERT INTO jira_connections (id, name, base_url, flavour, email, created_at, updated_at) VALUES (${siteId}, ${name}, ${`https://${name}.example`}, ${flavour}, ${email}, 1, 1)`);
    };
    const binding = (n: number, projectId: string, config: unknown): void => {
      db.run(sql`INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) VALUES (${id(0x500 + n)}, ${projectId}, 'jira', ${JSON.stringify(config)}, 1, 1)`);
    };
    const keyring = KEYCHAINS.keyring!;
    const token = (owner: string, content: Buffer): Entry => ({ path: `jira-${owner}.bin`, base64: content.toString("base64"), mode: 0o600 });

    /** Two projects with workspaces of every kind, pointing at every shape of path. */
    const world = (): void => {
      project(P1, "Shop", "SHOP", 1000);
      project(P2, "Web", "WEB", 2000);
      setting("ui.activeProjectId", P2);
      git(W(1), P1, "shop-api", at("repo"), 0, 101, { baseBranch: "trunk", testCommand: "pnpm test", stray: true, checkTimeoutMinutes: 15 });
      git(W(2), P1, "gone", at("missing"), 1, 102);
      git(W(3), P1, "a file", at("file.txt"), 2, 103);
      git(W(4), P1, "plain", at("plain"), 3, 104);
      git(W(5), P1, "linked", at("linked"), 5, 105, { forgeOpenPr: true, forgeKind: "gitlab", forgeReviewers: ["ann", "bo"], extraWritablePaths: ["/cache"] });
      git(W(6), P2, "", "", 0, 106);
      git(W(7), P2, "spaces", "   ", 1, 107);
      git(W(8), P2, "through sub", at("repo/sub/.."), 2, 108);
      git(W(9), P2, "through a file", at("file.txt/.."), 3, 109);
      git(W(10), null, "loose", at("repo2"), 0, 110);
      git(W(11), P2, "relative", "relative/nowhere", 4, 111);
      workspace(W(20), P1, "folder", { path: at("drive"), extra: 1 }, 4, 120);
      workspace(W(21), P2, "folder", { path: at("drive/reports"), perItemSubfolder: true }, 5, 121);
      workspace(W(22), P2, "folder", { path: at("missing") }, 6, 122);
      workspace(W(23), P2, "folder", { path: at("file.txt") }, 7, 123);
      workspace(W(24), P2, "folder", { path: " " }, 8, 124);
      workspace(W(30), P2, "scratch", {}, 9, 130);
      workspace(W(31), P2, "none", { ignored: true }, 10, 131);
      workspace(W(32), null, "s3", [1, 2], 0, 132);
      workspace(W(33), P1, "s3", '{"b":1,"10":2,"2":3,"a":{"y":1,"1":0}}', 6, 133);
      type(T(1), P1, "developer", "story", 100);
      type(T(2), P2, "developer", "feature", 100);
      item(1, T(1), P1, W(1));
      extension(1);
      item(2, T(1), P1, W(1), { archivedAt: 900 });
      item(3, T(1), P1, W(20));
      item(4, T(2), P2, W(21));
      item(5, id(0x7ff), P1, W(1));
    };

    /** Installation item types, items on no workspace and the pipelines a first project settles. */
    const fresh = (): void => {
      type(T(10), null, "developer", "story", 50, '{"required":["title"],"zz":1,"properties":{"title":{"title":"Title","type":"string","q":1},"tags":{"type":"array","items":{"x":1,"type":"string"},"enum":["a"]}}}', '{"triage":{"poster":"p","schema":"s","resultKey":"r","extra":1}}');
      type(T(11), null, "developer", "feature", 50, "[]", "null");
      type(T(12), null, "support", "case", 60, '{"type":"object","properties":{"":{"type":"string"}}}', '{"x":{"schema":""}}');
      type(T(13), null, "legal", "case", 70);
      item(1, T(10), null, null, { pipelineId: PIPE(2) });
      item(2, T(12), null, null);
      item(3, T(11), null, null, { archivedAt: 5 });
      extension(1);
      pipeline(PIPE(1), "Delivery", 0);
      pipeline(PIPE(2), "Support", 1);
      pipeline(PIPE(3), "Pipeline changes", 2);
      pipeline(PIPE(4), "Discussions", 3);
      step(1, PIPE(4), true);
      step(2, PIPE(1), false);
      pipeline(PIPE(5), "Old", 4, { archivedAt: 9 });
      pipeline(PIPE(6), "Trial", 5, { trialAt: 9 });
      pipeline(PIPE(7), "Theirs", 6, { projectId: P_GONE });
    };

    const createRepo = (extra: Record<string, unknown> = {}): Ask => ["repositories:create", { name: "Shop API", repoPath: at("repo"), ...extra }];

    const cases: (Case | Refusals)[] = [
      // ── workspaces:list and repositories:list ──
      {
        what: "every workspace of every kind, its problem asked of the disk",
        arrange: world,
        asks: [
          ["workspaces:list", {}],
          ["workspaces:list", { projectId: null }],
          ["workspaces:list", { projectId: P1 }],
          ["workspaces:list", { projectId: P2, extra: 1 }],
          ["workspaces:list", { projectId: P_GONE }],
          ["repositories:list"],
        ],
      },
      { what: "nothing attached", arrange: () => undefined, asks: [["workspaces:list", {}], ["repositories:list"]] },
      ["workspaces:list", [undefined, null, "x", [], { projectId: 5 }, { projectId: {} }]],
      ["repositories:list", [null, {}, 0]],

      {
        what: "repositories with their projects' Jira, and the token each site has",
        keychain: "keyring",
        credentials: [
          token(J1, createOsCryptStore(keyring).encryptString("secret one")),
          token(J3, Buffer.from("v11 not a ciphertext")),
          token(J4, Buffer.from("written in the clear")),
        ],
        arrange: () => {
          project(P1, "Shop", "SHOP", 1000);
          project(P2, "Web", "WEB", 2000);
          project(P_ARCHIVED, "Old", "OLD", 3000, { archivedAt: 3001 });
          project(P_MOVING, "Moving", "MOVE", 4000, { adoptingAt: 4001 });
          git(W(1), P1, "shop-api", at("repo"), 0, 101);
          git(W(2), P1, "shop-web", at("repo2"), 1, 102);
          git(W(3), P2, "web", at("plain"), 0, 103);
          git(W(4), P_ARCHIVED, "old", at("missing"), 0, 104);
          git(W(5), P_MOVING, "moving", at("linked"), 0, 105);
          git(W(6), null, "loose", at("broken"), 0, 106);
          git(W(7), P_GONE, "orphan", at("repo"), 0, 107);
          site(J1, "one", "cloud", "me@example.com");
          site(J2, "two", "datacenter", null);
          site(J3, "three", "cloud", null);
          site(J4, "four", "cloud", null);
          binding(1, P1, {
            connectionId: J1,
            projectKey: "SHOP",
            featureIssueType: "Epic",
            fields: { priority: { name: "High" } },
            statusMap: { [STEP(1)]: "In Progress" },
            transitionFields: { Done: { requires: [{ id: "f1", name: "Resolution", required: true, schemaType: "option", allowedValues: [{ id: "1", value: "Fixed", extra: 1 }] }], values: { f1: "1" } } },
            createByDefault: false,
            stray: 1,
          });
          binding(2, P2, { connectionId: J2, projectKey: "WEB" });
          binding(3, P_ARCHIVED, { connectionId: J3 });
          binding(4, P_MOVING, { connectionId: J4, storyIssueType: "Story" });
          binding(5, P_GONE, { connectionId: J1 });
        },
        asks: [["repositories:list"]],
      },
      {
        what: "a token nobody can read without a keychain",
        credentials: [token(J1, createOsCryptStore(keyring).encryptString("secret one"))],
        arrange: () => {
          project(P1, "Shop", "SHOP", 1000);
          git(W(1), P1, "shop-api", at("repo"), 0, 101);
          site(J1, "one", "cloud", null);
          binding(1, P1, { connectionId: J1, projectKey: "SHOP" });
        },
        asks: [["repositories:list"]],
      },
      {
        what: "a binding naming no site, and a site that is not there",
        keychain: "keyring",
        arrange: () => {
          project(P1, "Shop", "SHOP", 1000);
          project(P2, "Web", "WEB", 2000);
          git(W(1), P1, "shop-api", at("repo"), 0, 101);
          git(W(2), P2, "web", at("repo2"), 0, 102);
          binding(1, P1, { projectKey: "SHOP", connectionId: "" });
          binding(2, P2, { connectionId: J2 });
        },
        asks: [["repositories:list"]],
      },
      {
        what: "a site whose id cannot name a file",
        keychain: "keyring",
        arrange: () => {
          project(P1, "Shop", "SHOP", 1000);
          git(W(1), P1, "shop-api", at("repo"), 0, 101);
          site(J_ODD, "odd", "cloud", null);
          binding(1, P1, { connectionId: J_ODD });
        },
        asks: [["repositories:list"], ["workspaces:list", {}]],
      },

      // ── repositories:create ──
      {
        what: "the first repository makes its project, adopts the work and settles the pipelines",
        arrange: fresh,
        asks: [createRepo({ description: "the API", testCommand: "pnpm test", baseBranch: "trunk", extra: 1 }), ["repositories:list"], ["workspaces:list", {}]],
      },
      {
        what: "a repository joins the project the window shows, then a named one",
        arrange: () => {
          world();
          setting("ui.activeProjectId", P1);
        },
        asks: [
          createRepo({ repoPath: at("repo/"), name: "trailing" }),
          createRepo({ repoPath: at("repo/sub"), name: "sub", projectId: P2, description: null, lintCommand: "lint", buildCommand: null }),
        ],
      },
      {
        what: "the refusals before anything is written",
        arrange: () => {
          world();
          project(P_MOVING, "Moving", "MOVE", 4000, { adoptingAt: 4001 });
        },
        asks: [
          createRepo({ repoPath: at("plain") }),
          createRepo({ repoPath: at("missing") }),
          createRepo({ repoPath: at("file.txt") }),
          createRepo({ repoPath: at("broken") }),
          createRepo({ repoPath: at("repo/.git") }),
          createRepo({ repoPath: "relative/nowhere" }),
          createRepo({ repoPath: " " }),
          createRepo({ projectId: P_GONE }),
          createRepo({ projectId: "" }),
          createRepo({ projectId: P_MOVING }),
          createRepo({ keyPrefix: "abc" }),
          createRepo({ keyPrefix: "  " }),
          createRepo(),
          createRepo({ repoPath: at("repo2") }),
        ],
      },
      {
        what: "with only the gallery's preview, a project is made, and a prefix asked for is checked",
        arrange: () => {
          project(P_PREVIEW, "Preview", "PRE", 500);
          project(P_ARCHIVED, "Old", "SHOP", 600, { archivedAt: 601 });
          setting("gallery.previewProjectId", P_PREVIEW);
          setting("ui.activeProjectId", P_PREVIEW);
          type(T(10), null, "developer", "story", 50);
          type(T(11), P_PREVIEW, "developer", "story", 50);
          pipeline(PIPE(1), "Delivery", 0);
          item(1, T(10), null, null);
        },
        asks: [
          createRepo({ keyPrefix: " shop " }),
          createRepo({ keyPrefix: " shop2 " }),
          createRepo({ name: "123 ünïcødé ßtraße", repoPath: at("repo2"), projectId: P_PREVIEW }),
        ],
      },
      {
        what: "a key prefix derived from the name, past the ones taken",
        arrange: () => {
          project(P_ARCHIVED, "One", "EO", 600, { archivedAt: 601 });
          project(P_MANAGED, "Two", "EO2", 700, { managedAt: 701, archivedAt: 702 });
        },
        asks: [createRepo({ name: "!!!" })],
      },
      {
        what: "a second own project leaves the shared pipelines alone",
        arrange: () => {
          project(P_ARCHIVED, "Old", "OLD", 600, { archivedAt: 601 });
          fresh();
        },
        asks: [createRepo({ name: "Shop" })],
      },
      {
        what: "a managed project and a preview are not this machine's own",
        arrange: () => {
          project(P_MANAGED, "Theirs", "ORG", 700, { managedAt: 701, archivedAt: 702 });
          project(P_PREVIEW, "Preview", "PRE", 500, { archivedAt: 501 });
          setting("gallery.previewProjectId", P_PREVIEW);
          fresh();
        },
        asks: [createRepo({ name: "Shop" })],
      },
      {
        what: "an item's type resolved in its new project, or kept where there is none to resolve",
        arrange: () => {
          type(T(10), null, "developer", "story", 50);
          type(T(12), null, "support", "case", 60);
          type(T(14), P_GONE, "legal", "brief", 60);
          item(1, T(10), null, null);
          item(2, T(14), null, null);
          item(3, T(12), P_GONE, null);
        },
        asks: [createRepo()],
      },
      [
        "repositories:create",
        [
          undefined,
          null,
          {},
          [],
          { name: "", repoPath: "" },
          { name: [], repoPath: { length: 0 } },
          { name: 1, repoPath: { length: "x" }, description: 2, projectId: null, keyPrefix: 3, baseBranch: null, testCommand: 4, lintCommand: [], buildCommand: {} },
          { name: "a", repoPath: "/x", description: [] },
        ],
      ],

      // ── repositories:update ──
      {
        what: "a repository's settings changed, its reviewers and paths normalised",
        arrange: world,
        asks: [
          [
            "repositories:update",
            {
              id: W(1),
              name: "shop api",
              description: null,
              baseBranch: "develop",
              testCommand: null,
              lintCommand: "lint",
              buildCommand: "build",
              checkTimeoutMinutes: 30,
              forgeOpenPr: true,
              forgeKind: "github",
              forgeRemote: "upstream",
              forgeDraft: true,
              forgeTemplatePath: ".github/pr.md",
              forgeReviewers: [" ann ", "", "bo", "ann"],
              extraWritablePaths: ["  /cache  ", "C:\\store"],
              extra: 1,
            },
          ],
          ["repositories:update", { id: W(5) }],
          ["repositories:update", { id: W(5), forgeKind: null, forgeReviewers: [] }],
        ],
      },
      {
        what: "a repository moved: to a checkout, onto itself, onto another's, and to what is not one",
        arrange: world,
        asks: [
          ["repositories:update", { id: W(1), repoPath: at("plain") }],
          ["repositories:update", { id: W(1), repoPath: at("repo2") }],
          ["repositories:update", { id: W(1), repoPath: at("linked"), name: "x" }],
          ["repositories:update", { id: W(5), repoPath: at("linked") }],
          ["repositories:update", { id: W(2), repoPath: at("repo/sub") }],
          ["repositories:update", { id: W(2), forgeReviewers: ["a b"], name: "kept" }],
          ["repositories:update", { id: W(2), forgeReviewers: ["a,b"] }],
          ["repositories:update", { id: W(20), name: "a folder" }],
          ["repositories:update", { id: W_GONE }],
        ],
      },
      [
        "repositories:update",
        [
          undefined,
          null,
          {},
          { id: 5 },
          { id: "x", name: "", repoPath: "", forgeRemote: "" },
          { id: "x", checkTimeoutMinutes: 0 },
          { id: "x", checkTimeoutMinutes: 121 },
          { id: "x", checkTimeoutMinutes: 1.5 },
          { id: "x", checkTimeoutMinutes: "5" },
          { id: "x", checkTimeoutMinutes: 1e16 },
          { id: "x", checkTimeoutMinutes: -1e300 },
          { id: "x", forgeKind: "bitbucket", forgeOpenPr: "yes", forgeDraft: 1 },
          { id: "x", forgeReviewers: "ann", extraWritablePaths: "/x" },
          { id: "x", forgeReviewers: [1, "a", null], extraWritablePaths: ["", " rel ", 5, [], { length: 0 }, {}, "/ok"] },
          { id: "x", description: 1, testCommand: [], baseBranch: null, name: [], forgeRemote: { length: 1 } },
        ],
      ],

      // ── workspaces:create ──
      {
        what: "a repository attached as a workspace, its forge settings laid over",
        arrange: fresh,
        asks: [
          [
            "workspaces:create",
            {
              kind: "git-worktree",
              keyPrefix: "ab",
              config: {
                name: "Shop",
                repoPath: at("repo"),
                forgeOpenPr: true,
                forgeKind: "gitlab",
                forgeReviewers: [" r1 ", "r2", "r1"],
                checkTimeoutMinutes: 20,
                extraWritablePaths: ["/dropped"],
                stray: 1,
              },
            },
          ],
          ["workspaces:create", { kind: "git-worktree", projectId: null, keyPrefix: "", config: { name: "", repoPath: at("linked") } }],
        ],
      },
      {
        what: "a repository workspace on a named project, and every refusal of its configuration",
        arrange: world,
        asks: [
          ["workspaces:create", { kind: "git-worktree", projectId: P1, config: { name: "Second", repoPath: at("repo/sub") } }],
          ["workspaces:create", { kind: "git-worktree", projectId: P1, keyPrefix: "X", config: { name: "Prefixed", repoPath: at("repo2") } }],
          ["workspaces:create", { kind: "git-worktree", config: null }],
          ["workspaces:create", { kind: "git-worktree" }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a" } }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a", repoPath: at("repo"), checkTimeoutMinutes: 0, extraWritablePaths: ["rel"] } }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a", repoPath: at("repo"), extraWritablePaths: ["rel", ""] } }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a", repoPath: at("repo"), extraWritablePaths: [[]] } }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a", repoPath: at("repo"), forgeKind: "x" } }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a", repoPath: at("repo"), forgeReviewers: ["a, b"] } }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a", repoPath: at("plain") } }],
          ["workspaces:create", { kind: "git-worktree", projectId: P_GONE, config: { name: "a", repoPath: at("repo") } }],
          ["workspaces:create", { kind: "git-worktree", config: { name: "a", repoPath: at("repo") } }],
        ],
      },
      {
        what: "a repository workspace at an empty path asks git where EO runs",
        arrange: () => project(P1, "Shop", "SHOP", 1000),
        asks: [["workspaces:create", { kind: "git-worktree", config: { name: "here", repoPath: "" } }], ["workspaces:list", {}]],
      },
      {
        what: "folders, scratch, none and a pack's kind on a project",
        arrange: world,
        asks: [
          ["workspaces:create", { kind: "folder", config: { path: at("drive/reports"), perItemSubfolder: true, extra: 1 } }],
          ["workspaces:create", { kind: "folder", projectId: P1, config: { path: at("plain") } }],
          ["workspaces:create", { kind: "folder", config: { path: at("missing") } }],
          ["workspaces:create", { kind: "folder", config: { path: at("file.txt") } }],
          ["workspaces:create", { kind: "folder", config: { path: "  " } }],
          ["workspaces:create", { kind: "folder", config: { path: 5 } }],
          ["workspaces:create", { kind: "folder", config: null }],
          ["workspaces:create", { kind: "folder" }],
          ["workspaces:create", { kind: "folder", projectId: P_GONE, config: { path: at("drive") } }],
          ["workspaces:create", { kind: "scratch", projectId: P1 }],
          ["workspaces:create", { kind: "none", config: null }],
          ["workspaces:create", { kind: "s3", config: [1, 2] }],
          ["workspaces:create", { kind: "s3", projectId: P1, keyPrefix: "IGNORED", config: { bucket: "b", "2": 1, "1": { b: 1, "0": 2 } } }],
          ["workspaces:create", { kind: "s3", config: "text" }],
          ["workspaces:list", { projectId: P2 }],
        ],
      },
      {
        what: "a kind other than git needs a project to attach to",
        arrange: () => {
          project(P_ARCHIVED, "Old", "OLD", 600, { archivedAt: 601 });
        },
        asks: [
          ["workspaces:create", { kind: "scratch" }],
          ["workspaces:create", { kind: "folder", config: { path: at("drive") } }],
          ["workspaces:create", { kind: "scratch", projectId: P_ARCHIVED }],
        ],
      },
      ["workspaces:create", [undefined, null, {}, { kind: "" }, { kind: [] }, { kind: 1, projectId: 2, keyPrefix: null }, { kind: "scratch", projectId: [] }]],

      // ── workspaces:update ──
      {
        what: "a folder, scratch and a pack's kind changed in place",
        arrange: world,
        asks: [
          ["workspaces:update", { id: W(20), config: { path: at("missing") } }],
          ["workspaces:update", { id: W(20), config: { path: at("file.txt") } }],
          ["workspaces:update", { id: W(20), config: { path: "" } }],
          ["workspaces:update", { id: W(20), config: { path: 7 } }],
          ["workspaces:update", { id: W(20), config: { perItemSubfolder: true, extra: 2 } }],
          ["workspaces:update", { id: W(20), config: { path: at("plain") } }],
          ["workspaces:update", { id: W(21) }],
          ["workspaces:update", { id: W(21), config: null }],
          ["workspaces:update", { id: W(21), config: "ab" }],
          // A character outside the Basic Multilingual Plane spreads into two lone surrogates,
          // which a folder's schema drops with every other index key (W8 LF-2).
          ["workspaces:update", { id: W(21), config: "a🔑b" }],
          ["workspaces:update", { id: W(30), config: { size: 3, "1": "x" } }],
          ["workspaces:update", { id: W(30), config: "hé" }],
          ["workspaces:update", { id: W(30), config: ["p", "q"] }],
          ["workspaces:update", { id: W(30), config: 5 }],
          ["workspaces:update", { id: W(33), config: { b: 9, "3": 3 } }],
          ["workspaces:update", { id: W(32), config: true }],
          ["workspaces:update", { id: W_GONE, config: {} }],
        ],
      },
      {
        what: "a repository changed through the workspace's door",
        arrange: world,
        asks: [
          ["workspaces:update", { id: W(1), config: { name: "renamed", forgeReviewers: [" r "], extraWritablePaths: [" /p "], stray: 1 } }],
          ["workspaces:update", { id: W(1), config: { repoPath: at("plain") } }],
          ["workspaces:update", { id: W(1), config: { repoPath: " " } }],
          ["workspaces:update", { id: W(1), config: { name: " " } }],
          ["workspaces:update", { id: W(1), config: { checkTimeoutMinutes: 0 } }],
          ["workspaces:update", { id: W(1), config: { extraWritablePaths: ["rel"] } }],
          ["workspaces:update", { id: W(1), config: { forgeKind: "svn" } }],
          ["workspaces:update", { id: W(1), config: { forgeReviewers: ["a b"] } }],
          ["workspaces:update", { id: W(1), config: { repoPath: at("linked") } }],
          ["workspaces:update", { id: W(1), config: { repoPath: at("repo/sub"), forgeRemote: "" } }],
          ["workspaces:update", { id: W(5), config: {} }],
          ["workspaces:update", { id: W(5), config: null }],
          ["workspaces:update", { id: W(5), config: [1] }],
          ["workspaces:update", { id: W(2), config: { baseBranch: "b" } }],
          ["workspaces:update", { id: W(6), config: { name: "named" } }],
        ],
      },
      ["workspaces:update", [undefined, null, {}, { id: 5 }, { id: [], config: 1 }, "x"]],
    ];

    const recorded: Recorded[] = [];
    for (const entry of cases) {
      const arranged: Case = Array.isArray(entry) ? { what: `${entry[0]} refused`, arrange: world, asks: refusals(entry[0], entry[1]) } : entry;
      const keys = KEYCHAINS[arranged.keychain ?? "recorder"]!;
      clearTables(db, TABLES);
      arranged.arrange();
      const credentials = arranged.credentials ?? [];
      arrange(credentialsDir, credentials);
      keychain.current = keys;
      const tables = snapshot(db, TABLES);
      const calls: RecordedWrite[] = [];
      try {
        for (const [channel, payload] of arranged.asks) calls.push(await write(backend, NOW, channel, payload));
      } finally {
        keychain.current = null;
      }
      recorded.push(
        steadied(
          placeheld({
            what: arranged.what,
            now: NOW,
            keychain: asHello(keys),
            credentials,
            tables,
            calls,
            after: snapshot(db, TABLES),
          }),
        ),
      );
    }
    rmSync(credentialsDir, { recursive: true, force: true });
    if (!existsSync(root)) throw new Error("the arranged tree went away");
    holdTo("ported-workspaces.json", { root: ROOT, disk: diskEntries, cases: recorded });
  });
});
