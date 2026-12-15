import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { ipcContract, SkillCopySchema, withActingAgent, withMcpClient, withPathsFrom, type IpcChannel, type PathsFrom } from "@eo/core";
import type { Db, DbHandle } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { movedToTheRecord, onTheRecord, projectMovedToTheRecord } from "../db/repos/projectsRepo.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { handleIpcRequest } from "../ipc/handleRequest.js";
import { shellAnswers } from "../ipc/shellAnswers.js";
import { sectionLockFor } from "../managed/locks.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W8 M1a (rust/W8.md): the door every channel goes through, which the core's router now is for
 * the channels it holds (rust/eo-core/src/router.rs, "The door"; rust/eo-core/src/core/door.rs).
 *
 * Recorded three ways, each in a database state with fixed ids, as an organisation's replica
 * (`linked`) or a solo desktop:
 *
 * - `asks`: `shellAnswers`' `isReplica`, `isProjectReplica` and `sectionLock`, which the core
 *   answers under `core` in the backend's place, with the device record's predicates installed
 *   as `deviceRecord.ts` installs them (`markReplica`).
 * - `requests`: a call through each door, by every class of channel the door treats apart (a
 *   section-locked one of each section, the agent-acted, the MCP-client-marked, the path-granted
 *   and a plain one): what `handleIpcRequest` is handed once the door has stamped or stripped the
 *   payload, and the section-locked refusal where there is one. The lock is asked before the
 *   payload is read, so a refusal is the same whatever was sent. A window's call has the three
 *   stamps taken off (`withActingAgent(channel, payload, undefined)`); a tool's is stamped as
 *   `dispatchAs` stamps it.
 * - `zod`: the contract's verdict on the stamps' lengths, which zod counts in code points rather
 *   than `.length`'s UTF-16 units: `actingDeviceId` and `actingAgentId` made of characters
 *   outside the Basic Multilingual Plane.
 *
 * `apps/shell/tests/ported/door.rs` replays every one: the asks through `door::answer`, the
 * requests through a router whose door is `door::section_lock_for`, and the verdicts through the
 * Rust checks of the channels the core holds.
 */

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const MOVED = id(0x91);
const KEPT = id(0x92);
const PIPE = id(0x51);
const DIVERGED = id(0x52);
const ITEM_MOVED = id(0x1001);
const ITEM_KEPT = id(0x1002);
const ITEM_NOWHERE = id(0x1003);
const SKILL_MOVED = id(0x7001);
const SKILL_PUBLISHED = id(0x7002);
const SKILL_MINE = id(0x7003);
const MISSING = id(0xfff);

const TABLES = ["projects", "pipelines", "items", "skills", "published_sections"];

type Put = (table: string, row: Record<string, unknown>) => void;

function base(put: Put): void {
  put("projects", { id: MOVED, name: "Moved", key_prefix: "MV", created_at: 1, updated_at: 1, managed_at: 5 });
  put("projects", { id: KEPT, name: "Mine", key_prefix: "MINE", created_at: 2, updated_at: 2 });
  put("pipelines", { id: PIPE, project_id: KEPT, name: "Delivery", position: 1, created_at: 1, updated_at: 1 });
  put("pipelines", { id: DIVERGED, project_id: KEPT, name: "My copy", position: 2, created_at: 1, updated_at: 1, diverged_at: 9 });
  put("items", { id: ITEM_MOVED, project_id: MOVED, type_id: "type", key: "MV-1", title: "Moved", created_at: 1, updated_at: 1 });
  put("items", { id: ITEM_KEPT, project_id: KEPT, type_id: "type", key: "MINE-1", title: "Kept", created_at: 1, updated_at: 1 });
  put("items", { id: ITEM_NOWHERE, project_id: null, type_id: "type", key: "X-1", title: "Nowhere", created_at: 1, updated_at: 1 });
  const skill = (skillId: string, slug: string, projectId: string | null): Record<string, unknown> => ({
    id: skillId,
    slug,
    name: slug,
    description: "d",
    body: "b",
    project_id: projectId,
    created_at: 1,
    updated_at: 1,
  });
  put("skills", skill(SKILL_MOVED, "moved", MOVED));
  put("skills", skill(SKILL_PUBLISHED, "published", null));
  put("skills", skill(SKILL_MINE, "mine", KEPT));
}

const published = (section: string, at: number, by: string | null, name: string | null, document: unknown = null, subject = ""): Record<string, unknown> => ({
  section,
  subject_id: subject,
  published_at: at,
  published_by: by,
  published_by_name: name,
  document,
});

/** A skill as the record's packs section carries one (`SkillCopySchema`). */
const copied = (skillId: string): Record<string, unknown> => ({
  id: skillId,
  slug: "published",
  name: "Published",
  description: "d",
  body: "b",
  files: [],
  disableModelInvocation: false,
  enabled: true,
  createdAt: 1,
  updatedAt: 2,
  archivedAt: null,
});

interface State {
  what: string;
  linked: boolean;
  arrange: (put: Put) => void;
}

const STATES: State[] = [
  {
    what: "a solo desktop, with every section published, locks nothing",
    linked: false,
    arrange: (put) => {
      base(put);
      for (const section of ["pipelines", "agents", "packs", "connectors"]) put("published_sections", published(section, 10, "admin", "Ada"));
    },
  },
  { what: "a replica nothing was published to locks nothing", linked: true, arrange: base },
  {
    what: "a replica with the pipelines section published, newest first, a diverged copy still its own",
    linked: true,
    arrange: (put) => {
      base(put);
      put("published_sections", published("pipelines", 10, "old-admin", "Old", null, PIPE));
      put("published_sections", published("pipelines", 20, "admin", null, null, DIVERGED));
    },
  },
  {
    what: "a replica with the agents and packs sections published, one skill on the record's packs",
    linked: true,
    arrange: (put) => {
      base(put);
      put("published_sections", published("agents", 10, null, null));
      put("published_sections", published("packs", 11, "admin", "Ada", { skills: [{ id: SKILL_PUBLISHED, slug: "published" }] }));
    },
  },
  {
    what: "a replica whose packs section carries the skill as the record copies one, which restores past the lock",
    linked: true,
    arrange: (put) => {
      base(put);
      put("published_sections", published("packs", 11, "admin", null, { skills: [SkillCopySchema.parse(copied(SKILL_PUBLISHED))] }));
    },
  },
  {
    what: "a replica whose packs document has a skill that is not a copy, which holds nothing",
    linked: true,
    arrange: (put) => {
      base(put);
      put("published_sections", published("packs", 11, "admin", null, { skills: [copied(SKILL_PUBLISHED), { ...copied(SKILL_MINE), enabled: "yes" }] }));
    },
  },
  {
    what: "a replica with everything published",
    linked: true,
    arrange: (put) => {
      base(put);
      for (const [at, section] of ["connectors", "packs", "agents", "pipelines"].entries()) put("published_sections", published(section, 10 + at, `by-${section}`, `Name ${section}`));
    },
  },
];

const ASKS: [string, unknown][] = [
  ["isReplica", { itemId: null }],
  ["isReplica", { itemId: ITEM_MOVED }],
  ["isReplica", { itemId: ITEM_KEPT }],
  ["isReplica", { itemId: ITEM_NOWHERE }],
  ["isReplica", { itemId: MISSING }],
  ["isReplica", {}],
  ["isReplica", { itemId: 7 }],
  ["isProjectReplica", { projectId: null }],
  ["isProjectReplica", { projectId: MOVED }],
  ["isProjectReplica", { projectId: KEPT }],
  ["isProjectReplica", { projectId: MISSING }],
  ["isProjectReplica", { projectId: false }],
  ["sectionLock", { channel: "pipeline:save", payload: { pipelineId: PIPE } }],
  ["sectionLock", { channel: "pipeline:save", payload: { pipelineId: DIVERGED } }],
  ["sectionLock", { channel: "pipelines:update", payload: { pipelineId: DIVERGED } }],
  ["sectionLock", { channel: "agents:save", payload: {} }],
  ["sectionLock", { channel: "skills:restoreVersion", payload: { id: SKILL_PUBLISHED } }],
  ["sectionLock", { channel: "gallery:use" }],
  ["sectionLock", { channel: "items:list", payload: null }],
  ["sectionLock", { payload: {} }],
];

/** A door: the window's, or EO's MCP host's with the agent (if any) and client it stamps. */
type Door = { window: true } | { agent: string | null; audience: "admin" | "external"; pathsFrom: PathsFrom };

const WINDOW: Door = { window: true };
const SYSTEM_AGENT: Door = { agent: "system-agent", audience: "admin", pathsFrom: { kind: "anywhere" } };
const OUTSIDE: Door = { agent: null, audience: "external", pathsFrom: { kind: "directory", directory: "/work" } };

/** What a caller claims, which only a door may say. */
const CLAIMS = { actingAgentId: "me", pathsFrom: { kind: "anywhere" }, actingMcpClient: true };

const REQUESTS: [Door, IpcChannel, unknown?][] = [];
for (const door of [WINDOW, SYSTEM_AGENT, OUTSIDE]) {
  REQUESTS.push(
    // Section-locked, a section each, and the two every section locks.
    [door, "pipeline:save", { pipelineId: PIPE, ...CLAIMS }],
    [door, "pipeline:save", { pipelineId: DIVERGED, document: "not a pipeline" }],
    [door, "pipelines:delete", { pipelineId: DIVERGED }],
    [door, "modules:save", "nonsense"],
    [door, "agents:save", { ...CLAIMS, agent: 1 }],
    [door, "agentAttachments:set"],
    [door, "skills:save", { skill: {}, ...CLAIMS }],
    [door, "skills:restoreVersion", { id: SKILL_MOVED, versionId: "v" }],
    [door, "skills:restoreVersion", { id: SKILL_PUBLISHED, versionId: "v" }],
    [door, "skills:restoreVersion", { id: SKILL_MINE, versionId: "v", ...CLAIMS }],
    [door, "gallery:use", { templateId: "t" }],
    [door, "pipelines:import", []],
    // The agent-acted, the MCP-client-marked and the path-granted, none locked.
    [door, "items:decide", { itemId: ITEM_KEPT, resultKey: "done", ...CLAIMS }],
    [door, "comments:post", { itemId: ITEM_KEPT, body: "hi", ...CLAIMS }],
    [door, "messages:answer", { id: "m", answer: "yes", ...CLAIMS }],
    [door, "messages:dismiss", { id: "m", actingMcpClient: false }],
    [door, "work:submitItem", { title: "t", ...CLAIMS }],
    [door, "items:update", { id: ITEM_KEPT, pathsFrom: { kind: "anywhere" } }],
    // And one nothing marks.
    [door, "items:list", { ...CLAIMS, projectId: KEPT }],
    [door, "items:list", null],
    [door, "items:list"],
  );
}

/** The payload as the door hands it on (`platform/shell.ts`' `onInvoke`, `mcpHost/server.ts`' `dispatchAs`). */
function through(door: Door, channel: IpcChannel, payload: unknown): unknown {
  if ("window" in door) return withActingAgent(channel, payload, undefined);
  const asAgent = door.agent === null ? payload : withActingAgent(channel, payload, door.agent);
  const asClient = door.audience === "external" ? withMcpClient(channel, asAgent) : asAgent;
  return withPathsFrom(channel, asClient, door.pathsFrom);
}

const astral = (count: number): string => "😀".repeat(count);

const ZOD: [IpcChannel, unknown][] = [
  ["items:move", { itemId: ITEM_KEPT, toStepId: "s", actingDeviceId: astral(100) }],
  ["items:move", { itemId: ITEM_KEPT, toStepId: "s", actingDeviceId: astral(101) }],
  ["items:move", { itemId: ITEM_KEPT, toStepId: "s", actingDeviceId: `${astral(99)}ab` }],
  ["items:move", { itemId: ITEM_KEPT, toStepId: "s", actingDeviceId: "a".repeat(101) }],
  ["items:decide", { itemId: ITEM_KEPT, resultKey: "done", actingAgentId: astral(100), actingDeviceId: astral(60) }],
  ["items:decide", { itemId: ITEM_KEPT, resultKey: "done", actingAgentId: astral(101) }],
  ["items:decide", { itemId: ITEM_KEPT, resultKey: "done", actingAgentId: astral(51), actingDeviceId: astral(101) }],
  ["items:claim", { itemId: ITEM_KEPT, actingDeviceId: astral(100) }],
  ["items:claim", { itemId: ITEM_KEPT, actingDeviceId: astral(101) }],
  ["items:claim", { itemId: ITEM_KEPT, actingDeviceId: `é${astral(100)}` }],
];

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

/** Every row of each table, raw, in rowid order. */
function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

function arrange(db: Db, state: State): void {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  state.arrange((table, row) => {
    const columns = Object.keys(row);
    const values = Object.values(row).map((value) =>
      typeof value === "boolean" ? (value ? 1 : 0) : typeof value === "object" && value !== null ? JSON.stringify(value) : (value as string | number | null),
    );
    db.run(
      sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
        columns.map((column) => sql.identifier(column)),
        sql`, `,
      )}) VALUES (${sql.join(
        values.map((value) => sql`${value}`),
        sql`, `,
      )})`,
    );
  });
  db.run(sql`PRAGMA foreign_keys = ON`);
}

it("the door refuses, stamps and strips as handleIpcRequest's callers do", async () => {
  const db = handle.db;
  const cases: unknown[] = [];
  for (const state of STATES) {
    arrange(db, state);
    const tables = snapshot(db);
    // As `deviceRecord.ts` marks a replica: the record owns a moved project's items, and, while
    // linked, anything on none or not here at all.
    const stop = markReplica(
      db,
      (itemId) => (itemId === undefined ? state.linked : movedToTheRecord(db, itemId) || (state.linked && onTheRecord(db, itemId))),
      (projectId) => (projectId === null ? state.linked : projectMovedToTheRecord(db, projectId)),
    );
    try {
      const answers = shellAnswers(db);
      const asks = ASKS.map(([question, args]) => {
        try {
          return { question, args, answered: answers[question]?.(args) ?? null };
        } catch {
          return { question, args, threw: true };
        }
      });
      const requests: unknown[] = [];
      for (const [door, channel, payload] of REQUESTS) {
        const delivered = through(door, channel, payload);
        const asked: unknown[] = [];
        const result = await handleIpcRequest(channel, delivered, () => Promise.reject(new Error("reached the handler")), {
          exposeErrorDetails: false,
          sectionLock: (lockChannel, lockPayload) => {
            asked.push(lockPayload);
            return sectionLockFor(db, lockChannel, lockPayload);
          },
        });
        // The lock reads what the handler would have: the payload as the door handed it on.
        expect(asked).toEqual([delivered]);
        const refused = !result.ok && result.error.code === "section-locked";
        requests.push({
          door: "window" in door ? "window" : "mcp",
          channel,
          ...(payload === undefined ? {} : { payload }),
          ...(delivered === undefined ? {} : { delivered }),
          ...(refused ? { refused: result } : {}),
        });
      }
      cases.push({ what: state.what, linked: state.linked, tables, asks, requests });
    } finally {
      stop();
    }
  }
  const zod = ZOD.map(([channel, payload]) => {
    const parsed = ipcContract[channel].request.safeParse(payload);
    return { channel, payload, issues: parsed.success ? null : parsed.error.issues.map((issue) => issue.message) };
  });
  holdTo("ported-door.json", { tables: TABLES, cases, zod });
});
