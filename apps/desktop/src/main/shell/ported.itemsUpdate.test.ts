import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { onItemAttachmentsChanged } from "../db/itemAttachmentEvents.js";
import { markReplica } from "../db/recordRole.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import type { HandlerResources } from "../ipc/handlers.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 LF-2 (rust/W8.md): `items:update` whole, recorded for
 * `rust/eo-core/src/core/channels/item_update.rs`, the core's answer where no backend is spawned.
 *
 * `updateItemCommand` (`ipc/itemAttachmentCommands.ts`) with `updateItemFields` and
 * `updateItemText` (`ipc/domainCommands.ts`): the payload as zod holds it, the item's text and
 * priority, its type, its criteria (by either door) and its other spec fields, its branches,
 * Reference and reviewers, what it waits for, the developer pack's Jira half, its files named by
 * path or removed by id, and an edit on an item the organisation's record holds (the edit rule of
 * a group-owned step, and its edges asked of the record). The record is a stand-in answering from
 * each call's script, every question kept as a table; the Jira pull's drain is a stand-in that
 * counts. Everything else is the real backend, through `registerAllHandlers` and `dispatchIpc`,
 * with the clock stopped at the call's `now`.
 *
 * Paths name the platform's data directory as `<userData>`, as `ported.commentsPost.test.ts`
 * does. Each call records its answer, what the record was asked, the drains asked for, what it
 * announced on the write buses and as the link's effects, its pushes, and the files under
 * `<userData>/attachments`; each case its rows before and after. apps/shell's
 * `tests/ported/items_update.rs` replays every case and must arrive at the same.
 */

const kicks = vi.hoisted(() => ({ made: 0 }));

vi.mock("../packs/developer/jira/pullSchedule.js", async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  requestJiraPullDrain: () => {
    kicks.made += 1;
  },
}));

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const WORKSPACE = id(0x81);
const STORY = id(0x71);
const BUG = id(0x72);
const CASE = id(0x73);
const FEATURE = id(0x74);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_REVIEW = id(0x63);
const S_DONE = id(0x64);
const S_READ = id(0x65);
const S_GROUP = id(0x66);
const AGENT = id(0xe1);
const GROUP = id(0xd1);
const DANA = id(0xa1);
const ERIN = id(0xa2);
const ITEM = (n: number): string => id(0x1000 + n);
const ITEM_GONE = id(0x1fff);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x6000 + n);

/** Where the platform's data directory stands in payloads and recordings. */
const USER_DATA = "<userData>";

/** Every table `items:update` reads or writes. */
const TABLES = [
  "app_settings",
  "people",
  "groups",
  "group_members",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "items",
  "item_extensions",
  "item_deps",
  "transitions",
  "comments",
  "comment_mentions",
  "attachments",
  "attachment_removals",
  "outbox",
  "runs",
  "record_commands",
] as const;

const CHANNELS: IpcChannel[] = ["items:update"];

const STORY_SHAPE = {
  type: "object",
  properties: {
    acceptance_criteria: {
      minItems: 1,
      type: "array",
      items: { type: "string", minLength: 1 },
      title: "at least one acceptance criterion",
      description: "it is what EO checks the implementer's claim against",
      "x-eo-criteria": true,
    },
  },
  required: ["acceptance_criteria"],
};

const BUG_SHAPE = {
  type: "object",
  properties: {
    steps_to_reproduce: { type: "string", minLength: 1 },
    expected: { type: "string", minLength: 1, "x-eo-criteria-offer": true },
    actual: { type: "string", minLength: 1 },
    environment: { type: "string", minLength: 1 },
    acceptance_criteria: { default: [], type: "array", items: { type: "string", minLength: 1 }, "x-eo-criteria": true },
  },
  required: ["steps_to_reproduce", "expected", "actual", "environment"],
};

/** A type of a pack's own, whose criteria are called something else. */
const CASE_SHAPE = {
  type: "object",
  properties: {
    customer: { type: "string", minLength: 1, title: "the customer it is for" },
    severity: { type: "string", enum: ["low", "high"] },
    resolution: { type: "array", items: { type: "string", minLength: 1 }, "x-eo-criteria": true },
  },
  required: ["customer"],
};

/** What the stand-in record answers, per method, in order. */
type Script = Partial<Record<string, unknown[]>>;

interface Call {
  /** Absent: no payload at all. */
  payload?: unknown;
  now?: number;
  record?: Script;
  /** Files written under `<userData>`, before the call. */
  files?: Record<string, string>;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  /** The items the organisation's record holds in this case. */
  replicas?: string[];
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

interface ItemFields {
  typeId?: string;
  stepId?: string | null;
  spec?: unknown;
  archivedAt?: number | null;
  assigneeId?: string | null;
  jira?: unknown;
  git?: unknown;
}

function rows(db: Db) {
  return {
    board(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
            VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`,
      );
      const type = (typeId: string, slug: string, container: number, shape: unknown): void => {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeId}, ${PROJECT}, 'developer', ${slug}, ${slug}, ${`${slug}s`}, ${container}, ${JSON.stringify(shape)}, '{}', ${typeId === FEATURE ? 2 : 1})`,
        );
      };
      type(STORY, "story", 0, STORY_SHAPE);
      type(BUG, "bug", 0, BUG_SHAPE);
      type(CASE, "case", 0, CASE_SHAPE);
      type(FEATURE, "feature", 1, { type: "object", properties: {}, required: [] });
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${AGENT}, 'Builder', 'implementer', 'claude', 'm', 'x', '{}', 1, 0)`,
      );
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, current_version_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1, ${null})`,
      );
      const step = (stepId: string, position: number, name: string, type: string, fields: { terminal?: boolean; entryAction?: string; mode?: string; group?: string } = {}): void => {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal, workspace_mode, owner_group_id)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${type === "agent" ? AGENT : null}, ${fields.entryAction ?? null},
                      ${fields.terminal === true ? 1 : 0}, ${fields.mode ?? "isolated"}, ${fields.group ?? null})`,
        );
      };
      step(S_TODO, 0, "To do", "user");
      step(S_BUILD, 1, "Build", "agent");
      step(S_REVIEW, 2, "Review", "agent", { entryAction: "review" });
      step(S_READ, 3, "Read", "agent", { mode: "read" });
      step(S_GROUP, 4, "Design sign-off", "user", { group: GROUP });
      step(S_DONE, 5, "Done", "user", { terminal: true });
    },
    item(n: number, fields: ItemFields = {}): void {
      const typeId = fields.typeId ?? STORY;
      const spec = fields.spec ?? (typeId === STORY ? { acceptance_criteria: ["It works"] } : {});
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, priority, archived_at, assignee_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${typeId}, ${`Item ${n}`}, 'Body', ${PROJECT}, ${JSON.stringify(spec)}, ${PIPE},
                    ${fields.stepId === undefined ? S_TODO : fields.stepId}, 0, ${fields.archivedAt ?? null}, ${fields.assigneeId ?? null}, 20, 20)`,
      );
      if (fields.jira !== undefined) {
        db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, 'jira', ${JSON.stringify(fields.jira)}, 20)`);
      }
      if (fields.git !== undefined) {
        db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, 'git', ${JSON.stringify(fields.git)}, 20)`);
      }
    },
    run(n: number, itemN: number): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, started_at, synced_seq, updated_at, dry_run)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${AGENT}, 'implement', ${S_BUILD}, 'running', ${40 + n}, -1, 50, 0)`,
      );
    },
    dependsOn(itemN: number, otherN: number): void {
      db.run(sql`INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES (${ITEM(itemN)}, ${ITEM(otherN)}, 'finished', ${null})`);
    },
    /** An organisation: Dana and Erin, the group Design with Dana in it, and this machine signed in as Dana. */
    organisation(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${DANA}, 'Dana', 2, 0)`);
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${ERIN}, 'Erin', 3, 0)`);
      db.run(sql`INSERT INTO groups (id, name, created_at) VALUES (${GROUP}, 'Design', 4)`);
      db.run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${GROUP}, ${DANA})`);
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('managed.personId', ${JSON.stringify(DANA)}, 5)`);
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('managed.personName', '"Dana"', 5)`);
    },
    /** A claim this machine has queued for the record and not yet heard back about. */
    queuedClaim(itemN: number): void {
      db.run(
        sql`INSERT INTO record_commands (id, kind, item_id, payload, created_at, attempts, last_error)
            VALUES (${id(0x8000 + itemN)}, 'claim', ${ITEM(itemN)}, '{}', 6, 0, ${null})`,
      );
    },
    /** One of the item's own files, its bytes under `<userData>/attachments`; or a comment's. */
    file(n: number, itemN: number, name: string, commentN: number | null = null): void {
      if (commentN !== null) {
        db.run(
          sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
              VALUES (${COMMENT(commentN)}, ${ITEM(itemN)}, 'human', ${LOCAL_PERSON_ID}, ${null}, ${null}, 'See attached', 'note', ${null}, '[]', 0, ${null}, 30)`,
        );
      }
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, jira_sync_error, created_at)
            VALUES (${FILE(n)}, ${ITEM(itemN)}, ${commentN === null ? null : COMMENT(commentN)}, ${`${USER_DATA}/attachments/${FILE(n)}.bin`},
                    ${name}, 'text/plain', 5, 1, ${null}, 30)`,
      );
    },
  };
}

const post = (itemN: number, payload: Record<string, unknown>): Call => ({ payload: { itemId: ITEM(itemN), ...payload } });

const CASES: Case[] = [
  {
    what: "the title, body and priority, then a call that names nothing",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [post(1, { title: "Renamed" }), post(1, { body: "New body", priority: 5 }), post(1, {})],
  },
  {
    what: "criteria edited, tidied, sent again, sent twice, emptied, and sent as a spec field",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      post(1, { acceptanceCriteria: ["  Checkout works  ", "", "Refunds work"] }),
      post(1, { acceptanceCriteria: ["Checkout works", "Refunds work"] }),
      post(1, { acceptanceCriteria: ["One"], spec: { acceptance_criteria: ["Two"] } }),
      post(1, { acceptanceCriteria: [" ", ""] }),
      post(1, { spec: { acceptance_criteria: ["From the spec editor", 7] } }),
    ],
  },
  {
    what: "criteria on an item in review: supplying the missing ones alone, and with anything else",
    arrange: (r) => {
      r.board();
      r.item(1, { stepId: S_REVIEW, spec: {} });
      r.item(2, { stepId: S_REVIEW });
    },
    calls: [
      post(1, { acceptanceCriteria: ["Has some"], title: "And a title" }),
      post(1, { acceptanceCriteria: ["Has some"], priority: 2 }),
      post(2, { acceptanceCriteria: ["Changed in review"] }),
      post(2, { spec: { touches: ["src/a.ts"] } }),
      post(2, { priority: 9 }),
    ],
  },
  {
    what: "criteria refused on an item mirroring Jira, archived, finished and being worked on, and allowed when the mirror is let go",
    arrange: (r) => {
      r.board();
      r.item(1, { jira: { key: "KAN-1", id: "10001", sync: true, pullPending: false } });
      r.item(2, { archivedAt: 500 });
      r.item(3, { stepId: S_DONE });
      r.item(4, { stepId: S_BUILD });
      r.run(1, 4);
    },
    calls: [
      post(1, { acceptanceCriteria: ["Mine now"] }),
      post(2, { acceptanceCriteria: ["Late"] }),
      post(3, { acceptanceCriteria: ["After the fact"] }),
      post(4, { acceptanceCriteria: ["Under the agent"] }),
      post(4, { title: "Renamed under the agent" }),
      post(1, { acceptanceCriteria: ["Mine now"], jiraSync: false }),
    ],
  },
  {
    what: "a type that is not there, one whose fields are missing, one that refuses a value, and the criteria moving with a reclassification",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2, { spec: { acceptance_criteria: ["Kept where it was"] } });
      r.item(3, { stepId: S_REVIEW });
    },
    calls: [
      post(1, { type: "epic", title: "Not written" }),
      post(1, { type: "bug" }),
      post(1, { type: "case", spec: { customer: "Acme", severity: "medium" } }),
      post(1, { type: "case", spec: { customer: "Acme" }, acceptanceCriteria: ["It works", "Acme signs off"] }),
      post(2, { type: "case", spec: { customer: "Bolt" } }),
      post(1, { type: "story", acceptanceCriteria: ["It works", "Acme signs off"] }),
      post(3, { spec: { customer: "Not a story's" } }),
    ],
  },
  {
    what: "the base and existing branches: written, sent again, cleared, refused by name, by git, by a run and where nothing works on a branch",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2, { git: { branch: "shop-2-cut", pullRequest: null, baseBranch: null, namedBranch: false, attachedAt: null, reference: null, reviewers: null, stackedOn: null, restacked: false, pushedHead: null } });
      r.item(3, { stepId: S_BUILD });
      r.run(1, 3);
      r.item(4, { stepId: S_READ, git: { branch: null, pullRequest: null, baseBranch: "old", namedBranch: false, attachedAt: null, reference: null, reviewers: null, stackedOn: null, restacked: false, pushedHead: null } });
    },
    calls: [
      post(1, { baseBranch: " main " }),
      post(1, { baseBranch: "main" }),
      post(1, { existingBranch: "feature/checkout" }),
      post(1, { baseBranch: "develop", existingBranch: "feature/checkout" }),
      post(1, { existingBranch: "  " }),
      post(1, { baseBranch: null }),
      post(1, { baseBranch: "has space" }),
      post(2, { baseBranch: "main" }),
      post(2, { existingBranch: "mine" }),
      post(3, { baseBranch: "main" }),
      post(4, { baseBranch: "main" }),
      post(4, { existingBranch: "mine" }),
      post(4, { baseBranch: "" }),
    ],
  },
  {
    what: "the Reference and the reviewers: written, refused, cleared and sent again",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      post(1, { reference: " ABC-1 " }),
      post(1, { reference: "ABC-1" }),
      post(1, { reference: "two words" }),
      post(1, { reference: "" }),
      post(1, { reviewers: ["alice", " bob ", "alice", ""] }),
      post(1, { reviewers: ["alice", "bob"] }),
      post(1, { reviewers: ["carol dee"], title: "Not written" }),
      post(1, { reviewers: [] }),
      post(1, { reviewers: null }),
      post(1, { reviewers: null }),
    ],
  },
  {
    what: "what it waits for: added, gated, changed, removed, a key naming nothing, itself and a loop",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.item(3);
      r.item(4);
      r.dependsOn(4, 1);
    },
    calls: [
      post(1, { addDependsOn: ["SHOP-2"] }),
      post(1, { addDependsOn: [{ item: "SHOP-3", wait: "reached", step: "Build" }], title: "Waits on two" }),
      post(1, { updateDependsOn: [{ item: "SHOP-2", wait: "none" }] }),
      post(1, { removeDependsOn: ["SHOP-2", "SHOP-3"] }),
      post(1, { addDependsOn: ["SHOP-99"] }),
      post(1, { addDependsOn: ["SHOP-1"] }),
      post(1, { addDependsOn: ["SHOP-4"] }),
      post(1, { updateDependsOn: [] }),
    ],
  },
  {
    what: "an item the organisation's record holds: the edit rule of a group's step, and its edges asked of the record",
    arrange: (r) => {
      r.board();
      r.organisation();
      r.item(1, { stepId: S_GROUP });
      r.item(2, { stepId: S_GROUP, assigneeId: ERIN });
      r.item(3, { stepId: S_GROUP, assigneeId: DANA });
      r.queuedClaim(3);
      r.item(4, { stepId: S_GROUP, assigneeId: DANA });
      r.item(5);
      r.item(6);
    },
    replicas: [ITEM(1), ITEM(2), ITEM(3), ITEM(4), ITEM(5)],
    calls: [
      post(1, { title: "Unclaimed" }),
      post(2, { title: "Erin's" }),
      post(3, { title: "Mine, not yet confirmed" }),
      post(4, { title: "Mine, confirmed" }),
      {
        ...post(5, { addDependsOn: ["SHOP-6"] }),
        record: { changeDependencies: [{ ok: true, dependencies: { added: ["SHOP-6"], removed: [], stillWaitsFor: ["SHOP-6"], freed: false } }] },
      },
      { ...post(5, { removeDependsOn: ["SHOP-6"] }), record: { changeDependencies: [{ ok: false, problem: "The record could not be reached." }] } },
      { ...post(5, { updateDependsOn: [{ item: "SHOP-6", wait: "none" }] }), record: { changeDependencies: [{ ok: true, dependencies: null }] } },
      post(5, { addDependsOn: ["SHOP-6"], title: "Both", priority: 3, removeAttachmentIds: [] }),
      post(1, { addDependsOn: ["SHOP-6"] }),
      post(5, { title: "A replica's own text" }),
    ],
  },
  {
    what: "files: added by path, refused without a grant, removed by id, a comment's refused, one not there, and taken back with a refused edit",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.file(1, 1, "old.txt");
      r.file(2, 1, "said.txt", 1);
      r.file(3, 2, "theirs.txt");
    },
    calls: [
      {
        ...post(1, { paths: [`${USER_DATA}/outside/notes.md`], pathsFrom: { kind: "anywhere" }, title: "With notes" }),
        files: { "outside/notes.md": "# Notes\n", [`attachments/${FILE(1)}.bin`]: "hello", [`attachments/${FILE(2)}.bin`]: "hello" },
      },
      post(1, { paths: [`${USER_DATA}/outside/notes.md`] }),
      post(1, { removeAttachmentIds: [FILE(1), FILE(1)] }),
      post(1, { removeAttachmentIds: [FILE(2), FILE(3), "not-a-file"] }),
      post(1, { paths: [`${USER_DATA}/outside/missing.md`], pathsFrom: { kind: "anywhere" } }),
      {
        ...post(1, { paths: [`${USER_DATA}/outside/again.md`], pathsFrom: { kind: "anywhere" }, acceptanceCriteria: [] }),
        files: { "outside/again.md": "again\n" },
      },
      post(1, { paths: [`${USER_DATA}/outside/again.md`], pathsFrom: { kind: "directory", directory: null } }),
    ],
  },
  {
    what: "payloads zod refuses, an item that is gone, and a desktop with no person of its own",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      { payload: { itemId: 5 } },
      post(1, { title: "" }),
      post(1, { priority: -1, reviewers: "alice" }),
      post(1, { addDependsOn: [{ item: "SHOP-2", wait: "later" }] }),
      post(1, { jiraKey: 5 }),
      post(1, { jiraSync: "yes", jiraKey: ["SHOP-1"] }),
      post(1, { title: "", jiraSync: 1 }),
      { payload: { itemId: ITEM_GONE, title: "Gone" } },
      { payload: { itemId: ITEM_GONE, paths: ["/x"], pathsFrom: { kind: "anywhere" } } },
    ],
  },
  {
    what: "no local person",
    arrange: (r) => {
      r.board();
      r.item(1);
      db().run(sql`DELETE FROM people WHERE id = ${LOCAL_PERSON_ID}`);
    },
    calls: [post(1, { title: "Nobody home" })],
  },
];

// ---------------------------------------------------------------------------------------------
// The stand-in record and engine.

interface Asked {
  fn: string;
  args: unknown[];
  returned: unknown;
}

let script: Script = {};
let asked: Asked[] = [];

function ask(fn: string, args: unknown[]): unknown {
  const queue = script[fn];
  const answer = queue !== undefined && queue.length > 0 ? queue.shift() : undefined;
  if (answer === undefined) throw new Error(`the stand-in record was asked ${fn} with no answer scripted`);
  asked.push({ fn, args: JSON.parse(JSON.stringify(args)) as unknown[], returned: JSON.parse(JSON.stringify(answer)) as unknown });
  return answer;
}

const record = {
  changeDependencies: (request: unknown) => Promise.resolve(ask("changeDependencies", [request])),
};

/** Nothing `items:update` does reaches the engine: every method throws, naming itself. */
const unexpected = (fn: string) => (): never => {
  throw new Error(`items:update asked the engine for ${fn}`);
};

const engine = new Proxy({} as EngineHandle, {
  // `registerAllHandlers` reads the lock once, as it registers.
  get: (_target, name) => (name === "itemLock" ? undefined : unexpected(String(name))),
});

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let userData: string;

const db = (): Db => handle.db;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform, record: record as unknown as NonNullable<HandlerResources["record"]> });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(userData);
});

/** `<userData>` made the real directory, everywhere in a payload. */
function placed(value: unknown): unknown {
  if (typeof value === "string") return value.split(USER_DATA).join(userData);
  if (Array.isArray(value)) return value.map(placed);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, placed(item)]));
  return value;
}

/** The real directory made `<userData>` again, everywhere in what was recorded. */
function unplaced(value: unknown): unknown {
  if (typeof value === "string") return value.split(userData).join(USER_DATA);
  if (Array.isArray(value)) return value.map(unplaced);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, unplaced(item)]));
  return value;
}

/** Every file under `<userData>/attachments`, relative to it, in order. */
function attachmentFiles(): string[] {
  const root = join(userData, "attachments");
  const found: string[] = [];
  const walk = (directory: string): void => {
    let entries;
    try {
      entries = readdirSync(directory, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) walk(path);
      else found.push(relative(root, path).split("\\").join("/"));
    }
  };
  walk(root);
  return found.sort();
}

function write(files: NonNullable<Call["files"]>): void {
  for (const [path, text] of Object.entries(files)) {
    const target = join(userData, path);
    mkdirSync(join(target, ".."), { recursive: true });
    writeFileSync(target, text);
  }
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** The ids a case minted renamed in order of first appearance, as `ported.commentsPost.test.ts` does. */
function steadied(recorded: { tables: unknown; calls: Record<string, unknown>[]; after: unknown }): { calls: unknown[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const call of recorded.calls) collect(call.payload);
  for (const text of [...known]) for (const inside of text.match(UUIDS) ?? []) known.add(inside);
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (known.has(value)) return value;
      if (UUID.test(value)) return name(value);
      return value.replace(UUIDS, (inside) => (known.has(inside) ? inside : name(inside)));
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    calls: recorded.calls.map(({ payload, now, files, ...made }) => ({
      ...(payload === undefined ? {} : { payload }),
      now,
      ...(files === undefined ? {} : { files }),
      ...(rename(made) as object),
    })),
    after: rename(recorded.after),
  };
}

function snapshot(database: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, unplaced(database.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))) as unknown[]]));
}

async function recordCase(database: Db, recordedCase: Case): Promise<unknown> {
  database.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) database.run(sql.raw(`DELETE FROM "${table}"`));
  removeScratch(join(userData, "attachments"));
  removeScratch(join(userData, "outside"));
  recordedCase.arrange(rows(database));
  // The rows name the data directory as `<userData>`; the backend reads the real one.
  database.run(sql`UPDATE attachments SET storage_path = replace(storage_path, ${USER_DATA}, ${userData})`);
  database.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(database);
  const replicas = new Set(recordedCase.replicas ?? []);
  const unmark = markReplica(database, (itemId) => itemId !== undefined && replicas.has(itemId));

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const listening = [
    onCommentPosted(database, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(database, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(database, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(database, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(database, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    onItemAttachmentsChanged(database, {
      added: (itemId, attachments) => heard.fired.push({ bus: "itemAttachmentsAdded", itemId, attachments }),
      removed: (attachment) => heard.fired.push({ bus: "itemAttachmentRemoved", attachment }),
    }),
    observeShellEffects(database, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: Record<string, unknown>[] = [];
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      if (call.files !== undefined) write(call.files);
      script = structuredClone(call.record ?? {});
      asked = [];
      kicks.made = 0;
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await dispatchIpc("items:update", call.payload === undefined ? undefined : placed(structuredClone(call.payload)));
        await new Promise((resolve) => setImmediate(resolve));
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now,
        ...(call.files === undefined ? {} : { files: call.files }),
        result: unplaced(JSON.parse(JSON.stringify(result))),
        record: unplaced(asked),
        kicks: kicks.made,
        fired: unplaced(JSON.parse(JSON.stringify(heard.fired))),
        effects: unplaced(JSON.parse(JSON.stringify(heard.effects))),
        pushes: unplaced(JSON.parse(JSON.stringify(heard.pushes))),
        attachmentFiles: attachmentFiles(),
      });
    }
  } finally {
    for (const stop of listening) stop();
    unmark();
  }
  return { what: recordedCase.what, replicas: recordedCase.replicas ?? [], tables, ...steadied({ tables, calls, after: snapshot(database) }) };
}

it("records what items:update answers, writes, stores, pushes and asks of the record, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await recordCase(handle.db, recordedCase));
  holdTo("ported-items-update.json", { channels: CHANNELS, tables: TABLES, cases });
}, 60_000);
