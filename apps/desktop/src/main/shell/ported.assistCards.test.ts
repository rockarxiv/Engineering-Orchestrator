import { LOCAL_PERSON_ID, type IpcChannel, type IpcResult } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { applyAssistCardCommand, readAssistCardCommand, type AssistCardDoors } from "../ipc/assistCommands.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { handleIpcRequest } from "../ipc/handleRequest.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 LD-1 (rust/W8.md): the assistant's cards, `assist:card` and `assist:applyCard`, recorded for
 * `rust/eo-core/src/core/channels/assist_cards.rs`.
 *
 * Every card kind is read and pressed. A card is carried out through the channel the editor, the
 * Jobs screen or the Agent tools screen calls (`AssistCardDoors.dispatch`), and its document read
 * from the attachment store (`readAttachment`): those two doors are the recording's own, so what
 * a card dispatches, with what, and what it was answered is recorded beside what the card made
 * of it. An answer is scripted per case, or `"real"`: the channel itself, through `dispatchIpc`,
 * inside a savepoint rolled back once it has answered, so the rows after are the card's alone.
 * The pushes a dispatched channel makes are recorded on its dispatch, not on the press.
 *
 * The handlers are the real ones, through `handleIpcRequest` (the payload's parse, the answer's
 * parse and the envelope) with the packaged build's error words, the clock stopped at `NOW`. Only
 * the supervisor is a stand-in, asked nothing but `notifyStateChange`.
 *
 * apps/shell's `tests/ported/assist_cards.rs` replays every case through the Rust.
 */

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const TYPE = id(0x71);
const CHAT_TYPE = id(0x72);
const TASK_TYPE = id(0x73);
const PIPE = id(0x51);
const OTHER_PIPE = id(0x52);
const S_TODO = id(0x61);
const S_DONE = id(0x62);
const WORKSPACE = id(0xa2);
const ASSISTANT = id(0xe1);
const BUILDER = id(0xe2);
const TOOL = id(0xc1);
const JOB = id(0xb1);
const HOOK_JOB = id(0xb2);
const FILE_HERE = id(0xd1);
const FILE_ELSEWHERE = id(0xd2);
const FILE_GONE = id(0xd3);
const MISSING = id(0xfff);

/** Every table the cards read or write. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "workspaces",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "modules",
  "module_versions",
  "key_counters",
  "items",
  "transitions",
  "comments",
  "comment_mentions",
  "runs",
  "attachments",
  "jobs",
  "cli_tools",
  "agent_cli_tools",
] as const;

const CHANNELS: IpcChannel[] = ["assist:card", "assist:applyCard"];

/** A scripted answer, or the channel itself. */
type Scripted = IpcResult<unknown> | "real";

interface Call {
  channel: "assist:card" | "assist:applyCard";
  /** Absent: no payload at all. */
  payload?: unknown;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void | Promise<void>;
  /** What each channel a card dispatches answers, in order. */
  answers?: Partial<Record<IpcChannel, Scripted[]>>;
  /** What the attachment store holds, by path; `null` for a file that cannot be read. */
  files?: () => Record<string, string | null>;
  calls: (ids: Ids) => Call[];
}

interface Ids {
  item: (n: number) => string;
  comment: (n: number) => string;
  run: (n: number) => string;
}

function idsOf(base: number): Ids {
  return {
    item: (n) => id(0x10000 + base * 0x100 + n),
    comment: (n) => id(0x20000 + base * 0x100 + n),
    run: (n) => id(0x40000 + base * 0x100 + n),
  };
}

const ok = (data: unknown): IpcResult<unknown> => ({ ok: true, data });
const no = (message: string): IpcResult<unknown> => ({ ok: false, error: { message } });

/** A job as the Jobs screen's channels answer one. */
const jobSummary = (jobId: string, name: string) => ({
  id: jobId,
  projectId: PROJECT,
  name,
  trigger: { kind: "manual" },
  pipelineId: PIPE,
  template: { type: "story", title: "Check the shop", body: null },
  ownerId: LOCAL_PERSON_ID,
  pausedAt: null,
  pausedReason: null,
  budgetPerOccurrenceCents: null,
  maxItemsPerHour: null,
  runsOn: "device",
  workspaceId: null,
  deletedAt: null,
  createdAt: NOW,
  updatedAt: NOW,
  nextRunAt: null,
  lastRunAt: null,
  lastStatus: null,
  watch: null,
  workspaceName: null,
});

const typeView = (typeId: string, label: string, plural: string, slug: string) => ({
  id: typeId,
  projectId: PROJECT,
  packSlug: "local",
  slug,
  label,
  plural,
  container: false,
  specShape: { type: "object", properties: {}, required: [] },
  itemCount: 0,
});

const EMPTY_GRAPH = { steps: [], routes: [], entryStepId: null };

/** A template update held for a pipeline, as `pipeline:updateConflict` answers one. */
const conflictDetail = (pipelineId: string, pipelineName: string) => ({
  conflictId: id(0x99),
  pipelineId,
  pipelineName,
  templateSlug: "delivery",
  templateTitle: "Delivery template",
  fromVersion: "1.0.0",
  toVersion: "1.1.0",
  releaseNotes: "",
  base: EMPTY_GRAPH,
  current: EMPTY_GRAPH,
  template: EMPTY_GRAPH,
  changes: [],
  problems: [],
  takenStepIds: [],
  linkedSteps: [],
  chatId: null,
  edits: [],
});

const tool = (toolId: string, name: string, command: string) => ({
  id: toolId,
  name,
  command,
  description: "",
  archivedAt: null,
  createdAt: NOW,
  updatedAt: NOW,
});

const SECRET = "s".repeat(64);

type Rows = ReturnType<typeof rows>;

function rows(db: Db, ids: Ids) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    /** One project, its board, two pipelines, item types, the person, the System agent and a builder. */
    board(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TASK_TYPE}, ${PROJECT}, 'local', 'task', 'Task', 'Tasks', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${CHAT_TYPE}, ${null}, 'eo', 'conversation', 'Conversation', 'Conversations', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${ASSISTANT}, 'System', 'system', 'claude', 'm', 'x', '{"effort":"high"}', 1, 0)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at)
            VALUES (${BUILDER}, 'Builder', 'implementer', 'claude', 'm', 'x', '{}', 1, 0)`,
      );
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
            VALUES (${WORKSPACE}, ${PROJECT}, 'folder', '{"path":"/tmp"}', 0, 1, 1)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_TODO}, 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_TODO}, ${PIPE}, 0, 'To do', 'user', 0)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${S_DONE}, ${PIPE}, 1, 'Done', 'user', 1)`);
      db.run(sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, target, position) VALUES (${id(0x81)}, ${PIPE}, ${S_TODO}, 'done', 'Done', ${S_DONE}, 0)`);
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${OTHER_PIPE}, ${PROJECT}, 'Support', ${null}, 1, 1)`);
      this.setting("ui.activeProjectId", PROJECT);
    },
    /** Items on the Delivery board: one live, one archived. */
    work(): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${ids.item(50)}, 'SHOP-1', ${TYPE}, 'Fix the login', ${PROJECT}, '{}', ${PIPE}, ${S_TODO}, ${null}, 10, 10)`,
      );
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${ids.item(51)}, 'SHOP-2', ${TYPE}, 'Old work', ${PROJECT}, '{}', ${PIPE}, ${S_DONE}, 15, 10, 10)`,
      );
    },
    /** An assistant chat (`step` "assist") or a module's scenario thread ("scenario"), and what the person asked in it. */
    chat(n: number, fields: { step?: string; archivedAt?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${ids.item(n)}, ${`ASK-${n}`}, ${CHAT_TYPE}, ${`Chat ${n}`}, ${null}, ${PROJECT}, '{}',
                    'discussions', ${fields.step ?? "assist"}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
      this.comment(n * 10, n, "human", { body: "Can you do that?" });
    },
    comment(n: number, itemN: number, who: "human" | "agent", fields: { runN?: number; parentN?: number; body?: string; kind?: string; at?: number } = {}): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${ids.comment(n)}, ${ids.item(itemN)}, ${who}, ${who === "agent" ? ASSISTANT : LOCAL_PERSON_ID},
                    ${fields.runN === undefined ? null : ids.run(fields.runN)}, ${fields.parentN === undefined ? null : ids.comment(fields.parentN)},
                    ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "note"}, ${null}, '[]', 0, ${null}, ${fields.at ?? 30 + n})`,
      );
    },
    /**
     * A finished assistant turn on chat `itemN` returning `cards`: its message, then the card
     * comment `messageN`, each card headed where there are several.
     */
    turn(runN: number, itemN: number, messageN: number, cards: unknown[], at = 40): void {
      const parsed = { message: "That one is yours to press.", questions: [], proposals: [], cards };
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, initiation_id, result, started_at, ended_at, synced_seq, updated_at)
            VALUES (${ids.run(runN)}, ${ids.item(itemN)}, ${ASSISTANT}, 'assist', 'assist', 'succeeded', ${ids.comment(itemN * 10)},
                    ${JSON.stringify({ raw: JSON.stringify(parsed), parsed })}, ${at}, ${at + 1}, -1, 50)`,
      );
      this.comment(messageN, itemN, "agent", { runN, parentN: itemN * 10, body: "That one is yours to press.", at: at + 2 });
      const body =
        cards.length === 1
          ? "**Press** it to carry it out."
          : cards.map((_, index) => `**Card ${index + 1} of ${cards.length}.** **Press** it to carry it out.`).join("\n\n");
      this.comment(messageN + 1, itemN, "agent", { runN, parentN: itemN * 10, body, kind: "decision", at: at + 3 });
    },
    attachment(attachmentId: string, itemN: number, path: string, name: string): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${attachmentId}, ${ids.item(itemN)}, ${null}, ${path}, ${name}, 'application/json', 10, 1, 25)`,
      );
    },
    job(jobId: string, name: string, trigger: unknown): void {
      db.run(
        sql`INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, budget_per_occurrence_cents, max_items_per_hour, runs_on, workspace_id, created_at, updated_at)
            VALUES (${jobId}, ${PROJECT}, ${name}, ${JSON.stringify(trigger)}, ${PIPE}, ${JSON.stringify({ type: "story", title: "Check the shop", body: null })},
                    ${LOCAL_PERSON_ID}, ${null}, ${null}, 'device', ${null}, 5, 5)`,
      );
    },
    tool(toolId: string, name: string, command: string, givenTo: string | null = null): void {
      db.run(sql`INSERT INTO cli_tools (id, name, command, description, archived_at, created_at, updated_at) VALUES (${toolId}, ${name}, ${command}, '', ${null}, 5, 5)`);
      if (givenTo !== null) db.run(sql`INSERT INTO agent_cli_tools (agent_id, cli_tool_id, created_at) VALUES (${givenTo}, ${toolId}, 6)`);
    },
  };
}

// ---------------------------------------------------------------------------------------------
// The stand-in supervisor.

let asked: { fn: string; args: unknown[] }[] = [];

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in supervisor was asked ${fn}`);
};

const copied = (args: unknown[]): unknown[] => JSON.parse(JSON.stringify(args)) as unknown[];

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  cancelRun: unexpected("cancelRun"),
  steerRun: unexpected("steerRun"),
  pause: unexpected("pause"),
  resume: unexpected("resume"),
  isPaused: unexpected("isPaused"),
  dispatchBlockerFor: unexpected("dispatchBlockerFor"),
  activeRunCount: unexpected("activeRunCount"),
  finishingRunCount: unexpected("finishingRunCount"),
  notifyStateChange: (...args: unknown[]) => void asked.push({ fn: "notifyStateChange", args: copied(args) }),
  itemLock: {
    isHeld: unexpected("itemLock.isHeld"),
    tryClaim: unexpected("itemLock.tryClaim"),
    release: unexpected("itemLock.release"),
  } as unknown as EngineHandle["itemLock"],
  offerWork: unexpected("offerWork"),
  prewarmConversation: unexpected("prewarmConversation"),
  suggestedReplyMade: unexpected("suggestedReplyMade"),
};

// ---------------------------------------------------------------------------------------------
// The cases.

const card = (ids: Ids, chatN: number, messageN: number, index = 0) => ({ conversationId: ids.item(chatN), messageId: ids.comment(messageN), index });

const PIPELINE_CARDS = [
  { kind: "pipelineExport", pipelineId: PIPE },
  { kind: "pipelineDelete", pipelineId: PIPE },
  { kind: "pipelineDiscardEdits", pipelineId: PIPE },
  { kind: "pipelineWebhookUnattended", pipelineId: PIPE, unattended: true },
  { kind: "pipelineKeepMine", pipelineId: PIPE },
  { kind: "pipelineExport", pipelineId: MISSING },
  { kind: "pipelineWebhookUnattended", pipelineId: OTHER_PIPE, unattended: false },
  { kind: "pipelineKeepMine", pipelineId: OTHER_PIPE },
];

const CASES: Case[] = [
  {
    what: "what is not a card, or not this chat's, or not a payload, is refused before anything is dispatched",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.chat(2, { archivedAt: 25 });
      r.chat(3, { step: "scenario" });
      r.turn(1, 1, 1, [{ kind: "pipelineExport", pipelineId: PIPE }]);
      r.turn(2, 2, 3, [{ kind: "pipelineExport", pipelineId: PIPE }]);
    },
    answers: { "pipelines:export": [ok({ written: false, path: null, document: null, problem: null })] },
    calls: (ids) => [
      { channel: "assist:card", payload: { conversationId: MISSING, messageId: ids.comment(2) } },
      { channel: "assist:card", payload: { conversationId: ids.item(3), messageId: ids.comment(2) } },
      { channel: "assist:card", payload: card(ids, 1, MISSING_COMMENT) },
      { channel: "assist:card", payload: card(ids, 1, 10) },
      { channel: "assist:card", payload: card(ids, 1, 1) },
      { channel: "assist:card", payload: card(ids, 1, 4) },
      { channel: "assist:card", payload: card(ids, 1, 2, 1) },
      { channel: "assist:card", payload: card(ids, 2, 4) },
      { channel: "assist:card", payload: { conversationId: ids.item(1), messageId: ids.comment(2), index: -1 } },
      { channel: "assist:card", payload: { conversationId: ids.item(1), messageId: ids.comment(2), index: 0.5 } },
      { channel: "assist:card", payload: { conversationId: ids.item(1) } },
      { channel: "assist:card" },
      { channel: "assist:applyCard", payload: { conversationId: MISSING, messageId: ids.comment(2) } },
      { channel: "assist:applyCard", payload: { conversationId: ids.item(3), messageId: ids.comment(2) } },
      { channel: "assist:applyCard", payload: { conversationId: ids.item(2), messageId: ids.comment(4) } },
      { channel: "assist:applyCard", payload: card(ids, 1, 10) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 3) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2), choices: { deploy: "maybe" } } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2), agents: { implementer: 3 } } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2), archiveItems: "yes" } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2), unticked: { adds: [1], rows: [{ agentId: BUILDER }] } } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2), value: 7 } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2) },
    ],
  },
  {
    what: "a pipeline's cards: read, then pressed, each through its channel and said under the card",
    arrange: (r) => {
      r.board();
      r.work();
      r.job(HOOK_JOB, "Orders in", { kind: "webhook", path: "orders-in", secret: SECRET, mapping: { title: null, body: null, eventKey: null, spec: {} } });
      r.chat(1);
      r.turn(1, 1, 1, PIPELINE_CARDS);
    },
    answers: {
      "pipeline:updateConflict": [
        ok({ conflict: conflictDetail(PIPE, "Delivery"), problem: null, authoritative: false }),
        "real",
      ],
      "pipelines:export": [
        ok({ written: false, path: null, document: null, problem: null }),
        ok({ written: true, path: "/home/you/Delivery.eo-pipeline.json", document: null, problem: null }),
        no("The pipeline could not be exported."),
      ],
      "pipelines:delete": [ok({ deleted: false, archivedItemCount: 0, blockedByActiveRun: true })],
      "pipelines:discardEdits": [ok({ discarded: true, version: 3, problem: null })],
      "pipelines:setWebhookUnattended": [ok({ unattended: true, refused: null }), ok({ unattended: true, refused: "No webhook job files onto this pipeline, so there is nothing to send on unread. Nothing was changed." })],
      "pipeline:keepOwnVersion": [ok({ kept: true, toVersion: "1.1.0", problem: null }), ok({ kept: false, toVersion: null, problem: null })],
    },
    calls: (ids) => [
      ...PIPELINE_CARDS.map((_, index) => ({ channel: "assist:card" as const, payload: card(ids, 1, 2, index) })),
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 0) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 0) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 0) },
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 1) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 2) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 3) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 4) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 5) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 6) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 7) },
    ],
  },
  {
    what: "deleting a pipeline: done with the items on it, with one, and refused",
    arrange: (r) => {
      r.board();
      r.work();
      r.chat(1);
      r.turn(1, 1, 1, [
        { kind: "pipelineDelete", pipelineId: PIPE },
        { kind: "pipelineDelete", pipelineId: OTHER_PIPE },
        { kind: "pipelineDelete", pipelineId: PIPE },
        { kind: "pipelineDiscardEdits", pipelineId: OTHER_PIPE },
        { kind: "pipelineDiscardEdits", pipelineId: PIPE },
        { kind: "pipelineKeepMine", pipelineId: PIPE },
      ]);
    },
    answers: {
      "pipelines:delete": [ok({ deleted: true, archivedItemCount: 2, blockedByActiveRun: false }), ok({ deleted: true, archivedItemCount: 1, blockedByActiveRun: false }), ok({ deleted: false, archivedItemCount: 0, blockedByActiveRun: false })],
      "pipelines:discardEdits": [ok({ discarded: false, version: null, problem: null }), no("That pipeline is not one of your organisation's.")],
      "pipeline:keepOwnVersion": [no("Nothing is held for that pipeline.")],
    },
    calls: (ids) => [0, 1, 2, 3, 4, 5].map((index) => ({ channel: "assist:applyCard" as const, payload: card(ids, 1, 2, index) })),
  },
  {
    what: "importing a pipeline file attached to the chat: read, needs, refused and imported",
    arrange: async (r) => {
      r.board();
      r.chat(1);
      r.chat(2);
      r.attachment(FILE_HERE, 1, "/attachments/delivery.json", "delivery.eo-pipeline.json");
      r.attachment(FILE_ELSEWHERE, 2, "/attachments/other.json", "other.eo-pipeline.json");
      r.attachment(FILE_GONE, 1, "/attachments/gone.json", "gone.eo-pipeline.json");
      r.turn(1, 1, 1, [
        { kind: "pipelineImport", attachmentId: FILE_HERE },
        { kind: "pipelineImport", attachmentId: FILE_ELSEWHERE },
        { kind: "pipelineImport", attachmentId: FILE_GONE },
        { kind: "pipelineImport", attachmentId: FILE_HERE },
        { kind: "pipelineImport", attachmentId: FILE_HERE },
        { kind: "pipelineImport", attachmentId: FILE_HERE },
      ]);
      const exported = await dispatchIpc("pipelines:export", { pipelineId: PIPE, destination: "document" });
      if (!exported.ok) throw new Error(exported.error.message);
      document = (exported.data as { document: string }).document;
    },
    files: () => ({ "/attachments/delivery.json": document, "/attachments/other.json": "{}", "/attachments/gone.json": null }),
    answers: {
      "pipelines:importPreflight": [
        "real",
        ok({ preflight: null, document: null, problem: "the file is not JSON." }),
        ok({ preflight: null, document: null, problem: null }),
        ok({ preflight: null, document: null, problem: "A pipeline belongs to a project, and there is no project to put this one on. Make a project first, then try again. Nothing was written." }),
        no("The import could not be checked."),
      ],
      "pipelines:import": [
        ok({ imported: true, pipelineId: PIPE, unapprovedModules: ["deploy", "notify"], keptDefinitions: [{ role: "implementer", action: "implement" }], problem: null }),
        ok({ imported: false, pipelineId: null, unapprovedModules: [], keptDefinitions: [], problem: "Every slug collides." }),
        no("The file could not be imported."),
        ok({ imported: true, pipelineId: MISSING, unapprovedModules: ["deploy"], keptDefinitions: [], problem: null }),
      ],
    },
    calls: (ids) => [
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
      { channel: "assist:card", payload: card(ids, 1, 2, 1) },
      { channel: "assist:card", payload: card(ids, 1, 2, 2) },
      { channel: "assist:card", payload: card(ids, 1, 2, 3) },
      { channel: "assist:card", payload: card(ids, 1, 2, 4) },
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 0), choices: { deploy: "reuse" }, agents: { implementer: BUILDER } } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 1) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 2) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 3) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 4) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 5) },
    ],
  },
  {
    what: "a step's own secret and variable: where the name stands, typed and set, cleared, and a step that is gone",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.turn(1, 1, 1, [
        { kind: "stepSecret", stepId: S_TODO, name: "API_TOKEN", action: "set" },
        { kind: "stepVariable", stepId: S_TODO, name: "REGION", action: "clear" },
        { kind: "stepSecret", stepId: MISSING, name: "API_TOKEN", action: "clear" },
        { kind: "stepVariable", stepId: S_TODO, name: "REGION", action: "set" },
        { kind: "stepSecret", stepId: S_TODO, name: "API_TOKEN", action: "clear" },
        { kind: "stepVariable", stepId: S_DONE, name: "MODE", action: "set" },
      ]);
    },
    answers: {
      "moduleSecrets:list": [
        ok({ names: ["API_TOKEN"], overrides: [], organisation: [], references: [], stored: { shared: ["API_TOKEN"], step: [] } }),
        ok({ names: [], overrides: [], organisation: ["REGION"], references: [], stored: { shared: [], step: [] } }),
        ok({ names: [], overrides: [], organisation: [], references: [{ name: "API_TOKEN", variable: "TOKEN", scope: "step", available: false }], stored: { shared: [], step: [] } }),
        no("The secrets could not be read."),
        // After the secret is set: the step now has its own.
        ok({ names: ["API_TOKEN"], overrides: ["API_TOKEN"], organisation: [], references: [], stored: { shared: ["API_TOKEN"], step: ["API_TOKEN"] } }),
        // After the variable is cleared: nothing for it anywhere.
        ok({ names: [], overrides: [], organisation: [], references: [], stored: { shared: [], step: [] } }),
        // After the secret is cleared: the shared one.
        ok({ names: ["API_TOKEN"], overrides: [], organisation: [], references: [], stored: { shared: ["API_TOKEN"], step: [] } }),
        // After the other variable is set: a shared secret of the name.
        ok({ names: ["MODE"], overrides: [], organisation: [], references: [], stored: { shared: ["MODE"], step: [] } }),
      ],
      "environmentVariables:list": [
        ok({ variables: [{ name: "REGION", value: "eu", scope: "shared" }] }),
        ok({ variables: [{ name: "REGION", value: "us", scope: "step" }] }),
        ok({ variables: [{ name: "API_TOKEN", value: "x", scope: "shared" }] }),
        ok({ variables: [] }),
        ok({ variables: [] }),
        ok({ variables: [{ name: "REGION", value: "eu", scope: "shared" }] }),
        ok({ variables: [{ name: "MODE", value: "fast", scope: "step" }] }),
      ],
      "moduleSecrets:set": [ok({ saved: true, problem: null, replaced: null })],
      "environmentVariables:clear": [ok({ cleared: true })],
      "moduleSecrets:clear": [ok({ cleared: true })],
      "environmentVariables:set": [ok({ saved: true, problem: null }), ok({ saved: false, problem: null })],
    },
    calls: (ids) => [
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
      { channel: "assist:card", payload: card(ids, 1, 2, 1) },
      { channel: "assist:card", payload: card(ids, 1, 2, 3) },
      { channel: "assist:card", payload: card(ids, 1, 2, 2) },
      { channel: "assist:card", payload: card(ids, 1, 2, 4) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 0) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 0), value: "" } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 0), value: "hunter2" } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 1) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 2) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 4) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 5), value: "fast" } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 3), value: "eu" } },
    ],
  },
  {
    what: "a step value's channels refusing: not set, not cleared, and where the name stands unread",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.turn(1, 1, 1, [
        { kind: "stepSecret", stepId: S_TODO, name: "API_TOKEN", action: "set" },
        { kind: "stepVariable", stepId: S_TODO, name: "REGION", action: "clear" },
        { kind: "stepSecret", stepId: S_TODO, name: "API_TOKEN", action: "clear" },
        { kind: "stepVariable", stepId: S_TODO, name: "REGION", action: "set" },
        { kind: "stepSecret", stepId: S_TODO, name: "API_TOKEN", action: "set" },
      ]);
    },
    answers: {
      "moduleSecrets:list": [no("The secrets could not be read.")],
      "moduleSecrets:set": [no("The keychain is locked."), ok({ saved: false, problem: "That name is taken.", replaced: null })],
      "environmentVariables:clear": [ok({ cleared: false })],
      "moduleSecrets:clear": [no("The keychain is locked.")],
      "environmentVariables:set": [ok({ saved: true, problem: null })],
    },
    calls: (ids) => [
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 0), value: "hunter2" } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 1) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 2) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 3), value: "eu" } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 4), value: "hunter3" } },
    ],
  },
  {
    what: "a project's item types: added, changed and removed, refused, and one that is gone",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.turn(1, 1, 1, [
        { kind: "itemTypeCreate", projectId: PROJECT, label: " Bug ", plural: "Bugs", container: false, fields: [] },
        { kind: "itemTypeUpdate", itemTypeId: TASK_TYPE, label: "Chore", plural: "Chores", container: null, fields: null },
        { kind: "itemTypeDelete", itemTypeId: TASK_TYPE },
        { kind: "itemTypeDelete", itemTypeId: MISSING },
        { kind: "itemTypeCreate", projectId: PROJECT, label: "Epic", plural: "Epics", container: true, fields: [] },
        { kind: "itemTypeUpdate", itemTypeId: TASK_TYPE, label: "Job", plural: null, container: null, fields: null },
        { kind: "itemTypeDelete", itemTypeId: TASK_TYPE },
        { kind: "itemTypeCreate", projectId: PROJECT, label: "Spike", plural: "Spikes", container: false, fields: [] },
      ]);
    },
    answers: {
      "itemTypes:create": [ok({ type: typeView(id(0x74), "Bug", "Bugs", "bug"), problem: null }), ok({ type: null, problem: "A type called Epic is already here." }), no("Item types could not be written.")],
      "itemTypes:update": [ok({ type: typeView(TASK_TYPE, "Chore", "Chores", "task"), problem: null }), ok({ type: null, problem: null })],
      "itemTypes:delete": [ok({ deleted: true, itemCount: 0, problem: null }), ok({ deleted: false, itemCount: 2, problem: "Items are filed under it." })],
    },
    calls: (ids) => [
      ...[0, 1, 2, 3].map((index) => ({ channel: "assist:card" as const, payload: card(ids, 1, 2, index) })),
      ...[0, 1, 2, 3, 4, 5, 6, 7].map((index) => ({ channel: "assist:applyCard" as const, payload: card(ids, 1, 2, index) })),
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
    ],
  },
  {
    what: "jobs: made, changed, deleted, a webhook's two buttons, refused, and one that is gone",
    arrange: (r) => {
      r.board();
      r.job(JOB, "Nightly sweep", { kind: "manual" });
      r.job(HOOK_JOB, "Orders in", { kind: "webhook", path: "orders-in", secret: SECRET, mapping: { title: null, body: null, eventKey: null, spec: {} } });
      r.chat(1);
      const create = {
        kind: "jobCreate",
        projectId: PROJECT,
        name: " Weekly check ",
        trigger: { kind: "manual" },
        pipelineId: PIPE,
        template: { type: "story", title: "Check the shop", body: null },
        budgetPerOccurrenceCents: null,
        maxItemsPerHour: null,
        runsOn: null,
        workspaceId: null,
      };
      const update = { kind: "jobUpdate", jobId: JOB, name: "Nightly tidy", trigger: null, pipelineId: null, template: null, budgetPerOccurrenceCents: 500, maxItemsPerHour: null, runsOn: null, workspaceId: null };
      r.turn(1, 1, 1, [
        create,
        update,
        { kind: "jobDelete", jobId: JOB },
        { kind: "jobWebhook", jobId: HOOK_JOB, action: "regenerateSecret" },
        { kind: "jobWebhook", jobId: HOOK_JOB, action: "testEvent" },
        { kind: "jobDelete", jobId: MISSING },
        { ...create, name: "Second check", runsOn: "device" },
        { ...update, name: "Nightly sweep", budgetPerOccurrenceCents: null },
        { ...update, name: "Nightly clean" },
        { kind: "jobDelete", jobId: JOB },
        { kind: "jobDelete", jobId: JOB },
        { kind: "jobWebhook", jobId: HOOK_JOB, action: "regenerateSecret" },
        { kind: "jobWebhook", jobId: HOOK_JOB, action: "testEvent" },
        { kind: "jobWebhook", jobId: HOOK_JOB, action: "testEvent" },
        { kind: "jobWebhook", jobId: HOOK_JOB, action: "testEvent" },
      ]);
    },
    answers: {
      "jobs:create": [ok({ job: jobSummary(id(0xb3), "Weekly check"), problem: null, notice: "It runs only when you press Run." }), ok({ job: null, problem: "A job called Second check is here already.", notice: null })],
      "jobs:update": [
        ok({ job: jobSummary(JOB, "Nightly tidy"), problem: null, notice: "The budget applies from the next occurrence." }),
        ok({ job: null, problem: null }),
        ok({ job: jobSummary(JOB, "Nightly clean"), problem: null }),
      ],
      "jobs:delete": [ok({ deleted: true, archivedItemCount: 3 }), ok({ deleted: true, archivedItemCount: 1 }), ok({ deleted: false, archivedItemCount: 0 })],
      "jobs:regenerateSecret": [ok({ job: jobSummary(HOOK_JOB, "Orders in"), problem: null }), ok({ job: null, problem: "That job is not a webhook's." })],
      "jobs:testEvent": [
        ok({ outcome: "created", itemId: id(0x10fff), itemKey: "SHOP-9", problem: null }),
        ok({ outcome: "held", itemId: null, itemKey: null, problem: "The job is at its items-per-hour." }),
        ok({ outcome: null, itemId: null, itemKey: null, problem: null }),
        no("The job could not be reached."),
      ],
    },
    calls: (ids) => [
      ...[0, 1, 2, 3, 4, 5].map((index) => ({ channel: "assist:card" as const, payload: card(ids, 1, 2, index) })),
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 0) },
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 1) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 2), archiveItems: true } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 3) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 4) },
      { channel: "assist:card", payload: card(ids, 1, 2, 4) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 5) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 6) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 7) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 8) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 9), archiveItems: true } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 10) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 11) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 12) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 13) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 14) },
    ],
  },
  {
    what: "a job's delete with nothing, one or no items archived",
    arrange: (r) => {
      r.board();
      r.job(JOB, "Nightly sweep", { kind: "manual" });
      r.chat(1);
      r.turn(1, 1, 1, [
        { kind: "jobDelete", jobId: JOB },
        { kind: "jobDelete", jobId: JOB },
        { kind: "jobDelete", jobId: JOB },
      ]);
    },
    answers: { "jobs:delete": [ok({ deleted: true, archivedItemCount: 0 }), ok({ deleted: true, archivedItemCount: 2 }), no("Jobs could not be written.")] },
    calls: (ids) => [
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 0), archiveItems: true } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 1) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 2) },
    ],
  },
  {
    what: "command-line tools: added, given and taken away, several at once, refused and retried",
    arrange: (r) => {
      r.board();
      r.tool(TOOL, "GitHub CLI", "gh", BUILDER);
      r.tool(id(0xc2), "jq", "jq");
      r.chat(1);
      r.turn(1, 1, 1, [
        { kind: "cliToolAdd", name: " Ripgrep ", command: " rg ", description: "Searches files." },
        { kind: "cliToolAttach", agentId: BUILDER, cliToolId: id(0xc2), attached: true },
        { kind: "cliToolAttach", agentId: BUILDER, cliToolId: TOOL, attached: false },
        {
          kind: "cliToolsAssign",
          add: [{ name: "Ripgrep", command: "rg", description: "Searches files." }, { name: "fd", command: " fd ", description: "" }],
          agents: [{ agentId: BUILDER, give: ["rg", "fd", id(0xc2)], take: [TOOL] }],
        },
        { kind: "cliToolAdd", name: "Ripgrep", command: "rg", description: "" },
        { kind: "cliToolAttach", agentId: MISSING, cliToolId: MISSING, attached: true },
        { kind: "cliToolAdd", name: "Bat", command: "bat", description: "" },
      ]);
    },
    answers: {
      "cliTools:detect": [
        ok({ detection: { found: true, path: "/usr/bin/rg" } }),
        ok({ detection: { found: true, path: "/usr/bin/rg" } }),
        ok({ detection: { found: false } }),
        no("The command could not be looked up."),
        ok({ detection: { found: true, path: "/usr/bin/rg" } }),
        ok({ detection: { found: false } }),
      ],
      "cliTools:save": [ok({ saved: true, cliTool: tool(id(0xc3), "Ripgrep", "rg"), problem: null }), ok({ saved: false, cliTool: null, problem: "A tool runs `rg` already." }), no("The catalogue could not be written.")],
      "agentCliTools:set": [ok({ attachments: { agentId: BUILDER, cliToolIds: [TOOL, id(0xc2)] }, problem: null }), ok({ attachments: { agentId: BUILDER, cliToolIds: [] }, problem: null }), ok({ attachments: null, problem: null })],
      "agentCliTools:assign": [
        ok({ applied: false, problem: "`fd` is not installed here.", added: [], ticks: [] }),
        no("The tools could not be written."),
        ok({
          applied: true,
          problem: null,
          added: [tool(id(0xc3), "Ripgrep", "rg")],
          ticks: [
            { agentId: BUILDER, cliToolId: id(0xc3), attached: true },
            { agentId: BUILDER, cliToolId: id(0xc2), attached: true },
            { agentId: BUILDER, cliToolId: TOOL, attached: false },
          ],
        }),
      ],
    },
    calls: (ids) => [
      { channel: "assist:card", payload: card(ids, 1, 2, 0) },
      { channel: "assist:card", payload: card(ids, 1, 2, 1) },
      { channel: "assist:card", payload: card(ids, 1, 2, 3) },
      { channel: "assist:card", payload: card(ids, 1, 2, 6) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 0) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 1) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 2) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 3), unticked: { adds: ["rg", "fd"], rows: [{ agentId: BUILDER, cli: "rg" }, { agentId: BUILDER, cli: "fd" }, { agentId: BUILDER, cli: id(0xc2) }, { agentId: BUILDER, cli: TOOL }] } } },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 3) },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 3), unticked: { adds: [], rows: [] } } },
      { channel: "assist:applyCard", payload: { ...card(ids, 1, 2, 3), unticked: { adds: ["fd"], rows: [] } } },
      { channel: "assist:card", payload: card(ids, 1, 2, 3) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 4) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 5) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2, 6) },
    ],
  },
  {
    what: "the trial's publish card is read from the trial, and pressed only on its own button; a superseded card is refused",
    arrange: (r) => {
      r.board();
      r.chat(1);
      r.turn(1, 1, 1, [{ kind: "trialPublish" }]);
      r.chat(2);
      r.turn(2, 2, 3, [{ kind: "pipelineExport", pipelineId: PIPE }], 40);
      r.turn(3, 2, 5, [{ kind: "pipelineDelete", pipelineId: PIPE }], 60);
    },
    calls: (ids) => [
      { channel: "assist:card", payload: card(ids, 1, 2) },
      { channel: "assist:applyCard", payload: card(ids, 1, 2) },
      { channel: "assist:applyCard", payload: card(ids, 2, 4) },
      { channel: "assist:card", payload: card(ids, 2, 4) },
    ],
  },
];

/** What was dispatched with nothing scripted to answer it: a recording that fails. */
const unscripted: string[] = [];

/** A comment id no case makes. */
const MISSING_COMMENT = 0xff;
let document = "";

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
  registerAllHandlers(handle.db, engine, { platform });
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
  removeScratch(scratch);
});

const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** What the recording wrote itself: the fixed ids, and the person's. */
const authored = (value: string): boolean => value.startsWith("01900000-0000-7000-8000-") || value === LOCAL_PERSON_ID;

/** The ids a write minted renamed in order of first appearance, inside strings too (`steadyIds`), as the replay's `minted` names them. */
function steadied<T>(recorded: T): T {
  const names = new Map<string, string>();
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      return value.replace(UUIDS, (inside) => {
        if (authored(inside)) return inside;
        const name = names.get(inside) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
        names.set(inside, name);
        return name;
      });
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return rename(recorded) as T;
}

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

const plain = (value: unknown): unknown => (value === undefined ? null : (JSON.parse(JSON.stringify(value)) as unknown));

async function record(db: Db, recordedCase: Case, base: number): Promise<unknown> {
  const ids = idsOf(base);
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    await recordedCase.arrange(rows(db, ids));
  } finally {
    vi.useRealTimers();
  }
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);
  const files = recordedCase.files?.() ?? {};
  const answers = new Map<IpcChannel, Scripted[]>(Object.entries(recordedCase.answers ?? {}).map(([channel, list]) => [channel as IpcChannel, [...(list ?? [])]]));

  let pushes: unknown[] = [];
  let doorPushes: unknown[] | null = null;
  const bridge = bridgePushChannels({
    send: (wireChannel, payload) => (doorPushes ?? pushes).push({ channel: wireChannel.replace(/^push:/, ""), payload: plain(payload) }),
  });
  let dispatches: unknown[] = [];
  let reads: unknown[] = [];
  const doors: AssistCardDoors = {
    dispatch: async (channel, payload) => {
      const scripted = answers.get(channel)?.shift();
      if (scripted === undefined) {
        unscripted.push(`${recordedCase.what}: ${channel} was dispatched with no answer scripted for it`);
        throw new Error("unscripted");
      }
      const sent = plain(payload);
      doorPushes = [];
      let answer: IpcResult<unknown>;
      try {
        if (scripted === "real") {
          db.run(sql`SAVEPOINT card_door`);
          try {
            answer = await dispatchIpc(channel, structuredClone(payload));
          } finally {
            db.run(sql`ROLLBACK TO card_door`);
            db.run(sql`RELEASE card_door`);
          }
        } else {
          answer = scripted;
        }
      } finally {
        dispatches.push({ channel, payload: sent, pushes: doorPushes });
        doorPushes = null;
      }
      (dispatches.at(-1) as Record<string, unknown>).answer = plain(answer);
      return structuredClone(answer);
    },
    readAttachment: (path) => {
      const held = files[path];
      const text = held === undefined ? null : held;
      reads.push({ path, text });
      return Promise.resolve(text === null ? null : Buffer.from(text, "utf8"));
    },
  };

  const calls: Record<string, unknown>[] = [];
  try {
    for (const call of recordedCase.calls(ids)) {
      asked = [];
      pushes = [];
      dispatches = [];
      reads = [];
      vi.useFakeTimers({ toFake: ["Date"], now: NOW });
      let result: unknown;
      try {
        const raw = call.payload === undefined ? undefined : structuredClone(call.payload);
        result =
          call.channel === "assist:card"
            ? await handleIpcRequest("assist:card", raw, (payload) => readAssistCardCommand(db, doors, payload), { exposeErrorDetails: false })
            : await handleIpcRequest("assist:applyCard", raw, (payload) => applyAssistCardCommand(db, engine, doors, payload), { exposeErrorDetails: false });
      } finally {
        vi.useRealTimers();
      }
      calls.push({
        channel: call.channel,
        ...(call.payload === undefined ? {} : { payload: call.payload }),
        now: NOW,
        result: plain(result),
        supervisor: asked,
        pushes: plain(pushes),
        dispatches: plain(dispatches),
        reads: plain(reads),
      });
    }
  } finally {
    bridge();
  }
  for (const [channel, left] of answers) {
    if (left.length > 0) throw new Error(`${recordedCase.what}: ${left.length} answer(s) for ${channel} were never asked for`);
  }
  return { what: recordedCase.what, tables, calls, after: snapshot(db) };
}

it("records what the assistant's cards answer, dispatch, write and push, as the Rust must", async () => {
  const cases: unknown[] = [];
  let base = 1;
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase, base++));
  const kinds = new Set<string>();
  for (const recordedCase of cases as { tables: { runs: { result: string | null }[] } }[]) {
    for (const run of recordedCase.tables.runs) {
      const parsed = run.result === null ? null : (JSON.parse(run.result) as { parsed?: { cards?: { kind: string }[] } }).parsed;
      for (const each of parsed?.cards ?? []) kinds.add(each.kind);
    }
  }
  const every = [
    "pipelineExport",
    "pipelineImport",
    "pipelineDelete",
    "pipelineDiscardEdits",
    "pipelineWebhookUnattended",
    "stepSecret",
    "stepVariable",
    "itemTypeCreate",
    "itemTypeUpdate",
    "itemTypeDelete",
    "jobCreate",
    "jobUpdate",
    "jobDelete",
    "jobWebhook",
    "cliToolAdd",
    "cliToolAttach",
    "cliToolsAssign",
    "pipelineKeepMine",
    "trialPublish",
  ];
  if (unscripted.length > 0) throw new Error(unscripted.join("\n"));
  const missing = every.filter((kind) => !kinds.has(kind));
  if (missing.length > 0) throw new Error(`every card kind must be recorded; missing ${missing.join(", ")}`);
  holdTo("ported-assist-cards.json", steadied({ channels: CHANNELS, tables: TABLES, cases }));
});
