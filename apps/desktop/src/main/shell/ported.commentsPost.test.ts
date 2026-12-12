import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 C3 (rust/W8.md): `comments:post`, recorded for `rust/eo-core/src/core/channels/comments.rs`.
 *
 * A person's comment (`postCommentCommand`, `ipc/domainCommands.ts`): the payload as zod holds
 * it, the files it carries (staged by id, or named by path where an MCP host stamped the grant),
 * the system agent standing in on a trial item, its delivery into the turn that is running
 * (`deliverToLiveRun`, bounded by `STEER_REPLY_WITHIN_MS`), the person's answer to a stop on
 * testing a draft, and the parked run it resumes. The running supervisor is a stand-in answering
 * from each call's script, every question kept as the table the Rust replay answers its own
 * `LiveSupervisor` from; everything else is the real backend, through `registerAllHandlers` and
 * `dispatchIpc`, with the clock stopped at the call's `now`.
 *
 * Paths name the platform's data directory as `<userData>`, in the payloads and in what is
 * recorded, so the replay can stand its own directory in its place. Each call records its answer,
 * the supervisor's table, what it announced on the write buses and as the link's effects, its
 * pushes, and the files under `<userData>/attachments`; each case its rows before and after.
 * apps/shell's `tests/ported/comments_post.rs` replays every case and must arrive at the same.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const S_DONE = id(0x63);
const AGENT = id(0xe1);
const REVIEWER = id(0xe2);
const SYSTEM = id(0xe3);
const TRIAL = id(0x55);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const STAGED = (n: number): string => id(0x7000 + n);
const STOP = id(0x7f00);
const DEVICE = "laptop-1";
const DANA = id(0xa1);

/** Where the platform's data directory stands in payloads and recordings. */
const USER_DATA = "<userData>";

/** Every table `comments:post` reads or writes. */
const TABLES = [
  "app_settings",
  "people",
  "devices",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "items",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "jira_attachment_links",
  "outbox",
  "runs",
  "run_events",
  "trial_stops",
  "trial_rounds",
] as const;

const CHANNELS: IpcChannel[] = ["comments:post"];

/** What the stand-in supervisor answers, per method, in order; a method with no script answers its default. */
type Script = Partial<Record<string, unknown[]>>;

interface Call {
  /** Absent: no payload at all. */
  payload?: unknown;
  now?: number;
  supervisor?: Script;
  /** `setTimeout` faked too and run out, for a steer the backend has not taken in time. */
  timers?: boolean;
  /** Files staged as `attachments:stage` stages them, before the call. */
  stage?: { id: string; name: string; data: string; size?: number }[];
  /** Files written under `<userData>`, before the call. */
  files?: Record<string, string>;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    local(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
    },
    /** The local person's row taken away again, as a database nothing migrated would lack it. */
    nobodyLocal(): void {
      db.run(sql`DELETE FROM people WHERE id = ${LOCAL_PERSON_ID}`);
    },
    device(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${DANA}, 'Dana', 2, 0)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE}, ${DANA}, 'Laptop', 'hash', 2)`);
    },
    agent(agentId: string, name: string, role: string, fields: { archivedAt?: number | null; config?: unknown } = {}): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${agentId}, ${name}, ${role}, 'claude', 'm', 'x', ${JSON.stringify(fields.config ?? {})}, 1, 0, ${fields.archivedAt ?? null})`,
      );
    },
    board(): void {
      this.local();
      db.run(
        sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`,
      );
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      this.agent(AGENT, "Builder", "implementer");
      this.agent(REVIEWER, "Reviewer", "reviewer");
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, current_version_id)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1, ${null})`,
      );
      const step = (stepId: string, position: number, name: string, type: string, terminal: boolean): void => {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, is_terminal)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${type === "agent" ? AGENT : null}, ${terminal ? 1 : 0})`,
        );
      };
      step(S_TODO, 0, "To do", "user", false);
      step(S_BUILD, 1, "Build", "agent", false);
      step(S_DONE, 2, "Done", "user", true);
    },
    item(n: number, fields: { trialAt?: number | null; pipelineId?: string } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, trial_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${`Item ${n}`}, 'Body', ${PROJECT}, '{}', ${fields.pipelineId ?? PIPE}, ${S_BUILD},
                    ${fields.trialAt ?? null}, 20, 20)`,
      );
    },
    run(n: number, itemN: number, status: string, fields: { agentId?: string | null; dryRun?: boolean; startedAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, started_at, synced_seq, updated_at, dry_run)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${fields.agentId === undefined ? AGENT : fields.agentId}, 'implement', ${S_BUILD}, ${status},
                    ${fields.startedAt ?? 40 + n}, -1, 50, ${fields.dryRun === true ? 1 : 0})`,
      );
    },
    /** A comment; `asks` makes it an agent's question to the person (kind `question`, with an open mention of them). */
    comment(n: number, itemN: number, fields: { author?: "agent" | "human" | "engine"; runN?: number; asks?: boolean; parentN?: number } = {}): void {
      const author = fields.author ?? "agent";
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${author}, ${author === "agent" ? AGENT : null}, ${fields.runN === undefined ? null : RUN(fields.runN)},
                    ${fields.parentN === undefined ? null : COMMENT(fields.parentN)}, ${`Comment ${n}`}, ${fields.asks === true ? "question" : "note"}, ${null}, '[]', 0, ${null}, ${30 + n})`,
      );
      if (fields.asks === true) {
        db.run(
          sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${COMMENT(n)}, 'human', ${LOCAL_PERSON_ID}, 'open')`,
        );
      }
    },
    /** An open mention of an agent on a comment. */
    mentionAgent(commentN: number, agentId: string): void {
      db.run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${COMMENT(commentN)}, 'agent', ${agentId}, 'open')`);
    },
    /** A trial of the pipeline, its conversation (item 9), and a stop on it posted as comment 90. */
    trial(answeredWith: string | null = null): void {
      this.agent(SYSTEM, "Assistant", "system", { config: { adminTools: true } });
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, created_at, updated_at)
            VALUES (${ITEM(9)}, 'SHOP-9', ${TYPE}, 'The chat', 'Body', ${PROJECT}, '{}', ${null}, 'assist', 20, 20)`,
      );
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, current_version_id, trial_at, trial_conversation_id, trial_target_pipeline_id)
            VALUES (${TRIAL}, ${PROJECT}, 'Delivery (draft)', ${S_TODO}, 1, 1, ${null}, 5, ${ITEM(9)}, ${PIPE})`,
      );
      this.comment(90, 9, { author: "engine" });
      db.run(
        sql`INSERT INTO trial_stops (id, trial_pipeline_id, guard, comment_id, created_at, choice, answered_at, answered_after_round)
            VALUES (${STOP}, ${TRIAL}, 'rounds', ${COMMENT(90)}, 31, ${answeredWith}, ${answeredWith === null ? null : 32}, ${answeredWith === null ? null : 0})`,
      );
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in supervisor.

interface Asked {
  fn: string;
  args: unknown[];
  /** Absent where the method returns nothing. */
  returned?: unknown;
}

const DEFAULTS: Record<string, unknown> = { steerRun: "steered", resumeItem: null };

const VOID = new Set(["notifyStateChange"]);

let script: Script = {};
let asked: Asked[] = [];

function ask(fn: string, args: unknown[]): unknown {
  const queue = script[fn];
  const answer = queue !== undefined && queue.length > 0 ? queue.shift() : DEFAULTS[fn];
  const entry: Asked = { fn, args: JSON.parse(JSON.stringify(args)) as unknown[] };
  if (!VOID.has(fn)) entry.returned = JSON.parse(JSON.stringify(answer ?? null)) as unknown;
  asked.push(entry);
  return VOID.has(fn) ? undefined : answer;
}

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in supervisor was asked ${fn}`);
};

/** A scripted answer the backend takes `late` milliseconds to give (`{ late, returned }`), or one it throws (`{ throws }`). */
function settle(answer: unknown): Promise<unknown> {
  if (typeof answer === "object" && answer !== null && "late" in answer) {
    const { late, returned } = answer as { late: number; returned: unknown };
    return new Promise((resolve) => setTimeout(() => resolve(returned), late));
  }
  if (typeof answer === "object" && answer !== null && "throws" in answer) {
    return Promise.reject(new Error((answer as { throws: string }).throws));
  }
  return Promise.resolve(answer);
}

const engine: EngineHandle = {
  resumeItem: (...args: unknown[]) => settle(ask("resumeItem", args)).then(() => undefined),
  steerRun: (...args: unknown[]) => settle(ask("steerRun", args)) as ReturnType<EngineHandle["steerRun"]>,
  notifyStateChange: (...args: unknown[]) => void ask("notifyStateChange", args),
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

// ---------------------------------------------------------------------------------------------
// The cases.

const post = (payload: Record<string, unknown>, more: Omit<Call, "payload"> = {}): Call => ({ payload: { itemId: ITEM(1), ...payload }, ...more });

const CASES: Case[] = [
  {
    what: "refused payloads, in zod's words",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      {},
      { payload: null },
      { payload: {} },
      { payload: { itemId: 7, body: 3, pinned: "yes" } },
      post({ attachmentIds: ["a", "b", "c", "d", "e", "f", "g", "h", "i"] }),
      post({ attachmentIds: [1, "b"], mentions: "reviewer" }),
      post({ mentions: ["ok", 2], parentId: 4, delivery: "later" }),
      post({ paths: [""] }),
      post({ paths: ["/a", "/b", "/c", "/d", "/e", "/f", "/g", "/h", "/i"] }),
      post({ paths: "a.txt", pathsFrom: { kind: "nowhere" } }),
      post({ pathsFrom: { kind: "directory" } }),
      post({ pathsFrom: "anywhere" }),
      post({ actingDeviceId: 5, actingAgentId: "x".repeat(101) }),
      post({ actingDeviceId: "d".repeat(101), actingAgentId: 3 }),
      post({ body: "Fine", unknown: true, delivery: "next" }),
    ],
  },
  {
    what: "a comment needs words or a file; a mention nobody answers to; an item that is not there",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      post({ body: "   " }),
      post({ body: "Hello @nobody", mentions: ["nobody", "builder"] }),
      { payload: { itemId: id(0xfff), body: "Into the void" } },
    ],
  },
  {
    what: "plain comments: the scheduler told, mentions resolved from the body and the list, pinned, filed under a parent",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.comment(1, 1);
    },
    calls: [
      post({ body: "  Looks good to me.  " }),
      post({ body: "@builder please look, and @user too", mentions: ["Reviewer", "human"], pinned: true }),
      post({ body: "Under it.", parentId: COMMENT(1) }, { now: NOW + 5 }),
    ],
  },
  {
    what: "a reply resumes the parked run, unless the agent is still owed an answer; a resume that fails says so",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.item(3);
      r.run(1, 1, "awaiting_input");
      r.comment(1, 1, { runN: 1, asks: true });
      r.run(2, 2, "awaiting_input");
      r.comment(2, 2, { runN: 2, asks: true });
      r.comment(3, 2, { runN: 2, asks: true });
      r.run(3, 3, "awaiting_input");
      r.comment(4, 3, { runN: 3, asks: true });
    },
    calls: [
      post({ body: "Yes: empty input gets a 400.", parentId: COMMENT(1) }),
      { payload: { itemId: ITEM(2), body: "One answer.", parentId: COMMENT(2) } },
      { payload: { itemId: ITEM(2), body: "And the other.", parentId: COMMENT(3) }, now: NOW + 1 },
      { payload: { itemId: ITEM(3), body: "Go on.", parentId: COMMENT(4) }, supervisor: { resumeItem: [{ throws: "the item lock is gone" }] } },
    ],
  },
  {
    what: "delivery with nothing running: the next turn, said or not",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.run(1, 1, "succeeded");
      r.run(2, 1, "running", { dryRun: true });
    },
    calls: [post({ body: "For later.", delivery: "next" }), post({ body: "Right now.", delivery: "now" })],
  },
  {
    what: "delivery into the running turn: steered (the agent's mention closed), queued, and each way it can miss",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.item(2);
      r.run(1, 1, "running");
      r.run(2, 2, "running", { agentId: null });
    },
    calls: [
      post({ body: "@builder use a token bucket, and @user see this", delivery: "now" }),
      post({ body: "@builder afterwards, the README.", delivery: "next" }, { supervisor: { steerRun: ["queued"] } }),
      post({ body: "Now?", delivery: "now" }, { supervisor: { steerRun: ["unsupported"] } }),
      post({ body: "Now??", delivery: "now" }, { supervisor: { steerRun: ["no-live-run"] } }),
      post({ body: "Now!", delivery: "now" }, { supervisor: { steerRun: ["turn-over"] } }),
      { payload: { itemId: ITEM(2), body: "To EO's own run.", delivery: "now" }, supervisor: { steerRun: ["turn-over"] } },
    ],
  },
  {
    what: "a steer the backend takes too long over: pending, then landed or missed after the answer",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.run(1, 1, "running");
    },
    calls: [
      post({ body: "@builder slowly, now", delivery: "now" }, { timers: true, supervisor: { steerRun: [{ late: 2000, returned: "steered" }] } }),
      post({ body: "@builder slowly, next", delivery: "next" }, { timers: true, now: NOW + 9, supervisor: { steerRun: [{ late: 1500, returned: "turn-over" }] } }),
    ],
  },
  {
    what: "files staged by id: moved into the store and the staging cleared; a staged id that is not there",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      post(
        { body: "", attachmentIds: [STAGED(1), STAGED(2)] },
        { stage: [{ id: STAGED(1), name: "notes.txt", data: "hello" }, { id: STAGED(2), name: "shot.png", data: "\u0089PNG\r\n\u001a\nxx" }] },
      ),
      post({ body: "Gone", attachmentIds: [STAGED(3)] }),
      post({ body: "Twice", attachmentIds: [STAGED(4), STAGED(4)] }, { stage: [{ id: STAGED(4), name: "a.md", data: "# A" }] }),
      post({ body: "Not an id", attachmentIds: ["not-an-id"] }),
      post({ body: "Altered", attachmentIds: [STAGED(5)] }, { stage: [{ id: STAGED(5), name: "b.csv", data: "a,b", size: 99 }] }),
    ],
  },
  {
    what: "files named by path: only with a grant, every reason at once, and stored all or nothing",
    arrange: (r) => {
      r.board();
      r.item(1);
    },
    calls: [
      post({ body: "From the window", paths: [`${USER_DATA}/outside/report.txt`] }),
      post(
        { body: "Bad paths", paths: ["relative.txt", `${USER_DATA}/outside/missing.txt`, `${USER_DATA}/outside`, `${USER_DATA}/outside/report.txt`, `${USER_DATA}/outside/report.txt`], pathsFrom: { kind: "anywhere" } },
        { files: { "outside/report.txt": "a report" } },
      ),
      post(
        { body: "Too many", attachmentIds: [STAGED(1), STAGED(2), STAGED(3), STAGED(4)], paths: ["/a", "/b", "/c", "/d", "/e"], pathsFrom: { kind: "anywhere" } },
      ),
      post({ body: "With the report", paths: [`${USER_DATA}/outside/report.txt`, `${USER_DATA}/outside/data.json`], pathsFrom: { kind: "anywhere" } }, { files: { "outside/data.json": "{}" } }),
      post({ body: "No turn directory", paths: ["a.txt"], pathsFrom: { kind: "directory", directory: null } }),
      post(
        { body: "From the turn", paths: ["out/result.md", "../outside/report.txt"], pathsFrom: { kind: "directory", directory: `${USER_DATA}/turn` } },
        { files: { "turn/out/result.md": "# Result" } },
      ),
      post({ body: "From the turn, fine", paths: ["out/result.md"], pathsFrom: { kind: "directory", directory: `${USER_DATA}/turn` } }),
      post(
        { body: "Staged and named", attachmentIds: [STAGED(6)], paths: [`${USER_DATA}/outside/report.txt`], pathsFrom: { kind: "anywhere" } },
        { stage: [{ id: STAGED(6), name: "c.log", data: "log" }] },
      ),
    ],
  },
  {
    what: "who wrote it: a signed-in device's person, the operator's key, the system agent standing in on a trial item and off one",
    arrange: (r) => {
      r.board();
      r.device();
      r.item(1);
      r.item(2, { trialAt: 5 });
      r.trial();
    },
    calls: [
      post({ body: "From the laptop", actingDeviceId: DEVICE }),
      post({ body: "From an unknown device", actingDeviceId: "nobody" }),
      post({ body: "From the operator", actingDeviceId: null }),
      { payload: { itemId: ITEM(2), body: "I'll take this one", actingAgentId: SYSTEM } },
      { payload: { itemId: ITEM(2), body: "Answered for you", actingAgentId: SYSTEM, parentId: COMMENT(1) } },
      post({ body: "Off a trial", actingAgentId: SYSTEM }),
      post({ body: "A ghost", actingAgentId: id(0xeee) }),
      { payload: { itemId: ITEM(9), body: "Keep going", actingAgentId: SYSTEM, parentId: COMMENT(90) } },
    ],
  },
  {
    what: "the person answering a stop on testing a draft: kept going, then asked again, and an answer that is none",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.trial();
    },
    calls: [
      { payload: { itemId: ITEM(9), body: "Maybe?", parentId: COMMENT(90) } },
      { payload: { itemId: ITEM(9), body: "Keep going", parentId: COMMENT(90) }, now: NOW + 1 },
      { payload: { itemId: ITEM(9), body: "Publish anyway", parentId: COMMENT(90) }, now: NOW + 2 },
    ],
  },
  {
    what: "the person choosing to publish anyway",
    arrange: (r) => {
      r.board();
      r.trial();
    },
    calls: [{ payload: { itemId: ITEM(9), body: "Publish anyway", parentId: COMMENT(90) } }],
  },
  {
    what: "no local person: a desktop's comment cannot be filed",
    arrange: (r) => {
      r.board();
      r.item(1);
      r.nobodyLocal();
    },
    calls: [post({ body: "Nobody home" })],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let userData: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform });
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

function stage(staged: NonNullable<Call["stage"]>): void {
  const directory = join(userData, "attachments", "staging");
  mkdirSync(directory, { recursive: true });
  for (const file of staged) {
    const data = Buffer.from(file.data, "latin1");
    writeFileSync(join(directory, `${file.id}.bin`), data);
    const mimeType = file.name.endsWith(".png") ? "image/png" : file.name.endsWith(".md") ? "text/markdown" : "text/plain";
    writeFileSync(
      join(directory, `${file.id}.json`),
      JSON.stringify({ id: file.id, name: file.name, mimeType, size: file.size ?? data.byteLength, kind: mimeType.startsWith("image/") ? "image" : "file", stagedAt: 1 }),
    );
  }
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

/** The ids a case minted renamed in order of first appearance, as `ported.coreChannels.test.ts` does. */
function steadied(recorded: { tables: unknown; calls: Record<string, unknown>[]; after: unknown }): { calls: unknown[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const call of recorded.calls) {
    collect(call.payload);
    collect(call.stage);
  }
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
    calls: recorded.calls.map(({ payload, now, stage: staged, files, ...made }) => ({
      ...(payload === undefined ? {} : { payload }),
      now,
      ...(staged === undefined ? {} : { stage: staged }),
      ...(files === undefined ? {} : { files }),
      ...(rename(made) as object),
    })),
    after: rename(recorded.after),
  };
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  removeScratch(join(userData, "attachments"));
  removeScratch(join(userData, "outside"));
  removeScratch(join(userData, "turn"));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const listening = [
    onCommentPosted(db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(db, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(db, new Set(), (effect) => heard.effects.push(effect)),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const calls: Record<string, unknown>[] = [];
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      if (call.stage !== undefined) stage(call.stage);
      if (call.files !== undefined) write(call.files);
      script = structuredClone(call.supervisor ?? {});
      asked = [];
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: call.timers === true ? ["Date", "setTimeout"] : ["Date"], now });
      let result: unknown;
      try {
        const answering = dispatchIpc("comments:post", call.payload === undefined ? undefined : placed(structuredClone(call.payload)));
        if (call.timers === true) {
          // The handler sets its timer once it has asked for the steer, some real ticks into the
          // call: the clock stays where the call stopped it until then, is moved on until the
          // handler has answered, then run out, so what it left going finishes.
          let answered = false;
          void answering.finally(() => (answered = true));
          // Bounded by real time, not by a count of ticks: under load the handler can take more
          // than a thousand turns of the loop to reach the steer, and moving the clock before it
          // has set its timer changes the comment's time (performance.now is not faked).
          const waitedFrom = performance.now();
          while (!answered && !asked.some((entry) => entry.fn === "steerRun") && performance.now() - waitedFrom < 30_000) {
            await new Promise((resolve) => setImmediate(resolve));
          }
          for (let step = 0; !answered && step < 200; step += 1) await vi.advanceTimersByTimeAsync(100);
          await vi.runAllTimersAsync();
        }
        result = await answering;
        // What a reply set going and nobody awaited (a resume that failed) has its say.
        await new Promise((resolve) => setImmediate(resolve));
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now,
        ...(call.stage === undefined ? {} : { stage: call.stage }),
        ...(call.files === undefined ? {} : { files: call.files }),
        result: unplaced(JSON.parse(JSON.stringify(result))),
        supervisor: unplaced(asked),
        fired: unplaced(JSON.parse(JSON.stringify(heard.fired))),
        effects: unplaced(JSON.parse(JSON.stringify(heard.effects))),
        pushes: unplaced(JSON.parse(JSON.stringify(heard.pushes))),
        attachmentFiles: attachmentFiles(),
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  return { what: recordedCase.what, tables, ...steadied({ tables, calls, after: unplaced(snapshot(db)) }) };
}

it("records what comments:post answers, writes, stores, pushes and asks of the supervisor, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  holdTo("ported-comments-post.json", { channels: CHANNELS, tables: TABLES, cases });
});
