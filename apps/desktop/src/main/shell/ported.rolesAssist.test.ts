import { LOCAL_PERSON_ID, RespondOutputSchema, type AssistOutput, type Item, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { getComment, getItem } from "../db/repos/index.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import { onPush } from "../ipc/push.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import {
  approvedModuleTestWriteRefusal,
  assistBoardFor,
  assistBoards,
  assistChatProjectId,
  clearAssistRoom,
  draftsOf,
  freshAssistRoom,
  isAssistProposal,
  listAssistThreads,
  liveAssistConversations,
  newAssistRoom,
  openAssistConversation,
  openAssistRoom,
  orderedAssistConversations,
  readAssistExpiryDays,
  recordAssistBoard,
  reorderAssistConversation,
  resumeAssistRoom,
  shownAssistConversation,
  writeAssistExpiryDays,
} from "../roles/assist.js";
import {
  cliToolAddProblem,
  cliToolCardBody,
  cliToolCardDetail,
  cliToolCardRefusal,
  cliToolsAssignDetail,
  cliToolsAssignedSaid,
  cliToolsAssignPress,
  isCliToolCard,
  type CliToolCard,
  type CliToolsAssignPress,
  type CliToolsUnticked,
} from "../roles/cliToolCards.js";
import { outputOf, runOf, threadOf } from "../roles/conversationThread.js";
import { holdTo, snapshot } from "../testing/portedRecorder.js";
import { steadied } from "../testing/unportedRecorder.js";

/**
 * W7c, roles — the assistant's room (rust/CORE.md, "W7 is developed in four dark sub-steps"):
 * the synchronous functions of `roles/assist.ts` and `roles/conversationThread.ts`, recorded
 * function by function for rust/eo-core/src/core/roles (`assist.rs`, `conversation_thread.rs`), as
 * `ported.roles.test.ts` records the rest of `roles/`. A recording of its own so that it and that
 * one can grow apart.
 *
 * Each case starts from the rows a migrated database is born with (the `discussions` pipeline and
 * its off-board `assist` step among them), adds its own with fixed ids and times, and calls one
 * function after another with the clock stopped at a moment the call names. Each call's arguments,
 * what it returned or threw, what it announced on the write buses and what it pushed are recorded,
 * and every row of every table afterwards. `tests/ported/roles_assist.rs` replays it.
 *
 * A function that takes an `Item` (a `Comment`) is called here by its id, and both sides read it
 * with `getItem` (`getComment`) just before the call; an object argument is handed over as it is.
 * A `ConversationThread` is asked as a list of questions (`threadOf`).
 *
 * What of `assist.ts` is not here: `postAssistReply` and everything that reads a run's answer
 * through `AssistOutputSchema` (the module-change cards, the draft cards and their publishing),
 * which has no gated port yet, and which reaches `discussion.ts`, `architect.ts`, `moduleChange.ts`
 * and the staging area of `moduleChangeProposals.ts`.
 */

const NOW = 1_760_000_000_000;
const DAY = 24 * 60 * 60 * 1000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const P1 = id(0x91);
const P2 = id(0x92);
const P_ARCHIVED = id(0x93);
const P_BARE = id(0x94);
const PIPE = id(0x51);
const PIPE_GONE = id(0x5f);
const CHAT = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MODULE = (n: number): string => id(0x7000 + n);
const CASE = (n: number): string => id(0x7100 + n);
const SECOND_PERSON = id(0xa1);
const CLI = (n: number): string => id(0x7200 + n);
const BUILDER = id(0xe1);
const GONE_AGENT = id(0xe9);
const SYSTEM = id(0xe2);
const MISSING = id(0xfff);

/** Every table the room reads or writes, and what `createItem` touches on the way. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "step_routes",
  "pipeline_versions",
  "key_counters",
  "items",
  "item_extensions",
  "transitions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "runs",
  "run_events",
  "modules",
  "module_tests",
  "outbox",
  "cli_tools",
  "agent_cli_tools",
];

interface Call {
  fn: string;
  args?: unknown[];
  /** Milliseconds after `NOW` the clock is stopped at for this call. */
  at?: number;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  fired: unknown[];
  effects: unknown[];
  pushes: unknown[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  const json = (value: unknown): string | null => (value === null ? null : JSON.stringify(value));
  const typeOf = (project: string | null): string => (project === null ? id(0x70) : id(0x70 + Number.parseInt(project.slice(-2), 16) - 0x90));
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      for (const [projectId, name, prefix, createdAt, archivedAt] of [
        [P1, "Shop", "SHOP", 1, null],
        [P2, "Blog", "BLOG", 2, null],
        [P_ARCHIVED, "Old", "OLD", 3, 5],
        [P_BARE, "Bare", "BARE", 4, null],
      ] as const) {
        db.run(
          sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at, archived_at) VALUES (${projectId}, ${name}, ${prefix}, NULL, ${createdAt}, ${createdAt}, ${archivedAt})`,
        );
      }
      for (const project of [null, P1, P2, P_ARCHIVED]) {
        db.run(
          sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${typeOf(project)}, ${project}, 'developer', 'feature', 'Feature', 'Features', 1, '{}', '{}', 1)`,
        );
      }
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, created_at, updated_at) VALUES (${PIPE}, ${P1}, 'Delivery', NULL, 1, 1)`);
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${SYSTEM}, 'System', 'system', 'test', 'm', 'x', '{}', 1, 0)`);
    },
    secondPerson(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${SECOND_PERSON}, 'Ann', 2, 0)`);
    },
    chat(n: number, project: string | null, fields: { createdAt?: number; archivedAt?: number | null; spec?: unknown; stepId?: string } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, archived_at, created_at, updated_at)
            VALUES (${CHAT(n)}, ${`ASK-${100 + n}`}, ${typeOf(project === P_BARE ? null : project)}, 'Assistance', NULL, ${project}, ${json(fields.spec === undefined ? null : fields.spec)},
                    'discussions', ${fields.stepId ?? "assist"}, ${fields.archivedAt ?? null}, ${fields.createdAt ?? NOW - DAY}, ${fields.createdAt ?? NOW - DAY})`,
      );
    },
    say(
      n: number,
      chatN: number,
      fields: { authorType?: string; authorId?: string | null; parentId?: string | null; body?: string; kind?: string; runId?: string | null; createdAt?: number } = {},
    ): void {
      const authorType = fields.authorType ?? "human";
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${CHAT(chatN)}, ${authorType}, ${fields.authorId === undefined ? (authorType === "human" ? LOCAL_PERSON_ID : authorType === "agent" ? SYSTEM : null) : fields.authorId},
                    ${fields.runId ?? null}, ${fields.parentId ?? null}, ${fields.body ?? `Said ${n}`}, ${fields.kind ?? "note"}, NULL, '[]', 0, NULL, ${fields.createdAt ?? NOW - DAY + n})`,
      );
    },
    run(n: number, chatN: number, fields: { action?: string; status?: string; result?: unknown; initiationId?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, initiation_id, synced_seq, updated_at)
            VALUES (${RUN(n)}, ${CHAT(chatN)}, ${SYSTEM}, ${fields.action ?? "assist"}, 'assist', ${fields.status ?? "succeeded"},
                    ${fields.result === undefined ? null : json(fields.result)}, ${fields.initiationId ?? null}, -1, 50)`,
      );
    },
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 1)`);
    },
    module(n: number, fields: { approvedAt?: number | null; archivedAt?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO modules (id, slug, name, description, code, manifest, source, approved_at, created_at, updated_at, archived_at)
            VALUES (${MODULE(n)}, ${`mod-${n}`}, ${`Module ${n}`}, 'd', 'export default 1', '{}', 'user', ${fields.approvedAt === undefined ? 10 : fields.approvedAt}, 1, 1, ${fields.archivedAt ?? null})`,
      );
    },
    agent(agentId: string, name: string, deletedAt: number | null = null): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, deleted_at) VALUES (${agentId}, ${name}, 'implementer', 'test', 'm', 'x', '{}', 1, 0, ${deletedAt})`);
    },
    cliTool(n: number, name: string, command: string, archivedAt: number | null = null): void {
      db.run(sql`INSERT INTO cli_tools (id, name, command, description, archived_at, created_at, updated_at) VALUES (${CLI(n)}, ${name}, ${command}, '', ${archivedAt}, 1, 1)`);
    },
    attach(agentId: string, toolN: number): void {
      db.run(sql`INSERT INTO agent_cli_tools (agent_id, cli_tool_id, created_at) VALUES (${agentId}, ${CLI(toolN)}, 1)`);
    },
    moduleTest(n: number, moduleN: number): void {
      db.run(sql`INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) VALUES (${CASE(n)}, ${MODULE(moduleN)}, 'case', 'x', 1, 1)`);
    },
  };
}

/** What the CLI cards are read against: a builder with GitHub's CLI, a deleted agent, an archived CLI. */
function cliArrange(r: Rows): void {
  r.base();
  r.agent(BUILDER, "Builder");
  r.agent(GONE_AGENT, "Gone", 5);
  r.cliTool(1, "GitHub CLI", "gh");
  r.cliTool(2, "Ripgrep", "rg");
  r.cliTool(3, "Old tool", "old-tool", 9);
  r.attach(BUILDER, 1);
  r.attach(BUILDER, 3);
}

/** A `cliToolsAssign` card, with what a case does not name left empty. */
const assign = (card: { add?: unknown[]; agents?: unknown[] }) => ({ kind: "cliToolsAssign", add: card.add ?? [], agents: card.agents ?? [] });

/** An assign card with a bit of everything: a new CLI, gives and takes in place and not, two agents. */
const WIDE = assign({
  add: [{ name: " jq ", command: " jq ", description: " JSON " }],
  agents: [
    { agentId: BUILDER, give: [CLI(1), CLI(2), "jq"], take: [CLI(3)] },
    { agentId: SYSTEM, give: [CLI(1)], take: [CLI(2)] },
  ],
});

const ASSIST_SPEC = (scope: unknown, rest: Record<string, unknown> = {}) => ({ ...rest, assist: scope });

const CASES: Case[] = [
  // ── The expiry ────────────────────────────────────────────────────
  {
    what: "the expiry reads as the default until a positive, finite number is stored, and a write answers with what is in force",
    arrange: (r) => r.base(),
    calls: [
      { fn: "readAssistExpiryDays" },
      { fn: "writeAssistExpiryDays", args: [5] },
      { fn: "writeAssistExpiryDays", args: [0] },
      { fn: "writeAssistExpiryDays", args: [2.5], at: 10 },
      { fn: "writeAssistExpiryDays", args: [-1] },
      { fn: "writeAssistExpiryDays", args: ["7"] },
      { fn: "writeAssistExpiryDays", args: [1e21] },
      { fn: "readAssistExpiryDays" },
    ],
  },

  // ── The conversation ──────────────────────────────────────────────
  {
    what: "a chat is a feature on the assist step with an ASK key, the only person's, on the discussions pipeline's version; a project with no feature type refuses",
    arrange: (r) => r.base(),
    calls: [
      { fn: "openAssistConversation", args: [P1] },
      { fn: "openAssistConversation", args: [null], at: 1 },
      { fn: "openAssistConversation", args: [P2], at: 2 },
      { fn: "openAssistConversation", args: [P_BARE], at: 3 },
      { fn: "openAssistConversation", args: [MISSING], at: 4 },
    ],
  },
  {
    what: "with a second person a new chat is nobody's, and a chat with no project counts as on the first project made",
    arrange: (r) => {
      r.base();
      r.secondPerson();
      r.chat(1, null);
      r.chat(2, P2);
    },
    calls: [
      { fn: "openAssistConversation", args: [P1] },
      { fn: "assistChatProjectId", args: [CHAT(1)] },
      { fn: "assistChatProjectId", args: [CHAT(2)] },
    ],
  },
  {
    what: "with no project at all a chat is on none",
    arrange: (r) => {
      db().run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at) VALUES (${id(0x70)}, NULL, 'developer', 'feature', 'Feature', 'Features', 1, '{}', '{}', 1)`);
      r.chat(1, null);
    },
    calls: [
      { fn: "assistChatProjectId", args: [CHAT(1)] },
      { fn: "liveAssistConversations", args: [null] },
      { fn: "shownAssistConversation", args: [null] },
      { fn: "openAssistRoom", args: [null] },
    ],
  },
  {
    what: "the live chats are newest first, ties by the larger id; put away, on an archived project or on another step they are not; a project answers for its own and the first project for a chat on none",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 5000 });
      r.chat(2, P1, { createdAt: NOW - 1000 });
      r.chat(3, P1, { archivedAt: 7 });
      r.chat(4, P_ARCHIVED);
      r.chat(5, null, { createdAt: NOW - 3000 });
      r.chat(6, P2, { createdAt: NOW - 2000 });
      r.chat(7, P2, { createdAt: NOW - 2000 });
      r.chat(8, P1, { stepId: "architecture" });
    },
    calls: [
      { fn: "liveAssistConversations" },
      { fn: "liveAssistConversations", args: [P1] },
      { fn: "liveAssistConversations", args: [P2] },
      { fn: "liveAssistConversations", args: [null] },
      { fn: "liveAssistConversations", args: [P_ARCHIVED] },
    ],
  },
  {
    what: "the chat on show is the one stored for its project while it is live there, else the project's newest",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 5000 });
      r.chat(2, P1, { createdAt: NOW - 1000 });
      r.chat(3, P1, { archivedAt: 7 });
      r.chat(4, P2, { createdAt: NOW - 2000 });
      r.setting("assist.shownConversationId", { [P1]: CHAT(1), [P2]: CHAT(3), nonsense: 4 });
    },
    calls: [
      { fn: "shownAssistConversation", args: [P1] },
      { fn: "shownAssistConversation", args: [P2] },
      { fn: "shownAssistConversation", args: [P_BARE] },
      { fn: "shownAssistConversation", args: [null] },
    ],
  },
  {
    what: "a single id from before EO-765 is the chat on show of whichever project it is on, and showing another keeps it there",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 5000 });
      r.chat(2, P1, { createdAt: NOW - 1000 });
      r.chat(3, P2, { createdAt: NOW - 2000 });
      r.chat(4, P2, { createdAt: NOW - 1500 });
      r.setting("assist.shownConversationId", CHAT(1));
    },
    calls: [
      { fn: "shownAssistConversation", args: [P1] },
      { fn: "shownAssistConversation", args: [P2] },
      { fn: "resumeAssistRoom", args: [CHAT(3)] },
      { fn: "shownAssistConversation", args: [P1] },
      { fn: "shownAssistConversation", args: [P2] },
    ],
  },
  {
    what: "a stored value that is neither an id nor an object shows the newest",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 5000 });
      r.chat(2, P1, { createdAt: NOW - 1000 });
      r.setting("assist.shownConversationId", [CHAT(1)]);
      r.setting("assist.openOrder", { not: "a list" });
    },
    calls: [
      { fn: "shownAssistConversation", args: [P1] },
      { fn: "orderedAssistConversations", args: [P1] },
    ],
  },
  {
    what: "the open chats with no place come first, newest first, then the placed ones in their places; a drag clamps, keeps other projects' slots and refuses a chat that is not open",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 9000 });
      r.chat(2, P1, { createdAt: NOW - 8000 });
      r.chat(3, P1, { createdAt: NOW - 7000 });
      r.chat(4, P1, { createdAt: NOW - 6000 });
      r.chat(5, P2, { createdAt: NOW - 5000 });
      r.chat(6, P1, { archivedAt: 9 });
      r.chat(7, P_ARCHIVED);
      r.setting("assist.openOrder", [CHAT(3), CHAT(5), CHAT(1), MISSING, CHAT(7), 12, CHAT(6)]);
    },
    calls: [
      { fn: "orderedAssistConversations", args: [P1] },
      { fn: "reorderAssistConversation", args: [CHAT(4), 0] },
      { fn: "orderedAssistConversations", args: [P1] },
      { fn: "reorderAssistConversation", args: [CHAT(1), 99], at: 1 },
      { fn: "reorderAssistConversation", args: [CHAT(2), -3], at: 2 },
      { fn: "reorderAssistConversation", args: [CHAT(3), 1.7], at: 3 },
      { fn: "orderedAssistConversations", args: [P1] },
      { fn: "reorderAssistConversation", args: [CHAT(6), 0] },
      { fn: "reorderAssistConversation", args: [CHAT(7), 0] },
      { fn: "reorderAssistConversation", args: [MISSING, 0] },
      { fn: "reorderAssistConversation", args: [CHAT(5), 0], at: 4 },
      { fn: "orderedAssistConversations", args: [P2] },
      { fn: "listAssistThreads", args: [P1] },
    ],
  },
  {
    what: "an order that names one open chat twice gives the later place, and arranging writes it out whole",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 9000 });
      r.chat(2, P1, { createdAt: NOW - 8000 });
      r.chat(3, P1, { createdAt: NOW - 7000 });
      r.setting("assist.openOrder", [CHAT(1), CHAT(2), CHAT(1)]);
    },
    calls: [
      { fn: "orderedAssistConversations", args: [P1] },
      { fn: "reorderAssistConversation", args: [CHAT(3), 1] },
      { fn: "orderedAssistConversations", args: [P1] },
    ],
  },

  // ── Opening, starting, clearing ───────────────────────────────────
  {
    what: "opening with nothing stale hands back the chat on show and writes nothing",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - DAY });
      r.chat(2, P1, { createdAt: NOW - 2 * DAY });
      r.say(1, 2, { createdAt: NOW - 1000 });
    },
    calls: [
      { fn: "openAssistRoom", args: [P1] },
      { fn: "newAssistRoom", args: [P1] },
    ],
  },
  {
    what: "opening archives every stale chat of every project, keeps the one on show when it is not stale, and says how many it swept",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 1000 });
      r.chat(2, P1, { createdAt: NOW - 10 * DAY });
      r.chat(3, P2, { createdAt: NOW - 10 * DAY });
      r.say(1, 3, { createdAt: NOW - 3 * DAY - 1 });
      r.chat(4, P2, { createdAt: NOW - 10 * DAY });
      r.say(2, 4, { createdAt: NOW - 3 * DAY });
      r.chat(5, P2, { createdAt: NOW - 10 * DAY, spec: ASSIST_SPEC({ resumedAt: NOW - DAY }, { model: "m" }) });
      r.chat(6, P2, { createdAt: NOW - 10 * DAY, spec: ASSIST_SPEC({ resumedAt: "yesterday" }) });
    },
    calls: [{ fn: "openAssistRoom", args: [P1] }, { fn: "liveAssistConversations" }],
  },
  {
    what: "opening on a stale chat on show archives it and shows an empty live one on the project, or a new one",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 10 * DAY });
      r.say(1, 1, { createdAt: NOW - 9 * DAY });
      r.chat(2, P1, { createdAt: NOW - 2 * DAY });
      r.say(2, 2, { createdAt: NOW - 2 * DAY });
      r.chat(3, P1, { createdAt: NOW - DAY });
      r.chat(4, P2, { createdAt: NOW - DAY });
      r.setting("assist.shownConversationId", { [P1]: CHAT(1) });
      r.setting("engine.assistExpiryDays", 4);
    },
    calls: [
      { fn: "openAssistRoom", args: [P1] },
      { fn: "openAssistRoom", args: [P2], at: 1 },
      { fn: "writeAssistExpiryDays", args: [1], at: 2 },
      { fn: "openAssistRoom", args: [P1], at: 3 },
      { fn: "listAssistThreads", args: [P1], at: 4 },
    ],
  },
  {
    what: "opening with no chat at all makes one and shows it; a new room beside a chat somebody spoke in shows an empty one",
    arrange: (r) => r.base(),
    calls: [
      { fn: "openAssistRoom", args: [P1] },
      { fn: "newAssistRoom", args: [P1], at: 1 },
      { fn: "openAssistRoom", args: [P2], at: 2 },
    ],
  },
  {
    what: "a new room shows an empty chat on the project, making one only when there is none; one on another project is not it",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 1000 });
      r.say(1, 1, { createdAt: NOW - 900 });
      r.chat(2, P2, { createdAt: NOW - 800 });
      r.chat(3, P1, { createdAt: NOW - 5000 });
    },
    calls: [
      { fn: "newAssistRoom", args: [P1] },
      { fn: "newAssistRoom", args: [P1], at: 1 },
      { fn: "newAssistRoom", args: [null], at: 2 },
      { fn: "freshAssistRoom", args: [P2], at: 3 },
      { fn: "freshAssistRoom", args: [P_BARE], at: 4 },
    ],
  },
  {
    what: "clear: with nothing on show it shows an empty chat, an empty one on show is shown again, and one somebody spoke in is archived and replaced",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 1000 });
      r.chat(2, P2, { createdAt: NOW - 1000 });
      r.say(1, 2, { createdAt: NOW - 500 });
    },
    calls: [
      { fn: "clearAssistRoom", args: [P1] },
      { fn: "clearAssistRoom", args: [P2], at: 1 },
      { fn: "clearAssistRoom", args: [P2], at: 2 },
      { fn: "clearAssistRoom", args: [P_BARE], at: 3 },
      { fn: "listAssistThreads", args: [P2], at: 4 },
    ],
  },

  // ── The list, and going back ──────────────────────────────────────
  {
    what: "the list: open chats in their places, then put-away ones somebody spoke in by activity, each titled by its first word, an engine brief, or Attachments",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 9000 });
      r.say(1, 1, { body: "\n   \n  How do I add a QA step?  \nAnd more", createdAt: NOW - 8000 });
      r.chat(2, P1, { createdAt: NOW - 7000 });
      r.say(2, 2, { authorType: "engine", body: "You asked for a brief.", createdAt: NOW - 7000 });
      r.say(3, 2, { authorType: "agent", body: "Agent", createdAt: NOW - 6900 });
      r.chat(3, P1, { createdAt: NOW - 6000 });
      r.chat(4, P1, { createdAt: NOW - 20 * DAY, archivedAt: 10 });
      r.say(4, 4, { body: `${"A very long first line about pipelines, ".repeat(3)}and the rest`, createdAt: NOW - 19 * DAY });
      r.chat(5, P1, { createdAt: NOW - 30 * DAY, archivedAt: 10 });
      r.say(5, 5, { body: "  \n ", createdAt: NOW - 29 * DAY });
      r.chat(6, P1, { createdAt: NOW - 30 * DAY, archivedAt: 10 });
      r.say(6, 6, { authorType: "agent", body: "Only the agent", createdAt: NOW - 29 * DAY });
      r.chat(7, null, { createdAt: NOW - 40 * DAY, archivedAt: 10 });
      r.say(7, 7, { body: `Ünïcode — ✓ ${"x".repeat(75)} 🚀 end`, createdAt: NOW - 39 * DAY });
      r.chat(8, P1, { createdAt: NOW - 40 * DAY, archivedAt: 10 });
      r.say(8, 8, { body: "Under a question", parentId: COMMENT(7), createdAt: NOW - 39 * DAY });
      r.say(9, 8, { body: "At the top", createdAt: NOW - 38 * DAY });
      r.chat(9, P_ARCHIVED, { createdAt: NOW - 1000 });
      r.chat(10, P2, { createdAt: NOW - 1000 });
      r.chat(11, P1, { createdAt: NOW - 30 * DAY, archivedAt: 10 });
      r.say(10, 11, { body: "Same moment", createdAt: NOW - 29 * DAY });
      r.setting("assist.openOrder", [CHAT(2)]);
      r.setting("assist.shownConversationId", { [P1]: CHAT(3) });
    },
    calls: [
      { fn: "listAssistThreads", args: [P1] },
      { fn: "listAssistThreads", args: [P2] },
      { fn: "listAssistThreads", args: [null] },
      { fn: "listAssistThreads", args: [P_ARCHIVED] },
    ],
  },
  {
    what: "going back: refused for what is not a chat and for one on an archived project; the one on show is handed back; another is shown with being picked up as its last word; a put-away one is restored and placed last",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { createdAt: NOW - 1000 });
      r.chat(2, P1, { createdAt: NOW - 2000, spec: ASSIST_SPEC({ boards: [] }, { model: "m" }) });
      r.chat(3, P1, { createdAt: NOW - 20 * DAY, archivedAt: 10, spec: "odd" });
      r.chat(4, P_ARCHIVED, { createdAt: NOW - 1000 });
      r.chat(5, P1, { stepId: "architecture" });
      r.chat(6, P2, { createdAt: NOW - 20 * DAY, archivedAt: 10 });
      r.setting("assist.openOrder", [CHAT(2), CHAT(1)]);
    },
    calls: [
      { fn: "resumeAssistRoom", args: [MISSING] },
      { fn: "resumeAssistRoom", args: [CHAT(5)] },
      { fn: "resumeAssistRoom", args: [CHAT(4)] },
      { fn: "resumeAssistRoom", args: [CHAT(1)], at: 1 },
      { fn: "resumeAssistRoom", args: [CHAT(2)], at: 2 },
      { fn: "resumeAssistRoom", args: [CHAT(3)], at: 3 },
      { fn: "orderedAssistConversations", args: [P1], at: 4 },
      { fn: "resumeAssistRoom", args: [CHAT(6)], at: 5 },
      { fn: "openAssistRoom", args: [P1], at: 6 },
    ],
  },

  // ── Boards ────────────────────────────────────────────────────────
  {
    what: "a board is pinned to the message it was sent from, verified, kept only where it changed, and a turn reads the one standing at its initiating comment",
    arrange: (r) => {
      r.base();
      r.chat(1, P1, { spec: { model: "kept", assist: { reasoningEffort: "high", boards: [{ from: COMMENT(1), pipelineId: PIPE }, { from: "", pipelineId: PIPE }, "junk", { from: COMMENT(9), pipelineId: "" }] } } });
      r.run(1, 1, { initiationId: COMMENT(3) });
      r.run(2, 1, { initiationId: COMMENT(0) });
      r.run(3, 1, { initiationId: null });
      r.run(4, 1, { initiationId: COMMENT(6) });
    },
    calls: [
      { fn: "assistBoards", args: [CHAT(1)] },
      { fn: "recordAssistBoard", args: [CHAT(1), COMMENT(2), PIPE] },
      { fn: "recordAssistBoard", args: [CHAT(1), COMMENT(4), PIPE_GONE], at: 1 },
      { fn: "recordAssistBoard", args: [CHAT(1), COMMENT(5), null], at: 2 },
      { fn: "recordAssistBoard", args: [CHAT(1), COMMENT(6), PIPE], at: 3 },
      { fn: "recordAssistBoard", args: [CHAT(1), COMMENT(5), PIPE], at: 4 },
      { fn: "assistBoards", args: [CHAT(1)] },
      { fn: "assistBoardFor", args: [CHAT(1), RUN(1)] },
      { fn: "assistBoardFor", args: [CHAT(1), RUN(2)] },
      { fn: "assistBoardFor", args: [CHAT(1), RUN(3)] },
      { fn: "assistBoardFor", args: [CHAT(1), RUN(4)] },
      { fn: "assistBoardFor", args: [CHAT(1), MISSING] },
      { fn: "assistBoardFor", args: [CHAT(1), null] },
    ],
  },
  {
    what: "a board recorded on a chat with no spec, an odd spec, or a room that is not an object; and on a conversation that is not there",
    arrange: (r) => {
      r.base();
      r.chat(1, P1);
      r.chat(2, P1, { spec: ["a"] });
      r.chat(3, P1, { spec: { assist: "flat", other: 1 } });
    },
    calls: [
      { fn: "recordAssistBoard", args: [CHAT(1), COMMENT(1), PIPE] },
      { fn: "recordAssistBoard", args: [CHAT(2), COMMENT(1), null] },
      { fn: "recordAssistBoard", args: [CHAT(3), COMMENT(1), PIPE] },
      { fn: "recordAssistBoard", args: [{ id: MISSING, spec: null }, COMMENT(1), PIPE] },
      { fn: "assistBoards", args: [{ id: MISSING, spec: { assist: { boards: "nope" } } }] },
    ],
  },

  // ── The thread, and which comments are an assist turn's cards ─────
  {
    what: "the thread in (createdAt, id) order: what a run's agent posted, what was filed under a comment, the run and what it returned; a proposal of an assist run",
    arrange: (r) => {
      r.base();
      r.chat(1, P1);
      r.run(1, 1, { result: { parsed: { message: "Hello" }, raw: "x" } });
      r.run(2, 1, { action: "scenario", result: { message: "" } });
      r.run(3, 1, { result: "not an object" });
      r.run(4, 1, { result: [1] });
      r.say(1, 1, { body: "Question", createdAt: NOW - 100 });
      r.say(3, 1, { authorType: "agent", runId: RUN(1), parentId: COMMENT(1), body: "Reply", createdAt: NOW - 50 });
      r.say(2, 1, { authorType: "agent", runId: RUN(1), kind: "decision", parentId: COMMENT(1), body: "Card", createdAt: NOW - 50 });
      r.say(4, 1, { authorType: "engine", runId: RUN(1), body: "Turn stopped.", createdAt: NOW - 40 });
      r.say(5, 1, { kind: "approval", parentId: COMMENT(2), body: "Done", createdAt: NOW - 30 });
      r.say(6, 1, { authorType: "agent", runId: RUN(2), kind: "decision", body: "Scenario card", createdAt: NOW - 20 });
      r.say(7, 1, { authorType: "agent", runId: null, kind: "decision", body: "No run", createdAt: NOW - 10 });
      r.say(8, 1, { authorType: "agent", runId: MISSING, kind: "decision", body: "Gone run", createdAt: NOW - 5 });
    },
    calls: [
      {
        fn: "threadOf",
        args: [
          CHAT(1),
          [
            ["comments"],
            ["find", COMMENT(2)],
            ["find", MISSING],
            ["agentCommentsOf", RUN(1)],
            ["agentCommentsOf", null],
            ["agentCommentsOf", RUN(2)],
            ["under", COMMENT(1)],
            ["under", COMMENT(2)],
            ["under", MISSING],
            ["run", RUN(1)],
            ["run", null],
            ["run", MISSING],
            ["output", RUN(1), "RespondOutputSchema"],
            ["output", RUN(1), "RespondOutputSchema"],
            ["output", RUN(2), "RespondOutputSchema"],
            ["output", RUN(4), "RespondOutputSchema"],
            ["output", null, "RespondOutputSchema"],
            ["output", MISSING, "RespondOutputSchema"],
          ],
        ],
      },
      { fn: "threadOf", args: [CHAT(1), [["output", RUN(3), "RespondOutputSchema"]]] },
      { fn: "threadOf", args: [MISSING, [["comments"], ["agentCommentsOf", RUN(1)]]] },
      { fn: "outputOf", args: [RUN(1), "RespondOutputSchema"] },
      { fn: "outputOf", args: [RUN(2), "RespondOutputSchema"] },
      { fn: "outputOf", args: [RUN(3), "RespondOutputSchema"] },
      { fn: "outputOf", args: [null, "RespondOutputSchema"] },
      { fn: "runOf", args: [RUN(2)] },
      { fn: "runOf", args: [MISSING] },
      { fn: "runOf", args: [null] },
      { fn: "isAssistProposal", args: [COMMENT(2), false] },
      { fn: "isAssistProposal", args: [COMMENT(2), true] },
      { fn: "isAssistProposal", args: [COMMENT(3), true] },
      { fn: "isAssistProposal", args: [COMMENT(6), false] },
      { fn: "isAssistProposal", args: [COMMENT(6), true] },
      { fn: "isAssistProposal", args: [COMMENT(7), true] },
      { fn: "isAssistProposal", args: [COMMENT(8), false] },
    ],
  },
  {
    what: "a turn's drafts are its draft and then its alternatives, and none without a draft",
    arrange: (r) => r.base(),
    calls: [
      { fn: "draftsOf", args: [{ message: "m" }] },
      { fn: "draftsOf", args: [{ message: "m", draft: { steps: [] } }] },
      { fn: "draftsOf", args: [{ message: "m", draft: { steps: [1] }, alternatives: [{ steps: [2] }, { steps: [3] }] }] },
      { fn: "draftsOf", args: [{ message: "m", draft: { steps: [1] }, alternatives: null }] },
    ],
  },
  {
    what: "a test-case write on an approved module is refused unless a scenario turn about it is running; other tools, unapproved, deleted and unknown modules go through",
    arrange: (r) => {
      r.base();
      r.module(1);
      r.module(2, { approvedAt: null });
      r.module(3, { archivedAt: 20 });
      r.module(4);
      r.moduleTest(1, 1);
      r.moduleTest(4, 4);
      r.chat(1, P1, { stepId: "scenario", spec: { scenario: { moduleId: MODULE(4) } } });
      r.run(1, 1, { action: "scenario", status: "running" });
      r.chat(2, P1, { stepId: "scenario", spec: { scenario: { moduleId: MODULE(1) } } });
      r.run(2, 2, { action: "scenario", status: "queued" });
    },
    calls: [
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_save", { moduleId: MODULE(1) }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_delete", { id: CASE(1) }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_delete", { id: "" }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_delete", { id: MISSING }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_save", { moduleId: MODULE(2) }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_save", { moduleId: MODULE(3) }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_save", { moduleId: MODULE(4) }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_delete", { id: CASE(4) }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_save", { moduleId: MISSING }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_save", { moduleId: 7 }] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_test_save", null] },
      { fn: "approvedModuleTestWriteRefusal", args: ["module_save", { moduleId: MODULE(1) }] },
    ],
  },  // ── Command-line tool cards ───────────────────────────────────────
  {
    what: "CLI cards: an add refused for a command the catalogue runs or a draft it would refuse; a give or take refused for a gone agent or CLI, an archived CLI, or a tick already in place",
    arrange: cliArrange,
    calls: [
      { fn: "isCliToolCard", args: [{ kind: "cliToolAdd" }] },
      { fn: "isCliToolCard", args: [{ kind: "pipelineExport", pipelineId: PIPE }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAdd", name: "GitHub", command: "  gh ", description: "" }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAdd", name: "Old", command: "old-tool", description: "" }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAdd", name: "", command: "bin/thing", description: "" }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAdd", name: "jq", command: "jq", description: "JSON" }] },
      { fn: "cliToolAddProblem", args: [{ name: "Old", command: " old-tool ", description: "" }] },
      { fn: "cliToolAddProblem", args: [{ name: "x".repeat(200), command: "/usr/bin/x", description: "d".repeat(2000) }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: GONE_AGENT, cliToolId: CLI(1), attached: true }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: MISSING, cliToolId: CLI(1), attached: true }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: MISSING, attached: true }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: CLI(2), attached: true }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: CLI(2), attached: false }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: CLI(1), attached: true }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: CLI(1), attached: false }] },
      { fn: "cliToolCardRefusal", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: CLI(3), attached: true }] },
    ],
  },
  {
    what: "CLI cards say what they do in prose, and show what EO reads now",
    arrange: cliArrange,
    calls: [
      { fn: "cliToolCardBody", args: [{ kind: "cliToolAdd", name: " jq ", command: " jq", description: " JSON on the command line " }] },
      { fn: "cliToolCardBody", args: [{ kind: "cliToolAdd", name: "jq", command: "jq", description: "  " }] },
      { fn: "cliToolCardBody", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: CLI(1), attached: true }] },
      { fn: "cliToolCardBody", args: [{ kind: "cliToolAttach", agentId: MISSING, cliToolId: MISSING, attached: false }] },
      { fn: "cliToolCardDetail", args: [{ kind: "cliToolAdd", name: " jq ", command: " jq ", description: " d " }, { installed: true, path: "/usr/bin/jq" }] },
      { fn: "cliToolCardDetail", args: [{ kind: "cliToolAdd", name: "", command: "gh", description: " d " }, null] },
      { fn: "cliToolCardDetail", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: CLI(1), attached: false }, null] },
      { fn: "cliToolCardDetail", args: [{ kind: "cliToolAttach", agentId: GONE_AGENT, cliToolId: CLI(1), attached: false }, null] },
      { fn: "cliToolCardDetail", args: [{ kind: "cliToolAttach", agentId: BUILDER, cliToolId: MISSING, attached: false }, null] },
    ],
  },
  {
    what: "an assign card: refused for a taken or broken add, a gone agent, a command named where an id belongs, an unknown id or word, an archived give, or nothing to change; else drawn, said, pressed and reported",
    arrange: cliArrange,
    calls: [
      { fn: "cliToolCardRefusal", args: [assign({ add: [{ name: "GitHub", command: "gh", description: "" }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ add: [{ name: "Old", command: "old-tool", description: "" }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ add: [{ name: "  ", command: "a/b", description: "" }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ add: [{ name: "", command: "", description: "" }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ agents: [{ agentId: GONE_AGENT, give: [CLI(1)], take: [] }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ agents: [{ agentId: BUILDER, give: ["gh"], take: [] }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ agents: [{ agentId: BUILDER, give: [MISSING], take: [] }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ agents: [{ agentId: BUILDER, give: ["what"], take: [] }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ agents: [{ agentId: BUILDER, give: [CLI(3)], take: [] }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ agents: [{ agentId: BUILDER, give: [CLI(2)], take: [CLI(1)] }] })] },
      { fn: "cliToolCardRefusal", args: [assign({ agents: [{ agentId: BUILDER, give: [CLI(1)], take: [CLI(2)] }] })] },
      { fn: "cliToolCardRefusal", args: [WIDE] },
      { fn: "cliToolCardBody", args: [WIDE] },
      { fn: "cliToolCardBody", args: [assign({ add: [{ name: "jq", command: "jq", description: "JSON" }] })] },
      { fn: "cliToolCardBody", args: [assign({ add: [{ name: "jq", command: "jq", description: "" }, { name: "rg", command: "rg", description: "Search" }] })] },
      { fn: "cliToolsAssignDetail", args: [WIDE, [{ installed: true }]] },
      { fn: "cliToolsAssignDetail", args: [assign({ add: [{ name: "", command: "x/y", description: "  d  " }], agents: [{ agentId: GONE_AGENT, give: [CLI(3)], take: [] }] }), []] },
      { fn: "cliToolsAssignPress", args: [WIDE, null] },
      { fn: "cliToolsAssignPress", args: [WIDE, { adds: [" jq "], rows: [{ agentId: BUILDER, cli: CLI(1) }] }] },
      { fn: "cliToolsAssignPress", args: [assign({ agents: [{ agentId: BUILDER, give: [CLI(2)], take: [CLI(1)] }] }), { rows: [] }] },
      {
        fn: "cliToolsAssignedSaid",
        args: [
          { unticked: ["adding “jq” (`jq`)"], already: ["Builder already had “GitHub CLI”"] },
          {
            added: [{ id: CLI(9), name: "jq", command: "jq" }],
            ticks: [
              { agentId: BUILDER, cliToolId: CLI(2), attached: true },
              { agentId: BUILDER, cliToolId: CLI(9), attached: true },
              { agentId: BUILDER, cliToolId: CLI(1), attached: false },
              { agentId: MISSING, cliToolId: MISSING, attached: false },
            ],
          },
        ],
      },
      { fn: "cliToolsAssignedSaid", args: [{ unticked: [], already: [] }, { added: [{ id: CLI(9), name: "jq", command: "jq" }], ticks: [] }] },
      { fn: "cliToolsAssignedSaid", args: [{ unticked: [], already: [] }, { added: [], ticks: [{ agentId: BUILDER, cliToolId: CLI(1), attached: false }] }] },
    ],
  },
];


/** Every function this recording ports, each of which some case calls. */
const ASSIST_FUNCTIONS = [
  "readAssistExpiryDays",
  "writeAssistExpiryDays",
  "openAssistConversation",
  "assistChatProjectId",
  "liveAssistConversations",
  "shownAssistConversation",
  "orderedAssistConversations",
  "reorderAssistConversation",
  "openAssistRoom",
  "newAssistRoom",
  "clearAssistRoom",
  "freshAssistRoom",
  "listAssistThreads",
  "resumeAssistRoom",
  "assistBoards",
  "recordAssistBoard",
  "assistBoardFor",
  "isAssistProposal",
  "draftsOf",
  "approvedModuleTestWriteRefusal",
  "threadOf",
  "outputOf",
  "runOf",
  "isCliToolCard",
  "cliToolAddProblem",
  "cliToolCardRefusal",
  "cliToolCardDetail",
  "cliToolCardBody",
  "cliToolsAssignDetail",
  "cliToolsAssignPress",
  "cliToolsAssignedSaid",
];

/** The schemas a recorded question names. */
const SCHEMAS = { RespondOutputSchema } as const;

function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  const item = (given: unknown): Item => {
    if (typeof given !== "string") return given as Item;
    const found = getItem(db, given as Uuid);
    if (found === undefined) throw new Error(`no item ${given}`);
    return found;
  };
  const schema = (name: keyof typeof SCHEMAS) => SCHEMAS[name];
  return {
    readAssistExpiryDays: () => readAssistExpiryDays(db),
    writeAssistExpiryDays: (days: number) => writeAssistExpiryDays(db, days),
    openAssistConversation: (projectId: string | null) => openAssistConversation(db, projectId as Uuid | null),
    assistChatProjectId: (itemId: string) => assistChatProjectId(db, item(itemId)),
    liveAssistConversations: (...args: (string | null)[]) => (args.length === 0 ? liveAssistConversations(db) : liveAssistConversations(db, args[0] as Uuid | null)),
    shownAssistConversation: (projectId: string | null) => shownAssistConversation(db, projectId as Uuid | null),
    orderedAssistConversations: (projectId: string | null) => orderedAssistConversations(db, projectId as Uuid | null),
    reorderAssistConversation: (conversationId: string, index: number) => reorderAssistConversation(db, conversationId as Uuid, index),
    openAssistRoom: (projectId: string | null) => openAssistRoom(db, projectId as Uuid | null),
    newAssistRoom: (projectId: string | null) => newAssistRoom(db, projectId as Uuid | null),
    clearAssistRoom: (projectId: string | null) => clearAssistRoom(db, projectId as Uuid | null),
    freshAssistRoom: (projectId: string | null) => freshAssistRoom(db, projectId as Uuid | null),
    listAssistThreads: (projectId: string | null) => listAssistThreads(db, projectId as Uuid | null),
    resumeAssistRoom: (conversationId: string) => resumeAssistRoom(db, conversationId as Uuid),
    assistBoards: (itemId: unknown) => assistBoards(item(itemId)),
    recordAssistBoard: (itemId: unknown, from: string, pipelineId: string | null) => recordAssistBoard(db, item(itemId), from, pipelineId),
    assistBoardFor: (itemId: unknown, runId: string | null) => assistBoardFor(db, item(itemId), runId as Uuid | null),
    isAssistProposal: (commentId: string, withThread: boolean) => {
      const comment = getComment(db, commentId as Uuid);
      if (comment === undefined) throw new Error(`no comment ${commentId}`);
      return isAssistProposal(db, comment, withThread ? threadOf(db, comment.itemId) : undefined);
    },
    draftsOf: (output: AssistOutput) => draftsOf(output),
    approvedModuleTestWriteRefusal: (tool: string, args: unknown) => approvedModuleTestWriteRefusal(db, tool, args),
    threadOf: (conversationId: string, questions: [string, ...unknown[]][]) => {
      const thread = threadOf(db, conversationId as Uuid);
      return questions.map(([question, first, second]) => {
        switch (question) {
          case "comments":
            return thread.comments;
          case "find":
            return thread.find(first as string) ?? null;
          case "agentCommentsOf":
            return thread.agentCommentsOf(first as string | null);
          case "under":
            return thread.under(first as string);
          case "run":
            return thread.run(first as Uuid | null) ?? null;
          case "output":
            return thread.output(first as Uuid | null, schema(second as keyof typeof SCHEMAS));
          default:
            throw new Error(`no question ${question}`);
        }
      });
    },
    outputOf: (runId: string | null, name: keyof typeof SCHEMAS) => outputOf(db, runId as Uuid | null, schema(name)),
    runOf: (runId: string | null) => runOf(db, runId as Uuid | null),
    isCliToolCard: (card: CliToolCard) => isCliToolCard(card),
    cliToolAddProblem: (card: Parameters<typeof cliToolAddProblem>[1]) => cliToolAddProblem(db, card),
    cliToolCardRefusal: (card: CliToolCard) => cliToolCardRefusal(db, card),
    cliToolCardDetail: (card: Parameters<typeof cliToolCardDetail>[1], detection: Parameters<typeof cliToolCardDetail>[2]) => cliToolCardDetail(db, card, detection),
    cliToolCardBody: (card: CliToolCard) => cliToolCardBody(db, card),
    cliToolsAssignDetail: (card: Parameters<typeof cliToolsAssignDetail>[1], detections: Parameters<typeof cliToolsAssignDetail>[2]) => cliToolsAssignDetail(db, card, detections),
    cliToolsAssignPress: (card: Parameters<typeof cliToolsAssignPress>[1], unticked: CliToolsUnticked | null) => cliToolsAssignPress(db, card, unticked ?? undefined),
    cliToolsAssignedSaid: (press: CliToolsAssignPress, applied: Parameters<typeof cliToolsAssignedSaid>[2]) => cliToolsAssignedSaid(db, press, applied),
  };
}

let handle: DbHandle;
/** The rows of a migrated database every case starts from. */
let born: Record<string, unknown[]>;
const db = (): Db => handle.db;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  // Only what a case needs and what holds no moment of its own: the seeded `discussions` pipeline
  // with its off-board steps, and the key counters. The rest a migrated database is born with
  // carries the time it was born and ids minted then.
  const seeded = snapshot(handle.db, TABLES);
  const discussions = (row: unknown): boolean => {
    const fields = row as Record<string, unknown>;
    return fields["id"] === "discussions" || fields["pipeline_id"] === "discussions";
  };
  born = {
    pipelines: (seeded["pipelines"] ?? []).filter(discussions),
    pipeline_steps: (seeded["pipeline_steps"] ?? []).filter(discussions),
    step_routes: (seeded["step_routes"] ?? []).filter(discussions),
    key_counters: seeded["key_counters"] ?? [],
  };
});

afterAll(() => {
  handle.close();
});

function insertRows(target: Db, table: string, tableRows: unknown[]): void {
  for (const row of tableRows as Record<string, unknown>[]) {
    const columns = Object.keys(row);
    target.run(
      sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
        columns.map((column) => sql.identifier(column)),
        sql`, `,
      )}) VALUES (${sql.join(
        columns.map((column) => sql`${row[column]}`),
        sql`, `,
      )})`,
    );
  }
}

function record(target: Db, recordedCase: Case): unknown {
  target.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) target.run(sql.raw(`DELETE FROM "${table}"`));
  for (const table of TABLES) insertRows(target, table, born[table] ?? []);
  recordedCase.arrange(rows(target));
  target.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(target, TABLES);

  const heard: { fired: unknown[]; effects: unknown[]; pushes: unknown[] } = { fired: [], effects: [], pushes: [] };
  const stops = [
    onCommentPosted(target, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(target, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onCommentsRemoved(target, (itemId) => heard.fired.push({ bus: "commentsRemoved", itemId })),
    onMentionSettled(target, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(target, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    observeShellEffects(target, new Set(), (effect) => heard.effects.push(effect)),
    onPush("messages:changed", (payload) => heard.pushes.push({ channel: "messages:changed", payload })),
    onPush("config:changed", (payload) => heard.pushes.push({ channel: "config:changed", payload })),
  ];

  const table = functions(target);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = NOW + (call.at ?? 0);
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      heard.fired = [];
      heard.effects = [];
      heard.pushes = [];
      const recorded: Recorded = { fn: call.fn, args, now, fired: [], effects: [], pushes: [] };
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = JSON.parse(JSON.stringify(returned)) as unknown;
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      recorded.fired = heard.fired;
      recorded.effects = heard.effects;
      recorded.pushes = heard.pushes;
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    for (const stop of stops) stop();
  }
  const steady = steadied(calls, tables, snapshot(target, TABLES));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what the assistant's room does, as apps/shell's roles must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  // Every function this recording ports is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...ASSIST_FUNCTIONS].sort());
  holdTo("ported-roles-assist.json", { functions: ASSIST_FUNCTIONS, tables: TABLES, cases });
});
