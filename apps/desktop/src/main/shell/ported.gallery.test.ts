import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { installPacks } from "../engine.js";
import { forgetListed } from "../gallery/session.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C6 (rust/W8.md): the gallery's channels the core answers
 * (`rust/eo-core/src/core/channels/gallery/`), through the real handlers (`registerAllHandlers`,
 * `dispatchIpc`) with the clock stopped, the bundled templates this build ships, an index that
 * never answers, and the backends signed in each call says (`signedInBackends`, stubbed).
 *
 * Each case starts from the migrated database's own rows and what it arranges over them; each
 * call records its answer, its pushes and its shell effects, and each case its rows before and
 * after. Only what the core judges is recorded here: a template carrying modules, a desktop
 * signed in to an organisation and `gallery:openFirstItemChat` are handed back to the backend
 * whole, which the replay would refuse.
 *
 * Ids the backend minted are renamed in order of first appearance (whole or inside a JSON
 * column), so the file is the same on every run. The replay is `apps/shell/tests/ported/gallery.rs`.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const signedIn = vi.hoisted(() => ({ now: ["claude"] as string[] }));
vi.mock("../ipc/runtimeCommands.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../ipc/runtimeCommands.js")>()),
  signedInBackends: async () => [...signedIn.now],
}));

const NOW = 1_750_000_000_000;
const PREFIX = "01900000-0000-7000-8000-";
const id = (n: number): string => `${PREFIX}${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0xa1);
const OTHER = id(0xa2);
const ADOPTING = id(0xa3);
const SYSTEM = "019fb8c6-de8d-7131-a72b-323288ec44ad";
const CONTENT = "content-draft-and-approve";
const GALLERY = resolve(dirname(fileURLToPath(import.meta.url)), "../../../resources/gallery");
/** A folder that is there on any machine the recording is replayed on. */
const FOLDER = "/tmp";
const NOWHERE = "/eo-gallery-recording/nowhere";

/** Every table the channels read or write, parents first. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "action_definitions",
  "action_settings",
  "connector_bindings",
  "mcp_servers",
  "agent_mcp_servers",
  "modules",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "template_versions",
  "workspaces",
  "key_counters",
  "items",
  "item_extensions",
  "comments",
  "jobs",
] as const;

const CHANNELS: IpcChannel[] = [
  "gallery:list",
  "gallery:needs",
  "gallery:preview",
  "gallery:use",
  "gallery:attachWorkspace",
  "gallery:staffAssistant",
  "gallery:staffRole",
];

/** A call: its channel and payload, and the backends signed in while it is answered (Claude unless it says). */
interface Call {
  channel: IpcChannel;
  payload?: unknown;
  signedIn?: string[];
}

interface Case {
  what: string;
  arrange: string[];
  calls: Call[];
}

const project = (projectId: string, name: string, prefix: string, extra = ""): string =>
  `INSERT INTO projects (id, name, key_prefix, created_at, updated_at${extra === "" ? "" : ", adopting_at"}) VALUES ('${projectId}', '${name}', '${prefix}', 1, 1${extra === "" ? "" : `, ${extra}`})`;

const refusals = (channel: IpcChannel, payloads: unknown[]): Call[] => payloads.map((payload) => ({ channel, payload }));

const CASES: Case[] = [
  {
    what: "a solo desktop adds Content draft and approve to its project, and staffs what the needs check says",
    arrange: [project(PROJECT, "Scenarios", "SC"), `INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '"${PROJECT}"', 1)`],
    calls: [
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER, keyPrefix: "DOC" }, projectId: PROJECT } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT }, signedIn: [] },
      // The same template again: the project already has a pipeline of that name.
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER, keyPrefix: "DOC" }, projectId: PROJECT } },
      { channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: FOLDER, kind: "folder" } },
      { channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: NOWHERE, kind: "folder" } },
      { channel: "gallery:attachWorkspace", payload: { projectId: PROJECT, path: NOWHERE, kind: "git" } },
      { channel: "gallery:attachWorkspace", payload: { projectId: id(0xaf), path: FOLDER, kind: "folder" } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: PROJECT }, signedIn: [] },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: PROJECT } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: PROJECT, backend: "codex" }, signedIn: ["claude", "codex"] },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "editor" } },
      { channel: "gallery:staffAssistant", payload: { backend: "codex" } },
      { channel: "gallery:staffAssistant", payload: { backend: "claude" } },
      { channel: "gallery:staffAssistant", payload: { backend: "claude" } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT } },
      { channel: "gallery:needs", payload: { projectId: id(0xaf), slug: CONTENT } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: CONTENT, token: "not-held" } },
      { channel: "gallery:needs", payload: { projectId: PROJECT, slug: "no-such-template" } },
      { channel: "gallery:use", payload: { slug: CONTENT, projectId: id(0xaf) } },
    ],
  },
  {
    what: "a fresh installation: the cards, a Preview, and Use this making a project of its own",
    arrange: [],
    calls: [
      { channel: "gallery:list" },
      { channel: "gallery:preview", payload: { slug: CONTENT } },
      // The second Preview finds the pipeline the first imported.
      { channel: "gallery:preview", payload: { slug: CONTENT } },
      { channel: "gallery:list" },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER, keyPrefix: "DOC" }, projectName: "Drafts" } },
      { channel: "gallery:list" },
      { channel: "gallery:needs", payload: { projectId: "$project", slug: CONTENT } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer", projectId: "$project" } },
      { channel: "gallery:needs", payload: { projectId: "$project", slug: CONTENT } },
    ],
  },
  {
    what: "the project Use this goes on: a missing one, the Preview project, and a repository refused before anything is written",
    arrange: [project(PROJECT, "Scenarios", "SC"), project(OTHER, "Other", "OT"), project(ADOPTING, "Moving", "MV", "5")],
    calls: [
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER }, projectId: id(0xaf) } },
      { channel: "gallery:preview", payload: { slug: CONTENT } },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER }, projectId: "$project" } },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: NOWHERE }, projectId: OTHER } },
      { channel: "gallery:use", payload: { slug: CONTENT, answers: { folder: FOLDER }, projectId: OTHER, agents: { writer: SYSTEM } } },
      { channel: "gallery:attachWorkspace", payload: { projectId: ADOPTING, path: NOWHERE, kind: "git" } },
      { channel: "gallery:staffRole", payload: { slug: CONTENT, role: "writer" } },
    ],
  },
  {
    what: "payloads the contract refuses",
    arrange: [],
    calls: [
      ...refusals("gallery:list", [{}, "x"]),
      ...refusals("gallery:preview", [undefined, {}, { slug: "" }, { slug: CONTENT, token: 7 }]),
      ...refusals("gallery:use", [undefined, { slug: CONTENT, answers: { folder: 7 } }, { slug: CONTENT, answers: "x" }, { slug: CONTENT, roleSlots: [] }, { slug: CONTENT, projectId: 7, projectName: 8 }]),
      ...refusals("gallery:needs", [{}, { projectId: 7, slug: "" }]),
      ...refusals("gallery:staffRole", [{ slug: CONTENT }, { slug: CONTENT, role: "", backend: 7 }]),
      ...refusals("gallery:staffAssistant", [{}, { backend: "" }, "claude"]),
      ...refusals("gallery:attachWorkspace", [{ projectId: PROJECT, path: "", kind: "disk" }, { path: FOLDER }]),
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

const unexpected =
  (name: string) =>
  (): never => {
    throw new Error(`The engine was asked ${name}, which nothing here should ask.`);
  };

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  steerRun: unexpected("steerRun"),
  notifyStateChange: () => {},
  cancelRun: unexpected("cancelRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  itemLock: { isHeld: unexpected("itemLock.isHeld"), acquire: unexpected("itemLock.acquire") } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
};

let handle: DbHandle;
let userData: string;
/** The migrated database's own rows, which every case starts from. */
let seeded: Record<string, Record<string, unknown>[]>;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  // The index is never reachable: the bundled set is the whole gallery.
  vi.stubGlobal("fetch", () => Promise.reject(new Error("offline")));
  handle = openMigratedTestDb();
  // The ids the migrations write themselves are the same in any database; one they mint is not.
  const twin = openMigratedTestDb();
  const elsewhere = new Set(JSON.stringify(snapshot(twin.db)).match(UUIDS) ?? []);
  twin.close();
  const migrated = new Set((JSON.stringify(snapshot(handle.db)).match(UUIDS) ?? []).filter((found) => elsewhere.has(found)));
  installPacks({ db: handle.db, eoMcpServerPath: "", runtimeRoot: "/nowhere", worktreeRoot: "/nowhere" });
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform, galleryDirectory: GALLERY });
  seeded = startSteadied(snapshot(handle.db), migrated) as Record<string, Record<string, unknown>[]>;
});

afterAll(() => {
  vi.unstubAllGlobals();
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/**
 * Every id the backend minted renamed in order of first appearance, whole or inside a JSON
 * column: what the case wrote itself (`01900000-…`), the local person and the migration's own
 * rows keep theirs.
 */
function steadied<T>(recorded: T, kept: Set<string>): T {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (minted.startsWith(PREFIX) || minted === LOCAL_PERSON_ID || kept.has(minted)) return minted;
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, name);
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return rename(recorded) as T;
}

/**
 * The rows every case starts from, the same on every run: the time the database was opened at
 * (after the cases' own `NOW`) pinned to 1, and each id the start minted, which a second
 * migrated database does not hold, renamed in order of first appearance. Each case writes these rows back, so
 * the database holds what the recording says.
 */
function startSteadied(rows: Record<string, unknown[]>, migrated: Set<string>): Record<string, unknown[]> {
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    if (migrated.has(minted) || minted === LOCAL_PERSON_ID) return minted;
    const named = names.get(minted) ?? `0000eeee-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const steady = (value: unknown): unknown => {
    if (typeof value === "string") return value.replace(UUIDS, name);
    if (typeof value === "number") return value > NOW ? 1 : value;
    if (Array.isArray(value)) return value.map(steady);
    if (typeof value === "object" && value !== null && !(value instanceof Uint8Array)) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, steady(item)]));
    return value;
  };
  return steady(rows) as Record<string, unknown[]>;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/** Every id the migration's rows name, which the recording keeps as they are. */
function migrationIds(): Set<string> {
  return new Set(JSON.stringify(seeded).match(UUIDS) ?? []);
}

/** `"$project"` in a payload: the project the case's last `gallery:use` or `gallery:preview` answered with. */
function resolved(payload: unknown, latest: string | null): unknown {
  if (payload === undefined) return undefined;
  return JSON.parse(JSON.stringify(payload).split('"$project"').join(JSON.stringify(latest)));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  forgetListed();
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  for (const table of TABLES) {
    for (const row of seeded[table] ?? []) {
      const columns = Object.keys(row);
      db.run(sql.raw(`INSERT INTO "${table}" (${columns.map((column) => `"${column}"`).join(", ")}) VALUES (${columns.map((column) => literal(row[column])).join(", ")})`));
    }
  }
  for (const statement of recordedCase.arrange) db.run(sql.raw(statement));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { effects: unknown[]; pushes: unknown[] } = { effects: [], pushes: [] };
  const listening = [
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: unknown[] = [];
  let latest: string | null = null;
  try {
    for (const call of recordedCase.calls) {
      heard.effects = [];
      heard.pushes = [];
      signedIn.now = call.signedIn ?? ["claude"];
      const payload = resolved(call.payload, latest);
      vi.useFakeTimers({ toFake: ["Date"], now: NOW });
      let result: unknown;
      try {
        result = await dispatchIpc(call.channel, payload === undefined ? undefined : structuredClone(payload));
      } finally {
        vi.useRealTimers();
      }
      const answered = result as { ok?: boolean; data?: { projectId?: unknown } };
      if (answered.ok === true && typeof answered.data?.projectId === "string") latest = answered.data.projectId;
      calls.push({
        channel: call.channel,
        // As the case wrote it, `"$project"` and all: the replay resolves it against its own answers.
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        signedIn: signedIn.now,
        now: NOW,
        result: JSON.parse(JSON.stringify(result ?? null)),
        effects: JSON.parse(JSON.stringify(heard.effects)),
        pushes: JSON.parse(JSON.stringify(heard.pushes)),
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  return steadied({ what: recordedCase.what, tables, calls, after: snapshot(db) }, migrationIds());
}

/** A value as an SQL literal: text quoted, a number or null as itself. */
function literal(value: unknown): string {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "number" || typeof value === "bigint") return String(value);
  if (typeof value === "string") return `'${value.split("'").join("''")}'`;
  if (value instanceof Uint8Array) return `X'${Buffer.from(value).toString("hex")}'`;
  throw new Error(`A seeded value EO cannot write back: ${JSON.stringify(value)}`);
}

it("records what the gallery's channels answer, write and push, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-gallery.json", { channels: CHANNELS, tables: TABLES, gallery: "apps/desktop/resources/gallery", cases });
});
