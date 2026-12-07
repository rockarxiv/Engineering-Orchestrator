import { ipcContract, type IpcChannel } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { assignItem, claimItem, takeOverItem } from "../ipc/domainCommands.js";
import { observeShellEffects } from "../ipc/shellEffects.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * The writes of items:*, comments:*, attachments:*, mentions:*, messages:* and inbox:* the shell
 * makes in Rust, as the TypeScript backend makes them: the answer, the rows they leave, the
 * pushes they send and the effects they announce, for rust/eo-core/src/ported/items_writes.rs
 * (rust/eo-core/src/ported/PORTING.md, "Writes").
 *
 * Held beside the cases: every candidate, sorted into the ported, the left (items_writes.rs says
 * why, channel by channel) and the reads (weighed in items.rs), so a write added to one of these
 * groups changes the recording, and apps/shell's `cargo test` fails until items_writes.rs has said
 * what becomes of it.
 *
 * Two things about the recording are not the handler's own, and are taken out of it here:
 *
 * - The push the engine makes when it hears of a posted comment (`onCommentPosted` →
 *   `announceItem`, an `items:changed` for the comment's item). It is the listener's, which the
 *   backend runs when it applies the `commentPosted` effect the Rust handler announces; the effect
 *   stands for it. The engine coalesces those per item over 150ms, so each write that posts a
 *   comment waits out the window first, and the push is required to be there before it is taken.
 *   The other listeners write nothing on these cases' items; a comment on an item of a project
 *   handed to the organisation is one the outbound queue would queue a record command for, which
 *   is the listener's write, not the handler's, so no case posts on one.
 * - `messages:answer` and `messages:dismiss` on a message copied from the organisation's record,
 *   and an answer to a message whose answering sets something off (a skipped job's occurrence, a
 *   template update's agent choice): those are handed back to the backend (`with_partial`), so
 *   there is no Rust answer to hold them to. apps/shell's own test holds the hand-back.
 *
 * A case whose rows hold a minted id inside a JSON text (the Jira outbox entry's payload names the
 * comment) is kept under `embedded`: `replay_writes` renames whole ids only, and the Rust test
 * replays those with the embedded ids renamed too.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const PREFIXES = ["items:", "comments:", "attachments:", "mentions:", "messages:", "inbox:"];

/**
 * The channels of these groups that only read the database, and so are no write's to port:
 * rust/eo-core/src/ported/items.rs is where they are weighed.
 */
const READS = new Set([
  "items:list",
  "items:listArchived",
  "items:get",
  "items:getSections",
  "items:earlierComments",
  "items:brief",
  "items:resolveKey",
  "items:waitSteps",
  "items:authority",
  "inbox:list",
  "mentions:open",
  "attachments:preview",
]);

/** The writes made in Rust (items_writes.rs, `CHANNELS`). */
const PORTED = new Set([
  "items:setArchived",
  "items:setOutput",
  "comments:setPinned",
  "messages:answer",
  "messages:dismiss",
  "items:claim",
  "items:takeOver",
  "items:assign",
  "items:moveToVersion",
  "items:update",
]);

/** Every table these channels read or write. */
const TABLES = [
  "app_settings",
  "people",
  "devices",
  "projects",
  "workspaces",
  "item_types",
  "items",
  "item_extensions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "outbox",
  "messages",
  "jobs",
  "job_occurrences",
  "agents",
  "record_commands",
];
/**
 * …and, for who holds an item, what decides whether it may change hands: the step it stands on,
 * as its own version has it, and the group that step waits on.
 */
const HELD_TABLES = [...TABLES, "pipelines", "pipeline_steps", "pipeline_versions", "groups", "group_members"];
const NOW = 1_750_000_000_000;

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const LOCAL_PERSON_ID = "01a0a0af-6d78-73d8-9954-953391d30f68";
const ANNA = id(0xa1);
const DANA = id(0xa2);
const DEVICE = id(0xd1);
const ORPHAN_DEVICE = id(0xd2);
const PROJECT = id(0x91);
const WORKSPACE = id(0x81);
const TYPE = id(0x71);
const TYPE_GONE = id(0x7f);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const MESSAGE = (n: number): string => id(0x3000 + n);
const ITEM_GONE = id(0x1fff);
const COMMENT_GONE = id(0x2fff);
const MESSAGE_GONE = id(0x3fff);
const AGENT = id(0xe1);
const ARCHIVED_AGENT = id(0xe2);
const BOSS = id(0xa3);
const NAMELESS = id(0xa4);
const STRANGER = id(0xee);
const DANA_DEVICE = id(0xd3);
const BOSS_DEVICE = id(0xd4);
const PIPE = id(0x51);
const GROUP = id(0x55);
const GROUP_GONE = id(0x5f);
const VERSION_OLD = id(0x5a);
const VERSION_CURRENT = id(0x5b);
const S_AGENT = id(0x61);
const S_GROUP = id(0x62);
const S_NOBODY = id(0x63);
const S_LOST = id(0x64);

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;

/**
 * A case with the ids its writes minted (`uuidv7()`, random past the frozen clock) renamed, in
 * the order they first appear, to fixed ids of the same shape, so the recording is the same on
 * every run. An id the case arranged or asked with is kept: apps/shell's `replay_writes` matches
 * minted ids by order of appearance. An id inside a longer string (a JSON column) is renamed too.
 */
function steadied(recorded: RecordedWriteCase): RecordedWriteCase {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(recorded.tables);
  for (const asked of recorded.calls) collect(asked.payload);
  // An id inside an arranged JSON column is as known as a column holding one.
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
    ...recorded,
    calls: recorded.calls.map((asked) => ({
      ...asked,
      result: rename(asked.result),
      pushes: rename(asked.pushes) as RecordedWrite["pushes"],
      effects: rename(asked.effects) as unknown[],
    })),
    after: rename(recorded.after) as RecordedWriteCase["after"],
  };
}

/** Whether a minted id sits inside a longer string anywhere the write left or said. */
function embedsMinted(recorded: RecordedWriteCase): boolean {
  const inside = (value: unknown): boolean => {
    if (typeof value === "string") return !UUID.test(value) && /0000ffff-0000-7000-8000-\d{12}/.test(value);
    if (Array.isArray(value)) return value.some(inside);
    if (typeof value === "object" && value !== null) return Object.values(value).some(inside);
    return false;
  };
  return inside(recorded.calls) || inside(recorded.after);
}

/** The channels whose writes post a comment, which the engine announces (see the top of the file). */
const POSTS = new Set(["items:setOutput", "items:claim", "items:takeOver", "items:assign"]);

/** The channels whose replica branch is recorded under `replica`. */
type AskedOfTheRecord = "items:claim" | "items:takeOver" | "items:assign";

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
  // Nothing may dispatch the items these cases arrange.
  await backend.invoke("engine:pause", { cancelRunning: true });
});

afterAll(async () => {
  await backend.stop();
});

/** Rows, written raw with fixed ids and times. */
function rows(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    person(personId: string, name: string, createdAt = 10): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${personId}, ${name}, ${createdAt}, 0)`);
    },
    device(deviceId: string, personId: string): void {
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${deviceId}, ${personId}, 'laptop', ${`hash-${deviceId}`}, 10)`);
    },
    project(projectId: string): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (${projectId}, 'Shop', 'SHOP', ${null}, 1, 1)`);
    },
    workspace(): void {
      db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`);
    },
    type(): void {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
    },
    item(n: number, fields: { typeId?: string; projectId?: string | null; workspaceId?: string | null; archivedAt?: number | null; spec?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, workspace_id, spec, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${fields.typeId ?? TYPE}, ${`Item ${n}`}, ${fields.projectId === undefined ? PROJECT : fields.projectId}, ${fields.workspaceId ?? null}, ${fields.spec === undefined ? "{}" : fields.spec}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    extension(n: number, extension: string, data: string): void {
      db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(n)}, ${extension}, ${data}, 20)`);
    },
    comment(
      n: number,
      itemN: number,
      fields: { kind?: string; createdAt?: number; pinned?: number; pinnedAt?: number | null; options?: string | null; authorType?: string; parentId?: string | null; body?: string } = {},
    ): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${fields.authorType ?? "agent"}, ${null}, ${null}, ${fields.parentId ?? null}, ${fields.body ?? `Comment ${n}`}, ${fields.kind ?? "note"},
                    ${fields.options ?? null}, '[]', ${fields.pinned ?? 0}, ${fields.pinnedAt ?? null}, ${fields.createdAt ?? 30})`,
      );
    },
    mention(commentN: number, targetId: string, status = "open"): void {
      db.run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by) VALUES (${COMMENT(commentN)}, 'human', ${targetId}, ${status}, ${null})`);
    },
    jiraLink(commentN: number): void {
      db.run(sql`INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (${COMMENT(commentN)}, '10042')`);
    },
    attachment(n: number, commentN: number, itemN: number): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${id(0x4000 + n)}, ${ITEM(itemN)}, ${COMMENT(commentN)}, '/files/a.png', 'a.png', 'image/png', 12, 1, 31)`,
      );
    },
    agent(): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${AGENT}, 'Reviewer', 'reviewer', 'test', 'm', 'x', '{}', 1, 0)`);
    },
    archivedAgent(): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at) VALUES (${ARCHIVED_AGENT}, 'Old Hand', 'archived', 'test', 'm', 'x', '{}', 1, 0, 5)`,
      );
    },
    admin(personId: string, name: string): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${personId}, ${name}, 40, 1)`);
    },
    pipeline(currentVersionId: string | null = VERSION_CURRENT): void {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at, current_version_id) VALUES (${PIPE}, ${PROJECT}, 'Delivery', 1, 1, ${currentVersionId})`);
    },
    step(stepId: string, position: number, name: string, type: string, ownerGroupId: string | null = null): void {
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, owner_group_id) VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${ownerGroupId})`);
    },
    version(versionId: string, number: number, steps: unknown): void {
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules) VALUES (${versionId}, ${PIPE}, ${number}, ${JSON.stringify(steps)}, '[]', ${null}, 1, '[]')`);
    },
    group(groupId: string, members: string[]): void {
      db.run(sql`INSERT INTO groups (id, name, created_at) VALUES (${groupId}, 'Support', 1)`);
      for (const member of members) db.run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${groupId}, ${member})`);
    },
    /** An item standing on a step, held by somebody or nobody. */
    held(n: number, fields: { stepId?: string | null; pipelineId?: string | null; versionId?: string | null; assigneeId?: string | null; projectId?: string | null; typeId?: string; archivedAt?: number | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, project_id, spec, pipeline_id, step_id, pipeline_version_id, assignee_id, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${fields.typeId ?? TYPE}, ${`Item ${n}`}, ${fields.projectId === undefined ? PROJECT : fields.projectId}, '{}',
                    ${fields.pipelineId === undefined ? PIPE : fields.pipelineId}, ${fields.stepId === undefined ? S_AGENT : fields.stepId}, ${fields.versionId ?? null},
                    ${fields.assigneeId ?? null}, ${fields.archivedAt ?? null}, 20, 20)`,
      );
    },
    message(
      n: number,
      fields: {
        recipientId?: string;
        source?: string;
        options?: string | null;
        handledAt?: number | null;
        handledHow?: string | null;
        answer?: string | null;
        handledBy?: string | null;
        fromRecord?: number;
        projectId?: string | null;
        createdAt?: number;
      } = {},
    ): void {
      db.run(
        sql`INSERT INTO messages (id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, handled_how, answer, subject, handled_by, from_record)
            VALUES (${MESSAGE(n)}, ${fields.recipientId ?? LOCAL_PERSON_ID}, ${fields.projectId ?? null}, ${null}, ${fields.source ?? "template_conflict"}, ${`Message ${n}`},
                    ${fields.options === undefined ? '["Keep mine","Take theirs"]' : fields.options}, ${fields.createdAt ?? 40}, ${fields.handledAt ?? null}, ${fields.handledHow ?? null},
                    ${fields.answer ?? null}, ${null}, ${fields.handledBy ?? null}, ${fields.fromRecord ?? 0})`,
      );
    },
  };
}

type Ask = [string, unknown?];
type Case = [what: string, arrange: () => void, asks: Ask[], tables?: readonly string[]];

describe("the item writes the shell makes in Rust", () => {
  it("write, answer, push and announce as the TypeScript backend does", async () => {
    const db = backend.db;
    const r = rows(db);

    const channels = Object.keys(ipcContract).filter((channel) => PREFIXES.some((prefix) => channel.startsWith(prefix)));
    for (const channel of PORTED) expect(channels, `${channel} is not a channel of these groups`).toContain(channel);
    const ported = channels.filter((channel) => PORTED.has(channel)).sort();
    const left = channels.filter((channel) => !READS.has(channel) && !PORTED.has(channel)).sort();
    const reads = channels.filter((channel) => READS.has(channel)).sort();

    /**
     * The local person, a project with an item type, and nothing else — but the branch prefix the
     * backend's loops derive and save when they find none, so none is saved under a case.
     */
    const base = (): void => {
      r.setting("workspace.branchPrefix", { prefix: "eo" });
      r.person(LOCAL_PERSON_ID, "you", 1);
      r.project(PROJECT);
      r.type();
    };
    /** Items to archive, pin on and write outputs to. */
    const world = (): void => {
      base();
      r.workspace();
      r.item(1);
      r.item(2, { archivedAt: 500 });
      r.item(3, { typeId: TYPE_GONE });
      r.item(4, { projectId: null, spec: null });
      r.comment(1, 1);
      r.comment(2, 1, { pinned: 1, pinnedAt: 7 });
      r.comment(3, 4, { authorType: "human", options: '["Yes",{"kind":"open","label":"Fix","opens":{"type":"runtimeSignIn","runtime":"codex"}},7]' });
      r.jiraLink(3);
      r.attachment(1, 3, 4);
    };
    /** People to address messages to, and the messages. */
    const inbox = (): void => {
      base();
      r.person(ANNA, "Anna", 20);
      r.person(DANA, "Dana", 30);
      r.device(DEVICE, ANNA);
      r.message(1);
      r.message(2, { recipientId: ANNA, projectId: PROJECT, options: '["Run it",{"kind":"open","label":"Open","opens":{"type":"updateConflictChat","conflictId":"c1"}},{"kind":"open","label":""},5]' });
      r.message(3, { recipientId: DANA });
      r.message(4, { handledAt: 45, handledHow: "answered", answer: "Keep mine", handledBy: '{"kind":"assistant","agentId":"a1","extra":1}' });
      r.message(5, { handledAt: 45, handledHow: "dismissed", handledBy: '{"kind":"mcp_client"}' });
      r.message(6, { handledAt: 45, handledHow: "resolved" });
      r.message(7, { handledAt: 45, handledHow: "archived" });
      r.message(8, { handledAt: 45, handledHow: "dismissed", handledBy: '{"kind":"person"}' });
      r.message(9, { handledAt: 45, handledHow: "answered", answer: "Take theirs" });
      r.message(10, { options: null, source: "job_failed" });
      r.message(11, { options: "{}" });
      r.message(12, { handledAt: 45, handledHow: "dismissed", handledBy: '{"kind":"robot"}', fromRecord: 0 });
    };

    /**
     * Who holds what, on which step: a pipeline with an agent's step, a step that waits on a
     * group the local person and Anna are in, a person's step nobody owns and one whose group has
     * gone, and an older version on which the agent's step waited on the group.
     */
    const desk = (): void => {
      base();
      // The supervisor's once-only notice of the daily budget looks for an item on a pipeline to
      // say it on; it was said long ago.
      r.setting("engine.guards.dailyBudgetDefaultAnnounced", true);
      r.person(ANNA, "Anna", 20);
      r.person(DANA, "Dana", 30);
      r.admin(BOSS, "Boss");
      r.person(NAMELESS, "", 50);
      r.device(DEVICE, ANNA);
      r.device(DANA_DEVICE, DANA);
      r.device(BOSS_DEVICE, BOSS);
      r.device(ORPHAN_DEVICE, id(0xaf));
      r.pipeline();
      r.step(S_AGENT, 0, "Implement", "agent");
      r.step(S_GROUP, 1, "Approve", "user", GROUP);
      r.step(S_NOBODY, 2, "Sign off", "user");
      r.step(S_LOST, 3, "Check", "user", GROUP_GONE);
      r.group(GROUP, [LOCAL_PERSON_ID, ANNA]);
      const step = (stepId: string, name: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
        id: stepId,
        pipelineId: PIPE,
        position: 0,
        name,
        type: "agent",
        entryAction: null,
        instructionsSummary: null,
        isTerminal: false,
        planMode: false,
        ...fields,
      });
      r.version(VERSION_OLD, 1, [step(S_AGENT, "Implement", { type: "user", ownerGroupId: GROUP }), step(S_GROUP, "Approve")]);
      r.version(VERSION_CURRENT, 2, [step(S_AGENT, "Implement"), step(S_GROUP, "Approve", { type: "user", ownerGroupId: GROUP })]);
      r.held(1);
      r.held(2, { stepId: S_GROUP, assigneeId: ANNA });
      r.held(3, { stepId: S_GROUP });
      r.held(4, { projectId: null, pipelineId: null, stepId: null, assigneeId: DANA });
      r.held(5, { typeId: TYPE_GONE });
      r.held(6, { stepId: S_GROUP, assigneeId: DANA });
      r.held(7, { versionId: VERSION_OLD, assigneeId: ANNA });
      r.held(8, { stepId: S_NOBODY, assigneeId: ANNA });
      r.held(9, { stepId: S_LOST, assigneeId: ANNA });
      r.held(10, { stepId: S_GROUP, assigneeId: LOCAL_PERSON_ID });
      r.held(11, { stepId: S_GROUP, assigneeId: STRANGER });
      r.held(12, { archivedAt: 600 });
      r.held(13, { stepId: S_GROUP, assigneeId: NAMELESS });
      r.held(14, { stepId: null });
      r.held(15, { versionId: VERSION_CURRENT, stepId: S_GROUP, assigneeId: ANNA });
    };

    const refusals = (channel: string, payloads: unknown[]): Ask[] => payloads.map((payload) => (payload === undefined ? [channel] : [channel, payload]));

    const cases: Case[] = [
      // items:setArchived
      ["an item put away", world, [["items:setArchived", { itemId: ITEM(1), archived: true, extra: 1 }]]],
      ["an archived item brought back", world, [["items:setArchived", { itemId: ITEM(2), archived: false }]]],
      ["an archived item archived again", world, [["items:setArchived", { itemId: ITEM(2), archived: true }]]],
      ["a live item brought back", world, [["items:setArchived", { itemId: ITEM(1), archived: false }]]],
      ["an item of no project, put away and back", world, [["items:setArchived", { itemId: ITEM(4), archived: true }], ["items:setArchived", { itemId: ITEM(4), archived: false }]]],
      ["an item of no known type is no item", world, [["items:setArchived", { itemId: ITEM(3), archived: true }]]],
      ["an item that is not there", world, [["items:setArchived", { itemId: ITEM_GONE, archived: true }]]],
      [
        "items:setArchived refused",
        world,
        refusals("items:setArchived", [undefined, null, {}, [], "x", { itemId: ITEM(1) }, { archived: true }, { itemId: 1, archived: "yes" }, { itemId: null, archived: null }, { itemId: ITEM(1), archived: 1 }]),
      ],
      // comments:setPinned
      ["a comment pinned", world, [["comments:setPinned", { commentId: COMMENT(1), pinned: true }]]],
      ["a pinned comment unpinned", world, [["comments:setPinned", { commentId: COMMENT(2), pinned: false }]]],
      ["a pinned comment pinned again", world, [["comments:setPinned", { commentId: COMMENT(2), pinned: true }]]],
      ["a comment from Jira, with options and a file, pinned and unpinned", world, [["comments:setPinned", { commentId: COMMENT(3), pinned: true }], ["comments:setPinned", { commentId: COMMENT(3), pinned: false }]]],
      ["a comment that is not there", world, [["comments:setPinned", { commentId: COMMENT_GONE, pinned: true }], ["comments:setPinned", { commentId: COMMENT_GONE, pinned: false }]]],
      ["a comment on an item that is gone", () => (world(), r.comment(9, 0x0ff)), [["comments:setPinned", { commentId: COMMENT(9), pinned: true }]]],
      [
        "comments:setPinned refused",
        world,
        refusals("comments:setPinned", [undefined, null, {}, [], 5, { commentId: COMMENT(1) }, { pinned: true }, { commentId: 7, pinned: "no" }, { commentId: COMMENT(1), pinned: null }]),
      ],
      // items:setOutput
      ["an output written on an item that had none", world, [["items:setOutput", { itemId: ITEM(1), body: "  The reply, corrected.  " }]]],
      [
        "an output that supersedes the latest, a tie broken by id",
        () => {
          world();
          r.comment(10, 1, { kind: "output", createdAt: 50 });
          r.comment(12, 1, { kind: "output", createdAt: 60 });
          r.comment(11, 1, { kind: "output", createdAt: 60 });
          r.comment(13, 1, { kind: "note", createdAt: 70 });
          r.comment(14, 4, { kind: "output", createdAt: 80 });
        },
        [["items:setOutput", { itemId: ITEM(1), body: "Corrected" }]],
      ],
      ["two outputs in a row chain", world, [["items:setOutput", { itemId: ITEM(4), body: "First" }], ["items:setOutput", { itemId: ITEM(4), body: "Second" }]]],
      [
        "an output mentions nobody and answers nothing",
        () => {
          world();
          r.agent();
          r.comment(15, 1, { kind: "escalation", authorType: "agent" });
          r.mention(15, LOCAL_PERSON_ID);
        },
        [["items:setOutput", { itemId: ITEM(1), body: "@user @reviewer see @human" }]],
      ],
      [
        "an archived item's output",
        world,
        [["items:setOutput", { itemId: ITEM(2), body: "Late" }]],
      ],
      ["an output for an item synced with Jira but without a workspace", () => (world(), r.extension(1, "jira", '{"key":"KAN-7"}')), [["items:setOutput", { itemId: ITEM(1), body: "No mirror" }]]],
      [
        "an output for an item whose Jira sync is off",
        () => (world(), r.item(5, { workspaceId: WORKSPACE }), r.extension(5, "jira", '{"key":"KAN-7","sync":false}')),
        [["items:setOutput", { itemId: ITEM(5), body: "Not sent" }]],
      ],
      [
        "an output for an item whose Jira state does not read",
        () => (world(), r.item(5, { workspaceId: WORKSPACE }), r.extension(5, "jira", '{"key":"KAN-7","id":5}')),
        [["items:setOutput", { itemId: ITEM(5), body: "Not sent" }]],
      ],
      [
        "an output for an item with an empty Jira key",
        () => (world(), r.item(5, { workspaceId: WORKSPACE }), r.extension(5, "jira", '{"key":""}')),
        [["items:setOutput", { itemId: ITEM(5), body: "Not sent" }]],
      ],
      [
        "an output for an item whose Jira row is not an object",
        () => (world(), r.item(5, { workspaceId: WORKSPACE }), r.extension(5, "jira", '["KAN-7"]'), r.extension(5, "developer", '{"branch":"b"}')),
        [["items:setOutput", { itemId: ITEM(5), body: "Not sent" }]],
      ],
      [
        "an output for an item mirrored to Jira is queued for it",
        () => (world(), r.item(5, { workspaceId: WORKSPACE }), r.extension(5, "jira", '{"key":"KAN-7","id":null,"sync":true,"pullPending":true,"extra":1}')),
        [["items:setOutput", { itemId: ITEM(5), body: 'Says "hi"\n\t\u0001 — ✓ \\ /   😀' }]],
      ],
      ["an empty output", world, [["items:setOutput", { itemId: ITEM(1), body: "" }], ["items:setOutput", { itemId: ITEM(1), body: " \n\t ﻿" }]]],
      ["an empty output for an item that is not there", world, [["items:setOutput", { itemId: ITEM_GONE, body: "" }], ["items:setOutput", { itemId: ITEM(3), body: "x" }]]],
      [
        "items:setOutput refused",
        world,
        refusals("items:setOutput", [undefined, null, {}, [], "x", { itemId: ITEM(1) }, { body: "x" }, { itemId: 1, body: 2 }, { itemId: ITEM(1), body: null }]),
      ],
      // messages:dismiss
      ["a message dismissed", inbox, [["messages:dismiss", { messageId: MESSAGE(1) }]]],
      ["a message dismissed for the person by a client the door named", inbox, [["messages:dismiss", { messageId: MESSAGE(1), actingAgentId: AGENT, actingMcpClient: true, pathsFrom: "x" }]]],
      ["a claim to be a client is not a refusal", inbox, [["messages:dismiss", { messageId: MESSAGE(1), actingAgentId: 5, actingMcpClient: "yes" }]]],
      ["a message dismissed twice", inbox, [["messages:dismiss", { messageId: MESSAGE(1) }], ["messages:dismiss", { messageId: MESSAGE(1) }]]],
      ["somebody else's message", inbox, [["messages:dismiss", { messageId: MESSAGE(2) }], ["messages:dismiss", { messageId: MESSAGE(3) }]]],
      ["a message that is not there", inbox, [["messages:dismiss", { messageId: MESSAGE_GONE }]]],
      [
        "messages already handled, said with who",
        inbox,
        [4, 5, 6, 7, 8, 9, 12].map((n): Ask => ["messages:dismiss", { messageId: MESSAGE(n) }]),
      ],
      ["a signed-in desktop's own messages", () => (inbox(), r.setting("managed.personId", ANNA)), [["messages:dismiss", { messageId: MESSAGE(2) }], ["messages:dismiss", { messageId: MESSAGE(1) }], ["messages:dismiss", { messageId: MESSAGE(3) }]]],
      ["a signed-in id that is empty is the local person", () => (inbox(), r.setting("managed.personId", "")), [["messages:dismiss", { messageId: MESSAGE(2) }], ["messages:dismiss", { messageId: MESSAGE(1) }]]],
      ["a signed-in id that is not a string", () => (inbox(), r.setting("managed.personId", 7)), [["messages:dismiss", { messageId: MESSAGE(1) }]]],
      [
        "a device asking",
        () => (inbox(), r.device(ORPHAN_DEVICE, id(0xaf))),
        [
          ["messages:dismiss", { messageId: MESSAGE(1), actingDeviceId: DEVICE }],
          ["messages:dismiss", { messageId: MESSAGE(2), actingDeviceId: DEVICE }],
          ["messages:dismiss", { messageId: MESSAGE(3), actingDeviceId: ORPHAN_DEVICE }],
          ["messages:dismiss", { messageId: MESSAGE(3), actingDeviceId: "nobody" }],
        ],
      ],
      ["the operator's key handles nobody's", inbox, [["messages:dismiss", { messageId: MESSAGE(1), actingDeviceId: null }]]],
      [
        "messages:dismiss refused",
        inbox,
        refusals("messages:dismiss", [undefined, null, {}, [], "x", { messageId: 5 }, { messageId: MESSAGE(1), actingDeviceId: "d".repeat(101) }, { messageId: MESSAGE(1), actingDeviceId: "é".repeat(100) }, { messageId: null, actingDeviceId: 7 }]),
      ],
      // messages:answer
      ["a message answered", inbox, [["messages:answer", { messageId: MESSAGE(1), answer: "Take theirs" }]]],
      ["a message answered with what it does not offer", inbox, [["messages:answer", { messageId: MESSAGE(1), answer: "Both" }], ["messages:answer", { messageId: MESSAGE(1), answer: "keep mine" }]]],
      ["an action is not an answer", () => (inbox(), r.setting("managed.personId", ANNA)), [["messages:answer", { messageId: MESSAGE(2), answer: "Open" }], ["messages:answer", { messageId: MESSAGE(2), answer: "Run it" }]]],
      ["a message offering nothing", inbox, [["messages:answer", { messageId: MESSAGE(10), answer: "Yes" }], ["messages:answer", { messageId: MESSAGE(11), answer: "Yes" }]]],
      ["an answer for a client the door named", inbox, [["messages:answer", { messageId: MESSAGE(1), answer: "Keep mine", actingAgentId: AGENT }]]],
      ["a handled message answered", inbox, [4, 6, 9].map((n): Ask => ["messages:answer", { messageId: MESSAGE(n), answer: "Keep mine" }])],
      ["somebody else's message answered", inbox, [["messages:answer", { messageId: MESSAGE(3), answer: "Keep mine" }], ["messages:answer", { messageId: MESSAGE_GONE, answer: "x" }]]],
      ["a device answering", inbox, [["messages:answer", { messageId: MESSAGE(2), answer: "Run it", actingDeviceId: DEVICE }]]],
      [
        "messages:answer refused",
        inbox,
        refusals("messages:answer", [undefined, null, {}, [], { messageId: MESSAGE(1) }, { messageId: MESSAGE(1), answer: "" }, { answer: 5 }, { messageId: MESSAGE(1), answer: "x", actingDeviceId: "d".repeat(101) }, { messageId: 1, answer: null, actingDeviceId: false }]),
      ],
      // items:claim
      ["an item claimed on a desktop", desk, [["items:claim", { itemId: ITEM(1), extra: 1 }]], HELD_TABLES],
      ["a desktop's claim takes an item somebody holds", desk, [["items:claim", { itemId: ITEM(2) }]], HELD_TABLES],
      ["an item of no project, claimed twice", desk, [["items:claim", { itemId: ITEM(4) }], ["items:claim", { itemId: ITEM(4) }]], HELD_TABLES],
      [
        "a claim names its claimant, and a name can mention",
        () => {
          desk();
          r.agent();
          r.archivedAgent();
          db.run(sql`UPDATE people SET name = ${"Ana @user @Human @reviewer @RE-viewer @Reviewer @old-hand @archived @-- @nobody @"} WHERE id = ${LOCAL_PERSON_ID}`);
        },
        [["items:claim", { itemId: ITEM(1) }]],
        HELD_TABLES,
      ],
      [
        "a claim mentioning the person, on a signed-in desktop's own project",
        () => {
          desk();
          r.setting("managed.personId", ANNA);
          db.run(sql`UPDATE people SET name = ${"@user"} WHERE id = ${LOCAL_PERSON_ID}`);
        },
        [["items:claim", { itemId: ITEM(1) }]],
        HELD_TABLES,
      ],
      ["a member's device claims an unclaimed item on the group's step", desk, [["items:claim", { itemId: ITEM(3), actingDeviceId: DEVICE }]], HELD_TABLES],
      ["a member's device claims an item somebody else holds", desk, [["items:claim", { itemId: ITEM(6), actingDeviceId: DEVICE }]], HELD_TABLES],
      ["the holder's own device claims it again", desk, [["items:claim", { itemId: ITEM(2), actingDeviceId: DEVICE }]], HELD_TABLES],
      ["a member's device claims an item held by somebody with no row", desk, [["items:claim", { itemId: ITEM(11), actingDeviceId: DEVICE }]], HELD_TABLES],
      [
        "a device outside the group claims",
        desk,
        [
          ["items:claim", { itemId: ITEM(3), actingDeviceId: DANA_DEVICE }],
          ["items:claim", { itemId: ITEM(3), actingDeviceId: BOSS_DEVICE }],
          ["items:claim", { itemId: ITEM(3), actingDeviceId: ORPHAN_DEVICE }],
          ["items:claim", { itemId: ITEM(3), actingDeviceId: "nobody" }],
        ],
        HELD_TABLES,
      ],
      ["the operator's key claims on the group's step", desk, [["items:claim", { itemId: ITEM(3), actingDeviceId: null }]], HELD_TABLES],
      [
        "a device claims where no group waits",
        desk,
        [
          ["items:claim", { itemId: ITEM(1), actingDeviceId: null }],
          ["items:claim", { itemId: ITEM(8), actingDeviceId: DANA_DEVICE }],
          ["items:claim", { itemId: ITEM(9), actingDeviceId: DANA_DEVICE }],
          ["items:claim", { itemId: ITEM(14), actingDeviceId: ORPHAN_DEVICE }],
          ["items:claim", { itemId: ITEM(4), actingDeviceId: DANA_DEVICE }],
        ],
        HELD_TABLES,
      ],
      [
        "an item's own version decides whose step it is",
        desk,
        [
          ["items:claim", { itemId: ITEM(7), actingDeviceId: DANA_DEVICE }],
          ["items:claim", { itemId: ITEM(15), actingDeviceId: DANA_DEVICE }],
        ],
        HELD_TABLES,
      ],
      [
        "a version whose document does not read is the live graph",
        () => {
          desk();
          db.run(sql`UPDATE pipeline_versions SET steps = '[{"id":"x"}]' WHERE id = ${VERSION_OLD}`);
        },
        [["items:claim", { itemId: ITEM(7), actingDeviceId: DANA_DEVICE }]],
        HELD_TABLES,
      ],
      [
        "items:claim refused",
        desk,
        refusals("items:claim", [undefined, null, {}, [], "x", { itemId: 5 }, { itemId: null, actingDeviceId: 3 }, { itemId: ITEM(1), actingDeviceId: "d".repeat(101) }]),
        HELD_TABLES,
      ],
      // items:takeOver
      ["an item taken over from the holder warned about", desk, [["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA }]], HELD_TABLES],
      [
        "a takeover whose warning is stale",
        desk,
        [
          ["items:takeOver", { itemId: ITEM(2), fromPersonId: DANA }],
          ["items:takeOver", { itemId: ITEM(3), fromPersonId: ANNA }],
          ["items:takeOver", { itemId: ITEM(10), fromPersonId: LOCAL_PERSON_ID }],
        ],
        HELD_TABLES,
      ],
      [
        "a takeover where no group waits",
        desk,
        [
          ["items:takeOver", { itemId: ITEM(1), fromPersonId: ANNA }],
          ["items:takeOver", { itemId: ITEM(8), fromPersonId: ANNA }],
          ["items:takeOver", { itemId: ITEM(9), fromPersonId: ANNA }],
          ["items:takeOver", { itemId: ITEM(4), fromPersonId: DANA }],
          ["items:takeOver", { itemId: ITEM(15), fromPersonId: ANNA }],
        ],
        HELD_TABLES,
      ],
      [
        "a takeover from somebody with no row, or no name",
        desk,
        [
          ["items:takeOver", { itemId: ITEM(11), fromPersonId: STRANGER }],
          ["items:takeOver", { itemId: ITEM(13), fromPersonId: NAMELESS }],
        ],
        HELD_TABLES,
      ],
      ["a takeover on an item's own older version", desk, [["items:takeOver", { itemId: ITEM(7), fromPersonId: ANNA }]], HELD_TABLES],
      [
        "devices taking over",
        desk,
        [
          ["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA, actingDeviceId: DANA_DEVICE }],
          ["items:takeOver", { itemId: ITEM(3), fromPersonId: ANNA, actingDeviceId: BOSS_DEVICE }],
          ["items:takeOver", { itemId: ITEM(6), fromPersonId: DANA, actingDeviceId: DEVICE }],
          ["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA, actingDeviceId: null }],
          ["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA, actingDeviceId: ORPHAN_DEVICE }],
          ["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA, actingDeviceId: BOSS_DEVICE }],
        ],
        HELD_TABLES,
      ],
      [
        "a desktop whose person is not in the group",
        () => {
          desk();
          db.run(sql`DELETE FROM group_members WHERE person_id = ${LOCAL_PERSON_ID}`);
        },
        [["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA }]],
        HELD_TABLES,
      ],
      [
        "a desktop whose person is an administrator outside the group",
        () => {
          desk();
          db.run(sql`DELETE FROM group_members WHERE person_id = ${LOCAL_PERSON_ID}`);
          db.run(sql`UPDATE people SET is_admin = 1 WHERE id = ${LOCAL_PERSON_ID}`);
        },
        [
          ["items:takeOver", { itemId: ITEM(6), fromPersonId: DANA }],
          ["items:takeOver", { itemId: ITEM(3), fromPersonId: ANNA }],
        ],
        HELD_TABLES,
      ],
      [
        "items:takeOver refused",
        desk,
        refusals("items:takeOver", [undefined, null, {}, [], { itemId: ITEM(2) }, { fromPersonId: ANNA }, { itemId: 1, fromPersonId: null, actingDeviceId: false }]),
        HELD_TABLES,
      ],
      // items:assign
      ["an item assigned on a desktop", desk, [["items:assign", { itemId: ITEM(1), personId: ANNA }]], HELD_TABLES],
      [
        "an item assigned twice, and to the desktop's own person",
        desk,
        [
          ["items:assign", { itemId: ITEM(2), personId: DANA }],
          ["items:assign", { itemId: ITEM(2), personId: LOCAL_PERSON_ID }],
          ["items:assign", { itemId: ITEM(4), personId: NAMELESS }],
        ],
        HELD_TABLES,
      ],
      [
        "an assignment by a device names who assigned it",
        desk,
        [
          ["items:assign", { itemId: ITEM(3), personId: DANA, actingDeviceId: DEVICE }],
          ["items:assign", { itemId: ITEM(3), personId: DANA, actingDeviceId: null }],
          ["items:assign", { itemId: ITEM(3), personId: ANNA, actingDeviceId: ORPHAN_DEVICE }],
        ],
        HELD_TABLES,
      ],
      [
        "an assignee whose name mentions",
        () => {
          desk();
          r.agent();
          db.run(sql`UPDATE people SET name = ${"@reviewer and @user"} WHERE id = ${DANA}`);
        },
        [["items:assign", { itemId: ITEM(1), personId: DANA, actingDeviceId: DEVICE }]],
        HELD_TABLES,
      ],
      [
        "what claimItem, takeOverItem and assignItem throw on: an item that is not there, and a person with no row",
        desk,
        [
          ["items:claim", { itemId: ITEM_GONE }],
          ["items:claim", { itemId: ITEM(5), actingDeviceId: null }],
          ["items:takeOver", { itemId: ITEM_GONE, fromPersonId: ANNA }],
          ["items:assign", { itemId: ITEM(5), personId: ANNA }],
          ["items:assign", { itemId: ITEM(1), personId: STRANGER }],
          ["items:assign", { itemId: ITEM(1), personId: STRANGER, actingDeviceId: DEVICE }],
        ],
        HELD_TABLES,
      ],
      [
        "what they throw on a desktop with no local person",
        () => {
          desk();
          db.run(sql`DELETE FROM group_members WHERE person_id = ${LOCAL_PERSON_ID}`);
          db.run(sql`DELETE FROM people WHERE id = ${LOCAL_PERSON_ID}`);
        },
        [
          ["items:claim", { itemId: ITEM(1) }],
          ["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA }],
          ["items:assign", { itemId: ITEM(1), personId: ANNA }],
          ["items:claim", { itemId: ITEM(1), actingDeviceId: null }],
          ["items:update", { itemId: ITEM(1), title: "x" }],
        ],
        HELD_TABLES,
      ],
      [
        "items:assign refused",
        desk,
        refusals("items:assign", [undefined, null, {}, [], { itemId: ITEM(1) }, { personId: ANNA }, { itemId: ITEM(1), personId: 7, actingDeviceId: "d".repeat(101) }]),
        HELD_TABLES,
      ],
      // items:moveToVersion, as far as it is answered before the engine is asked
      [
        "an item with no version to move to",
        desk,
        [
          ["items:moveToVersion", { itemId: ITEM(12), version: 1 }],
          ["items:moveToVersion", { itemId: ITEM(4), version: 2, comment: "x" }],
          ["items:moveToVersion", { itemId: ITEM(14), version: 1, actingDeviceId: DEVICE }],
        ],
        HELD_TABLES,
      ],
      [
        "items:moveToVersion refused",
        desk,
        refusals("items:moveToVersion", [
          undefined,
          null,
          {},
          [],
          { itemId: ITEM(1) },
          { itemId: ITEM(1), version: 0 },
          { itemId: ITEM(1), version: -2 },
          { itemId: ITEM(1), version: 1.5 },
          { itemId: ITEM(1), version: -1.5 },
          { itemId: ITEM(1), version: "1" },
          { itemId: ITEM(1), version: 1, comment: null },
          { itemId: 4, version: null, comment: 5, actingDeviceId: "d".repeat(101) },
        ]),
        HELD_TABLES,
      ],
      // items:update, for an edit of the item's own text and priority
      [
        "an item's title, body and priority edited",
        desk,
        [
          ["items:update", { itemId: ITEM(1), title: "Renamed" }],
          ["items:update", { itemId: ITEM(2), body: "" }],
          ["items:update", { itemId: ITEM(3), priority: 2 }],
          ["items:update", { itemId: ITEM(4), title: "T", body: "B @user", priority: 0, actingAgentId: AGENT, pathsFrom: "x" }],
        ],
        HELD_TABLES,
      ],
      ["an edit that names nothing", desk, [["items:update", { itemId: ITEM(1) }], ["items:update", { itemId: ITEM(12), actingMcpClient: true }]], HELD_TABLES],
      ["an edit of an item that is not there", desk, [["items:update", { itemId: ITEM_GONE, title: "x" }], ["items:update", { itemId: ITEM(5), title: "x" }]], HELD_TABLES],
      ["items:update refused", desk, refusals("items:update", [undefined, null, [], "x", 5]), HELD_TABLES],
    ];

    const recorded: RecordedWriteCase[] = [];
    const embedded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks, tableNames = TABLES] of cases) {
      // What the last case set going in the backend's loops settles before this one's rows go in.
      await new Promise((resolve) => setTimeout(resolve, 50));
      clearTables(db, tableNames);
      arrange();
      const tables = snapshot(db, tableNames);
      const calls: RecordedWrite[] = [];
      for (const [channel, payload] of asks) {
        // The engine announces a posted comment's item at most once per 150ms window.
        if (POSTS.has(channel)) await new Promise((resolve) => setTimeout(resolve, 400));
        const made = await write(backend, NOW, channel, payload);
        calls.push(withoutListenersPushes(made));
      }
      const one = steadied({ what, now: NOW, tables, calls, after: snapshot(db, tableNames) });
      (embedsMinted(one) ? embedded : recorded).push(one);
    }
    expect(embedded.map((one) => one.what), "only the Jira case embeds a minted id: its outbox entry names the comment").toEqual(["an output for an item mirrored to Jira is queued for it"]);

    /**
     * A claim, a takeover and an assignment on an item the organisation's record holds: asked of
     * the record (`askTheRecord`), shown here at once, and announced for its queue. A recording
     * backend is a solo desktop, so these are the handlers themselves on the recorder's own
     * connection marked as a replica, each answer held to its contract as `handleIpcRequest`
     * holds it; apps/shell replays them with `isReplica` answered true.
     */
    const SIGNED_IN = id(0xb1);
    const signedIn = (personId: unknown, name?: unknown) => (): void => {
      desk();
      r.setting("managed.personId", personId);
      if (name !== undefined) r.setting("managed.personName", name);
    };
    const replicaCases: [what: string, arrange: () => void, asks: [AskedOfTheRecord, unknown][]][] = [
      ["a claim asked of the record by a desktop signed in to nobody", desk, [["items:claim", { itemId: ITEM(1) }], ["items:claim", { itemId: ITEM(4), actingDeviceId: DEVICE }]]],
      ["a claim by a person this desktop has no row for", signedIn(SIGNED_IN, "Bea"), [["items:claim", { itemId: ITEM(3) }], ["items:claim", { itemId: ITEM(2) }]]],
      ["a claim by a person this desktop knows by another name", signedIn(ANNA, "Annabel"), [["items:claim", { itemId: ITEM(6) }]]],
      ["a claim by a signed-in person with no name", signedIn(ANNA), [["items:claim", { itemId: ITEM(1) }]]],
      ["a claim by a signed-in person whose name is empty, or whose id is", signedIn(ANNA, ""), [["items:claim", { itemId: ITEM(1) }]]],
      ["a claim by a desktop whose signed-in id is empty", signedIn("", "Bea"), [["items:claim", { itemId: ITEM(1) }]]],
      [
        "a takeover asked of the record",
        signedIn(SIGNED_IN, "Bea"),
        [
          ["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA }],
          ["items:takeOver", { itemId: ITEM(1), fromPersonId: DANA, actingDeviceId: null }],
        ],
      ],
      ["a takeover by a desktop signed in to nobody", desk, [["items:takeOver", { itemId: ITEM(2), fromPersonId: ANNA }]]],
      [
        "an assignment asked of the record",
        signedIn(SIGNED_IN, "Bea"),
        [
          ["items:assign", { itemId: ITEM(1), personId: DANA }],
          ["items:assign", { itemId: ITEM(2), personId: NAMELESS, actingDeviceId: DEVICE }],
        ],
      ],
    ];
    const replica: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of replicaCases) {
      await new Promise((resolve) => setTimeout(resolve, 50));
      clearTables(db, HELD_TABLES);
      arrange();
      const tables = snapshot(db, HELD_TABLES);
      const calls: RecordedWrite[] = [];
      for (const [channel, payload] of asks) calls.push(await askedOfTheRecord(db, channel, payload));
      replica.push(steadied({ what, now: NOW, tables, calls, after: snapshot(db, HELD_TABLES) }));
    }
    holdTo("ported-items-writes.json", { ported, left, reads, cases: recorded, embedded, replica });
    // Every write that posts a comment waits out the engine's window first.
  }, 300_000);
});

/**
 * One of `askTheRecord`'s channels on `db`, marked as a replica, with the clock stopped at `NOW`:
 * the answer as `handleIpcRequest` gives it, the pushes it sent and the effects it announced.
 */
async function askedOfTheRecord(db: Db, channel: AskedOfTheRecord, payload: unknown): Promise<RecordedWrite> {
  backend.takePushes();
  const effects: unknown[] = [];
  const stopObserving = observeShellEffects(db, new Set(), (effect) => effects.push(effect));
  const stopBeingAReplica = markReplica(db, () => true);
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  let data: unknown;
  try {
    switch (channel) {
      case "items:claim":
        data = ipcContract[channel].response.parse(claimItem(db, ipcContract[channel].request.parse(payload)));
        break;
      case "items:takeOver":
        data = ipcContract[channel].response.parse(takeOverItem(db, ipcContract[channel].request.parse(payload)));
        break;
      case "items:assign":
        data = ipcContract[channel].response.parse(assignItem(db, ipcContract[channel].request.parse(payload)));
        break;
    }
  } finally {
    vi.useRealTimers();
    stopBeingAReplica();
    stopObserving();
  }
  // The push crosses the link on its way back, as a window's would.
  await new Promise((resolve) => setTimeout(resolve, 50));
  const asked: IpcChannel = channel;
  return { channel: asked, payload, result: { ok: true, data }, pushes: backend.takePushes(), effects };
}

/**
 * The write without the pushes its effects' listeners made: the engine's `items:changed` for a
 * posted comment's item (see the top of the file). Required to be there, so the recording never
 * depends on whether the engine's coalescing window happened to be open.
 */
function withoutListenersPushes(made: RecordedWrite): RecordedWrite {
  const pushes = [...made.pushes];
  for (const effect of made.effects) {
    if (typeof effect !== "object" || effect === null || (effect as { kind?: unknown }).kind !== "commentPosted") continue;
    const itemId = (made.payload as { itemId: string }).itemId;
    const at = pushes.findIndex((push) => push.channel === "items:changed" && JSON.stringify(push.payload) === JSON.stringify({ itemId }));
    expect(at, `the engine announced ${itemId}`).toBeGreaterThanOrEqual(0);
    pushes.splice(at, 1);
  }
  return { ...made, pushes };
}
