import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `inbox:list` and `costs:getForItem`, as the TypeScript backend answers them, for
 * rust/eo-core/src/ported/items.rs (rust/eo-core/src/ported/PORTING.md).
 *
 * The rest of the group's candidates stay with the backend; items.rs says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read, and the ones beside them a read hydrates. */
const TABLES = [
  "app_settings",
  "projects",
  "people",
  "devices",
  "groups",
  "group_members",
  "item_types",
  "items",
  "item_extensions",
  "comments",
  "comment_mentions",
  "jira_comment_links",
  "attachments",
  "runs",
  "agents",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "messages",
  "jobs",
  "job_occurrences",
  "side_calls",
];

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const LOCAL = "01a0a0af-6d78-73d8-9954-953391d30f68";
const ANNA = id(0xa1);
const BEN = id(0xa2);
const ADMIN = id(0xa3);
const SIGNED = id(0xa4);
const DEVICE_ANNA = id(0xd1);
const DEVICE_ADMIN = id(0xd2);
const DEVICE_GHOST = id(0xd3);
const GROUP = id(0x61);
const P1 = id(0x91);
const P2 = id(0x92);
const P3 = id(0x93);
const TYPE = id(0x71);
const TYPE_GONE = id(0x72);
const PIPE = id(0x81);
const PIPE_2 = id(0x82);
const S_AGENT = id(0x501);
const S_USER = id(0x502);
const S_TEAM = id(0x503);
const S_DONE = id(0x504);
const S_CHAT = id(0x505);
const S_OTHER = id(0x506);
const V1 = id(0x601);
const V2 = id(0x602);
const AGENT = id(0x701);
const JOB = id(0x801);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x3000 + n);
const MESSAGE = (n: number): string => id(0x4000 + n);

/** Every payload each case asks `inbox:list` with. */
const INBOX_PAYLOADS: unknown[] = [
  undefined,
  {},
  { projectId: P1 },
  { projectId: P2 },
  { projectId: null },
  { projectId: "no-such-project" },
  { actingDeviceId: null },
  { actingDeviceId: DEVICE_ANNA },
  { actingDeviceId: DEVICE_ANNA, projectId: P2 },
  { actingDeviceId: DEVICE_ADMIN },
  { actingDeviceId: DEVICE_GHOST, projectId: P1 },
  { projectId: P1, extra: true },
];

/** Payloads the contracts refuse, and a few they let through. */
const REFUSALS: [string, unknown][] = [
  ["inbox:list", null],
  ["inbox:list", "x"],
  ["inbox:list", 5],
  ["inbox:list", true],
  ["inbox:list", []],
  ["inbox:list", { projectId: 5 }],
  ["inbox:list", { projectId: {} }],
  ["inbox:list", { actingDeviceId: 5 }],
  ["inbox:list", { actingDeviceId: "x".repeat(101) }],
  ["inbox:list", { actingDeviceId: "é".repeat(100) }],
  ["inbox:list", { actingDeviceId: "😀".repeat(51) }],
  ["inbox:list", { actingDeviceId: "😀".repeat(101) }],
  ["inbox:list", { projectId: false, actingDeviceId: [] }],
  ["inbox:list", { projectId: "", actingDeviceId: "" }],
  ["costs:getForItem", undefined],
  ["costs:getForItem", null],
  ["costs:getForItem", {}],
  ["costs:getForItem", { itemId: 5 }],
  ["costs:getForItem", { itemId: null }],
  ["costs:getForItem", "x"],
  ["costs:getForItem", []],
  ["costs:getForItem", { itemId: "", extra: 1 }],
];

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

interface ItemFields {
  key?: string;
  typeId?: string;
  projectId?: string | null;
  pipelineId?: string | null;
  stepId?: string | null;
  versionId?: string | null;
  title?: string;
  archivedAt?: number | null;
  heldAt?: number | null;
  previewAt?: number | null;
  trialAt?: number | null;
  assigneeId?: string | null;
  createdBy?: string | null;
  spec?: string | null;
}

interface StepFields {
  type?: string;
  isTerminal?: unknown;
  offBoard?: unknown;
  ownerGroupId?: string | null;
  ownerPersonId?: string | null;
}

interface MessageFields {
  projectId?: string | null;
  createdAt?: unknown;
  handledAt?: number | null;
  handledHow?: string | null;
  answer?: string | null;
  handledBy?: string | null;
  options?: string | null;
  fromRecord?: unknown;
}

/** A step as a version's document holds it. */
function snapshotStep(stepId: string, pipelineId: string, name: string, fields: Record<string, unknown> = {}): Record<string, unknown> {
  return { id: stepId, pipelineId, position: 0, name, type: "agent", entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false, ...fields };
}

/** Rows, written raw so a case can hold what no writer in EO would. */
function rows(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      db.run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    person(personId: string, name: string, createdAt: number, isAdmin: unknown = 0): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${personId}, ${name}, ${createdAt}, ${isAdmin})`);
    },
    device(deviceId: string, personId: string): void {
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${deviceId}, ${personId}, ${"Laptop"}, ${`hash-${deviceId}`}, 1)`);
    },
    group(groupId: string, members: string[]): void {
      db.run(sql`INSERT INTO groups (id, name, created_at) VALUES (${groupId}, ${"Support"}, 1)`);
      for (const member of members) db.run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${groupId}, ${member})`);
    },
    project(projectId: string, prefix: string, createdAt: number, fields: { archivedAt?: number | null; managedAt?: number | null } = {}): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at, managed_at, archived_at)
        VALUES (${projectId}, ${`Project ${prefix}`}, ${prefix}, ${createdAt}, ${createdAt}, ${fields.managedAt ?? null}, ${fields.archivedAt ?? null})`);
    },
    itemType(typeId: string, slug: string, label: string): void {
      db.run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, created_at) VALUES (${typeId}, ${null}, ${"core"}, ${slug}, ${label}, ${`${label}s`}, 0, 1)`);
    },
    pipeline(pipelineId: string, projectId: string | null, currentVersionId: string | null = null): void {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at, current_version_id) VALUES (${pipelineId}, ${projectId}, ${"Delivery"}, 1, 1, ${currentVersionId})`);
    },
    step(stepId: string, pipelineId: string, position: number, name: string, fields: StepFields = {}): void {
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal, off_board, owner_group_id, owner_person_id)
        VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${fields.type ?? "agent"}, ${fields.isTerminal ?? 0}, ${fields.offBoard ?? 0}, ${fields.ownerGroupId ?? null}, ${fields.ownerPersonId ?? null})`);
    },
    version(versionId: string, pipelineId: string, number: number, steps: unknown, fields: { routes?: unknown; entryRules?: unknown; entryStepId?: unknown; raw?: string } = {}): void {
      db.run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, created_at, entry_rules)
        VALUES (${versionId}, ${pipelineId}, ${number}, ${fields.raw ?? JSON.stringify(steps)}, ${JSON.stringify(fields.routes ?? [])}, ${fields.entryStepId ?? null}, 1, ${JSON.stringify(fields.entryRules ?? [])})`);
    },
    item(itemId: string, fields: ItemFields = {}): void {
      db.run(sql`INSERT INTO items (id, key, type_id, project_id, title, spec, pipeline_id, step_id, pipeline_version_id, archived_at, created_at, updated_at, held_at, created_by, assignee_id, preview_at, trial_at)
        VALUES (${itemId}, ${fields.key ?? `K-${itemId.slice(-4)}`}, ${fields.typeId ?? TYPE}, ${fields.projectId === undefined ? P1 : fields.projectId}, ${fields.title ?? `Item ${itemId.slice(-4)}`},
          ${fields.spec ?? null}, ${fields.pipelineId === undefined ? PIPE : fields.pipelineId}, ${fields.stepId === undefined ? S_USER : fields.stepId}, ${fields.versionId ?? null},
          ${fields.archivedAt ?? null}, 10, 20, ${fields.heldAt ?? null}, ${fields.createdBy ?? null}, ${fields.assigneeId ?? null}, ${fields.previewAt ?? null}, ${fields.trialAt ?? null})`);
    },
    comment(commentId: string, itemId: string, createdAt: unknown, fields: { authorType?: string; authorId?: string | null; kind?: unknown; options?: string | null; body?: string } = {}): void {
      db.run(sql`INSERT INTO comments (id, item_id, author_type, author_id, body, kind, options, created_at)
        VALUES (${commentId}, ${itemId}, ${fields.authorType ?? "agent"}, ${fields.authorId === undefined ? AGENT : fields.authorId}, ${fields.body ?? `Said in ${commentId.slice(-4)}`},
          ${fields.kind ?? "question"}, ${fields.options ?? null}, ${createdAt})`);
    },
    mention(commentId: string, targetId: string | null = LOCAL, fields: { targetType?: string; status?: string } = {}): void {
      db.run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${commentId}, ${fields.targetType ?? "human"}, ${targetId}, ${fields.status ?? "open"})`);
    },
    /** A comment from the agent asking a person, and the mention that puts it in their inbox. */
    ask(commentId: string, itemId: string, createdAt: number, targetId: string = LOCAL): void {
      this.comment(commentId, itemId, createdAt);
      this.mention(commentId, targetId);
    },
    run(runId: string, itemId: string, status: string, costCents: unknown = null): void {
      db.run(sql`INSERT INTO runs (id, item_id, agent_id, action, status, cost_cents) VALUES (${runId}, ${itemId}, ${AGENT}, ${"implement"}, ${status}, ${costCents})`);
    },
    sideCall(callId: string, itemId: string | null, purpose: string, microcents: unknown): void {
      db.run(sql`INSERT INTO side_calls (id, purpose, item_id, backend, cost_microcents, started_at, duration_ms, outcome)
        VALUES (${callId}, ${purpose}, ${itemId}, ${"claude"}, ${microcents}, 5, 1, ${"ok"})`);
    },
    agent(agentId: string, name: string): void {
      db.run(sql`INSERT INTO agents (id, name, role, provider, instructions) VALUES (${agentId}, ${name}, ${"implementer"}, ${"claude"}, ${"Do it."})`);
    },
    message(messageId: string, recipientId: string, fields: MessageFields = {}): void {
      db.run(sql`INSERT INTO messages (id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, handled_how, answer, handled_by, from_record)
        VALUES (${messageId}, ${recipientId}, ${fields.projectId ?? null}, ${null}, ${"budget"}, ${`Message ${messageId.slice(-4)}`}, ${fields.options ?? null},
          ${fields.createdAt ?? 100}, ${fields.handledAt ?? null}, ${fields.handledHow ?? null}, ${fields.answer ?? null}, ${fields.handledBy ?? null}, ${fields.fromRecord ?? 0})`);
    },
    job(jobId: string, ownerId: string): void {
      db.run(sql`INSERT INTO jobs (id, project_id, name, trigger, owner_id, paused_at, created_at, updated_at, deleted_at)
        VALUES (${jobId}, ${P1}, ${"Nightly"}, ${JSON.stringify({ kind: "manual" })}, ${ownerId}, 1, 1, 1, 1)`);
    },
    occurrence(occurrenceId: string, jobId: string, itemId: string, status: string): void {
      db.run(sql`INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, item_id) VALUES (${occurrenceId}, ${jobId}, 1, 1, ${status}, ${itemId})`);
    },
  };
}

type Rows = ReturnType<typeof rows>;

/** The world most cases start from: the local person, two projects, one pipeline with a step of each kind. */
function base(r: Rows): void {
  r.person(LOCAL, "You", 0);
  r.project(P1, "ONE", 10);
  r.project(P2, "TWO", 20);
  r.itemType(TYPE, "story", "Story");
  r.pipeline(PIPE, P1);
  r.step(S_AGENT, PIPE, 0, "Implement");
  r.step(S_USER, PIPE, 1, "Approve", { type: "user" });
  r.step(S_TEAM, PIPE, 2, "Triage", { type: "user", ownerGroupId: GROUP });
  r.step(S_DONE, PIPE, 3, "Done", { type: "user", isTerminal: 1 });
  r.step(S_CHAT, PIPE, 4, "Chat", { type: "agent", offBoard: 1 });
  r.agent(AGENT, "Implementer");
}

/** Colleagues, so the installation is no longer solo. */
function colleagues(r: Rows): void {
  r.person(ANNA, "Anna Ruiz", 1);
  r.person(BEN, "Ben", 2);
  r.person(ADMIN, "Admin", 3, 1);
  r.device(DEVICE_ANNA, ANNA);
  r.device(DEVICE_ADMIN, ADMIN);
}

const STATES: [string, (r: Rows) => void][] = [
  ["only the local person", (r) => r.person(LOCAL, "You", 0)],
  ["projects and a pipeline, nothing asked", base],
  [
    "one question on a person's step",
    (r) => {
      base(r);
      r.item(ITEM(1));
      r.ask(COMMENT(1), ITEM(1), 1_000);
    },
  ],
  [
    "many questions, newest first, ties broken by id",
    (r) => {
      base(r);
      r.item(ITEM(1));
      r.item(ITEM(2), { stepId: S_AGENT });
      r.item(ITEM(3), { projectId: P2 });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.ask(COMMENT(2), ITEM(2), 3_000);
      r.ask(COMMENT(3), ITEM(1), 3_000);
      r.ask(COMMENT(4), ITEM(3), 2_000);
      r.ask(COMMENT(5), ITEM(2), 500);
    },
  ],
  [
    "mentions that are not open, not human, or not this person's",
    (r) => {
      base(r);
      colleagues(r);
      r.item(ITEM(1));
      r.comment(COMMENT(1), ITEM(1), 1_000);
      r.mention(COMMENT(1), LOCAL, { status: "addressed" });
      r.comment(COMMENT(2), ITEM(1), 1_001);
      r.mention(COMMENT(2), LOCAL, { status: "dismissed" });
      r.comment(COMMENT(3), ITEM(1), 1_002);
      r.mention(COMMENT(3), AGENT, { targetType: "agent" });
      r.comment(COMMENT(4), ITEM(1), 1_003);
      r.mention(COMMENT(4), ANNA);
      r.comment(COMMENT(5), ITEM(1), 1_004);
      r.mention(COMMENT(5), null);
      r.comment(COMMENT(6), ITEM(1), 1_005);
      r.mention(COMMENT(6), LOCAL);
      r.mention(COMMENT(6), ANNA);
      r.comment(COMMENT(7), ITEM(1), 1_006);
      r.mention(COMMENT(7), ADMIN);
    },
  ],
  [
    "every kind of author",
    (r) => {
      base(r);
      colleagues(r);
      r.item(ITEM(1));
      const authors: [string, string | null][] = [
        ["human", null],
        ["human", LOCAL],
        ["human", ANNA],
        ["human", "someone-gone"],
        ["engine", null],
        ["module", "mod"],
        ["agent", AGENT],
        ["agent", "agent-gone"],
        ["agent", null],
        ["agent", ""],
        ["bot", AGENT],
        ["human", ADMIN],
      ];
      authors.forEach(([authorType, authorId], index) => {
        r.comment(COMMENT(index), ITEM(1), 1_000 + index, { authorType, authorId });
        r.mention(COMMENT(index));
      });
    },
  ],
  [
    "kinds and options, as stored",
    (r) => {
      base(r);
      r.item(ITEM(1));
      const options: (string | null)[] = [
        null,
        JSON.stringify(["Yes", "No"]),
        JSON.stringify(["Yes", 5, "", { kind: "open", label: "Sign in", opens: { type: "runtimeSignIn", runtime: "codex" } }, { kind: "open", label: "" }]),
        JSON.stringify({ not: "a list" }),
        JSON.stringify([]),
        JSON.stringify("Yes"),
        JSON.stringify([{ kind: "open", label: "Resolve", opens: { type: "updateConflictChat", conflictId: "c1", extra: 1 }, more: true }]),
        "null",
      ];
      options.forEach((stored, index) => {
        r.comment(COMMENT(index), ITEM(1), 1_000 + index, { options: stored, kind: index % 2 === 0 ? "question" : "escalation" });
        r.mention(COMMENT(index));
      });
    },
  ],
  [
    "items the inbox leaves out: held, trial, archived, on an archived project, typeless",
    (r) => {
      base(r);
      r.project(P3, "OLD", 30, { archivedAt: 5 });
      r.item(ITEM(1), { heldAt: 5 });
      r.item(ITEM(2), { trialAt: 5 });
      r.item(ITEM(3), { archivedAt: 5 });
      r.item(ITEM(4), { projectId: P3 });
      r.item(ITEM(5), { typeId: TYPE_GONE });
      r.item(ITEM(6));
      r.item(ITEM(7), { previewAt: 5 });
      for (let n = 1; n <= 7; n++) r.ask(COMMENT(n), ITEM(n), 1_000 + n);
      r.run(RUN(7), ITEM(7), "awaiting_input");
    },
  ],
  [
    "items on no project",
    (r) => {
      base(r);
      r.item(ITEM(1), { projectId: null });
      r.item(ITEM(2), { projectId: null, stepId: S_AGENT });
      r.item(ITEM(3));
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.ask(COMMENT(3), ITEM(3), 1_001);
      r.run(RUN(1), ITEM(1), "awaiting_input");
    },
  ],
  [
    "blocking runs, and everything blocked",
    (r) => {
      base(r);
      r.item(ITEM(1));
      r.item(ITEM(2), { stepId: S_AGENT });
      r.item(ITEM(3), { stepId: S_DONE });
      r.item(ITEM(4), { stepId: S_CHAT });
      r.item(ITEM(5), { stepId: null, pipelineId: null });
      r.item(ITEM(6), { previewAt: 9 });
      r.item(ITEM(7), { heldAt: 9 });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.ask(COMMENT(2), ITEM(2), 1_001);
      r.ask(COMMENT(3), ITEM(2), 1_002);
      r.run(RUN(1), ITEM(1), "awaiting_input");
      r.run(RUN(2), ITEM(1), "succeeded");
      r.run(RUN(3), ITEM(2), "awaiting_input");
      r.run(RUN(4), ITEM(3), "running");
    },
  ],
  [
    "not everything blocked: one live item has no question",
    (r) => {
      base(r);
      r.item(ITEM(1));
      r.item(ITEM(2), { stepId: S_AGENT, projectId: P2 });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.run(RUN(1), ITEM(1), "awaiting_input");
    },
  ],
  [
    "a blocked preview does not make everything blocked",
    (r) => {
      base(r);
      r.item(ITEM(1), { previewAt: 3 });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.run(RUN(1), ITEM(1), "awaiting_input");
    },
  ],
  [
    "only finished work",
    (r) => {
      base(r);
      r.item(ITEM(1), { stepId: S_DONE });
      r.ask(COMMENT(1), ITEM(1), 1_000);
    },
  ],
  [
    "waiting on: solo, a team step, an assignee",
    (r) => {
      base(r);
      r.item(ITEM(1), { assigneeId: ANNA });
      r.item(ITEM(2), { stepId: S_TEAM });
      r.item(ITEM(3), { stepId: S_AGENT, assigneeId: LOCAL });
      r.item(ITEM(4), { assigneeId: LOCAL });
      r.item(ITEM(5), { stepId: "no-such-step" });
      for (let n = 1; n <= 5; n++) r.ask(COMMENT(n), ITEM(n), 1_000 + n);
    },
  ],
  [
    "waiting on, among colleagues",
    (r) => {
      base(r);
      colleagues(r);
      r.group(GROUP, [ANNA]);
      r.item(ITEM(1), { assigneeId: ANNA });
      r.item(ITEM(2), { stepId: S_TEAM });
      r.item(ITEM(3), { stepId: S_AGENT, assigneeId: ANNA });
      r.item(ITEM(4), { assigneeId: LOCAL });
      r.item(ITEM(5));
      r.item(ITEM(6), { assigneeId: "nobody-known" });
      r.item(ITEM(7), { stepId: S_TEAM, assigneeId: BEN });
      r.item(ITEM(8), { stepId: S_DONE, assigneeId: ADMIN, createdBy: ANNA });
      for (let n = 1; n <= 8; n++) r.ask(COMMENT(n), ITEM(n), 1_000 + n);
      r.ask(COMMENT(11), ITEM(1), 2_000, ANNA);
      r.ask(COMMENT(12), ITEM(8), 2_001, ANNA);
      r.ask(COMMENT(13), ITEM(4), 2_002, ADMIN);
      r.run(RUN(1), ITEM(1), "awaiting_input");
    },
  ],
  [
    "older versions: a step as the item's own version has it",
    (r) => {
      base(r);
      colleagues(r);
      r.pipeline(PIPE_2, P1, V2);
      r.step(S_OTHER, PIPE_2, 0, "Live review", { type: "agent" });
      r.version(V1, PIPE_2, 1, [
        snapshotStep(S_OTHER, PIPE_2, "Review", { type: "user", ownerGroupId: GROUP }),
        snapshotStep(S_USER, PIPE_2, "Old approve", { type: "agent", isTerminal: true }),
      ]);
      r.version(V2, PIPE_2, 2, [snapshotStep(S_OTHER, PIPE_2, "Live review")]);
      r.item(ITEM(1), { pipelineId: PIPE_2, stepId: S_OTHER, versionId: V1 });
      r.item(ITEM(2), { pipelineId: PIPE_2, stepId: S_OTHER, versionId: V2 });
      r.item(ITEM(3), { pipelineId: PIPE_2, stepId: S_USER, versionId: V1, assigneeId: ANNA });
      r.item(ITEM(4), { pipelineId: PIPE_2, stepId: S_AGENT, versionId: V1 });
      r.item(ITEM(5), { pipelineId: PIPE_2, stepId: S_OTHER, versionId: "no-such-version" });
      r.item(ITEM(6), { pipelineId: "no-such-pipeline", stepId: S_USER, versionId: V1, assigneeId: ANNA });
      r.item(ITEM(7), { pipelineId: null, stepId: S_USER, versionId: V1, assigneeId: ANNA });
      for (let n = 1; n <= 7; n++) r.ask(COMMENT(n), ITEM(n), 1_000 + n);
      for (let n = 1; n <= 7; n++) r.run(RUN(n), ITEM(n), "awaiting_input");
    },
  ],
  [
    "older versions whose documents do not parse, or say otherwise",
    (r) => {
      base(r);
      colleagues(r);
      r.pipeline(PIPE_2, P1, null);
      r.step(S_OTHER, PIPE_2, 0, "Live review", { type: "user", isTerminal: 1 });
      const variants: Record<string, unknown>[] = [
        { type: "nonsense" },
        { entryAction: undefined },
        { isTerminal: "yes" },
        { position: "1" },
        { workspaceMode: "read", workspaceId: "w", inputs: { a: "x", b: 2, c: true }, timeoutMs: 1000, watch: { everyMinutes: 5 }, results: [{ key: "ok", label: "OK" }], moduleVersion: 2, brief: [{ show: "output", step: "s" }, { show: "comment" }, { show: "field", field: "f" }] },
        { workspaceMode: "elsewhere" },
        { inputs: { a: null } },
        { inputs: [] },
        { timeoutMs: 0 },
        { timeoutMs: 1.5 },
        { watch: { everyMinutes: "5" } },
        { watch: { everyMinutes: 5, neverGivesUp: "no" } },
        { results: [{ key: "", label: "x" }] },
        { results: [{ key: "k", label: "x", tone: "loud" }] },
        { results: [{ key: "k", label: "x", requiresComment: 1 }] },
        { moduleVersion: -1 },
        { brief: [{ show: "output", step: "" }] },
        { brief: [{ show: "nothing" }] },
        { brief: [{ show: "comment", kind: "" }] },
        { brief: [] },
        { offBoard: true, ownerPersonId: "p", ownerGroupId: null },
        { offBoard: "x" },
        { ownerGroupId: 5 },
        { agentId: 3 },
        { agentId: null, extra: { anything: true } },
        { position: 1e300, timeoutMs: 2 ** 53 }, { timeoutMs: 2 ** 53 - 1 },
      ];
      variants.forEach((fields, index) => {
        const versionId = id(0x700 + index);
        r.version(versionId, PIPE_2, index + 1, [snapshotStep(S_OTHER, PIPE_2, `Version ${index}`, { type: "agent", isTerminal: false, offBoard: false, ...fields })]);
        r.item(ITEM(index), { pipelineId: PIPE_2, stepId: S_OTHER, versionId, assigneeId: ANNA });
        r.ask(COMMENT(index), ITEM(index), 1_000 + index);
      });
    },
  ],
  [
    "older versions: routes, entry rules and the document's own shape",
    (r) => {
      base(r);
      colleagues(r);
      r.pipeline(PIPE_2, P1, null);
      r.step(S_OTHER, PIPE_2, 0, "Live review", { type: "user", isTerminal: 1 });
      const route = { id: "r", pipelineId: PIPE_2, fromStepId: S_OTHER, resultKey: "ok", label: "OK", tone: "success", target: "next", position: 0 };
      const variants: [Record<string, unknown>, (step: Record<string, unknown>) => unknown][] = [
        [{ routes: [route] }, (step) => [step]],
        [{ routes: [{ ...route, traversalLimit: 0 }] }, (step) => [step]],
        [{ routes: [{ ...route, traversalLimit: 2 }] }, (step) => [step]],
        [{ routes: [{ ...route, tone: undefined }] }, (step) => [step]],
        [{ routes: { not: "a list" } }, (step) => [step]],
        [{ entryRules: [{ kind: "field", field: "title", types: ["story"], message: "Give it a title", timeoutMs: 5, moduleVersion: 1, module: "m" }] }, (step) => [step]],
        [{ entryRules: [{ kind: "" }] }, (step) => [step]],
        [{ entryRules: [{ kind: "field", types: [] }] }, (step) => [step]],
        [{ entryRules: null }, (step) => [step]],
        [{ entryStepId: S_OTHER }, (step) => [step]],
        [{ entryStepId: 7 }, (step) => [step]],
        [{}, (step) => ({ steps: [step] })],
        [{}, () => []],
        [{}, (step) => [step, step]],
        [{}, (step) => [{ ...step, id: "another" }, step]],
      ];
      variants.forEach(([fields, steps], index) => {
        const versionId = id(0x700 + index);
        r.version(versionId, PIPE_2, index + 1, steps(snapshotStep(S_OTHER, PIPE_2, `Version ${index}`, { type: "agent" })), fields);
        r.item(ITEM(index), { pipelineId: PIPE_2, stepId: S_OTHER, versionId, assigneeId: ANNA });
        r.ask(COMMENT(index), ITEM(index), 1_000 + index);
      });
    },
  ],
  [
    "odd stored step flags",
    (r) => {
      r.person(LOCAL, "You", 0);
      r.person(ANNA, "Anna", 1);
      r.project(P1, "ONE", 10);
      r.itemType(TYPE, "story", "Story");
      r.pipeline(PIPE, P1);
      r.step(S_AGENT, PIPE, 0, "Two", { type: "user", isTerminal: 2, offBoard: "1" });
      r.step(S_USER, PIPE, 1, "Text", { type: "user", isTerminal: "1", offBoard: 1.0 });
      r.step(S_TEAM, PIPE, 2, "Real", { type: "user", isTerminal: 1.5, offBoard: " 1 " });
      r.step(S_DONE, PIPE, 3, "Hex", { type: "user", isTerminal: "0x1", offBoard: "" });
      r.step(S_CHAT, PIPE, 4, "Odd", { type: "builtin", isTerminal: "1e0", offBoard: "x" });
      [S_AGENT, S_USER, S_TEAM, S_DONE, S_CHAT].forEach((stepId, index) => {
        r.item(ITEM(index), { stepId });
        r.ask(COMMENT(index), ITEM(index), 1_000 + index);
      });
    },
  ],
  [
    "messages: open and handled, scoped and ordered",
    (r) => {
      base(r);
      r.message(MESSAGE(1), LOCAL, { createdAt: 300 });
      r.message(MESSAGE(2), LOCAL, { createdAt: 300, projectId: P1, options: JSON.stringify(["Raise it", 3, { kind: "open", label: "Open", opens: { type: "runtimeSignIn", runtime: "claude" } }]) });
      r.message(MESSAGE(3), LOCAL, { createdAt: 200, projectId: P2, options: JSON.stringify({}) });
      r.message(MESSAGE(4), ANNA, { createdAt: 400 });
      r.message(MESSAGE(5), LOCAL, { handledAt: 500, handledHow: "answered", answer: "Raise it", handledBy: JSON.stringify({ kind: "assistant", agentId: AGENT }) });
      r.message(MESSAGE(6), LOCAL, { handledAt: 500, handledHow: "dismissed", handledBy: JSON.stringify({ kind: "robot" }), projectId: P1 });
      r.message(MESSAGE(7), LOCAL, { handledAt: 600, handledHow: "dismissed", handledBy: JSON.stringify({ kind: "robot" }), fromRecord: 1, projectId: P2 });
      r.message(MESSAGE(8), LOCAL, { handledAt: 700, handledHow: "resolved", handledBy: JSON.stringify({ kind: "person" }) });
      r.message(MESSAGE(9), LOCAL, { handledAt: 800, handledHow: "shelved", handledBy: JSON.stringify({ kind: "person" }) });
      r.message(MESSAGE(10), LOCAL, { handledAt: 900, handledHow: "answered", handledBy: null });
      r.message(MESSAGE(11), LOCAL, { handledAt: 450, handledHow: "answered", handledBy: JSON.stringify({ kind: "mcp_client", extra: 1 }), answer: "No" });
      r.message(MESSAGE(12), LOCAL, { handledAt: 450, handledHow: "dismissed", handledBy: JSON.stringify({ kind: "assistant" }) });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.item(ITEM(1));
    },
  ],
  [
    "messages: more handled than are shown",
    (r) => {
      base(r);
      for (let n = 1; n <= 14; n++) r.message(MESSAGE(n), LOCAL, { handledAt: 1_000 + (n % 5), handledHow: "answered", answer: `A${n}`, projectId: n % 3 === 0 ? P1 : null });
    },
  ],
  [
    "signed in to an organisation: managed and kept projects",
    (r) => {
      base(r);
      colleagues(r);
      r.person(SIGNED, "Signed In", 4);
      r.setting("managed.personId", SIGNED);
      r.setting("managed.personName", "Signed In");
      r.project(P3, "ORG", 30, { managedAt: 7 });
      r.item(ITEM(1));
      r.item(ITEM(2), { projectId: P3 });
      r.item(ITEM(3), { projectId: null });
      r.item(ITEM(4), { projectId: P3, assigneeId: SIGNED });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.ask(COMMENT(2), ITEM(1), 1_001, SIGNED);
      r.ask(COMMENT(3), ITEM(2), 1_002, SIGNED);
      r.ask(COMMENT(4), ITEM(2), 1_003);
      r.ask(COMMENT(5), ITEM(3), 1_004, SIGNED);
      r.ask(COMMENT(6), ITEM(4), 1_005, SIGNED);
      r.comment(COMMENT(7), ITEM(2), 1_006, { authorType: "human", authorId: SIGNED });
      r.mention(COMMENT(7), SIGNED);
      r.comment(COMMENT(8), ITEM(1), 1_007, { authorType: "human", authorId: SIGNED });
      r.mention(COMMENT(8));
      r.message(MESSAGE(1), SIGNED, { createdAt: 10 });
      r.message(MESSAGE(2), LOCAL, { createdAt: 20 });
      r.message(MESSAGE(3), ANNA, { createdAt: 30 });
      r.message(MESSAGE(4), SIGNED, { handledAt: 40, handledHow: "dismissed" });
      r.setting("ui.activeProjectId", P3);
    },
  ],
  [
    "a managed project with nobody signed in: a job's owner is who it reaches",
    (r) => {
      base(r);
      colleagues(r);
      r.project(P3, "ORG", 30, { managedAt: 7 });
      r.job(JOB, ANNA);
      r.item(ITEM(1), { projectId: P3, assigneeId: ANNA });
      r.item(ITEM(2), { projectId: P3, assigneeId: ANNA });
      r.item(ITEM(3), { projectId: null, assigneeId: ANNA });
      r.occurrence(id(0x901), JOB, ITEM(1), "fired");
      r.occurrence(id(0x902), JOB, ITEM(2), "skipped");
      r.occurrence(id(0x903), JOB, ITEM(3), "fired");
      r.comment(COMMENT(1), ITEM(1), 1_000, { authorType: "human", authorId: ANNA });
      r.mention(COMMENT(1));
      r.comment(COMMENT(2), ITEM(2), 1_001, { authorType: "human", authorId: ANNA });
      r.mention(COMMENT(2));
      r.comment(COMMENT(3), ITEM(3), 1_002, { authorType: "human", authorId: ANNA });
      r.mention(COMMENT(3));
      r.setting("ui.activeProjectId", P3);
    },
  ],
  [
    "who may see which project",
    (r) => {
      base(r);
      colleagues(r);
      r.project(P3, "THREE", 30);
      r.group(GROUP, [ANNA]);
      r.pipeline(PIPE_2, P3);
      r.step(S_OTHER, PIPE_2, 0, "Support", { type: "user", ownerGroupId: GROUP });
      r.item(ITEM(1), { assigneeId: ANNA });
      r.item(ITEM(2), { projectId: P2, createdBy: BEN });
      r.item(ITEM(3), { projectId: P3, pipelineId: PIPE_2, stepId: S_OTHER });
      r.item(ITEM(4), { projectId: null });
      r.ask(COMMENT(1), ITEM(1), 1_000, ANNA);
      r.ask(COMMENT(2), ITEM(2), 1_001, ANNA);
      r.ask(COMMENT(3), ITEM(3), 1_002, ANNA);
      r.ask(COMMENT(4), ITEM(4), 1_003, ANNA);
      r.ask(COMMENT(5), ITEM(1), 1_004, ADMIN);
      r.ask(COMMENT(6), ITEM(1), 1_005);
      r.message(MESSAGE(1), ANNA, { projectId: P2 });
      r.message(MESSAGE(2), ADMIN, { projectId: P1 });
      r.setting("ui.activeProjectId", P2);
    },
  ],
  [
    "a colleague who may see nothing, and a person-owned step",
    (r) => {
      base(r);
      colleagues(r);
      r.pipeline(PIPE_2, P2);
      r.step(S_OTHER, PIPE_2, 0, "Ben's", { type: "user", ownerPersonId: BEN });
      r.device(id(0xd4), BEN);
      r.item(ITEM(1));
      r.item(ITEM(2), { projectId: null });
      r.ask(COMMENT(1), ITEM(1), 1_000, ANNA);
      r.ask(COMMENT(2), ITEM(2), 1_001, ANNA);
    },
  ],
  [
    "a colleague in a solo-looking installation, and an archived project they work on",
    (r) => {
      r.person(LOCAL, "You", 0);
      r.project(P1, "ONE", 10, { archivedAt: 1 });
      r.project(P2, "TWO", 20);
      r.itemType(TYPE, "story", "Story");
      r.pipeline(PIPE, P1);
      r.step(S_USER, PIPE, 0, "Approve", { type: "user" });
      r.device(DEVICE_ANNA, LOCAL);
      r.item(ITEM(1), { assigneeId: LOCAL });
      r.item(ITEM(2), { projectId: P2 });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.ask(COMMENT(2), ITEM(2), 1_001);
      r.setting("ui.activeProjectId", P1);
    },
  ],
  [
    "the active project: archived, unknown, or not a string",
    (r) => {
      base(r);
      r.project(P3, "OLD", 5, { archivedAt: 1 });
      r.item(ITEM(1), { projectId: P2 });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.setting("ui.activeProjectId", 42);
    },
  ],
  [
    "the active project names one archived since",
    (r) => {
      base(r);
      r.project(P3, "OLD", 5, { archivedAt: 1 });
      r.item(ITEM(1), { projectId: P3 });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.setting("ui.activeProjectId", P3);
    },
  ],
  [
    "every project archived",
    (r) => {
      r.person(LOCAL, "You", 0);
      r.project(P1, "ONE", 10, { archivedAt: 1 });
      r.itemType(TYPE, "story", "Story");
      r.item(ITEM(1), { projectId: null, pipelineId: null, stepId: null });
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.message(MESSAGE(1), LOCAL, { projectId: P1 });
      r.message(MESSAGE(2), LOCAL);
    },
  ],
  [
    "the signed-in person stored as a number",
    (r) => {
      base(r);
      r.setting("managed.personId", 5);
      r.item(ITEM(1), { projectId: null });
      r.item(ITEM(2));
      r.ask(COMMENT(1), ITEM(1), 1_000, "5");
      r.ask(COMMENT(2), ITEM(1), 1_001, "5.0");
      r.ask(COMMENT(3), ITEM(2), 1_002);
      r.comment(COMMENT(4), ITEM(1), 1_003, { authorType: "human", authorId: "5" });
      r.mention(COMMENT(4), "5.0");
      r.message(MESSAGE(1), "5");
      r.message(MESSAGE(2), "5.0");
      r.message(MESSAGE(3), LOCAL);
    },
  ],
  [
    "the signed-in person stored as null",
    (r) => {
      base(r);
      r.setting("managed.personId", null);
      r.item(ITEM(1));
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.message(MESSAGE(1), LOCAL);
    },
  ],
  [
    "costs: runs and side calls",
    (r) => {
      base(r);
      r.item(ITEM(1));
      r.item(ITEM(2), { previewAt: 1 });
      r.item(ITEM(3));
      r.item(ITEM(4));
      r.run(RUN(1), ITEM(1), "succeeded", 120);
      r.run(RUN(2), ITEM(1), "failed", null);
      r.run(RUN(3), ITEM(1), "succeeded", 33);
      r.run(RUN(4), ITEM(2), "succeeded", 500);
      r.run(RUN(5), ITEM(3), "succeeded", 1.25);
      r.run(RUN(6), ITEM(3), "succeeded", "2.5");
      r.run(RUN(7), "no-such-item", "succeeded", 70);
      r.sideCall(id(0xc01), ITEM(1), "memory_select", 1_500_000);
      r.sideCall(id(0xc02), ITEM(1), "learning_review", 2_499_999);
      r.sideCall(id(0xc03), ITEM(1), "prompt_suggestion", 500_000);
      r.sideCall(id(0xc04), ITEM(1), "something_new", 1_000_000);
      r.sideCall(id(0xc05), ITEM(2), "memory_extract", 9_000_000);
      r.sideCall(id(0xc06), ITEM(3), "prompt_suggestion", 499_999);
      r.sideCall(id(0xc07), ITEM(3), "memory_consolidate", 2_500_000);
      r.sideCall(id(0xc08), ITEM(4), "memory_select", -1_500_000);
      r.sideCall(id(0xc09), ITEM(4), "prompt_suggestion", 3_500_000);
      r.sideCall(id(0xc0a), null, "memory_select", 7_000_000);
    },
  ],
];

/** Odd values a boolean column can hold, as drizzle reads them (`Number(value) === 1`). */
const FLAGS: unknown[] = [1, 2, 0, "1", " 1 ", 1.5, "0x1", "1e0", "", "x", "1.0", "\u00a01\n"];

for (const [index, flag] of FLAGS.entries()) {
  STATES.push([
    `a step whose flags are stored as ${JSON.stringify(flag)}`,
    (r) => {
      base(r);
      r.step(id(0x5a0), PIPE, 9, "Odd terminal", { type: "user", isTerminal: flag });
      r.step(id(0x5a1), PIPE, 10, "Odd off-board", { type: "user", offBoard: flag });
      r.item(ITEM(1));
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.run(RUN(1), ITEM(1), "awaiting_input");
      r.item(ITEM(2), { stepId: id(0x5a0) });
    },
  ]);
  STATES.push([
    `a step whose off-board flag is stored as ${JSON.stringify(flag)}`,
    (r) => {
      base(r);
      r.step(id(0x5a1), PIPE, 10, "Odd off-board", { type: "user", offBoard: flag });
      r.item(ITEM(1));
      r.ask(COMMENT(1), ITEM(1), 1_000);
      r.run(RUN(1), ITEM(1), "awaiting_input");
      r.item(ITEM(2), { stepId: index % 2 === 0 ? id(0x5a1) : S_USER });
    },
  ]);
}

const COST_ITEMS = [ITEM(1), ITEM(2), ITEM(3), ITEM(4), "no-such-item", ""];

describe("the item reads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const r = rows(db);
    const cases: RecordedCase[] = [];
    for (const [what, arrange] of STATES) {
      clearTables(db, TABLES);
      arrange(r);
      const calls: RecordedCall[] = [];
      for (const payload of INBOX_PAYLOADS) calls.push(await call(backend, "inbox:list", payload));
      for (const itemId of COST_ITEMS) calls.push(await call(backend, "costs:getForItem", { itemId }));
      cases.push({ what, tables: snapshot(db, TABLES), calls });
    }
    clearTables(db, TABLES);
    rows(db).person(LOCAL, "You", 0);
    const refusals: RecordedCall[] = [];
    for (const [channel, payload] of REFUSALS) refusals.push(await call(backend, channel, payload));
    cases.push({ what: "the contracts' refusals", tables: snapshot(db, TABLES), calls: refusals });
    holdTo("ported-items.json", { cases });
  });
});

/**
 * `items:list` and `items:listArchived`, which waited for the registry
 * (rust/eo-core/src/ported/registry.rs): every card's dispatch hold is the developer pack's gate.
 * A board the Rust hands back where a backend runs — a card a job filed, a card watching its
 * step, an item declaring `touches` — is recorded below, in `ported-items-beyond.json`, as the
 * core answers it where none was spawned; apps/shell's tests hold the hand-back.
 */
const BOARD_TABLES = [
  "app_settings",
  "projects",
  "people",
  "devices",
  "groups",
  "group_members",
  "item_types",
  "items",
  "item_extensions",
  "item_deps",
  "comments",
  "comment_mentions",
  "runs",
  "agents",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "transitions",
  "workspaces",
  "connector_bindings",
  "jira_connections",
  "job_occurrences",
  "jobs",
  "item_watches",
];

const B = (n: number): string => id(0x9000 + n);
const B_FEATURE = id(0x9a1);
const B_STORY = id(0x9a2);
const B_BUG = id(0x9a3);
const B_PIPE = id(0x9b1);
const B_BUILD = id(0x9c1);
const B_REVIEW = id(0x9c2);
const B_PR = id(0x9c3);
const B_APPROVE = id(0x9c4);
const B_DONE = id(0x9c5);
const B_CHAT = id(0x9c6);
const B_TEAM = id(0x9c7);
const B_NODISK = id(0x9c8);
const B_V1 = id(0x9d1);
const B_V2 = id(0x9d2);
const B_GIT = id(0x9e1);
const B_FOLDER = id(0x9e2);
const B_AGENT = id(0x9f1);
const B_JIRA = id(0x9f2);

const STORY_SHAPE = JSON.stringify({ type: "object", properties: { acceptance_criteria: { type: "array", items: { type: "string" }, "x-eo-criteria": true } }, required: [] });

interface CardFields {
  key?: string;
  typeId?: string;
  parentId?: string | null;
  workspaceId?: string | null;
  projectId?: string | null;
  title?: string;
  spec?: unknown;
  pipelineId?: string | null;
  stepId?: string | null;
  versionId?: string | null;
  priority?: number;
  archivedAt?: number | null;
  heldAt?: number | null;
  previewAt?: number | null;
  trialAt?: number | null;
  assigneeId?: string | null;
  createdAt?: number;
  updatedAt?: number;
}

function boardRows(db: Db) {
  const run = (statement: ReturnType<typeof sql>): void => {
    db.run(statement);
  };
  return {
    setting(key: string, value: unknown): void {
      run(sql`INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES (${key}, ${JSON.stringify(value)}, 0)`);
    },
    person(personId: string, name: string, createdAt: number): void {
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${personId}, ${name}, ${createdAt}, 0)`);
    },
    project(projectId: string, prefix: string, createdAt: number, archivedAt: number | null = null): void {
      run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at, archived_at) VALUES (${projectId}, ${`Project ${prefix}`}, ${prefix}, ${createdAt}, ${createdAt}, ${archivedAt})`);
    },
    type(typeId: string, slug: string, label: string, container: number, shape: string): void {
      run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, created_at) VALUES (${typeId}, ${P1}, ${"developer"}, ${slug}, ${label}, ${`${label}s`}, ${container}, ${shape}, 1)`);
    },
    pipeline(pipelineId: string, currentVersionId: string | null): void {
      run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at, current_version_id) VALUES (${pipelineId}, ${P1}, ${"Delivery"}, 1, 1, ${currentVersionId})`);
    },
    step(stepId: string, pipelineId: string, position: number, name: string, fields: { type?: string; entryAction?: string | null; terminal?: number; offBoard?: number; group?: string | null; workspaceId?: string | null; workspaceMode?: string } = {}): void {
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal, off_board, owner_group_id, workspace_id, workspace_mode)
        VALUES (${stepId}, ${pipelineId}, ${position}, ${name}, ${fields.type ?? "agent"}, ${fields.entryAction ?? null}, ${fields.terminal ?? 0}, ${fields.offBoard ?? 0}, ${fields.group ?? null}, ${fields.workspaceId ?? null}, ${fields.workspaceMode ?? "isolated"})`);
    },
    version(versionId: string, pipelineId: string, number: number, steps: unknown[]): void {
      run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at) VALUES (${versionId}, ${pipelineId}, ${number}, ${JSON.stringify(steps)}, ${"[]"}, ${null}, ${"[]"}, 1)`);
    },
    item(itemId: string, fields: CardFields = {}): void {
      run(sql`INSERT INTO items (id, key, type_id, parent_id, workspace_id, project_id, title, spec, pipeline_id, step_id, pipeline_version_id, priority, archived_at, held_at, preview_at, trial_at, assignee_id, created_at, updated_at)
        VALUES (${itemId}, ${fields.key ?? `B-${itemId.slice(-3)}`}, ${fields.typeId ?? B_STORY}, ${fields.parentId ?? null}, ${fields.workspaceId ?? null}, ${fields.projectId === undefined ? P1 : fields.projectId},
          ${fields.title ?? `Card ${itemId.slice(-3)}`}, ${fields.spec === undefined ? null : JSON.stringify(fields.spec)}, ${fields.pipelineId === undefined ? B_PIPE : fields.pipelineId},
          ${fields.stepId === undefined ? B_BUILD : fields.stepId}, ${fields.versionId ?? null}, ${fields.priority ?? 0}, ${fields.archivedAt ?? null}, ${fields.heldAt ?? null},
          ${fields.previewAt ?? null}, ${fields.trialAt ?? null}, ${fields.assigneeId ?? null}, ${fields.createdAt ?? 10}, ${fields.updatedAt ?? 20})`);
    },
    extension(itemId: string, extension: string, data: unknown): void {
      run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${itemId}, ${extension}, ${JSON.stringify(data)}, 1)`);
    },
    dep(itemId: string, dependsOnId: string, wait = "finished", waitStepId: string | null = null): void {
      run(sql`INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES (${itemId}, ${dependsOnId}, ${wait}, ${waitStepId})`);
    },
    move(moveId: string, itemId: string, from: string | null, to: string, ts: number): void {
      run(sql`INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, ts) VALUES (${moveId}, ${itemId}, ${from}, ${to}, ${"human"}, ${ts})`);
    },
    run(runId: string, itemId: string, status: string, agentId: string | null, startedAt: number | null): void {
      run(sql`INSERT INTO runs (id, item_id, agent_id, action, status, started_at) VALUES (${runId}, ${itemId}, ${agentId}, ${"implement"}, ${status}, ${startedAt})`);
    },
    agent(agentId: string, name: string): void {
      run(sql`INSERT INTO agents (id, name, role, provider, instructions) VALUES (${agentId}, ${name}, ${"implementer"}, ${"claude"}, ${"Do it."})`);
    },
    mention(commentId: string, itemId: string, target: string): void {
      run(sql`INSERT INTO comments (id, item_id, author_type, author_id, body, kind, created_at) VALUES (${commentId}, ${itemId}, ${"agent"}, ${B_AGENT}, ${"Look?"}, ${"question"}, 5)`);
      run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${commentId}, ${"human"}, ${target}, ${"open"})`);
    },
    workspace(workspaceId: string, kind: string, config: unknown, position: number): void {
      run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${workspaceId}, ${P1}, ${kind}, ${JSON.stringify(config)}, ${position}, ${position}, 1)`);
    },
    group(groupId: string): void {
      run(sql`INSERT INTO groups (id, name, created_at) VALUES (${groupId}, ${"Support"}, 1)`);
    },
    jira(): void {
      run(sql`INSERT INTO jira_connections (id, name, base_url, flavour, created_at, updated_at) VALUES (${B_JIRA}, ${"Jira"}, ${"https://jira.example"}, ${"cloud"}, 1, 1)`);
      run(sql`INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) VALUES (${id(0x9f3)}, ${P1}, ${"jira"}, ${JSON.stringify({ connectionId: B_JIRA, projectKey: "PRJ" })}, 1, 1)`);
    },
  };
}

/** A step as a version's document holds it. */
function boardSnapshotStep(stepId: string, name: string, fields: Record<string, unknown> = {}): Record<string, unknown> {
  return { id: stepId, pipelineId: B_PIPE, position: 0, name, type: "agent", entryAction: null, instructionsSummary: null, isTerminal: false, planMode: false, ...fields };
}

/** The pipeline, its steps and versions, the types, and the person this desktop is. */
function boardBase(r: ReturnType<typeof boardRows>): void {
  r.person(LOCAL, "You", 0);
  r.project(P1, "PA", 1);
  r.project(P2, "PB", 2);
  r.setting("ui.activeProjectId", P1);
  r.type(B_FEATURE, "feature", "Feature", 1, JSON.stringify({ type: "object", properties: {}, required: [] }));
  r.type(B_STORY, "story", "Story", 0, STORY_SHAPE);
  r.type(B_BUG, "bug", "Bug", 0, "{}");
  r.pipeline(B_PIPE, B_V2);
  r.step(B_BUILD, B_PIPE, 0, "Build", { entryAction: "implement" });
  r.step(B_REVIEW, B_PIPE, 1, "Review", { entryAction: "review" });
  r.step(B_PR, B_PIPE, 2, "Pull request", { type: "builtin", entryAction: "open_pull_request" });
  r.step(B_APPROVE, B_PIPE, 3, "Approve", { type: "user" });
  r.step(B_DONE, B_PIPE, 4, "Done", { type: "user", terminal: 1 });
  r.step(B_CHAT, B_PIPE, 5, "Chat", { type: "user", offBoard: 1 });
  r.step(B_TEAM, B_PIPE, 6, "Team", { type: "user", group: GROUP });
  r.step(B_NODISK, B_PIPE, 7, "No disk", { entryAction: "implement", workspaceId: "none" });
  r.version(B_V1, B_PIPE, 1, [
    boardSnapshotStep(B_BUILD, "Old build", { entryAction: "implement" }),
    boardSnapshotStep(B_REVIEW, "Old review", { entryAction: "review" }),
    boardSnapshotStep(B_APPROVE, "Old approve", { type: "user", isTerminal: true }),
  ]);
  r.version(B_V2, B_PIPE, 2, []);
  r.group(GROUP);
  r.agent(B_AGENT, "Ada");
}

/** A board with something of every kind on it. */
function boardFull(r: ReturnType<typeof boardRows>): void {
  boardBase(r);
  r.workspace(B_GIT, "git-worktree", { name: "repo", repoPath: "/r", baseBranch: "develop" }, 0);
  r.workspace(B_FOLDER, "folder", { path: "/notes" }, 1);
  r.jira();
  // Features: part done, none yet, all done.
  r.item(B(1), { typeId: B_FEATURE, stepId: null, pipelineId: null, title: "Half way", workspaceId: B_GIT });
  r.item(B(2), { parentId: B(1), stepId: B_DONE, title: "Shipped story" });
  r.item(B(3), { parentId: B(1), stepId: B_BUILD, title: "Building story", workspaceId: B_GIT, priority: 3, createdAt: 30 });
  r.item(B(4), { typeId: B_FEATURE, stepId: null, pipelineId: null, title: "Not started" });
  r.item(B(5), { typeId: B_FEATURE, stepId: null, pipelineId: null, title: "All done" });
  r.item(B(6), { parentId: B(5), stepId: B_DONE });
  // The gate: a review with nothing to judge against, and one with criteria.
  r.item(B(7), { stepId: B_REVIEW, title: "Review me" });
  r.item(B(8), { stepId: B_REVIEW, spec: { acceptance_criteria: ["It works", " "] }, workspaceId: B_FOLDER });
  r.item(B(9), { typeId: B_BUG, stepId: B_REVIEW, spec: { acceptance_criteria: ["Fixed"] } });
  // The gate: pull requests stacked on dependencies with and without one.
  r.item(B(10), { stepId: B_PR, title: "Stacked" });
  r.extension(B(10), "git", { branch: "eo/b10", stackedOn: { itemId: B(3), commit: "abc" } });
  r.item(B(11), { stepId: B_PR });
  r.extension(B(11), "git", { stackedOn: { itemId: B(8), commit: "def" } });
  r.extension(B(8), "git", { pullRequest: "https://forge/pr/8" });
  r.item(B(12), { stepId: B_PR });
  r.extension(B(12), "git", { stackedOn: { itemId: B(2), commit: "ghi" } });
  r.item(B(13), { stepId: B_PR });
  r.extension(B(13), "git", { stackedOn: { itemId: "gone", commit: "jkl" } });
  r.item(B(14), { stepId: B_PR });
  r.extension(B(14), "git", { stackedOn: { itemId: B(3), commit: 7 } });
  r.item(B(15), { stepId: B_DONE, title: "Finished PR" });
  r.extension(B(15), "git", { stackedOn: { itemId: B(3), commit: "x" } });
  // Left off the board.
  r.item(B(16), { stepId: B_CHAT, title: "A conversation" });
  r.item(B(17), { trialAt: 5, title: "A trial's" });
  r.item(B(18), { projectId: P2, title: "Elsewhere" });
  r.item(B(19), { archivedAt: 9, title: "Put away" });
  // Versions: a renamed step, and a step an older version made terminal.
  r.item(B(20), { stepId: B_BUILD, versionId: B_V1, title: "On v1" });
  r.item(B(21), { stepId: B_APPROVE, versionId: B_V1, title: "Finished on v1" });
  r.item(B(22), { stepId: B_BUILD, versionId: B_V2 });
  r.item(B(23), { stepId: "no-such-step", title: "Lost" });
  // People and teams.
  r.item(B(24), { stepId: B_TEAM, title: "For the team" });
  r.item(B(25), { stepId: B_APPROVE, assigneeId: ANNA });
  // Previews, held, nowhere.
  r.item(B(26), { stepId: B_APPROVE, previewAt: 3, heldAt: 4, title: "A preview" });
  r.item(B(27), { stepId: B_NODISK, workspaceId: B_GIT });
  r.extension(B(27), "jira", { key: "PRJ-27" });
  r.item(B(28), { stepId: B_BUILD, workspaceId: B_GIT });
  r.extension(B(28), "jira", { key: "PRJ-28", sync: false });
  r.extension(B(28), "git", { branch: "eo/b28", reviewers: ["a"], pushedHead: { commit: "c", pushUrl: null }, extra: 1 });
  r.item(B(29), { stepId: B_BUILD });
  r.extension(B(29), "jira", { key: 5 });
  r.extension(B(29), "git", { branch: 5 });
  // Dependencies of every rule.
  r.dep(B(7), B(2));
  r.dep(B(8), B(3));
  r.dep(B(9), B(3), "none");
  r.dep(B(20), B(3), "reached", B_REVIEW);
  r.dep(B(22), B(3), "reached", B_BUILD);
  r.dep(B(22), B(25), "reached", "gone-step");
  r.dep(B(24), "nobody");
  r.dep(B(24), B(5));
  r.dep(B(24), B(1));
  r.dep(B(28), B(19));
  r.dep(B(28), B(21));
  r.dep(B(29), B(16), "unknown");
  // Moves, runs and mentions.
  r.move(id(0x9701), B(3), B_APPROVE, B_BUILD, 500);
  r.move(id(0x9702), B(3), null, B_APPROVE, 100);
  r.move(id(0x9703), B(7), B_BUILD, B_BUILD, 300);
  r.run(id(0x9801), B(3), "failed", B_AGENT, 50);
  r.run(id(0x9802), B(3), "running", B_AGENT, 60);
  r.run(id(0x9803), B(3), "queued", null, null);
  r.run(id(0x9804), B(7), "succeeded", null, 5);
  r.run(id(0x9805), B(8), "succeeded", "gone-agent", 5);
  r.mention(id(0x9901), B(3), LOCAL);
  r.mention(id(0x9902), B(26), LOCAL);
  r.mention(id(0x9903), B(7), ANNA);
}

const BOARD_ASKED: [string, unknown][] = [
  ["items:list", undefined],
  ["items:list", {}],
  ["items:list", { projectId: P2 }],
  ["items:list", { projectId: null }],
  ["items:listArchived", undefined],
  ["items:list", { actingDeviceId: null }],
  ["items:list", { actingDeviceId: "unknown-device" }],
];

const BOARD_FILTERS: unknown[] = [
  { stepId: B_REVIEW },
  { stepName: "OLD BUILD" },
  { stepName: "build" },
  { pipelineId: B_PIPE },
  { type: "feature" },
  { type: "bug" },
  { parentKey: "B-001" },
  { parentKey: "nothing" },
  { keys: ["B-001", "B-007", "B-404"] },
  { text: "STORY" },
  { text: "%" },
  { createdSince: 20 },
  { updatedSince: 20 },
  { atTerminalStep: true },
  { atTerminalStep: false },
  { type: "story", atTerminalStep: false, text: "review" },
  { projectId: P1, keys: ["B-005"] },
];

describe("the board's lists, which the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const r = boardRows(db);
    const states: [string, () => void, unknown[]][] = [
      ["no project, no items", () => r.person(LOCAL, "You", 0), []],
      ["an empty board", () => boardBase(r), []],
      ["a board with every kind of card", () => boardFull(r), BOARD_FILTERS],
      ["a board with colleagues on it", () => {
        boardFull(r);
        r.person(ANNA, "Anna", 5);
      }, [{ stepId: B_APPROVE }, { stepId: B_TEAM }]],
      ["the archive", () => {
        boardBase(r);
        r.item(B(40), { archivedAt: 100, title: "Older" });
        r.item(B(41), { archivedAt: 300, title: "Newest", stepId: B_DONE });
        r.item(B(42), { archivedAt: 200, previewAt: 1, title: "A preview" });
        r.item(B(43), { archivedAt: 250, trialAt: 1 });
        r.item(B(44), { archivedAt: 150, typeId: B_FEATURE, stepId: null, pipelineId: null, title: "Old feature" });
        r.item(B(45), { archivedAt: 160, parentId: B(44), stepId: B_DONE });
        r.item(B(46), { title: "Live" });
        r.item(B(47), { archivedAt: 170, projectId: P2 });
        r.item(B(48), { archivedAt: 180, projectId: null });
      }, [{ type: "feature" }, { text: "old" }, { atTerminalStep: true }]],
      ["an archived project", () => {
        r.person(LOCAL, "You", 0);
        r.project(P1, "PA", 1, 9);
        r.project(P2, "PB", 2);
        r.type(B_STORY, "story", "Story", 0, STORY_SHAPE);
        r.item(B(50), { stepId: null, pipelineId: null });
        r.item(B(51), { projectId: P2, stepId: null, pipelineId: null });
      }, [{ projectId: P1 }]],
    ];
    const cases: RecordedCase[] = [];
    for (const [what, arrange, filters] of states) {
      clearTables(db, BOARD_TABLES);
      arrange();
      const calls: RecordedCall[] = [];
      for (const [channel, payload] of BOARD_ASKED) calls.push(await call(backend, channel, payload));
      for (const payload of filters) {
        calls.push(await call(backend, "items:list", payload));
        calls.push(await call(backend, "items:listArchived", payload));
      }
      cases.push({ what, tables: snapshot(db, BOARD_TABLES), calls });
    }
    clearTables(db, BOARD_TABLES);
    boardRows(db).person(LOCAL, "You", 0);
    const refusals: RecordedCall[] = [];
    for (const payload of [
      null,
      1,
      "x",
      { projectId: 1 },
      { stepId: "" },
      { stepId: 5 },
      { stepId: [] },
      { stepName: null },
      { keys: [] },
      { keys: "B-1" },
      { keys: [""] },
      { keys: [1] },
      { text: {} },
      { createdSince: -1 },
      { createdSince: 1.5 },
      { createdSince: "1" },
      { updatedSince: true },
      { atTerminalStep: "yes" },
      { actingDeviceId: 5 },
      { actingDeviceId: "d".repeat(101) },
      { stepId: "", type: 1, keys: [], actingDeviceId: 2 },
    ]) {
      refusals.push(await call(backend, "items:list", payload));
      refusals.push(await call(backend, "items:listArchived", payload));
    }
    cases.push({ what: "the contracts' refusals", tables: snapshot(db, BOARD_TABLES), calls: refusals });
    holdTo("ported-items-board.json", { cases });
  });
});

/**
 * `items:resolveKey`, which turns a key a caller typed into the item's id (EO-539). The MCP host
 * asks it before any tool that takes an item's id runs, so the core answers it itself (W8 M1c):
 * an outside client naming an item by its key reaches no Node backend in the `rust` configuration.
 */
const KEY_TABLES = ["projects", "people", "item_types", "items", "item_extensions"];

describe("an item's key, which the shell resolves in Rust", () => {
  it("resolves as the TypeScript backend resolves it", async () => {
    const db = backend.db;
    const r = boardRows(db);
    clearTables(db, BOARD_TABLES);
    r.person(LOCAL, "You", 0);
    r.project(P1, "PA", 1);
    r.project(P2, "PB", 2);
    r.project(P3, "MY-APP", 3, 9);
    r.type(B_STORY, "story", "Story", 0, STORY_SHAPE);
    const loose = { stepId: null, pipelineId: null };
    r.item(B(60), { ...loose, key: "PA-1" });
    r.item(B(61), { ...loose, key: "PA-2", archivedAt: 5 });
    r.item(B(62), { ...loose, key: "PB-7", projectId: P2 });
    r.item(B(63), { ...loose, key: "ZZ-3", projectId: null });
    r.item(B(64), { ...loose, key: "PA-9", projectId: P2 });
    r.item(B(65), { ...loose, key: "MY-APP-4", projectId: P3 });
    r.item(B(66), { ...loose, key: "PB-8", projectId: null });
    const calls: RecordedCall[] = [];
    for (const key of [
      "PA-1",
      "pa-1",
      "  PA-1\n",
      "PA-01",
      "PA-2",
      "PB-7",
      "ZZ-3",
      "zz-3",
      "PA-9",
      "PA-99",
      "PB-8",
      "QQ-1",
      "MY-APP-4",
      "my-app-4",
      "MY-APP-5",
      "APP-4",
      "#486",
      "EO-",
      "-1",
      "EO-1a",
      "EO486",
      "",
      " ",
      "PA-١",
      "Straße-1",
      "PA--1",
    ]) {
      calls.push(await call(backend, "items:resolveKey", { key }));
    }
    for (const payload of [undefined, null, 1, "PA-1", [], {}, { key: 1 }, { key: null }, { key: "PA-1", extra: true }]) {
      calls.push(await call(backend, "items:resolveKey", payload));
    }
    const cases: RecordedCase[] = [{ what: "keys of every kind", tables: snapshot(db, KEY_TABLES), calls }];
    clearTables(db, BOARD_TABLES);
    holdTo("ported-items-keys.json", { cases });
  });
});

/**
 * `items:get` and `items:getSections`, the item page whole or in parts. A request the Rust hands
 * back where a backend runs — an item a job filed, an item watching its step, an item declaring
 * `touches` — is recorded below, in `ported-items-beyond.json`, with a Jira binding whose
 * transitions ask for fields; apps/shell's tests hold the hand-back.
 */
const DETAIL_TABLES = [
  ...BOARD_TABLES,
  "jira_comment_links",
  "attachments",
  "jira_attachment_links",
  "outbox",
  "modules",
  "step_routes",
];

const D = (n: number): string => id(0xd000 + n);
const D_CASE = id(0xda4);
const D_OTHER_PIPE = id(0xdb2);
const D_MERGE = id(0xdc9);
const D_RETIRED = id(0xdca);
const D_LOOSE = id(0xdcb);
const D_MODULE = id(0xdf1);
const D_V3 = id(0xdd3);
const D_COMMENT = (n: number): string => id(0xd100 + n);
const D_FILE = (n: number): string => id(0xd200 + n);
const D_RUN = (n: number): string => id(0xd300 + n);
const D_MOVE = (n: number): string => id(0xd400 + n);
const D_PUSH = (n: number): string => id(0xd500 + n);

function detailRows(db: Db) {
  const run = (statement: ReturnType<typeof sql>): void => {
    db.run(statement);
  };
  const r = boardRows(db);
  return {
    ...r,
    body(itemId: string, body: string | null): void {
      run(sql`UPDATE items SET body = ${body} WHERE id = ${itemId}`);
    },
    results(stepId: string, results: unknown): void {
      run(sql`UPDATE pipeline_steps SET results = ${JSON.stringify(results)} WHERE id = ${stepId}`);
    },
    retire(stepId: string, version: number): void {
      run(sql`UPDATE pipeline_steps SET retired_version = ${version} WHERE id = ${stepId}`);
    },
    otherPipeline(pipelineId: string, projectId: string | null, entryStepId: string | null): void {
      run(sql`INSERT INTO pipelines (id, project_id, name, position, created_at, updated_at, entry_step_id) VALUES (${pipelineId}, ${projectId}, ${"Merging"}, 5, 1, 1, ${entryStepId})`);
    },
    route(routeId: string, from: string, resultKey: string, target: string, position: number, pipelineId: string = B_PIPE): void {
      run(sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position) VALUES (${routeId}, ${pipelineId}, ${from}, ${resultKey}, ${resultKey}, ${"info"}, ${target}, ${position})`);
    },
    versionWith(versionId: string, pipelineId: string, number: number, steps: unknown[], routes: unknown[]): void {
      run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at) VALUES (${versionId}, ${pipelineId}, ${number}, ${JSON.stringify(steps)}, ${JSON.stringify(routes)}, ${null}, ${"[]"}, 1)`);
    },
    comment(commentId: string, itemId: string, fields: { authorType?: string; authorId?: string | null; body?: string; kind?: string; options?: unknown; pinned?: number; createdAt: number; parentId?: string | null; runId?: string | null }): void {
      run(sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, pinned, created_at)
        VALUES (${commentId}, ${itemId}, ${fields.authorType ?? "agent"}, ${fields.authorId === undefined ? B_AGENT : fields.authorId}, ${fields.runId ?? null}, ${fields.parentId ?? null},
          ${fields.body ?? `Comment ${commentId.slice(-3)}`}, ${fields.kind ?? "note"}, ${fields.options === undefined ? null : JSON.stringify(fields.options)}, ${fields.pinned ?? 0}, ${fields.createdAt})`);
    },
    humanMention(commentId: string, target: string, status = "open"): void {
      run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${commentId}, ${"human"}, ${target}, ${status})`);
    },
    jiraComment(commentId: string): void {
      run(sql`INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (${commentId}, ${`J-${commentId.slice(-3)}`})`);
    },
    file(fileId: string, itemId: string, commentId: string | null, name: string, mimeType: string, createdAt: number, syncError: string | null = null): void {
      run(sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, created_at, jira_sync_error) VALUES (${fileId}, ${itemId}, ${commentId}, ${`/files/${name}`}, ${name}, ${mimeType}, ${1024}, ${createdAt}, ${syncError})`);
    },
    jiraFile(fileId: string): void {
      run(sql`INSERT INTO jira_attachment_links (attachment_id, jira_attachment_id) VALUES (${fileId}, ${`JA-${fileId.slice(-3)}`})`);
    },
    push(pushId: string, itemId: string, kind: string, lastError: string | null): void {
      run(sql`INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, next_attempt_at, last_error, created_at) VALUES (${pushId}, ${itemId}, ${B_GIT}, ${"jira"}, ${kind}, ${"{}"}, 1, ${lastError}, 1)`);
    },
    fullRun(runId: string, itemId: string, fields: Record<string, unknown>): void {
      run(sql`INSERT INTO runs (id, item_id, agent_id, action, status, attempt, thread_id, provider, error, tokens_in, tokens_out, cache_read_tokens, cache_write_tokens, turns, turns_scope, cost_cents, started_at, ended_at, verification, checks, step_id)
        VALUES (${runId}, ${itemId}, ${(fields.agentId as string | null | undefined) ?? null}, ${(fields.action as string | undefined) ?? "implement"}, ${(fields.status as string | undefined) ?? "succeeded"}, ${(fields.attempt as number | undefined) ?? 1},
          ${(fields.threadId as string | null | undefined) ?? null}, ${(fields.provider as string | null | undefined) ?? null}, ${(fields.error as string | null | undefined) ?? null}, ${(fields.tokensIn as number | null | undefined) ?? null},
          ${(fields.tokensOut as number | null | undefined) ?? null}, ${(fields.cacheRead as number | null | undefined) ?? null}, ${(fields.cacheWrite as number | null | undefined) ?? null}, ${(fields.turns as number | null | undefined) ?? null},
          ${(fields.turnsScope as string | null | undefined) ?? null}, ${(fields.costCents as number | null | undefined) ?? null}, ${(fields.startedAt as number | null | undefined) ?? null}, ${(fields.endedAt as number | null | undefined) ?? null},
          ${fields.verification === undefined ? null : JSON.stringify(fields.verification)}, ${fields.checks === undefined ? null : JSON.stringify(fields.checks)}, ${(fields.stepId as string | null | undefined) ?? null})`);
    },
    module(moduleId: string, name: string): void {
      run(sql`INSERT INTO modules (id, slug, name, description, code, manifest, created_at, updated_at) VALUES (${moduleId}, ${"post-it"}, ${name}, ${"Posts it."}, ${"export default 1"}, ${"{}"}, 1, 1)`);
    },
    jiraBinding(config: unknown): void {
      run(sql`INSERT INTO jira_connections (id, name, base_url, flavour, created_at, updated_at) VALUES (${B_JIRA}, ${"Jira"}, ${"https://jira.example"}, ${"cloud"}, 1, 1)`);
      run(sql`INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) VALUES (${id(0x9f3)}, ${P1}, ${"jira"}, ${JSON.stringify(config)}, 1, 1)`);
    },
  };
}

/** The decision step, its routes, another pipeline to hand off to, and an older version. */
function detailBase(r: ReturnType<typeof detailRows>): void {
  boardBase(r);
  r.type(D_CASE, "case", "Case", 0, JSON.stringify({ type: "object", properties: { summary: { type: "string" }, resolution: { type: "array", items: { type: "string" }, "x-eo-criteria": true } }, required: [] }));
  r.workspace(B_GIT, "git-worktree", { name: "repo", repoPath: "/r", baseBranch: "develop", forgeReviewers: ["octo", "cat"] }, 0);
  r.workspace(B_FOLDER, "folder", { path: "/notes" }, 1);
  r.results(B_APPROVE, [
    { key: "approve", label: "Approve", tone: "success" },
    { key: "send_back", label: "Send back", tone: "warning", requiresComment: true, extra: 1 },
    { key: "ask", label: "Ask" },
    { key: "finish", label: "Finish" },
    { key: "merge", label: "Merge" },
    { key: "nowhere", label: "Nowhere" },
  ]);
  r.results(B_TEAM, [{ key: "next", label: "Next" }]);
  r.results(B_DONE, "not results");
  r.route(id(0xde1), B_APPROVE, "approve", B_DONE, 2);
  r.route(id(0xde2), B_APPROVE, "send_back", B_BUILD, 1);
  r.route(id(0xde3), B_APPROVE, "ask", "user_attention", 3);
  r.route(id(0xde4), B_APPROVE, "finish", "terminal", 4);
  r.route(id(0xde5), B_APPROVE, "merge", D_MERGE, 5);
  r.otherPipeline(D_OTHER_PIPE, P1, D_MERGE);
  r.step(D_MERGE, D_OTHER_PIPE, 0, "Merge");
  r.step(D_RETIRED, D_OTHER_PIPE, 1, "Old merge");
  r.retire(D_RETIRED, 1);
  r.step(D_LOOSE, D_OTHER_PIPE, 2, "Loose", { type: "user", offBoard: 1 });
  r.versionWith(D_V3, B_PIPE, 3, [
    boardSnapshotStep(B_BUILD, "Old build", { entryAction: "implement", position: 0 }),
    boardSnapshotStep(B_APPROVE, "Old approve", { type: "user", position: 1, results: [{ key: "keep", label: "Keep" }, { key: "retire", label: "Retire" }, { key: "walk", label: "Walk on" }] }),
    boardSnapshotStep(B_REVIEW, "Old review", { entryAction: "review", position: 2 }),
    boardSnapshotStep(B_DONE, "Old done", { type: "user", position: 3, isTerminal: true }),
  ], [
    { id: id(0xdf8), pipelineId: B_PIPE, fromStepId: B_APPROVE, resultKey: "keep", label: "Keep", tone: "info", target: B_DONE, position: 0 },
    { id: id(0xdf9), pipelineId: B_PIPE, fromStepId: B_APPROVE, resultKey: "retire", label: "Retire", tone: "info", target: D_RETIRED, position: 1 },
    { id: id(0xdfa), pipelineId: B_PIPE, fromStepId: B_BUILD, resultKey: "done", label: "Done", tone: "info", target: B_APPROVE, position: 0 },
  ]);
  r.module(D_MODULE, "Post it");
}

/** An item with something of every kind on it, and the items around it. */
function detailFull(r: ReturnType<typeof detailRows>): void {
  detailBase(r);
  // The feature it belongs to, with a Reference and reviewers of its own.
  r.item(D(1), { typeId: B_FEATURE, stepId: null, pipelineId: null, title: "The feature", workspaceId: B_GIT });
  r.extension(D(1), "git", { reference: "ABC-1", reviewers: ["lead"] });
  r.item(D(2), { parentId: D(1), stepId: B_APPROVE, title: "Decide me", workspaceId: B_GIT, spec: { acceptance_criteria: ["It works", "  ", 3, "It is fast"], other: true } });
  r.body(D(2), "What it is.");
  r.extension(D(2), "jira", { key: "PRJ-2" });
  r.item(D(3), { parentId: D(1), stepId: B_DONE, title: "Done story" });
  r.item(D(4), { parentId: D(1), stepId: B_BUILD, title: "Building story" });
  r.extension(D(4), "git", { reference: "OWN-4", reviewers: [] });
  // The thread: seven comments, two outputs, files, mentions and Jira links.
  r.comment(D_COMMENT(1), D(2), { authorType: "human", authorId: null, body: "Please start.", createdAt: 100, pinned: 1 });
  r.comment(D_COMMENT(2), D(2), { authorType: "agent", body: "Which one?", kind: "question", options: ["A", { kind: "open", label: "Sign in", opens: { type: "runtimeSignIn", runtime: "codex" } }, 5], createdAt: 110, runId: D_RUN(1) });
  r.humanMention(D_COMMENT(2), LOCAL);
  r.comment(D_COMMENT(3), D(2), { authorType: "human", authorId: ANNA, body: "A.", createdAt: 120, parentId: D_COMMENT(2) });
  r.jiraComment(D_COMMENT(3));
  r.comment(D_COMMENT(4), D(2), { authorType: "agent", body: "```diff\n- a\n+ b\n```", kind: "output", createdAt: 130 });
  r.file(D_FILE(1), D(2), D_COMMENT(4), "shot.png", "image/png", 131);
  r.jiraFile(D_FILE(1));
  r.file(D_FILE(2), D(2), D_COMMENT(4), "log.txt", "text/plain", 132, "Upload failed");
  r.file(D_FILE(7), D(2), D_COMMENT(4), "notes.md", "text/markdown", 133);
  r.comment(D_COMMENT(5), D(2), { authorType: "engine", authorId: null, body: "Moved.", createdAt: 140 });
  r.comment(D_COMMENT(6), D(2), { authorType: "module", authorId: null, body: "Posted.", createdAt: 140, pinned: 1 });
  r.comment(D_COMMENT(7), D(2), { authorType: "agent", authorId: "gone-agent", body: "  ~~~~diff\n-x\n~~~~", kind: "output", createdAt: 150, parentId: D_COMMENT(4) });
  r.humanMention(D_COMMENT(7), LOCAL, "dismissed");
  r.comment(D_COMMENT(8), D(2), { authorType: "agent", authorId: "", body: "Empty author.", createdAt: 160 });
  r.humanMention(D_COMMENT(8), ANNA);
  // The item's own files, and their Jira sync.
  r.file(D_FILE(3), D(2), null, "spec.pdf", "application/pdf", 50);
  r.file(D_FILE(4), D(2), null, "mock.png", "image/png", 40, "");
  r.jiraFile(D_FILE(4));
  r.file(D_FILE(5), D(2), null, "broken.png", "image/png", 60, "Too big");
  r.push(D_PUSH(1), D(2), "status", "Status refused");
  r.push(D_PUSH(2), D(2), "attachment_upload", null);
  r.push(D_PUSH(3), D(2), "attachment_delete", "Gone already");
  r.push(D_PUSH(4), D(2), "attachment_upload", "Second error");
  // Moves and runs of every kind.
  r.move(D_MOVE(2), D(2), B_BUILD, B_APPROVE, 300);
  r.move(D_MOVE(1), D(2), null, B_BUILD, 300);
  r.move(D_MOVE(3), D(2), B_APPROVE, B_REVIEW, 200);
  r.fullRun(D_RUN(1), D(2), { agentId: B_AGENT, provider: "claude", threadId: "t-1", tokensIn: 10, tokensOut: 5, cacheRead: 2, cacheWrite: 1, turns: 3, turnsScope: "turn", costCents: 1.5, startedAt: 10, endedAt: 20, verification: { ok: true, steps: [{ name: "test", ok: true, detail: "No test command configured — skipped." }, { name: "lint", skipped: true }, { name: "build", ok: true }] }, checks: [{ key: "branch", passed: true, describes: "On its branch", extra: 1 }] });
  r.fullRun(D_RUN(2), D(2), { agentId: null, action: D_MODULE, provider: "module", status: "failed", error: "Boom", verification: { ok: 0 } });
  r.fullRun(D_RUN(3), D(2), { agentId: null, action: id(0xdee), provider: null, stepId: B_APPROVE, verification: [] });
  r.fullRun(D_RUN(4), D(2), { agentId: null, action: id(0xdef), stepId: "gone-step", turnsScope: "session", provider: "codex" });
  r.fullRun(D_RUN(5), D(2), { agentId: "gone-agent", action: "review", provider: "fake", attempt: 2, verification: "yes" });
  r.fullRun(D_RUN(6), D(2), { agentId: null, action: "open_pull_request", provider: null });
  // What it waits for, by every rule.
  r.item(D(5), { stepId: B_REVIEW, title: "Dependency in review" });
  r.item(D(6), { typeId: B_FEATURE, stepId: null, pipelineId: null, title: "Empty feature" });
  r.item(D(7), { stepId: "no-such-step", title: "Lost dependency" });
  r.dep(D(2), D(5));
  r.dep(D(2), D(1), "reached", B_DONE);
  r.dep(D(2), D(6), "reached", "gone-step");
  r.dep(D(2), D(7), "none");
  r.dep(D(2), "nobody");
  r.dep(D(2), D(3), "odd");
  r.dep(D(4), D(5));
  // Around it: an archived item, one on an archived project, one on a terminal step, one in
  // review, one with a run in flight, one off the board, an older version's, one on no pipeline.
  r.project(P3, "PC", 3, 9);
  r.item(D(10), { archivedAt: 99, stepId: B_APPROVE, title: "Put away", parentId: D(1) });
  r.item(D(11), { projectId: P3, stepId: B_APPROVE, workspaceId: B_FOLDER, assigneeId: ANNA, title: "On an archived project" });
  r.item(D(12), { projectId: P3, stepId: B_BUILD, workspaceId: B_GIT, title: "Building elsewhere" });
  r.extension(D(12), "git", { branch: "eo/d12" });
  r.move(D_MOVE(4), D(12), null, B_BUILD, 77);
  r.item(D(13), { stepId: B_REVIEW, title: "In review" });
  r.item(D(14), { stepId: B_REVIEW, title: "Being reviewed" });
  r.fullRun(D_RUN(7), D(14), { agentId: B_AGENT, action: "review", status: "running", startedAt: 5 });
  r.item(D(15), { stepId: B_CHAT, title: "A conversation" });
  r.comment(D_COMMENT(9), D(15), { authorType: "agent", body: "Report", kind: "output", createdAt: 10 });
  r.item(D(16), { stepId: B_APPROVE, versionId: D_V3, title: "On v3" });
  r.item(D(17), { typeId: B_FEATURE, stepId: null, pipelineId: null, archivedAt: 5, title: "Archived feature" });
  r.item(D(18), { parentId: D(17), stepId: B_DONE });
  r.item(D(19), { typeId: D_CASE, stepId: B_TEAM, spec: { resolution: ["Refunded"], acceptance_criteria: ["Not this"] }, title: "A case" });
  r.comment(D_COMMENT(10), D(19), { authorType: "human", authorId: null, body: "Here.", kind: "output", createdAt: 10 });
  r.file(D_FILE(6), D(19), D_COMMENT(10), "refund.csv", "text/csv", 11);
  r.item(D(20), { stepId: B_DONE, title: "Finished", projectId: null, pipelineId: null });
  r.item(D(21), { stepId: B_APPROVE, previewAt: 1, heldAt: 2, title: "A preview" });
}

/** What each item is asked, beyond its page and its whole read. */
const DETAIL_SECTIONS: Record<string, unknown>[] = [
  { include: ["ticket"] },
  { include: ["comments"] },
  { include: ["comments"], commentsLimit: 2 },
  { include: ["comments", "comments"], commentsSince: 130 },
  { pinnedOnly: true },
  { pinnedOnly: false },
  { include: ["runs"], runsLimit: 2 },
  { include: ["decision", "dependsOn", "transitions"] },
  { commentsLimit: 1000, runsLimit: 1000 },
];

describe("the item page, which the shell answers in Rust", () => {
  it("answers as the TypeScript backend answers", async () => {
    const db = backend.db;
    const r = detailRows(db);
    const all = (n: number[]): string[] => n.map(D);
    const states: [string, () => void, string[]][] = [
      ["no items", () => r.person(LOCAL, "You", 0), [D(2)]],
      ["an item with everything on it", () => detailFull(r), all([1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 13, 14, 15, 16, 17, 19, 20])],
      ["the same with colleagues", () => {
        detailFull(r);
        r.person(ANNA, "Anna", 5);
        r.setting("ui.activeProjectId", P2);
      }, all([2, 11, 16, 21])],
      ["a project mirrored to Jira", () => {
        detailFull(r);
        r.jiraBinding({ connectionId: B_JIRA, projectKey: "PRJ" });
      }, all([2, 11])],
      ["a Jira binding naming no project", () => {
        detailFull(r);
        r.jiraBinding({ connectionId: B_JIRA, projectKey: "", transitionFields: {} });
      }, all([2])],
    ];
    const cases: RecordedCase[] = [];
    for (const [what, arrange, items] of states) {
      clearTables(db, DETAIL_TABLES);
      arrange();
      const calls: RecordedCall[] = [];
      for (const itemId of items) {
        calls.push(await call(backend, "items:get", { itemId }));
        calls.push(await call(backend, "items:getSections", { itemId }));
      }
      if (items.includes(D(2))) {
        calls.push(await call(backend, "items:get", { itemId: D(2), from: D_COMMENT(3) }));
        calls.push(await call(backend, "items:get", { itemId: D(2), from: D_COMMENT(1) }));
        calls.push(await call(backend, "items:get", { itemId: D(2), from: D_COMMENT(9) }));
        calls.push(await call(backend, "items:get", { itemId: D(2), from: "nothing" }));
        for (const sections of DETAIL_SECTIONS) calls.push(await call(backend, "items:getSections", { itemId: D(2), ...sections }));
      }
      for (const itemId of items.filter((each) => each !== D(2)).slice(0, 6)) {
        calls.push(await call(backend, "items:getSections", { itemId, include: ["decision", "comments"], commentsLimit: 1 }));
      }
      calls.push(await call(backend, "items:get", { itemId: "no-such-item" }));
      calls.push(await call(backend, "items:getSections", { itemId: "no-such-item", include: ["runs"] }));
      cases.push({ what, tables: snapshot(db, DETAIL_TABLES), calls });
    }
    clearTables(db, DETAIL_TABLES);
    boardRows(db).person(LOCAL, "You", 0);
    const refusals: RecordedCall[] = [];
    for (const payload of [undefined, null, "x", 1, [], {}, { itemId: 5 }, { itemId: null }, { itemId: "x", from: null }, { itemId: "x", from: 5 }, { from: "y" }, { itemId: "x", extra: 1 }]) {
      refusals.push(await call(backend, "items:get", payload));
    }
    for (const payload of [
      undefined,
      null,
      "x",
      {},
      { itemId: 1 },
      { itemId: "x", include: [] },
      { itemId: "x", include: "ticket" },
      { itemId: "x", include: null },
      { itemId: "x", include: ["nope", "ticket", 5] },
      { itemId: "x", commentsLimit: 0 },
      { itemId: "x", commentsLimit: 1001 },
      { itemId: "x", commentsLimit: 1.5 },
      { itemId: "x", commentsLimit: "1" },
      { itemId: "x", commentsLimit: null },
      { itemId: "x", commentsLimit: -3 },
      { itemId: "x", commentsSince: -1 },
      { itemId: "x", commentsSince: 0 },
      { itemId: "x", commentsSince: 1e20 },
      { itemId: "x", pinnedOnly: "yes" },
      { itemId: "x", runsLimit: 0 },
      { itemId: "x", runsLimit: 2000.5 },
      { itemId: "x", runsLimit: [] },
      { include: [], commentsLimit: 0, commentsSince: -1, pinnedOnly: 1, runsLimit: 0 },
    ]) {
      refusals.push(await call(backend, "items:getSections", payload));
    }
    cases.push({ what: "the contracts' refusals", tables: snapshot(db, DETAIL_TABLES), calls: refusals });
    holdTo("ported-items-detail.json", { cases });
  });
});

/**
 * The board and the item page past their own rows, as the core answers them where no backend
 * was spawned (W8 LF-1, `ported::items::register_without_backend`): cards declaring `touches`, one
 * held behind another; cards a scheduled job and a watch job filed; cards on a step that keeps
 * checking, with the watch of their stay and a stale one; and a Jira binding whose transitions ask
 * for fields. apps/shell's `tests/ported/items.rs` replays `ported-items-beyond.json` there; where
 * a backend runs, the Rust still hands these to it.
 */
const BEYOND_TABLES = [...DETAIL_TABLES, "job_events"];
const BEYOND_SCHEDULED = id(0xe01);
const BEYOND_WATCHING = id(0xe02);
const BEYOND_DELETED = id(0xe03);

function beyondRows(db: Db) {
  const run = (statement: ReturnType<typeof sql>): void => {
    db.run(statement);
  };
  return {
    job(jobId: string, name: string, trigger: unknown, deletedAt: number | null = null): void {
      run(sql`INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, owner_id, created_at, updated_at, deleted_at)
        VALUES (${jobId}, ${P1}, ${name}, ${JSON.stringify(trigger)}, ${B_PIPE}, ${LOCAL}, 1, 1, ${deletedAt})`);
    },
    occurrence(occurrenceId: string, jobId: string, itemId: string, status: string, dueAt: number): void {
      run(sql`INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, item_id) VALUES (${occurrenceId}, ${jobId}, ${dueAt}, ${status === "fired" ? dueAt + 1 : null}, ${status}, ${itemId})`);
    },
    finding(eventId: string, jobId: string, itemId: string, key: string, outcome = "created"): void {
      run(sql`INSERT INTO job_events (id, job_id, received_at, event_key, payload, outcome, item_id) VALUES (${eventId}, ${jobId}, 5, ${key}, ${"{}"}, ${outcome}, ${itemId})`);
    },
    watchStep(stepId: string, everyMinutes: number, giveUpHours: number | null): void {
      run(sql`UPDATE pipeline_steps SET watch_every_minutes = ${everyMinutes}, watch_give_up_hours = ${giveUpHours} WHERE id = ${stepId}`);
    },
    watch(watchId: string, itemId: string, stepId: string, initiationId: string | null, fields: { lastCheckedAt?: number; checks?: number; failures?: number; lastError?: string } = {}): void {
      run(sql`INSERT INTO item_watches (id, item_id, step_id, initiation_id, started_at, last_checked_at, next_check_at, checks, consecutive_failures, last_error)
        VALUES (${watchId}, ${itemId}, ${stepId}, ${initiationId}, 1000, ${fields.lastCheckedAt ?? null}, 2000, ${fields.checks ?? 0}, ${fields.failures ?? 0}, ${fields.lastError ?? null})`);
    },
  };
}

/** Every item page `beyondFull` adds something to. */
const BEYOND_ITEMS = [30, 31, 32, 33, 34, 35, 36, 37, 38, 19].map(D);

/** The item page's every kind, and the cards that go beyond their own rows. */
function beyondFull(r: ReturnType<typeof detailRows>, b: ReturnType<typeof beyondRows>): void {
  detailFull(r);
  // Two cards touching one path in one repository, one of them running; one touching elsewhere.
  r.item(D(30), { stepId: B_BUILD, workspaceId: B_GIT, title: "Running and touching", spec: { touches: ["src/a.ts"] }, createdAt: 40 });
  r.fullRun(D_RUN(30), D(30), { agentId: B_AGENT, status: "running", stepId: B_BUILD, startedAt: 41 });
  r.item(D(31), { stepId: B_BUILD, workspaceId: B_GIT, title: "Waiting to touch", spec: { touches: ["src/"] }, createdAt: 42 });
  r.item(D(32), { stepId: B_BUILD, workspaceId: B_GIT, title: "Touching elsewhere", spec: { touches: ["docs/x.md"] }, createdAt: 43 });
  // Filed by a scheduled job (twice skipped before), by a watch for a finding, and by a job since deleted.
  b.job(BEYOND_SCHEDULED, "Nightly", { kind: "schedule", schedule: { kind: "cron", expression: "0 3 * * *" }, timeZone: "UTC", catchUpWithinMinutes: 180 });
  b.job(BEYOND_WATCHING, "Shop watch", { kind: "watch", moduleId: D_MODULE, inputs: {}, everyMinutes: 5, waitWhileOpen: false });
  b.job(BEYOND_DELETED, "Gone job", { kind: "manual" }, 50);
  r.item(D(33), { stepId: B_BUILD, title: "Filed at night" });
  b.occurrence(id(0xe11), BEYOND_SCHEDULED, D(33), "skipped", 300);
  b.occurrence(id(0xe12), BEYOND_SCHEDULED, D(33), "fired", 200);
  r.fullRun(D_RUN(33), D(33), { agentId: B_AGENT, costCents: 2.25, startedAt: 210, endedAt: 220 });
  r.item(D(34), { stepId: B_REVIEW, title: "A finding" });
  b.occurrence(id(0xe13), BEYOND_WATCHING, D(34), "fired", 400);
  b.finding(id(0xe21), BEYOND_WATCHING, D(34), "order-42");
  b.finding(id(0xe22), BEYOND_WATCHING, D(34), "order-43", "duplicate");
  r.item(D(37), { stepId: B_DONE, title: "Filed by a deleted job", archivedAt: 600 });
  b.occurrence(id(0xe14), BEYOND_DELETED, D(37), "fired", 500);
  // A step that keeps checking: the watch of each stay, one counting failures, one left from an older stay.
  b.watchStep(B_TEAM, 5, 2);
  b.watch(id(0xe31), D(19), B_TEAM, `initial:${D(19)}:${B_TEAM}`);
  r.item(D(35), { stepId: B_TEAM, title: "Watched after a move" });
  r.move(D_MOVE(35), D(35), B_BUILD, B_TEAM, 700);
  b.watch(id(0xe32), D(35), B_TEAM, D_MOVE(35), { lastCheckedAt: 1500, checks: 3, failures: 1, lastError: "Timed out" });
  r.item(D(36), { stepId: B_TEAM, title: "A stale watch" });
  r.move(D_MOVE(36), D(36), B_BUILD, B_TEAM, 710);
  b.watch(id(0xe33), D(36), B_TEAM, "an-older-stay");
  r.item(D(38), { stepId: B_APPROVE, title: "Watched elsewhere" });
  b.watch(id(0xe34), D(38), B_TEAM, `initial:${D(38)}:${B_TEAM}`);
}

describe("the board and the item page past their own rows, which the core answers", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const r = detailRows(db);
    const b = beyondRows(db);
    const transitionFields = {
      Done: { requires: [{ id: "f1", name: "Resolution", schemaType: "option", allowedValues: [{ id: "1", value: "Fixed" }] }], values: { f1: { id: "1" } } },
      Closed: { requires: [], values: {} },
    };
    const states: [string, () => void, string[]][] = [
      ["cards past their own rows", () => beyondFull(r, b), BEYOND_ITEMS],
      ["the same, the watch never giving up", () => {
        beyondFull(r, b);
        b.watchStep(B_TEAM, 1, null);
      }, [D(19), D(35)]],
      ["the running card finished", () => {
        beyondFull(r, b);
        db.run(sql`UPDATE runs SET status = 'succeeded' WHERE id = ${D_RUN(30)}`);
      }, [D(31)]],
      ["a Jira binding whose transitions ask for fields", () => {
        detailFull(r);
        r.jiraBinding({ connectionId: B_JIRA, projectKey: "PRJ", transitionFields });
      }, [D(2), D(11)]],
    ];
    const cases: RecordedCase[] = [];
    for (const [what, arrange, items] of states) {
      clearTables(db, BEYOND_TABLES);
      arrange();
      const calls: RecordedCall[] = [];
      calls.push(await call(backend, "items:list", undefined));
      calls.push(await call(backend, "items:list", { stepId: B_TEAM }));
      calls.push(await call(backend, "items:list", { keys: ["B-d31", "B-d33"] }));
      calls.push(await call(backend, "items:listArchived", undefined));
      for (const itemId of items) {
        calls.push(await call(backend, "items:get", { itemId }));
        calls.push(await call(backend, "items:getSections", { itemId }));
        calls.push(await call(backend, "items:getSections", { itemId, include: ["ticket"] }));
      }
      cases.push({ what, tables: snapshot(db, BEYOND_TABLES), calls });
    }
    holdTo("ported-items-beyond.json", { cases });
  });
});
