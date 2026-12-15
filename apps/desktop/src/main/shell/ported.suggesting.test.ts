import { LOCAL_PERSON_ID, type IpcChannel, type IpcPayload } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type { ManagedDirectory } from "../managed/directory.js";
import { exportPipeline } from "../modules/pipelineTransfer.js";
import { bridgePushChannels, emitPush } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc, registerHandler } from "../ipc/registry.js";
import { createSuggestionCommand, suggestChangeCommand, type SuggestionContext } from "../ipc/suggestionCommands.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W8 LD-2 (rust/W8.md): a suggested change to a pipeline, both ends of it, recorded for
 * `rust/eo-core/src/core/channels/pipelines/suggesting.rs` and replayed by
 * `apps/shell/tests/ported/suggesting.rs`.
 *
 * `pipelines:suggest` (`suggestChangeCommand`, the desktop's half) and `suggestions:create`
 * (`createSuggestionCommand`, the record's half), each registered here exactly as
 * `ipc/handlers.ts` registers it (`announcePipeline` after a suggestion, `items:changed` after a
 * suggestion filed) and asked through `dispatchIpc`, so a payload refused is refused in the
 * contract's words. The organisation a desktop sends to is a stand-in for `managed.client()`: a
 * case says whether this machine is signed in and what the record answers, and each request it
 * is sent is kept. The clock is stopped at each call's `now`.
 *
 * Every table is emptied before a case and arranged by it; an id the TypeScript mints is renamed
 * by order of first appearance, which the replay reads the same way.
 */

/** 2025-06-15T15:06:40Z. */
const NOW = 1_750_000_000_000;
const MINUTE = 60_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0xa1);
const OTHER_PROJECT = id(0xa2);
const ADA = id(0xb1);
const DANA = id(0xb2);
const BEA = id(0xb3);
const ADAS_DEVICE = "desktop-ada";
const VERSION = id(0xc1);
const CURATED = id(0xd1);
const MODULE = id(0xe1);

const CHANNELS: IpcChannel[] = ["pipelines:suggest", "suggestions:create"];

const TABLES = [
  "projects",
  "pipelines",
  "pipeline_versions",
  "pipeline_steps",
  "step_routes",
  "published_sections",
  "people",
  "groups",
  "group_members",
  "devices",
  "item_types",
  "items",
  "item_extensions",
  "item_origins",
  "key_counters",
  "comments",
  "comment_mentions",
  "transitions",
  "app_settings",
  "modules",
  "module_versions",
];

/** What a case's organisation is: signed in or not, and what its record answers each request. */
interface Organisation {
  signedIn: boolean;
  /** One per request, in order; the last repeats. */
  answers: unknown[];
}

interface Call {
  channel: "pipelines:suggest" | "suggestions:create";
  payload?: unknown;
  now?: number;
}

interface Case {
  what: string;
  organisation: Organisation;
  arrange: (rows: Rows) => void;
  /** The calls, made once the rows are in: a document is exported from them. */
  calls: (rows: Rows) => Call[];
}

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  const run = (statement: ReturnType<typeof sql>): void => {
    db.run(statement);
  };
  return {
    /** The record's people: "you", Ada (an admin, with her desktop), Dana, and Bea (an admin). */
    people(): void {
      run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      run(sql`INSERT INTO people (id, name, email, created_at, is_admin) VALUES (${ADA}, 'Ada', 'ada@example.com', 2, 1)`);
      run(sql`INSERT INTO people (id, name, email, created_at, is_admin) VALUES (${DANA}, 'Dana', 'dana@example.com', 3, 0)`);
      run(sql`INSERT INTO people (id, name, email, created_at, is_admin) VALUES (${BEA}, 'Bea', 'bea@example.com', 4, 1)`);
      run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${ADAS_DEVICE}, ${ADA}, 'ada-laptop', 'hash-a', 2)`);
    },
    project(projectId = PROJECT, prefix = "SC", createdAt = 10): void {
      run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${projectId}, ${prefix}, ${prefix}, ${createdAt}, ${createdAt})`);
    },
    active(projectId: string): void {
      run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', ${JSON.stringify(projectId)}, 1)`);
    },
    /** "Intake": triage (a human step), done, one route between them. */
    intake(pipelineId = "intake", projectId: string | null = PROJECT): void {
      run(sql`INSERT INTO pipelines (id, name, project_id, entry_step_id, position, created_at, updated_at) VALUES (${pipelineId}, 'Intake', ${projectId}, ${`${pipelineId}-triage`}, 0, 5, 5)`);
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, instructions_summary, is_terminal, results)
              VALUES (${`${pipelineId}-triage`}, ${pipelineId}, 0, 'Triage', 'user', 'Sort it.', 0, ${JSON.stringify([{ key: "done", label: "Done", tone: "success", requiresComment: false }])})`);
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES (${`${pipelineId}-done`}, ${pipelineId}, 1, 'Done', 'user', 1)`);
      run(sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
              VALUES (${`${pipelineId}-route`}, ${pipelineId}, ${`${pipelineId}-triage`}, 'done', 'Done', 'success', ${`${pipelineId}-done`}, 0)`);
    },
    /** The organisation published "intake" as v3. */
    published(pipelineId = "intake"): void {
      run(sql`INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at) VALUES (${VERSION}, ${pipelineId}, 3, '[]', '[]', NULL, '[]', 6)`);
      run(sql`UPDATE pipelines SET current_version_id = ${VERSION} WHERE id = ${pipelineId}`);
      run(
        sql`INSERT INTO published_sections (section, subject_id, version_id, version_number, published_at, published_by, published_by_name, document)
            VALUES ('pipelines', ${pipelineId}, ${VERSION}, 3, 7, ${ADA}, 'Ada', '{"agents":[],"skills":[],"modules":[]}')`,
      );
    },
    diverged(pipelineId = "intake", at = 8): void {
      run(sql`UPDATE pipelines SET diverged_from_version_id = ${VERSION}, diverged_at = ${at} WHERE id = ${pipelineId}`);
    },
    /** A module step whose module this installation no longer has. */
    missingModule(pipelineId = "intake"): void {
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, entry_action, is_terminal) VALUES (${`${pipelineId}-check`}, ${pipelineId}, 2, 'Check', 'module', ${MODULE}, 0)`);
    },
    /** An "admins" group somebody curated by hand, with Dana on it. */
    curatedAdmins(): void {
      run(sql`INSERT INTO groups (id, name, created_at) VALUES (${CURATED}, 'admins', 9)`);
      run(sql`INSERT INTO group_members (group_id, person_id) VALUES (${CURATED}, ${DANA})`);
    },
    /** A "Pipeline changes" pipeline that lost its review step. */
    bareSuggestionsPipeline(): void {
      run(sql`INSERT INTO pipelines (id, name, project_id, position, created_at, updated_at) VALUES ('changes', 'Pipeline changes', NULL, 0, 4, 4)`);
      run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal) VALUES ('changes-old', 'changes', 0, 'Old review', 'user', 0)`);
    },
    /** The suggestion type, already in the project's scope. */
    suggestionType(projectId: string | null = PROJECT): void {
      run(sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
              VALUES (${id(0xf1)}, ${projectId}, 'eo', 'pipeline_change', 'Pipeline change', 'Pipeline changes', 0, '{"type":"object","properties":{},"required":[]}', '{}', 3)`);
    },
    /** "intake" exported as a suggestion carries it, as JSON text (`exportPipeline`). */
    document(pipelineId = "intake"): string {
      const exported = exportPipeline(db, pipelineId);
      if (!exported.ok) throw new Error(exported.reason);
      return JSON.stringify(exported.document, null, 2);
    },
  };
}

const at = (minutes: number): number => NOW + minutes * MINUTE;

const filed = (itemId: string, key: string) => ({ ok: true, data: { itemId, itemKey: key, problem: null } });

const CASES: Case[] = [
  {
    what: "the payloads refused",
    organisation: { signedIn: false, answers: [] },
    arrange: () => {},
    calls: () => [
      { channel: "pipelines:suggest" },
      { channel: "pipelines:suggest", payload: null },
      { channel: "pipelines:suggest", payload: {} },
      { channel: "pipelines:suggest", payload: { pipelineId: 3 } },
      { channel: "suggestions:create" },
      { channel: "suggestions:create", payload: "x" },
      { channel: "suggestions:create", payload: {} },
      { channel: "suggestions:create", payload: { pipelineId: 1, pipelineName: false, basedOn: "2", document: null, actingDeviceId: 4 } },
      { channel: "suggestions:create", payload: { pipelineId: "p", pipelineName: "P", basedOn: 0, document: "{}" } },
      { channel: "suggestions:create", payload: { pipelineId: "p", pipelineName: "P", basedOn: 1.5, document: "{}" } },
      { channel: "suggestions:create", payload: { pipelineId: "p", pipelineName: "P", basedOn: -2, document: "{}", actingDeviceId: "d".repeat(101) } },
    ],
  },
  {
    what: "a document that is not one",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.people();
      r.project();
    },
    calls: () => [
      { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document: "not json at all" } },
      { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document: '{"hello":"there"}' } },
      { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document: '{"eoPipelineExport":99}' } },
    ],
  },
  {
    what: "the first suggestion makes the pipeline, the admins' group and the type, and the second reuses them",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.people();
      r.project();
      r.intake();
    },
    calls: (r) => {
      const document = r.document();
      return [
        { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", basedOn: 3, document, actingDeviceId: ADAS_DEVICE } },
        { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake (renamed)", basedOn: null, document, actingDeviceId: ADAS_DEVICE }, now: at(5) },
      ];
    },
  },
  {
    what: "from the window, from the operator's key and from a device nobody has",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.people();
      r.project();
      r.intake();
    },
    calls: (r) => {
      const document = r.document();
      return [
        { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document } },
        { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document, actingDeviceId: null }, now: at(1) },
        { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document, actingDeviceId: "desktop-gone" }, now: at(2) },
      ];
    },
  },
  {
    what: "a pipeline the record does not hold lands on the project the window shows, then on the first",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.people();
      r.project(PROJECT, "SC", 10);
      r.project(OTHER_PROJECT, "OT", 20);
      r.active(OTHER_PROJECT);
      r.intake("intake", null);
    },
    calls: (r) => {
      const document = r.document();
      return [
        { channel: "suggestions:create", payload: { pipelineId: "elsewhere", pipelineName: "Elsewhere", document, actingDeviceId: ADAS_DEVICE } },
        { channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document, actingDeviceId: ADAS_DEVICE }, now: at(1) },
      ];
    },
  },
  {
    what: "a curated admins' group and a type already there are used as they are",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.people();
      r.project();
      r.intake();
      r.curatedAdmins();
      r.suggestionType();
    },
    calls: (r) => [{ channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document: r.document(), actingDeviceId: ADAS_DEVICE } }],
  },
  {
    what: "a pipeline of that name with no review step is given one",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.people();
      r.project();
      r.intake();
      r.bareSuggestionsPipeline();
    },
    calls: (r) => [{ channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document: r.document(), actingDeviceId: ADAS_DEVICE } }],
  },
  {
    what: "no project anywhere",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.people();
      r.intake("intake", null);
    },
    calls: (r) => [{ channel: "suggestions:create", payload: { pipelineId: "intake", pipelineName: "Intake", document: r.document(), actingDeviceId: ADAS_DEVICE } }],
  },
  {
    what: "suggesting a pipeline that has gone, and suggesting with nobody to suggest to",
    organisation: { signedIn: false, answers: [] },
    arrange: (r) => {
      r.project();
      r.intake();
      r.published();
    },
    calls: () => [
      { channel: "pipelines:suggest", payload: { pipelineId: "gone" } },
      { channel: "pipelines:suggest", payload: { pipelineId: "intake" } },
    ],
  },
  {
    what: "a pipeline nobody published is sent as it is, and the record files it",
    organisation: { signedIn: true, answers: [filed(id(0x501), "SC-1")] },
    arrange: (r) => {
      r.project();
      r.intake();
    },
    calls: () => [{ channel: "pipelines:suggest", payload: { pipelineId: "intake" } }],
  },
  {
    what: "a published pipeline is diverged first and sent as based on its version, then sent again",
    organisation: {
      signedIn: true,
      answers: [
        { ok: true, data: { itemId: null, itemKey: null, problem: "That document is not one this record can read." } },
        { ok: true, data: {} },
        { ok: false, error: { message: "EO could not reach https://eo.example.com: offline" } },
        { ok: false, error: {} },
      ],
    },
    arrange: (r) => {
      r.project();
      r.intake();
      r.published();
    },
    calls: () => [
      { channel: "pipelines:suggest", payload: { pipelineId: "intake" } },
      { channel: "pipelines:suggest", payload: { pipelineId: "intake" }, now: at(1) },
      { channel: "pipelines:suggest", payload: { pipelineId: "intake" }, now: at(2) },
      { channel: "pipelines:suggest", payload: { pipelineId: "intake" }, now: at(3) },
    ],
  },
  {
    what: "a copy already diverged keeps what it was based on",
    organisation: { signedIn: true, answers: [filed(id(0x502), "SC-7")] },
    arrange: (r) => {
      r.project();
      r.intake();
      r.published();
      r.diverged();
    },
    calls: () => [{ channel: "pipelines:suggest", payload: { pipelineId: "intake" } }],
  },
  {
    what: "a pipeline that cannot be exported is diverged and not sent",
    organisation: { signedIn: true, answers: [filed(id(0x503), "SC-2")] },
    arrange: (r) => {
      r.project();
      r.intake();
      r.published();
      r.missingModule();
    },
    calls: () => [{ channel: "pipelines:suggest", payload: { pipelineId: "intake" } }],
  },
];

let handle: DbHandle;
let organisation: Organisation = { signedIn: false, answers: [] };
let sent: unknown[] = [];

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
  const db = handle.db;
  const managed = {
    client: () =>
      organisation.signedIn
        ? {
            request: async (channel: string, payload: unknown) => {
              sent.push({ channel, payload: JSON.parse(JSON.stringify(payload)) as unknown });
              const answers = organisation.answers;
              return await Promise.resolve(answers[Math.min(sent.length - 1, answers.length - 1)]);
            },
          }
        : null,
  } as unknown as ManagedDirectory;
  const context = (): SuggestionContext => ({ managed, moduleSecrets: { directory: "", store: nothingStored }, signedInBackends: [] });
  const opts = { exposeErrorDetails: false };
  // As `ipc/handlers.ts` registers them.
  registerHandler(
    "pipelines:suggest",
    async (payload) => {
      const answer = await suggestChangeCommand(db, context(), payload);
      emitPush("config:changed", {});
      return answer;
    },
    opts,
  );
  registerHandler(
    "suggestions:create",
    (payload: IpcPayload<"suggestions:create">) => {
      const result = createSuggestionCommand(db, payload);
      if (result.itemId !== null) emitPush("items:changed", { itemId: result.itemId });
      return result;
    },
    opts,
  );
});

afterAll(() => {
  clearHandlerRegistry();
  handle.close();
});

/** A keychain that holds nothing. */
const nothingStored = { isEncryptionAvailable: () => false, encryptString: () => Buffer.from(""), decryptString: () => "" };

/**
 * Every id not authored here renamed in order of first appearance, wherever it appears: a version
 * snapshot carries the ids of the steps it froze inside its JSON text.
 */
function steady<T>(recorded: T, authored: (id: string) => boolean): T {
  const names = new Map<string, string>();
  const uuid = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      return value.replace(uuid, (found) => {
        if (authored(found)) return found;
        const name = names.get(found) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
        names.set(found, name);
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

function arrange(db: Db, how: (r: Rows) => void): void {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of TABLES) db.run(sql.raw(`DELETE FROM "${table}"`));
  how(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
}

it("records a change suggested and filed, as the Rust must", async () => {
  const db = handle.db;
  const recorded: unknown[] = [];
  for (const each of CASES) {
    arrange(db, each.arrange);
    const calls = each.calls(rows(db));
    const tables = snapshot(db);
    organisation = each.organisation;
    sent = [];
    const made: unknown[] = [];
    const pushes: unknown[] = [];
    const stop = bridgePushChannels({ send: (wire, payload) => pushes.push({ channel: wire.replace(/^push:/, ""), payload }) });
    try {
      for (const call of calls) {
        const now = call.now ?? NOW;
        const before = sent.length;
        pushes.length = 0;
        vi.useFakeTimers({ toFake: ["Date"], now });
        let result: unknown;
        try {
          result = await dispatchIpc(call.channel, call.payload);
        } finally {
          vi.useRealTimers();
        }
        made.push({
          channel: call.channel,
          ...(call.payload === undefined ? {} : { payload: call.payload }),
          now,
          result: JSON.parse(JSON.stringify(result)) as unknown,
          pushes: [...pushes],
          sent: sent.slice(before),
        });
      }
    } finally {
      stop();
    }
    const authored = (value: string): boolean => value.startsWith("01900000-") || value === LOCAL_PERSON_ID;
    const steadied = steady({ calls: made, after: snapshot(db) }, authored);
    recorded.push({ what: each.what, organisation: each.organisation, tables, calls: steadied.calls, after: steadied.after });
  }
  holdTo("ported-suggesting.json", { channels: CHANNELS, tables: TABLES, cases: recorded });
});
