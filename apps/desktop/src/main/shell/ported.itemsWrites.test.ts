import { ipcContract } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { clearTables, holdTo, snapshot, startPortedBackend, write, type PortedBackend, type RecordedWrite, type RecordedWriteCase } from "../testing/portedRecorder.js";

/**
 * The writes of items:*, comments:*, attachments:*, mentions:*, messages:* and inbox:* the shell
 * makes in Rust, as the TypeScript backend makes them: the answer, the rows they leave, the
 * pushes they send and the effects they announce, for apps/shell/src/ported/items_writes.rs
 * (apps/shell/src/ported/PORTING.md, "Writes").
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
 * apps/shell/src/ported/items.rs is where they are weighed.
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
const PORTED = new Set(["items:setArchived", "items:setOutput", "comments:setPinned", "messages:answer", "messages:dismiss"]);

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
type Case = [what: string, arrange: () => void, asks: Ask[]];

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
    ];

    const recorded: RecordedWriteCase[] = [];
    const embedded: RecordedWriteCase[] = [];
    for (const [what, arrange, asks] of cases) {
      // What the last case set going in the backend's loops settles before this one's rows go in.
      await new Promise((resolve) => setTimeout(resolve, 50));
      clearTables(db, TABLES);
      arrange();
      const tables = snapshot(db, TABLES);
      const calls: RecordedWrite[] = [];
      for (const [channel, payload] of asks) {
        // The engine announces a posted comment's item at most once per 150ms window.
        if (channel === "items:setOutput") await new Promise((resolve) => setTimeout(resolve, 400));
        const made = await write(backend, NOW, channel, payload);
        calls.push(withoutListenersPushes(made));
      }
      const one = steadied({ what, now: NOW, tables, calls, after: snapshot(db, TABLES) });
      (embedsMinted(one) ? embedded : recorded).push(one);
    }
    expect(embedded.map((one) => one.what), "only the Jira case embeds a minted id: its outbox entry names the comment").toEqual(["an output for an item mirrored to Jira is queued for it"]);
    holdTo("ported-items-writes.json", { ported, left, reads, cases: recorded, embedded });
  });
});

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
