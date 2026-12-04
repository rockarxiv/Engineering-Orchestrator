import { LOCAL_PERSON_ID, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { AssistDoors } from "../ipc/assistCommands.js";
import type { ItemWorkDoors } from "../ipc/deleteItemCommand.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { bridgePushChannels, emitPush } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import type { ScenarioDoors } from "../ipc/scenarioCommands.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { AttachmentStorage } from "../attachments/storage.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";
import { discardTrial } from "../trials/discard.js";

/**
 * W7d S13b (rust/W7D.md): the assistant's and a module's scenario chat's channels that stop a
 * turn or remove a chat, recorded channel by channel for `rust/eo-core/src/core/channels`
 * (`conversations.rs`, and `removals.rs`' conversation delete and trial discard).
 *
 * What the core ports is the loop's half: the run stopped, the requests waiting dismissed, EO's
 * notes, the chat and its trials deleted, the scheduler told. The room's half — which chat is on
 * show, archiving and opening one, a send's refusals and its message, the view — stays the
 * backend's, asked over `call pack.assist.*` and `call pack.scenario.*` (`AssistDoors`,
 * `ScenarioDoors`); here a stand-in answers each from the case's script and every question is
 * recorded with its arguments and its answer, as the supervisor's are and as the pack's checkout
 * and Jira doors are (`ItemWorkDoors`, for the trials a removed chat discards). Everything else is
 * the real backend: `registerAllHandlers` on a migrated database, each request through
 * `dispatchIpc` (the contract's zod parse of the payload and of the answer, the envelope in the
 * packaged build's words), the clock stopped at the case's `now`. A stand-in door asked to
 * announce (`view` with `announce`) pushes as the real one does.
 *
 * And `discardTrial` itself (`trials/discard.ts`), which the backend's own handlers ask of the
 * core under `core` (`core.channels.discardTrial`): recorded as the pseudo-channel
 * `discardTrial`, its answer the result unwrapped.
 *
 * apps/shell's `tests/ported/assist_channels.rs` replays every case through the Rust handlers.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const CHAT_TYPE = id(0x72);
const PIPE = id(0x51);
const S_TODO = id(0x61);
const S_BUILD = id(0x62);
const TRIAL = id(0x55);
const TRIAL_STEP = id(0x65);
const OTHER_TRIAL = id(0x56);
const ASSISTANT = id(0xe1);
const BUILDER = id(0xe2);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MODULE = (n: number): string => id(0xa000 + n);
const MISSING = id(0xfff);
const BOARD_PAGE = { route: "/", params: {} };

/** Every table the channels read or write, and every one a delete or a discard touches. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "modules",
  "module_trial_grants",
  "items",
  "item_extensions",
  "transitions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "outbox",
  "runs",
  "run_events",
  "side_calls",
  "item_deps",
  "attachment_removals",
  "jobs",
] as const;

/** The channels this slice ports, and the core method the backend's handlers ask. */
const CHANNELS: IpcChannel[] = ["assist:stop", "assist:clear", "assist:send", "assist:remove", "assist:removeMany", "scenario:clear", "scenario:send"];
const DISCARD = "discardTrial";

/** What a stand-in answers, per function, in order; a function with no script answers its default. */
type Script = Partial<Record<string, unknown[]>>;

interface Call {
  /** A channel, or `discardTrial`. */
  channel: IpcChannel | typeof DISCARD;
  /** Absent: no payload at all. */
  payload?: unknown;
  now?: number;
  /** The rooms' doors (`assist.*`, `scenario.*`) and the pack's (`items.*`), by `kind.method`. */
  pack?: Script;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    /** One project, its board and item types, the person, the System agent and a builder. */
    board(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${CHAT_TYPE}, ${null}, 'eo', 'conversation', 'Conversation', 'Conversations', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${ASSISTANT}, 'System', 'system', 'claude', 'm', 'x', '{}', 1, 0)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${BUILDER}, 'Builder', 'implementer', 'claude', 'm', 'x', '{}', 1, 0)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_TODO}, ${PIPE}, 0, 'To do', 'user', 0)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, is_terminal) VALUES (${S_BUILD}, ${PIPE}, 1, 'Build', 'agent', ${BUILDER}, 0)`);
      this.setting("ui.activeProjectId", PROJECT);
    },
    /** An assistant chat (`step` "assist") or a module's scenario thread ("scenario"); a story with `step` null. */
    chat(n: number, fields: { step?: string | null; archivedAt?: number | null; pipelineId?: string | null; parentId?: string | null; trialAt?: number | null } = {}): void {
      const step = fields.step === undefined ? "assist" : fields.step;
      db.run(
        sql`INSERT INTO items (id, key, type_id, parent_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, trial_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`ASK-${n}`}, ${step === null || fields.pipelineId !== undefined ? TYPE : CHAT_TYPE}, ${fields.parentId ?? null}, ${`Item ${n}`}, ${null}, ${PROJECT}, '{}',
                    ${fields.pipelineId === undefined ? (step === null ? null : "discussions") : fields.pipelineId}, ${step}, ${fields.archivedAt ?? null}, ${fields.trialAt ?? null}, 20, 20)`,
      );
    },
    /** A run on an item: `initiation` the comment that started it. */
    run(n: number, itemN: number, status: string, initiation: number | null = null, agentId = ASSISTANT): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, started_at, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${agentId}, 'assist', ${null}, ${status}, ${initiation === null ? null : COMMENT(initiation)}, 40, -1, 50)`,
      );
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(n)}, 1, 41, 'text', '{"text":"Working."}')`);
    },
    /** A comment by `who` (`human`, `agent` or `engine`), under a run where given. */
    comment(n: number, itemN: number, who: "human" | "agent" | "engine", runN: number | null = null): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${who}, ${who === "agent" ? ASSISTANT : who === "human" ? LOCAL_PERSON_ID : null},
                    ${runN === null ? null : RUN(runN)}, ${null}, ${`Comment ${n}`}, 'note', ${null}, '[]', 0, ${null}, ${30 + n})`,
      );
    },
    /** A request on a comment: of an agent (the assistant unless named) or of a person, open unless said. */
    mention(commentN: number, target: "agent" | "human" = "agent", status = "open", agentId = ASSISTANT): void {
      db.run(
        sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status)
            VALUES (${COMMENT(commentN)}, ${target}, ${target === "agent" ? agentId : LOCAL_PERSON_ID}, ${status})`,
      );
    },
    /** A file on a comment of the item (managed, not on disk), and one on the item EO does not manage. */
    files(itemN: number, commentN: number): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${id(0x7100 + itemN)}, ${ITEM(itemN)}, ${COMMENT(commentN)}, ${`/nonexistent/eo-ported/${itemN}-a.png`}, 'a.png', 'image/png', 3, 1, 45)`,
      );
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${id(0x7200 + itemN)}, ${ITEM(itemN)}, ${null}, ${`/nonexistent/eo-ported/${itemN}-b.txt`}, 'b.txt', 'text/plain', 3, 0, 46)`,
      );
    },
    /** A trial pipeline made from chat `chatN`, with one step, a route and a version. */
    trial(pipelineId: string, chatN: number, at: number): void {
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at, trial_at, trial_conversation_id, trial_target_pipeline_id, current_version_id)
            VALUES (${pipelineId}, ${PROJECT}, 'Hotfix', ${null}, 1, 1, ${at}, ${ITEM(chatN)}, ${PIPE}, ${null})`,
      );
      const step = pipelineId === TRIAL ? TRIAL_STEP : id(0x66);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${step}, ${pipelineId}, 0, 'Fix', 'user', 0)`);
      db.run(
        sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
            VALUES (${id(0x3000 + at)}, ${pipelineId}, ${step}, 'done', 'Done', 'success', ${step}, 0)`,
      );
      db.run(
        sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
            VALUES (${id(0x5000 + at)}, ${pipelineId}, 1, '[]', '[]', ${step}, 1, '[]')`,
      );
      db.run(sql`UPDATE pipelines SET entry_step_id = ${step}, current_version_id = ${id(0x5000 + at)} WHERE id = ${pipelineId}`);
    },
    /** A test item on a trial, at its step. */
    testItem(n: number, pipelineId: string, fields: { archivedAt?: number | null; parentId?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, parent_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, trial_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${fields.parentId ?? null}, ${`Test ${n}`}, 'Body', ${PROJECT}, '{}',
                    ${pipelineId}, ${pipelineId === TRIAL ? TRIAL_STEP : id(0x66)}, ${fields.archivedAt ?? null}, 5, 20, 20)`,
      );
    },
    /** A module, a draft copy of another where `forkedFrom` is given, granted to trials. */
    module(n: number, forkedFrom: number | null, grantedTo: string[], fields: { archivedAt?: number | null; liveStep?: boolean } = {}): void {
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, created_at, updated_at, archived_at, forked_from_module_id)
            VALUES (${MODULE(n)}, ${`module-${n}`}, ${`Module ${n}`}, 'Does a thing.', 'export default 1', '{}', 1, 1, ${fields.archivedAt ?? null},
                    ${forkedFrom === null ? null : MODULE(forkedFrom)})`,
      );
      grantedTo.forEach((pipelineId, index) => {
        db.run(
          sql`INSERT INTO module_trial_grants (id, module_id, trial_pipeline_id, granted_by, granted_at, needs)
              VALUES (${id(0xb000 + n * 16 + index)}, ${MODULE(n)}, ${pipelineId}, ${LOCAL_PERSON_ID}, 2, '{}')`,
        );
      });
      if (fields.liveStep === true) {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal)
              VALUES (${id(0x6a + n)}, ${PIPE}, 5, 'Check', 'module', ${MODULE(n)}, 0)`,
        );
      }
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-ins.

interface Asked {
  fn: string;
  args: unknown[];
  /** Absent where the function returns nothing. */
  returned?: unknown;
}

let asked: Asked[] = [];
let packScript: Script = {};
let packAsked: Asked[] = [];

function ask(fn: string, args: unknown[]): unknown {
  const entry: Asked = { fn, args: JSON.parse(JSON.stringify(args)) as unknown[] };
  asked.push(entry);
  return undefined;
}

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in supervisor was asked ${fn}`);
};

/** No `discardTrial`: this process's own discard, which is what is recorded. */
const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  cancelRun: (...args: unknown[]) => void ask("cancelRun", args),
  steerRun: unexpected("steerRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  notifyStateChange: (...args: unknown[]) => void ask("notifyStateChange", args),
  itemLock: {
    isHeld: unexpected("itemLock.isHeld"),
    tryClaim: unexpected("itemLock.tryClaim"),
    release: unexpected("itemLock.release"),
  } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
};

/** A view the contract accepts, as a door answers one. */
function view(conversationId: string): unknown {
  return {
    id: conversationId,
    key: "ASK-1",
    startedAt: 20,
    closedAt: null,
    messages: [],
    thinking: false,
    thinkingSince: null,
    liveOutput: "",
    liveActivity: [],
    liveTurn: null,
    activeRunId: null,
    earlier: 0,
    settings: {
      agentId: ASSISTANT,
      agentName: "System",
      provider: "claude",
      model: null,
      defaultModel: null,
      reasoningEffort: null,
      defaultReasoningEffort: null,
      reasoningEfforts: ["low", "medium", "high", "xhigh", "max"],
      showReasoning: true,
      suggestReplies: true,
      configurable: true,
    },
    deltaSeq: 0,
  };
}

const PACK_DEFAULTS: Record<string, (args: Record<string, unknown>) => unknown> = {
  "assist.view": ({ conversationId }) => view(String(conversationId)),
  "assist.freshView": () => view(id(0xc0)),
  "assist.agentId": () => ASSISTANT,
  "assist.shownId": () => null,
  "assist.sendPost": () => ({ delivery: null }),
  "scenario.view": ({ conversationId }) => view(String(conversationId)),
  "scenario.sendPost": () => null,
  "items.heldWorktrees": () => [],
  "items.removeWorktree": () => ({ removed: true }),
  "items.releaseReferenceCheckouts": () => null,
};

/** One door's question: answered from the script, or its default; `{ $throw }` throws, recorded as `{ $threw }`. */
function askPack(fn: string, args: Record<string, unknown>): unknown {
  const queue = packScript[fn];
  const scripted = queue !== undefined && queue.length > 0 ? queue.shift() : undefined;
  const answer = scripted !== undefined ? scripted : PACK_DEFAULTS[fn]?.(args);
  if (answer === undefined) throw new Error(`no answer scripted for ${fn}`);
  const threw = typeof answer === "object" && answer !== null && "$throw" in answer ? String((answer as { $throw: unknown }).$throw) : null;
  packAsked.push({
    fn,
    args: [JSON.parse(JSON.stringify(args)) as unknown],
    returned: threw === null ? (JSON.parse(JSON.stringify(answer)) as unknown) : { $threw: threw },
  });
  if (threw !== null) throw new Error(threw);
  return answer;
}

const assistDoors: AssistDoors = {
  view: (conversationId, announce) => {
    const answer = askPack("assist.view", announce === undefined ? { conversationId } : { conversationId, announce });
    if (announce !== undefined) emitPush("items:changed", announce.itemId === undefined ? {} : { itemId: announce.itemId });
    return answer as never;
  },
  clearRoom: () => askPack("assist.clearRoom", {}) as never,
  sendPrepare: (input) =>
    Promise.resolve(askPack("assist.sendPrepare", { page: input.page, conversationId: input.conversationId, body: input.body, attachmentIds: input.attachmentIds }) as never),
  sendPost: (input) => Promise.resolve(askPack("assist.sendPost", { ...input }) as never),
  agentId: () => askPack("assist.agentId", {}) as never,
  shownId: () => askPack("assist.shownId", {}) as never,
  freshView: () => askPack("assist.freshView", {}) as never,
};

const scenarioDoors: ScenarioDoors = {
  view: (conversationId) => askPack("scenario.view", { conversationId }) as never,
  clearRoom: (moduleId) => askPack("scenario.clearRoom", { moduleId }) as never,
  sendPrepare: (input) => askPack("scenario.sendPrepare", { ...input }) as never,
  sendPost: (input) => Promise.resolve(askPack("scenario.sendPost", { ...input }) as never),
};

const itemWorkDoors: ItemWorkDoors = {
  heldWorktrees: (doomed) => Promise.resolve(askPack("items.heldWorktrees", { doomed: doomed.map((item) => ({ key: item.key, workspaceId: item.workspaceId })) }) as never),
  removeWorktree: (entry, force) => Promise.resolve(askPack("items.removeWorktree", { entry, force }) as never),
  releaseReferenceCheckouts: (item) => {
    askPack("items.releaseReferenceCheckouts", { item: { id: item.id, key: item.key } });
    return Promise.resolve();
  },
  deleteJiraIssue: () => Promise.reject(new Error("the stand-in was asked to delete a Jira issue")),
  deleteJiraComment: () => Promise.reject(new Error("the stand-in was asked to delete a Jira comment")),
};

// ---------------------------------------------------------------------------------------------
// The cases.

const prepared = (conversationN: number, commentN = 0x99) => ({ conversationId: ITEM(conversationN), commentId: COMMENT(commentN), agentId: ASSISTANT });
const HELD = { key: "SHOP-31", path: "/work/SHOP-31", config: { repoPath: "/repo", baseBranch: "main" }, uncommittedChanges: 3 };

const CASES: Case[] = [
  {
    what: "assist:stop: refused payloads, a missing chat, a story, a closed chat, and nothing running",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2, { step: null });
      r.chat(3, { archivedAt: 9 });
      r.chat(4, { step: "scenario" });
      r.run(1, 2, "running", null, BUILDER);
      r.run(2, 1, "succeeded");
    },
    calls: [
      { channel: "assist:stop" },
      { channel: "assist:stop", payload: null },
      { channel: "assist:stop", payload: { conversationId: 4 } },
      { channel: "assist:stop", payload: { conversationId: MISSING } },
      { channel: "assist:stop", payload: { conversationId: ITEM(2) } },
      { channel: "assist:stop", payload: { conversationId: ITEM(3) } },
      { channel: "assist:stop", payload: { conversationId: ITEM(4) } },
      { channel: "assist:stop", payload: { conversationId: ITEM(1), extra: true } },
    ],
  },
  {
    what: "assist:stop: a turn that has already answered is not stopped",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.comment(1, 1, "human");
      r.mention(1, "agent", "addressed");
      r.run(1, 1, "running", 1);
      r.comment(2, 1, "agent", 1);
    },
    calls: [{ channel: "assist:stop", payload: { conversationId: ITEM(1) } }],
  },
  {
    what: "assist:stop: the turn stopped, the request that started it and two waiting after it dismissed",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.comment(1, 1, "human");
      r.mention(1);
      r.run(1, 1, "running", 1);
      r.comment(2, 1, "human");
      r.mention(2);
      r.comment(3, 1, "human");
      r.mention(3);
      r.mention(3, "human");
      r.comment(4, 1, "human");
      r.mention(4, "human");
      r.comment(5, 1, "human");
      r.mention(5, "agent", "open", BUILDER);
      r.comment(6, 1, "agent");
      r.mention(6);
      r.comment(7, 1, "human");
      r.mention(7, "agent", "dismissed");
    },
    calls: [{ channel: "assist:stop", payload: { conversationId: ITEM(1) } }],
  },
  {
    what: "assist:stop: one message waiting, a queued turn with no request behind it, and no assistant to ask about",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2);
      r.run(1, 1, "queued");
      r.comment(1, 1, "human");
      r.mention(1);
      r.comment(2, 2, "human");
      r.mention(2);
      r.run(2, 2, "running", 9);
    },
    calls: [
      { channel: "assist:stop", payload: { conversationId: ITEM(1) } },
      { channel: "assist:stop", payload: { conversationId: ITEM(2) }, pack: { "assist.agentId": [null] } },
    ],
  },
  {
    what: "assist:stop: the view could not be read",
    arrange: (r) => {
      r.board();
      r.chat(1);
    },
    calls: [{ channel: "assist:stop", payload: { conversationId: ITEM(1) }, pack: { "assist.view": [{ $throw: "conversation gone" }] } }],
  },
  {
    what: "assist:clear: a payload, an empty chat cleared by doing nothing, and a room that could not be cleared",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.run(1, 2, "running", null, BUILDER);
    },
    calls: [
      { channel: "assist:clear", payload: {} },
      { channel: "assist:clear", pack: { "assist.clearRoom": [{ conversationId: ITEM(1), expiredId: null }] } },
      { channel: "assist:clear", pack: { "assist.clearRoom": [{ $throw: "no project" }] } },
    ],
  },
  {
    what: "assist:clear: the turn running in the chat put away stopped, and a message waiting with it",
    arrange: (r) => {
      r.board();
      r.chat(1, { archivedAt: NOW });
      r.chat(2);
      r.chat(3);
      r.comment(1, 1, "human");
      r.mention(1);
      r.run(1, 1, "running", 1);
      r.comment(2, 1, "human");
      r.mention(2, "agent", "open", BUILDER);
      r.comment(3, 1, "human");
      r.mention(3, "human");
      r.comment(4, 3, "human");
      r.mention(4);
      r.run(2, 3, "running", 4);
    },
    calls: [{ channel: "assist:clear", pack: { "assist.clearRoom": [{ conversationId: ITEM(2), expiredId: ITEM(1) }] } }],
  },
  {
    what: "assist:clear: no turn started yet in the chat put away, and one with nothing waiting",
    arrange: (r) => {
      r.board();
      r.chat(1, { archivedAt: NOW });
      r.chat(2);
      r.chat(3, { archivedAt: NOW });
      r.comment(1, 1, "human");
      r.mention(1);
      r.comment(2, 1, "human");
      r.mention(2);
      r.comment(3, 3, "human");
      r.mention(3, "agent", "addressed");
      r.run(1, 3, "succeeded", 3);
    },
    calls: [
      { channel: "assist:clear", pack: { "assist.clearRoom": [{ conversationId: ITEM(2), expiredId: ITEM(1) }] } },
      { channel: "assist:clear", pack: { "assist.clearRoom": [{ conversationId: ITEM(2), expiredId: ITEM(3) }] } },
    ],
  },
  {
    what: "assist:send: refused payloads, in zod's words and order",
    arrange: (r) => r.board(),
    calls: [
      { channel: "assist:send" },
      { channel: "assist:send", payload: {} },
      { channel: "assist:send", payload: { page: "x", conversationId: null } },
      { channel: "assist:send", payload: { page: null, conversationId: 3, body: 1, attachmentIds: "a", interrupt: "y" } },
      {
        channel: "assist:send",
        payload: { page: { route: "", params: { "": "x", k: "", n: 4 } }, conversationId: undefined, body: null, attachmentIds: [1, "a"], interrupt: null },
      },
      { channel: "assist:send", payload: { page: { route: "x".repeat(201), params: { ["k".repeat(65)]: "v" } }, conversationId: null } },
      { channel: "assist:send", payload: { page: { route: 3, params: [] }, conversationId: null, attachmentIds: ["a", "a", "a", "a", "a", "a", "a", "a", 1] } },
      { channel: "assist:send", payload: { page: { route: "/x", params: { k: "v".repeat(201) } }, conversationId: null } },
      { channel: "assist:send", payload: { page: { route: "/x", params: null }, conversationId: null } },
    ],
  },
  {
    what: "assist:send: refused by the room, and a send with nothing running",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.run(1, 2, "running", null, BUILDER);
    },
    calls: [
      { channel: "assist:send", payload: { page: BOARD_PAGE, conversationId: MISSING, body: "Hello" }, pack: { "assist.sendPrepare": [{ $throw: "That conversation does not exist." }] } },
      {
        channel: "assist:send",
        payload: { page: { route: "/pipelines/:pipelineId", params: { pipelineId: PIPE }, extra: 1 }, conversationId: null, body: "  What is next?  ", extra: 2 },
        pack: { "assist.sendPrepare": [prepared(1)] },
      },
      {
        channel: "assist:send",
        payload: { page: BOARD_PAGE, conversationId: ITEM(1), body: "", attachmentIds: ["file-1", "file-2"] },
        pack: { "assist.sendPrepare": [prepared(1, 0x98)], "assist.sendPost": [{ $throw: "Attachment storage is unavailable." }] },
      },
    ],
  },
  {
    what: "assist:send: into the running turn, and interrupting it",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.comment(1, 1, "human");
      r.mention(1);
      r.comment(2, 1, "human");
      r.mention(2);
      r.run(1, 1, "running", 1);
      r.chat(2);
      r.run(2, 2, "queued");
    },
    calls: [
      {
        channel: "assist:send",
        payload: { page: BOARD_PAGE, conversationId: ITEM(1), body: "Only the first, please." },
        pack: { "assist.sendPrepare": [prepared(1)], "assist.sendPost": [{ delivery: { requested: "now", outcome: "now", note: null } }] },
      },
      {
        channel: "assist:send",
        payload: { page: BOARD_PAGE, conversationId: ITEM(1), body: "Stop, do this instead.", interrupt: true },
        pack: { "assist.sendPrepare": [prepared(1, 0x97)] },
      },
      {
        channel: "assist:send",
        payload: { page: BOARD_PAGE, conversationId: ITEM(2), body: "And this.", interrupt: true, attachmentIds: [] },
        pack: { "assist.sendPrepare": [prepared(2, 0x96)] },
      },
    ],
  },
  {
    what: "assist:remove: refused payloads, a story, a missing id, and a chat not on show",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2, { step: null });
      r.chat(3, { step: "scenario" });
      r.comment(1, 1, "human");
      r.mention(1);
      r.files(1, 1);
      r.run(1, 1, "running", 1);
      r.comment(2, 1, "agent", 1);
      r.run(2, 1, "cancelled", 1);
      r.comment(3, 2, "agent", 2);
      r.run(3, 2, "running", null, BUILDER);
    },
    calls: [
      { channel: "assist:remove" },
      { channel: "assist:remove", payload: { conversationId: null } },
      { channel: "assist:remove", payload: { conversationId: ITEM(2) } },
      { channel: "assist:remove", payload: { conversationId: MISSING } },
      { channel: "assist:remove", payload: { conversationId: ITEM(3) } },
      { channel: "assist:remove", payload: { conversationId: ITEM(1) }, pack: { "assist.shownId": [ITEM(9)] } },
    ],
  },
  {
    what: "assist:remove: the chat on show, put away, with the trials it was testing drafts on",
    arrange: (r) => {
      r.board();
      r.chat(1, { archivedAt: 9 });
      r.comment(1, 1, "human");
      r.trial(TRIAL, 1, 7);
      r.trial(OTHER_TRIAL, 1, 6);
      r.testItem(31, TRIAL);
      r.testItem(32, TRIAL, { parentId: ITEM(31) });
      r.testItem(33, TRIAL, { archivedAt: 8 });
      r.testItem(34, OTHER_TRIAL);
      r.run(1, 32, "running", null, BUILDER);
      r.run(2, 31, "succeeded", null, BUILDER);
      r.comment(2, 32, "agent", 1);
      r.files(32, 2);
      r.module(1, null, []);
      r.module(2, 1, [TRIAL]);
      r.module(3, 1, [TRIAL, OTHER_TRIAL]);
      r.module(4, null, [TRIAL]);
      r.module(5, 1, [OTHER_TRIAL], { liveStep: true });
    },
    calls: [
      {
        channel: "assist:remove",
        payload: { conversationId: ITEM(1) },
        now: NOW + 7,
        pack: {
          "assist.shownId": [ITEM(1)],
          "items.heldWorktrees": [[HELD], []],
          "items.removeWorktree": [{ removed: false, reason: "The checkout is in use." }],
        },
      },
    ],
  },
  {
    what: "assist:removeMany: refused payloads, a repeated id, one refused and the chat on show removed",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2);
      r.chat(3, { step: null });
      r.comment(1, 2, "human");
      r.mention(1);
      r.run(1, 2, "running", 1);
    },
    calls: [
      { channel: "assist:removeMany", payload: { conversationIds: [] } },
      { channel: "assist:removeMany", payload: { conversationIds: [1, "a", null] } },
      { channel: "assist:removeMany", payload: { conversationIds: "a" } },
      { channel: "assist:removeMany", payload: {} },
      {
        channel: "assist:removeMany",
        payload: { conversationIds: [ITEM(2), ITEM(3), ITEM(2), MISSING, ITEM(1)] },
        pack: { "assist.shownId": [ITEM(1)] },
      },
      { channel: "assist:removeMany", payload: { conversationIds: [ITEM(3)] }, pack: { "assist.shownId": [ITEM(3)] } },
    ],
  },
  {
    what: "scenario:clear: refused payloads, a module the room refuses, an empty thread, and a turn stopped",
    arrange: (r) => {
      r.board();
      r.chat(1, { step: "scenario", archivedAt: NOW });
      r.chat(2, { step: "scenario" });
      r.comment(1, 1, "human");
      r.mention(1);
      r.run(1, 1, "running", 1);
      r.comment(2, 1, "human");
      r.mention(2);
      r.run(2, 2, "running", null);
    },
    calls: [
      { channel: "scenario:clear" },
      { channel: "scenario:clear", payload: { moduleId: 7 } },
      { channel: "scenario:clear", payload: { moduleId: "gone" }, pack: { "scenario.clearRoom": [{ $throw: "That module does not exist." }] } },
      { channel: "scenario:clear", payload: { moduleId: MODULE(1) }, pack: { "scenario.clearRoom": [{ conversationId: ITEM(2), archivedId: null }] } },
      { channel: "scenario:clear", payload: { moduleId: MODULE(1) }, pack: { "scenario.clearRoom": [{ conversationId: ITEM(2), archivedId: ITEM(3) }] } },
      { channel: "scenario:clear", payload: { moduleId: MODULE(1), extra: 1 }, pack: { "scenario.clearRoom": [{ conversationId: ITEM(2), archivedId: ITEM(1) }] } },
    ],
  },
  {
    what: "scenario:send: refused payloads, refused by the room, a plain send, and one interrupting the turn",
    arrange: (r) => {
      r.board();
      r.chat(1, { step: "scenario" });
      r.comment(1, 1, "human");
      r.mention(1);
      r.run(1, 1, "running", 1);
    },
    calls: [
      { channel: "scenario:send", payload: { conversationId: null } },
      { channel: "scenario:send", payload: { moduleId: 1, conversationId: "x", attachmentIds: "x", body: 2, interrupt: 0 } },
      { channel: "scenario:send", payload: { moduleId: MODULE(1), conversationId: null, attachmentIds: ["a", "b", "c", "d", "e", "f", "g", "h", "i"] } },
      {
        channel: "scenario:send",
        payload: { moduleId: MODULE(1), conversationId: ITEM(1), body: "Hello" },
        pack: { "scenario.sendPrepare": [{ $throw: "That conversation is about another module." }] },
      },
      {
        channel: "scenario:send",
        payload: { moduleId: MODULE(1), conversationId: ITEM(1), body: " Add a case. " },
        pack: { "scenario.sendPrepare": [{ conversationId: ITEM(1), agentId: ASSISTANT }] },
      },
      {
        channel: "scenario:send",
        payload: { moduleId: MODULE(1), conversationId: null, body: "", attachmentIds: ["f1"], interrupt: true },
        pack: { "scenario.sendPrepare": [{ conversationId: ITEM(1), agentId: ASSISTANT }] },
      },
    ],
  },
  {
    what: "discardTrial: not a trial, and a trial with its items, grants and draft copies",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.trial(TRIAL, 1, 7);
      r.trial(OTHER_TRIAL, 1, 6);
      r.testItem(31, TRIAL);
      r.testItem(32, TRIAL, { parentId: ITEM(31) });
      r.testItem(33, TRIAL, { archivedAt: 8 });
      r.testItem(34, OTHER_TRIAL);
      r.run(1, 32, "queued", null, BUILDER);
      r.run(2, 33, "running", null, BUILDER);
      r.files(33, 1);
      r.comment(1, 33, "agent", 2);
      r.module(1, null, []);
      r.module(2, 1, [TRIAL]);
      r.module(3, 1, [TRIAL, OTHER_TRIAL]);
      r.module(4, null, [TRIAL]);
      r.module(5, 1, [TRIAL], { liveStep: true });
      r.module(6, 1, [TRIAL], { archivedAt: 3 });
    },
    calls: [
      { channel: DISCARD, payload: { trialPipelineId: PIPE } },
      { channel: DISCARD, payload: { trialPipelineId: MISSING } },
      {
        channel: DISCARD,
        payload: { trialPipelineId: TRIAL },
        now: NOW + 3,
        pack: { "items.heldWorktrees": [[HELD, { ...HELD, key: "SHOP-32", path: "/work/SHOP-32", uncommittedChanges: 0 }]] },
      },
      { channel: DISCARD, payload: { trialPipelineId: OTHER_TRIAL } },
    ],
  },
];

// ---------------------------------------------------------------------------------------------
// Recording.

let handle: DbHandle;
let scratch: string;

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const platform = fakePlatform();
  scratch = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(handle.db, engine, { platform, itemWorkDoors, assistDoors, scenarioDoors });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
});

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/**
 * The ids a case minted (`uuidv7()`: comment ids, inside strings too) renamed in order of first
 * appearance, so the recording is the same on every run; what the rows or the payloads held is
 * kept. The replay renames both sides alike.
 */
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
    collect(call.pack);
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
    calls: recorded.calls.map(({ channel, payload, now, ...made }) => ({ channel, ...(payload === undefined ? {} : { payload }), now, ...(rename(made) as object) })),
    after: rename(recorded.after),
  };
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function answer(db: Db, call: Call): Promise<unknown> {
  const payload = call.payload === undefined ? undefined : structuredClone(call.payload);
  if (call.channel !== DISCARD) return dispatchIpc(call.channel, payload);
  const storage = new AttachmentStorage(scratch);
  try {
    return await discardTrial(db, engine, storage, payload as { trialPipelineId: string }, undefined, itemWorkDoors);
  } catch (error) {
    return { threw: error instanceof Error ? error.message : String(error) };
  }
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db));
  // Enforced while the channels write, as `openDb` has it.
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
      asked = [];
      packScript = structuredClone(call.pack ?? {});
      packAsked = [];
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let result: unknown;
      try {
        result = await answer(db, call);
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        channel: call.channel,
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now,
        result: JSON.parse(JSON.stringify(result)) as unknown,
        supervisor: asked,
        pack: packAsked,
        fired: JSON.parse(JSON.stringify(heard.fired)) as unknown,
        effects: JSON.parse(JSON.stringify(heard.effects)) as unknown,
        pushes: JSON.parse(JSON.stringify(heard.pushes)) as unknown,
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  return { what: recordedCase.what, tables, ...steadied({ tables, calls, after: snapshot(db) }) };
}

it("records what the assistant's and the scenario chat's core channels answer, write, push and ask, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.channel)));
  if ([...called].sort().join() !== [...CHANNELS, DISCARD].sort().join()) throw new Error("every channel this slice ports must be recorded, and only those");
  holdTo("ported-assist-channels.json", { channels: CHANNELS, tables: TABLES, cases });
});
