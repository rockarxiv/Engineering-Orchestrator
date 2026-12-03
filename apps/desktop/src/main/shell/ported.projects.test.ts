import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { call, clearTables, holdTo, snapshot, startPortedBackend, type PortedBackend, type RecordedCall, type RecordedCase } from "../testing/portedRecorder.js";

/**
 * `projects:list` and `itemTypes:list`, as the TypeScript backend answers them, for
 * rust/eo-core/src/ported/projects.rs (rust/eo-core/src/ported/PORTING.md).
 *
 * The rest of the group's candidates stay with the backend; projects.rs says why.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

/** Every table these channels read. */
const TABLES = [
  "app_settings",
  "projects",
  "people",
  "devices",
  "group_members",
  "workspaces",
  "item_types",
  "items",
  "item_extensions",
  "runs",
  "side_calls",
  "pipelines",
  "pipeline_steps",
];

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;
const LOCAL = "01a0a0af-6d78-73d8-9954-953391d30f68";
const ANNA = id(0x101);
const BEN = id(0x102);
const GHOST = id(0x103);
const DEVICE_ADMIN = id(0xd1);
const DEVICE_ANNA = id(0xd2);
const DEVICE_BEN = id(0xd3);
const DEVICE_GHOST = id(0xd4);
const DEVICE_LOCAL = id(0xd5);
const GROUP = id(0x6a);
const OTHER_GROUP = id(0x6b);
const PROJECT_A = id(0xa);
const PROJECT_B = id(0xb);
const PROJECT_C = id(0xc);
const PROJECT_D = id(0xd);
const TYPE_STORY = id(0x71);
const TYPE_BUG = id(0x72);
const TYPE_FEATURE = id(0x73);
const TYPE_LOCAL = id(0x74);
const TYPE_OTHER = id(0x75);
const TYPE_GONE = id(0x7f);
const WORKSPACE_1 = id(0x81);
const WORKSPACE_2 = id(0x82);
const WORKSPACE_3 = id(0x83);
const WORKSPACE_4 = id(0x84);
const WORKSPACE_5 = id(0x85);
const PIPELINE_A = id(0x91);
const PIPELINE_B = id(0x92);
const PIPELINE_SEED = id(0x93);

/** What every case asks, in this order. */
const ASKED: [string, unknown][] = [
  ["projects:list", undefined],
  ["projects:list", {}],
  ["projects:list", { actingDeviceId: null }],
  ["projects:list", { actingDeviceId: DEVICE_ADMIN }],
  ["projects:list", { actingDeviceId: DEVICE_ANNA }],
  ["projects:list", { actingDeviceId: DEVICE_BEN }],
  ["projects:list", { actingDeviceId: DEVICE_GHOST }],
  ["projects:list", { actingDeviceId: DEVICE_LOCAL }],
  ["projects:list", { actingDeviceId: "no-such-device" }],
  ["itemTypes:list", {}],
  ["itemTypes:list", { projectId: null }],
  ["itemTypes:list", { projectId: PROJECT_A }],
  ["itemTypes:list", { projectId: PROJECT_B }],
  ["itemTypes:list", { projectId: "no-such-project" }],
];

/** Payloads each channel's contract refuses, and a few it lets through. */
const PAYLOADS: [string, unknown][] = [
  ["projects:list", null],
  ["projects:list", 5],
  ["projects:list", "x"],
  ["projects:list", []],
  ["projects:list", true],
  ["projects:list", { actingDeviceId: 5 }],
  ["projects:list", { actingDeviceId: true }],
  ["projects:list", { actingDeviceId: {} }],
  ["projects:list", { actingDeviceId: [] }],
  ["projects:list", { actingDeviceId: "x".repeat(101) }],
  ["projects:list", { actingDeviceId: "x".repeat(100) }],
  ["projects:list", { actingDeviceId: "é".repeat(100) }],
  ["projects:list", { actingDeviceId: "😀".repeat(100) }],
  ["projects:list", { actingDeviceId: "😀".repeat(101) }],
  ["projects:list", { actingDeviceId: "" }],
  ["projects:list", { other: 1 }],
  ["itemTypes:list", undefined],
  ["itemTypes:list", null],
  ["itemTypes:list", 5],
  ["itemTypes:list", "x"],
  ["itemTypes:list", []],
  ["itemTypes:list", { projectId: 5 }],
  ["itemTypes:list", { projectId: false }],
  ["itemTypes:list", { projectId: [] }],
  ["itemTypes:list", { projectId: {} }],
  ["itemTypes:list", { projectId: "" }],
  ["itemTypes:list", { other: 1 }],
];

let backend: PortedBackend;

beforeAll(async () => {
  vi.spyOn(console, "log").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  backend = await startPortedBackend();
});

afterAll(async () => {
  await backend.stop();
});

type Row = Record<string, string | number | null>;

/** One raw row, exactly as given. */
function insert(db: Db, table: string, row: Row): void {
  const columns = Object.keys(row).map((column) => `"${column}"`);
  const values = Object.values(row).map((value) => sql`${value}`);
  db.run(sql`${sql.raw(`INSERT INTO "${table}" (${columns.join(", ")}) VALUES (`)}${sql.join(values, sql`, `)}${sql.raw(")")}`);
}

function rows(db: Db) {
  return {
    setting(key: string, value: unknown): void {
      insert(db, "app_settings", { key, value: JSON.stringify(value), updated_at: 0 });
    },
    person(personId: string, name: string, createdAt: number, isAdmin: number | string = 0): void {
      insert(db, "people", { id: personId, name, created_at: createdAt, is_admin: isAdmin });
    },
    you(): void {
      insert(db, "people", { id: LOCAL, name: "You", created_at: 1, is_admin: 0 });
    },
    device(deviceId: string, personId: string, revokedAt: number | null = null): void {
      insert(db, "devices", { id: deviceId, person_id: personId, name: "laptop", token_hash: `hash-${deviceId}`, created_at: 1, revoked_at: revokedAt });
    },
    member(groupId: string, personId: string): void {
      insert(db, "group_members", { group_id: groupId, person_id: personId });
    },
    project(projectId: string, keyPrefix: string, createdAt: number, extra: Row = {}): void {
      insert(db, "projects", { id: projectId, name: `Project ${keyPrefix}`, key_prefix: keyPrefix, created_at: createdAt, updated_at: createdAt, ...extra });
    },
    workspace(workspaceId: string, projectId: string | null, kind: string, config: string, position: number): void {
      insert(db, "workspaces", { id: workspaceId, project_id: projectId, kind, config, position, created_at: 1, updated_at: 1 });
    },
    itemType(typeId: string, projectId: string | null, slug: string, createdAt: number, extra: Row = {}): void {
      insert(db, "item_types", {
        id: typeId,
        project_id: projectId,
        pack_slug: "developer",
        slug,
        label: slug[0]!.toUpperCase() + slug.slice(1),
        plural: `${slug}s`,
        container: 0,
        spec_shape: JSON.stringify({ type: "object", properties: {}, required: [] }),
        action_overrides: "{}",
        created_at: createdAt,
        ...extra,
      });
    },
    item(itemId: string, key: string, typeId: string, projectId: string | null, extra: Row = {}): void {
      insert(db, "items", { id: itemId, key, type_id: typeId, project_id: projectId, title: key, created_at: 1, updated_at: 1, ...extra });
    },
    extension(itemId: string, extension: string, data: string): void {
      insert(db, "item_extensions", { item_id: itemId, extension, data, updated_at: 1 });
    },
    run(runId: string, itemId: string, costCents: number | null): void {
      insert(db, "runs", { id: runId, item_id: itemId, action: "implement", status: "succeeded", cost_cents: costCents });
    },
    sideCall(callId: string, projectId: string | null, itemId: string | null, microcents: number): void {
      insert(db, "side_calls", {
        id: callId,
        purpose: "memory",
        project_id: projectId,
        item_id: itemId,
        backend: "claude",
        cost_microcents: microcents,
        started_at: 1,
        duration_ms: 1,
        outcome: "ok",
      });
    },
    pipeline(pipelineId: string, projectId: string | null): void {
      insert(db, "pipelines", { id: pipelineId, project_id: projectId, name: "Pipeline", created_at: 1, updated_at: 1 });
    },
    step(stepId: string, pipelineId: string, owner: { person?: string; group?: string }): void {
      insert(db, "pipeline_steps", {
        id: stepId,
        pipeline_id: pipelineId,
        position: 0,
        name: "Approve",
        type: "human",
        owner_person_id: owner.person ?? null,
        owner_group_id: owner.group ?? null,
      });
    },
  };
}

type Rows = ReturnType<typeof rows>;

const git = (name: string, extra: Record<string, unknown> = {}): string => JSON.stringify({ name, repoPath: `/repos/${name}`, ...extra });

/** Several people, devices for each, and projects each person has work on in a different way. */
function organisation(r: Rows): void {
  r.you();
  r.person(ANNA, "Anna", 2, 0);
  r.person(BEN, "Ben", 3, 1);
  r.device(DEVICE_ADMIN, BEN);
  r.device(DEVICE_ANNA, ANNA, 99);
  r.device(DEVICE_GHOST, GHOST);
  r.device(DEVICE_LOCAL, LOCAL);
  r.project(PROJECT_A, "AAA", 10);
  r.project(PROJECT_B, "BBB", 20);
  r.project(PROJECT_C, "CCC", 30);
  r.project(PROJECT_D, "DDD", 40);
  r.itemType(TYPE_STORY, null, "story", 1);
}

const STATES: [string, (r: Rows) => void][] = [
  ["a new installation", (r) => r.you()],
  [
    "one project, nothing on it",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
    },
  ],
  [
    "projects created at the same moment, the active one second",
    (r) => {
      r.you();
      r.project(PROJECT_C, "CCC", 10);
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 5);
      r.setting("ui.activeProjectId", PROJECT_A);
    },
  ],
  [
    "the active project is gone",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
      r.setting("ui.activeProjectId", "gone");
    },
  ],
  [
    "the active project is archived",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10, { archived_at: 50 });
      r.project(PROJECT_B, "BBB", 20);
      r.project(PROJECT_C, "CCC", 30);
      r.setting("ui.activeProjectId", PROJECT_A);
    },
  ],
  [
    "every project archived, one at nought",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10, { archived_at: 50 });
      r.project(PROJECT_B, "BBB", 20, { archived_at: 0 });
      r.setting("ui.activeProjectId", PROJECT_B);
      r.itemType(TYPE_STORY, null, "story", 1);
      r.itemType(TYPE_LOCAL, PROJECT_A, "case", 1);
    },
  ],
  [
    "the active project stored as a number",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
      r.setting("ui.activeProjectId", 7);
    },
  ],
  [
    "the active project stored as null",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
      r.setting("ui.activeProjectId", null);
    },
  ],
  [
    "the preview project, and the record's columns",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10, { managed_at: 100, kept_local_at: null, adopting_at: 300, owner_id: ANNA });
      r.project(PROJECT_B, "BBB", 20, { kept_local_at: 200 });
      r.project(PROJECT_C, "CCC", 30, { managed_at: 1.5 });
      r.setting("gallery.previewProjectId", PROJECT_B);
      r.setting("ui.activeProjectId", PROJECT_B);
    },
  ],
  [
    "the preview names a project that is gone",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.setting("gallery.previewProjectId", "gone");
    },
  ],
  [
    "the preview stored as null",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.setting("gallery.previewProjectId", null);
    },
  ],
  [
    "the preview stored as a number naming a project whose id is that number",
    (r) => {
      r.you();
      r.project("7", "SEV", 10);
      r.project("7.5", "SVF", 11);
      r.project(PROJECT_A, "AAA", 12);
      r.setting("gallery.previewProjectId", 7);
    },
  ],
  [
    "the preview stored as a fraction",
    (r) => {
      r.you();
      r.project("7", "SEV", 10);
      r.project("7.5", "SVF", 11);
      r.setting("gallery.previewProjectId", 7.5);
    },
  ],
  [
    "workspaces of every kind",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
      r.workspace(WORKSPACE_3, PROJECT_A, "git-worktree", git("web"), 1);
      r.workspace(WORKSPACE_2, PROJECT_A, "folder", JSON.stringify({ path: "/srv/share" }), 1);
      r.workspace(WORKSPACE_1, PROJECT_A, "scratch", "{}", 2);
      r.workspace(WORKSPACE_4, PROJECT_A, "none", "null", 0);
      r.workspace(WORKSPACE_5, null, "git-worktree", git("orphan"), 0);
      r.workspace(id(0x86), PROJECT_B, "a-pack-kind", JSON.stringify([1, 2]), -1);
      r.workspace(
        id(0x87),
        PROJECT_B,
        "git-worktree",
        git("full", {
          description: null,
          baseBranch: "trunk",
          testCommand: "pnpm test",
          lintCommand: null,
          buildCommand: null,
          checkTimeoutMinutes: 120,
          forgeOpenPr: true,
          forgeKind: "gitlab",
          forgeRemote: "upstream",
          forgeDraft: false,
          forgeTemplatePath: null,
          forgeReviewers: ["alice", "org/team"],
          extraWritablePaths: ["/home/me/.pnpm", " C:\\cache ", "\\\\server\\share"],
          unknown: { kept: true },
        }),
        3,
      );
      r.workspace(id(0x88), PROJECT_B, "folder", JSON.stringify({ path: "", perItemSubfolder: true }), 4);
    },
  ],
  [
    "items, live and archived, and of a type that is gone",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
      r.itemType(TYPE_STORY, null, "story", 1);
      r.itemType(TYPE_BUG, PROJECT_A, "bug", 1);
      r.item(id(0x201), "AAA-1", TYPE_STORY, PROJECT_A, { spec: JSON.stringify({ criteria: ["works"] }) });
      r.item(id(0x202), "AAA-2", TYPE_BUG, PROJECT_A, { archived_at: 5 });
      r.item(id(0x203), "AAA-3", TYPE_GONE, PROJECT_A);
      r.item(id(0x204), "AAA-4", TYPE_BUG, PROJECT_A, { preview_at: 3, held_at: 4 });
      r.item(id(0x205), "BBB-1", TYPE_BUG, PROJECT_B, { spec: "null" });
      r.item(id(0x206), "NONE-1", TYPE_STORY, null);
      r.item(id(0x207), "AAA-5", TYPE_STORY, PROJECT_A, { archived_at: 0 });
      r.extension(id(0x201), "developer.git", JSON.stringify({ branch: "x" }));
      r.extension(id(0x201), "developer.jira", "7");
      r.extension(id(0x205), "developer.git", "[]");
    },
  ],
  [
    "what work has cost",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
      r.project(PROJECT_C, "CCC", 30);
      r.project(PROJECT_D, "DDD", 40);
      r.itemType(TYPE_STORY, null, "story", 1);
      r.item(id(0x201), "AAA-1", TYPE_STORY, PROJECT_A);
      r.item(id(0x202), "AAA-2", TYPE_STORY, PROJECT_A, { preview_at: 9 });
      r.item(id(0x203), "BBB-1", TYPE_GONE, PROJECT_B, { archived_at: 4 });
      r.item(id(0x204), "CCC-1", TYPE_STORY, PROJECT_C);
      r.item(id(0x205), "NONE-1", TYPE_STORY, null);
      r.run(id(0x301), id(0x201), 120);
      r.run(id(0x302), id(0x201), null);
      r.run(id(0x303), id(0x201), 35);
      r.run(id(0x304), id(0x202), 1000);
      r.run(id(0x305), id(0x203), 2.5);
      r.run(id(0x306), id(0x204), null);
      r.run(id(0x307), id(0x205), 77);
      r.run(id(0x308), "no-such-item", 5000);
      r.sideCall(id(0x401), PROJECT_A, null, 1_500_000);
      r.sideCall(id(0x402), PROJECT_A, id(0x201), 1_000_000);
      r.sideCall(id(0x403), PROJECT_A, id(0x202), 9_000_000);
      r.sideCall(id(0x404), PROJECT_B, "no-such-item", 2_500_000);
      r.sideCall(id(0x405), PROJECT_D, null, 499_999);
      r.sideCall(id(0x406), PROJECT_C, null, -1_500_000);
      r.sideCall(id(0x407), null, null, 3_000_000);
    },
  ],
  [
    "an organisation: who sees which projects",
    (r) => {
      organisation(r);
      r.member(GROUP, ANNA);
      r.member(OTHER_GROUP, BEN);
      // Anna filed an item on A (archived: still hers) and is assigned one on B.
      r.item(id(0x201), "AAA-1", TYPE_STORY, PROJECT_A, { created_by: ANNA, archived_at: 9 });
      r.item(id(0x202), "BBB-1", TYPE_STORY, PROJECT_B, { assignee_id: ANNA });
      r.item(id(0x203), "NONE-1", TYPE_STORY, null, { created_by: ANNA });
      // A step on C waits on her group, one on D on somebody else's, and the seeded
      // pipeline's on her: it belongs to no project.
      r.pipeline(PIPELINE_A, PROJECT_C);
      r.step(id(0x501), PIPELINE_A, { group: GROUP });
      r.pipeline(PIPELINE_B, PROJECT_D);
      r.step(id(0x502), PIPELINE_B, { group: OTHER_GROUP });
      r.pipeline(PIPELINE_SEED, null);
      r.step(id(0x503), PIPELINE_SEED, { person: ANNA });
      r.setting("ui.activeProjectId", PROJECT_D);
    },
  ],
  [
    "an organisation: a person waited on by name, with no group",
    (r) => {
      organisation(r);
      r.pipeline(PIPELINE_A, PROJECT_D);
      r.step(id(0x501), PIPELINE_A, { person: ANNA });
      r.step(id(0x502), PIPELINE_A, { group: GROUP });
      r.project(id(0xe), "EEE", 50, { archived_at: 1 });
      r.item(id(0x201), "EEE-1", TYPE_STORY, id(0xe), { assignee_id: ANNA });
      r.setting("ui.activeProjectId", PROJECT_A);
    },
  ],
  [
    "an organisation: only archived projects are hers",
    (r) => {
      organisation(r);
      r.project(id(0xe), "EEE", 50, { archived_at: 1 });
      r.item(id(0x201), "EEE-1", TYPE_STORY, id(0xe), { created_by: ANNA });
    },
  ],
  [
    "an organisation whose admin flag is stored oddly",
    (r) => {
      // Kept as text where SQLite cannot read it as a number: Number("0x1") is 1.
      r.person(LOCAL, "You", 1, "yes");
      r.person(ANNA, "Anna", 2, 2);
      r.person(BEN, "Ben", 3, "1");
      r.person(GHOST, "Ghost", 4, "0x1");
      r.person(id(0x104), "Carol", 5, 1.5);
      r.device(DEVICE_ANNA, ANNA);
      r.device(DEVICE_BEN, BEN);
      r.device(DEVICE_GHOST, GHOST);
      r.device(DEVICE_LOCAL, LOCAL);
      r.device(DEVICE_ADMIN, id(0x104));
      r.project(PROJECT_A, "AAA", 10);
      r.item(id(0x201), "AAA-1", TYPE_STORY, PROJECT_A, { created_by: LOCAL });
    },
  ],
  [
    "a solo installation asked by a device",
    (r) => {
      r.you();
      r.device(DEVICE_LOCAL, LOCAL);
      r.device(DEVICE_GHOST, GHOST);
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
    },
  ],
  [
    "item types in each scope",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      r.project(PROJECT_B, "BBB", 20);
      r.setting("ui.activeProjectId", PROJECT_B);
      r.itemType(TYPE_STORY, null, "story", 5);
      r.itemType(TYPE_BUG, null, "bug", 5);
      r.itemType(TYPE_FEATURE, null, "feature", 1, { container: 1, label: "Feature", plural: "Features" });
      r.itemType(TYPE_LOCAL, PROJECT_A, "case", 3, { pack_slug: "support", container: 2 });
      r.itemType(TYPE_OTHER, PROJECT_A, "case", 3, { pack_slug: "local", updated_at: 9 });
      r.itemType(id(0x76), PROJECT_B, "task", 1, { container: 1.0 });
      r.itemType(id(0x77), "no-such-project", "orphan", 1);
      r.item(id(0x201), "AAA-1", TYPE_STORY, PROJECT_A);
      r.item(id(0x202), "AAA-2", TYPE_STORY, PROJECT_A, { archived_at: 4 });
      r.item(id(0x203), "BBB-1", TYPE_STORY, PROJECT_B, { preview_at: 4 });
      r.item(id(0x204), "AAA-3", TYPE_LOCAL, PROJECT_A);
      r.item(id(0x205), "X-1", TYPE_FEATURE, null);
    },
  ],
  [
    "spec shapes as they may be stored",
    (r) => {
      r.you();
      r.project(PROJECT_A, "AAA", 10);
      const shapes: unknown[] = [
        {
          type: "object",
          properties: {
            summary: { type: "string", title: "the summary", description: "What it is", "x-eo-criteria": false },
            criteria: { type: "array", items: { type: "string", extra: 1 }, "x-eo-criteria": true, minItems: 1 },
            severity: { type: "string", enum: ["low", "high"], "x-eo-added": true },
            count: { type: "number", minimum: 0, maximum: 10.5 },
            done: { type: "boolean", "x-eo-criteria-offer": true },
          },
          required: ["summary"],
          additionalProperties: false,
          $schema: "https://json-schema.org/draft/2020-12/schema",
        },
        {},
        { properties: { a: { type: "string" } } },
        { type: "array" },
        { type: null },
        { properties: [] },
        { properties: { "": { type: "string" } } },
        { properties: { a: { type: "date" } } },
        { properties: { a: {} } },
        { properties: { a: { type: "string", enum: [] } } },
        { properties: { a: { type: "string", enum: [1] } } },
        { properties: { a: { type: "string", title: "" } } },
        { properties: { a: { type: "string", description: null } } },
        { properties: { a: { type: "array", items: { type: 1 } } } },
        { properties: { a: { type: "array", items: "string" } } },
        { properties: { a: { type: "string", "x-eo-added": "yes" } } },
        { properties: { a: "string" } },
        { required: [""] },
        { required: "a" },
        { required: [1] },
        [],
        null,
        "object",
        3,
      ];
      shapes.forEach((shape, index) => {
        r.itemType(id(0x700 + index), PROJECT_A, `shape${index.toString().padStart(2, "0")}`, index, { spec_shape: JSON.stringify(shape) });
      });
      r.itemType(id(0x7f0), PROJECT_A, "floats", 100, { spec_shape: '{"properties":{"a":{"type":"number","minimum":1.0,"maximum":1e2,"multipleOf":0.5}},"x-big":12345678901234567890}' });
      r.itemType(id(0x7f1), PROJECT_A, "spaced", 101, { spec_shape: '  {"required": [] }  ' });
      r.itemType(id(0x7f2), PROJECT_A, "overrides", 102, { action_overrides: "[1, 2]" });
      r.itemType(id(0x7f3), PROJECT_A, "nulloverrides", 103, { action_overrides: "null" });
    },
  ],
  [
    "no projects, so the installation's types",
    (r) => {
      r.you();
      r.itemType(TYPE_STORY, null, "story", 1);
      r.itemType(TYPE_LOCAL, PROJECT_A, "case", 1);
    },
  ],
];

describe("the projects reads the shell answers in Rust", () => {
  it("answer as the TypeScript backend answers", async () => {
    const db = backend.db;
    const cases: RecordedCase[] = [];
    for (const [what, arrange] of STATES) {
      clearTables(db, TABLES);
      arrange(rows(db));
      const calls: RecordedCall[] = [];
      for (const [channel, payload] of ASKED) calls.push(await call(backend, channel, payload));
      cases.push({ what, tables: snapshot(db, TABLES), calls });
    }

    // Without the local person only a caller that is not the desktop is answered; the
    // desktop's own read throws, which is not recorded (an unpackaged backend's words).
    clearTables(db, TABLES);
    rows(db).project(PROJECT_A, "AAA", 10);
    rows(db).itemType(TYPE_STORY, null, "story", 1);
    const nobody: RecordedCall[] = [];
    for (const [channel, payload] of ASKED.filter(([channel, payload]) => channel !== "projects:list" || payload !== undefined)) {
      if (channel === "projects:list" && JSON.stringify(payload) === "{}") continue;
      nobody.push(await call(backend, channel, payload));
    }
    cases.push({ what: "no local person row", tables: snapshot(db, TABLES), calls: nobody });

    clearTables(db, TABLES);
    rows(db).you();
    const refusals: RecordedCall[] = [];
    for (const [channel, payload] of PAYLOADS) refusals.push(await call(backend, channel, payload));
    cases.push({ what: "the contract's refusals", tables: snapshot(db, TABLES), calls: refusals });

    holdTo("ported-projects.json", { cases });
  });
});
