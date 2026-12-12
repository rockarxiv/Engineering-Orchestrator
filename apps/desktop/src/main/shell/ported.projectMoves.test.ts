import { LOCAL_PERSON_ID, type IpcChannel, type Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { afterAll, beforeAll, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPinned, onCommentPosted, onMentionSettled } from "../db/commentEvents.js";
import { onItemAttachmentsChanged } from "../db/itemAttachmentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onTransitionApplied } from "../db/transitionEvents.js";
import type { EngineHandle } from "../ipc/domainCommands.js";
import { createProjectCommand, moveProjectToRecordCommand, undecidedProjectsCommand, type KeepOrMoveContext } from "../ipc/projectCommands.js";
import { bridgePushChannels } from "../ipc/push.js";
import { clearHandlerRegistry, dispatchIpc } from "../ipc/registry.js";
import { fakePlatform } from "../testing/platform.js";
import { holdTo } from "../testing/portedRecorder.js";
import { removeScratch } from "../testing/scratch.js";

/**
 * W8 LB-1 (rust/W8.md): a project made and a project moved to the organisation's record,
 * recorded for `rust/eo-core/src/core/channels/projects/` (the machine moving it) and
 * `core/channels/record/adopt.rs` (the record taking it), and replayed by
 * `apps/shell/tests/ported/project_moves.rs`.
 *
 * Two databases: the machine's, on which `createProjectCommand`, `moveProjectToRecordCommand`
 * and `undecidedProjectsCommand` run with a `KeepOrMoveContext` the case names (signed in or
 * not, as whom, with a file store or none), and the record's, this process's handlers
 * (`registerAllHandlers`, as a headless record server registers them), which every page the
 * move sends reaches through `dispatchIpc("record:adopt", …)` with the device id the server's
 * door would have stamped on it. The clock is stopped at each call's `now` on both. A call's
 * pushes are its registration's (`announce` for a create, `config:changed` and `items:changed`
 * for a move), and each page records what the record answered, announced and pushed.
 *
 * Every table of both is emptied before a case and arranged by it; an id either side mints is
 * renamed by order of first appearance.
 */

/** `2025-06-15T15:26:40Z`. */
const NOW = 1_750_000_000_000;
const MINUTE = 60_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const TYPE = id(0x71);
const INSTALL_TYPE = id(0x72);
const PIPE = id(0x51);
const SHARED_PIPE = id(0x52);
const S_BUILD = "lb1-build";
const S_REVIEW = "lb1-review";
const S_SIGN = "lb1-sign";
const S_DONE = "lb1-done";
const S_SHARED = "lb1-shared";
const PROJECT_AGENT = id(0xe1);
const GLOBAL_REVIEWER = id(0xe2);
const RECORD_REVIEWER = id(0xe3);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const MOVE = (n: number): string => id(0x3000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const FILE = (n: number): string => id(0x5000 + n);
const MEMORY = (n: number): string => id(0x6000 + n);
const WATCH = (n: number): string => id(0x6e00 + n);
const SKILL = (n: number): string => id(0x8000 + n);
const VERSION = (n: number): string => id(0x8800 + n);
const JOB = (n: number): string => id(0x9100 + n);
const OCCURRENCE = (n: number): string => id(0x9200 + n);
const WORKSPACE = (n: number): string => id(0xa000 + n);
const SERVER = id(0xc1);
const ADA = id(0xa5);
const DANA = id(0xa1);
const DEVICE = "desktop-ada";
const NOBODY = "desktop-unknown";

/** Where the record's data directory stands in recordings. */
const USER_DATA = "<userData>";

/** The channels this slice ports, the machine's and the record's. */
const CHANNELS: IpcChannel[] = ["projects:create", "projects:undecided", "projects:moveToRecord", "record:adopt"];

interface Handover {
  signedIn: boolean;
  personId: string | null;
  personName?: string;
  deviceId: string;
  /** Absent: no file store at all. */
  files?: Record<string, string> | undefined;
}

interface Call {
  channel: "projects:create" | "projects:undecided" | "projects:moveToRecord";
  payload?: unknown;
  now?: number;
}

interface Case {
  what: string;
  handover: Handover;
  device: (rows: Rows) => void;
  record: (rows: Rows) => void;
  calls: Call[];
}

type Rows = ReturnType<typeof rows>;

const at = (minutes: number): number => NOW + minutes * MINUTE;

function rows(db: Db) {
  return {
    /** The machine's implicit person, which a move hands to whoever signed in. */
    you(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 1)`);
    },
    /** The organisation: Ada, its admin, and her desktop; Dana; and the record's own "you". */
    organisation(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO people (id, name, email, created_at, is_admin, accepted_at) VALUES (${ADA}, 'Ada', 'ada@example.com', 2, 1, 2)`);
      db.run(sql`INSERT INTO people (id, name, email, created_at, is_admin, accepted_at) VALUES (${DANA}, 'Dana', 'dana@example.com', 3, 0, 3)`);
      db.run(sql`INSERT INTO devices (id, person_id, name, token_hash, created_at) VALUES (${DEVICE}, ${ADA}, 'ada-laptop', 'hash-a', 2)`);
    },
    /** The organisation's own reviewer, which a moved step naming one it has not got is bound to. */
    recordReviewer(): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${RECORD_REVIEWER}, 'House Reviewer', 'reviewer', 'claude', 'm', 'Review it.', '{}', 1, 5, ${null})`,
      );
    },
    installationType(): void {
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at)
            VALUES (${INSTALL_TYPE}, ${null}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 3, 3)`,
      );
    },
    project(projectId: string, name: string, prefix: string, fields: { managedAt?: number; keptLocalAt?: number; createdAt?: number } = {}): void {
      db.run(
        sql`INSERT INTO projects (id, name, key_prefix, managed_at, kept_local_at, created_at, updated_at)
            VALUES (${projectId}, ${name}, ${prefix}, ${fields.managedAt ?? null}, ${fields.keptLocalAt ?? null}, ${fields.createdAt ?? 10}, ${fields.createdAt ?? 10})`,
      );
    },
    folder(n: number, projectId: string | null, position = 0): void {
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at)
            VALUES (${WORKSPACE(n)}, ${projectId}, 'folder', ${JSON.stringify({ path: `/work/folder-${String(n)}`, perItemSubfolder: true })}, ${position}, 4, 4)`,
      );
    },
    /** Shop: its type, its own agent and a global reviewer, and Delivery (Build, Review, Sign-off, Done). */
    shop(): void {
      this.project(PROJECT, "Shop", "SHOP");
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 11, 11)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at, project_id, revision)
            VALUES (${PROJECT_AGENT}, 'Shop Builder', 'implementer', 'claude', 'm', 'Build it here.', '{"allowedTools":["Read"]}', 1, 12, ${null}, ${PROJECT}, 3)`,
      );
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at, archived_at)
            VALUES (${GLOBAL_REVIEWER}, 'Reviewer', 'reviewer', 'claude', 'm', 'Review it.', '{}', 1, 12, ${null})`,
      );
      db.run(
        sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at)
            VALUES (${PIPE}, ${PROJECT}, 'Delivery', ${S_BUILD}, 0, 14, 14)`,
      );
      const step = (stepId: string, position: number, name: string, type: string, fields: { agent?: string; terminal?: boolean; owner?: string } = {}): void => {
        db.run(
          sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal, owner_person_id, results)
              VALUES (${stepId}, ${PIPE}, ${position}, ${name}, ${type}, ${fields.agent ?? null}, ${fields.agent === PROJECT_AGENT ? "implement" : fields.agent === GLOBAL_REVIEWER ? "review" : null},
                      ${fields.terminal === true ? 1 : 0}, ${fields.owner ?? null}, '[]')`,
        );
      };
      step(S_BUILD, 0, "Build", "agent", { agent: PROJECT_AGENT });
      step(S_REVIEW, 1, "Review", "agent", { agent: GLOBAL_REVIEWER });
      step(S_SIGN, 2, "Sign-off", "user", { owner: LOCAL_PERSON_ID });
      step(S_DONE, 3, "Done", "user", { terminal: true });
      const route = (n: number, fromStep: string, key: string, label: string, target: string): void => {
        db.run(
          sql`INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position)
              VALUES (${`lb1-route-${String(n)}`}, ${PIPE}, ${fromStep}, ${key}, ${label}, 'info', ${target}, ${n})`,
        );
      };
      route(0, S_BUILD, "done", "Built", S_REVIEW);
      route(1, S_REVIEW, "approved", "Approved", S_SIGN);
      route(2, S_SIGN, "approve", "Signed", S_DONE);
      db.run(sql`INSERT INTO key_counters (prefix, next_value) VALUES ('SHOP', 7)`);
    },
    /** A pipeline nobody owns, with one step, that Shop's work does not use. */
    shared(): void {
      db.run(sql`INSERT INTO pipelines (id, project_id, name, entry_step_id, position, created_at, updated_at) VALUES (${SHARED_PIPE}, ${null}, 'Triage', ${S_SHARED}, 1, 15, 15)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, is_terminal, results) VALUES (${S_SHARED}, ${SHARED_PIPE}, 0, 'Look', 'user', 1, '[]')`);
    },
    item(n: number, fields: { step?: string; parent?: number; project?: string; type?: string; createdBy?: string | null; assignee?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, parent_id, title, body, project_id, spec, pipeline_id, step_id, created_by, assignee_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${String(n)}`}, ${fields.type ?? TYPE}, ${fields.parent === undefined ? null : ITEM(fields.parent)}, ${`Item ${String(n)}`}, 'Shop work.',
                    ${fields.project ?? PROJECT}, '{"acceptance_criteria":["It is done."]}', ${PIPE}, ${fields.step ?? S_BUILD},
                    ${fields.createdBy === undefined ? LOCAL_PERSON_ID : fields.createdBy}, ${fields.assignee === undefined ? null : fields.assignee}, ${20 + n}, ${20 + n})`,
      );
    },
    dep(itemN: number, dependsOnN: number): void {
      db.run(sql`INSERT INTO item_deps (item_id, depends_on_id) VALUES (${ITEM(itemN)}, ${ITEM(dependsOnN)})`);
    },
    run(n: number, itemN: number, status = "succeeded"): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, provider, cost_cents, tokens_in, tokens_out, started_at, ended_at, synced_seq, updated_at, dry_run)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${PROJECT_AGENT}, 'implement', ${S_BUILD}, ${status}, 'claude', ${100 + n}, ${1000 * n}, ${100 * n}, ${at(-60)}, ${status === "succeeded" ? at(-58) : null}, -1, ${50 + n}, 0)`,
      );
    },
    event(runN: number, seq: number, type: string, payload: unknown): void {
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, ${seq}, ${at(-59) + seq}, ${type}, ${JSON.stringify(payload)})`);
    },
    move(n: number, itemN: number, fromStep: string | null, toStep: string): void {
      db.run(
        sql`INSERT INTO transitions (id, device_id, item_id, from_step_id, to_step_id, actor, run_id, reason, ts)
            VALUES (${MOVE(n)}, ${null}, ${ITEM(itemN)}, ${fromStep}, ${toStep}, 'human', ${null}, ${null}, ${60 + n})`,
      );
    },
    comment(n: number, itemN: number, fields: { author?: "agent" | "human"; pinned?: boolean; asks?: string; runN?: number } = {}): void {
      const author = fields.author ?? "agent";
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${author}, ${author === "agent" ? PROJECT_AGENT : LOCAL_PERSON_ID}, ${fields.runN === undefined ? null : RUN(fields.runN)},
                    ${null}, ${`Comment ${String(n)}`}, 'note', ${null}, '[]', ${fields.pinned === true ? 1 : 0}, ${fields.pinned === true ? 70 + n : null}, ${30 + n})`,
      );
      if (fields.asks !== undefined) {
        db.run(sql`INSERT INTO comment_mentions (comment_id, target_type, target_id, status) VALUES (${COMMENT(n)}, 'human', ${fields.asks}, 'open')`);
      }
    },
    extension(itemN: number): void {
      db.run(sql`INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (${ITEM(itemN)}, 'notes', ${JSON.stringify({ seen: true })}, 33)`);
    },
    memory(n: number): void {
      db.run(
        sql`INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, source_person_id, source_run_id, source_item_id, created_at, updated_at, extracted, contradicts_repository_file, project_id, superseded_ids)
            VALUES (${MEMORY(n)}, 'project', ${PROJECT}, ${`Memory ${String(n)}.`}, 'run', ${null}, ${RUN(1)}, ${ITEM(1)}, ${80 + n}, ${80 + n}, 1, 0, ${PROJECT}, '[]')`,
      );
    },
    job(n: number): void {
      db.run(
        sql`INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, owner_id, created_at, updated_at)
            VALUES (${JOB(n)}, ${PROJECT}, 'Nightly', ${JSON.stringify({ kind: "manual" })}, ${PIPE}, ${LOCAL_PERSON_ID}, 16, 16)`,
      );
      db.run(sql`INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, item_id) VALUES (${OCCURRENCE(n)}, ${JOB(n)}, 17, 17, 'fired', ${ITEM(1)})`);
    },
    file(n: number, itemN: number, commentN: number | null, name: string, data: string): void {
      db.run(
        sql`INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, created_at)
            VALUES (${FILE(n)}, ${ITEM(itemN)}, ${commentN === null ? null : COMMENT(commentN)}, ${`/device/files/${name}`}, ${name}, 'text/plain', ${data.length}, 1, ${40 + n})`,
      );
    },
    watch(n: number, itemN: number, stepId: string): void {
      db.run(
        sql`INSERT INTO item_watches (id, item_id, step_id, initiation_id, started_at, last_checked_at, next_check_at, checks, consecutive_failures, last_error, posted_news_ids, updated_at)
            VALUES (${WATCH(n)}, ${ITEM(itemN)}, ${stepId}, 'init-1', 61, 62, 63, 2, 0, ${null}, '["news-1"]', 64)`,
      );
    },
    skill(n: number, projectId: string | null, slug: string): void {
      db.run(
        sql`INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, created_at, updated_at, archived_at, scope, scope_id, project_id, local_changed_at, created_by, locked)
            VALUES (${SKILL(n)}, ${slug}, ${`Skill ${String(n)}`}, 'What it is for.', 'How to do it.', '[]', 0, 1, ${85 + n}, ${86 + n}, ${null}, ${projectId === null ? "global" : "project"}, ${projectId},
                    ${projectId}, ${87 + n}, 'person', 0)`,
      );
      db.run(
        sql`INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, restored_from, created_at, report)
            VALUES (${VERSION(n)}, ${SKILL(n)}, 'create', 'What it is for.', 'How to do it.', '[]', 'person', ${null}, ${null}, ${85 + n}, ${null})`,
      );
    },
    attach(agentId: string, skillN: number, serverId?: string): void {
      db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, ${SKILL(skillN)}, 17)`);
      if (serverId !== undefined) {
        db.run(sql`INSERT INTO mcp_servers (id, name, transport, command, args, enabled, created_at, updated_at) VALUES (${serverId}, 'tracker', 'stdio', 'tracker-mcp', '[]', 1, 16, 16)`);
        db.run(sql`INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (${agentId}, ${serverId}, 17)`);
      }
    },
    /** The project a gallery template's preview made, which the undecided list leaves out. */
    preview(projectId: string): void {
      db.run(sql`INSERT INTO app_settings (key, value, updated_at) VALUES ('gallery.previewProjectId', ${JSON.stringify(projectId)}, 1)`);
    },
    /** The record holding a project of its own under a prefix. */
    holding(prefix: string): void {
      db.run(sql`INSERT INTO projects (id, name, key_prefix, owner_id, created_at, updated_at) VALUES (${OTHER_PROJECT}, 'Theirs', ${prefix}, ${DANA}, 9, 9)`);
    },
  };
}

/** Shop as a machine holds it after a week's work: everything a move carries, once each. */
function wholeShop(r: Rows): void {
  r.you();
  r.shop();
  r.shared();
  r.skill(1, PROJECT, "shop-style");
  r.skill(2, null, "house-rules");
  r.attach(PROJECT_AGENT, 1, SERVER);
  r.attach(PROJECT_AGENT, 2);
  r.item(1, { assignee: LOCAL_PERSON_ID });
  r.item(2, { step: S_SIGN, parent: 1, createdBy: null });
  r.dep(2, 1);
  r.run(1, 1);
  r.event(1, 0, "status", { status: "running" });
  r.event(1, 1, "result", { ok: true });
  r.move(1, 2, S_BUILD, S_SIGN);
  r.comment(1, 1, { author: "human", pinned: true, asks: LOCAL_PERSON_ID });
  r.comment(2, 1, { runN: 1 });
  r.extension(1);
  r.memory(1);
  r.job(1);
  r.file(1, 1, 1, "notes.txt", "the notes");
  r.watch(1, 1, S_BUILD);
}

const ADA_SIGNED_IN: Handover = { signedIn: true, personId: ADA, personName: "Ada", deviceId: DEVICE, files: { "/device/files/notes.txt": "the notes" } };
const SIGNED_OUT: Handover = { signedIn: false, personId: null, deviceId: "local" };

const CASES: Case[] = [
  {
    what: "the undecided projects, signed out and signed in; kept, moved and preview projects left out",
    handover: ADA_SIGNED_IN,
    device: (r) => {
      r.you();
      r.project(PROJECT, "Shop", "SHOP", { createdAt: 12 });
      r.project(OTHER_PROJECT, "Kept", "KEPT", { keptLocalAt: 13, createdAt: 10 });
      r.project(id(0x93), "Moved", "MOVED", { managedAt: 14, createdAt: 11 });
      r.project(id(0x94), "Preview", "PREV", { createdAt: 9 });
      r.project(id(0x95), "Older", "OLD", { createdAt: 8 });
      r.folder(1, PROJECT);
      r.folder(2, PROJECT, 1);
      r.preview(id(0x94));
    },
    record: (r) => r.organisation(),
    calls: [{ channel: "projects:undecided" }],
  },
  {
    what: "the undecided projects signed out",
    handover: SIGNED_OUT,
    device: (r) => {
      r.you();
      r.project(PROJECT, "Shop", "SHOP");
    },
    record: (r) => r.organisation(),
    calls: [{ channel: "projects:undecided" }],
  },
  {
    what: "a project refused, then made with its folders while signed out",
    handover: SIGNED_OUT,
    device: (r) => {
      r.you();
      r.installationType();
      r.project(OTHER_PROJECT, "Kept", "KEPT");
      r.folder(1, null);
      r.folder(2, null);
      r.folder(3, OTHER_PROJECT);
      r.item(1, { project: OTHER_PROJECT, type: INSTALL_TYPE });
      r.shared();
    },
    record: (r) => r.organisation(),
    calls: [
      { channel: "projects:create", payload: { name: "   ", keyPrefix: "NEW" } },
      { channel: "projects:create", payload: { name: "New", keyPrefix: "2NEW" } },
      { channel: "projects:create", payload: { name: "New", keyPrefix: " kept " } },
      { channel: "projects:create", payload: { name: "New", keyPrefix: "new", repositoryIds: [WORKSPACE(1), "nowhere", "elsewhere"] } },
      { channel: "projects:create", payload: { name: "New", keyPrefix: "new", repositoryIds: [WORKSPACE(3)] } },
      { channel: "projects:create", payload: { name: " New ", keyPrefix: "new2", repositoryIds: [WORKSPACE(2), WORKSPACE(1), WORKSPACE(2)] }, now: at(1) },
      { channel: "projects:undecided" },
    ],
  },
  {
    what: "a project made while signed in goes to the record at once",
    handover: ADA_SIGNED_IN,
    device: (r) => {
      r.you();
      r.installationType();
      r.shared();
    },
    record: (r) => r.organisation(),
    calls: [
      { channel: "projects:create", payload: { name: "Fresh", keyPrefix: "FRESH" } },
      { channel: "projects:undecided", now: at(1) },
    ],
  },
  {
    what: "a project made while signed in that the record refuses stays here",
    handover: ADA_SIGNED_IN,
    device: (r) => {
      r.you();
      r.installationType();
    },
    record: (r) => {
      r.organisation();
      r.holding("FRESH");
    },
    calls: [{ channel: "projects:create", payload: { name: "Fresh", keyPrefix: "FRESH" } }],
  },
  {
    what: "a whole project moved: graph, skills, agents, work, runs, thread, jobs, memory and files",
    handover: ADA_SIGNED_IN,
    device: wholeShop,
    record: (r) => {
      r.organisation();
      r.recordReviewer();
    },
    calls: [
      { channel: "projects:moveToRecord", payload: { projectId: "nowhere" } },
      { channel: "projects:moveToRecord", payload: { projectId: PROJECT } },
      { channel: "projects:moveToRecord", payload: { projectId: PROJECT }, now: at(5) },
    ],
  },
  {
    what: "a move the record refuses for its prefix is taken back",
    handover: { ...ADA_SIGNED_IN, files: undefined },
    device: wholeShop,
    record: (r) => {
      r.organisation();
      r.holding("SHOP");
    },
    calls: [{ channel: "projects:moveToRecord", payload: { projectId: PROJECT } }],
  },
  {
    what: "a move with no file store is taken back after the record has half of it",
    handover: { ...ADA_SIGNED_IN, files: undefined },
    device: wholeShop,
    record: (r) => r.organisation(),
    calls: [{ channel: "projects:moveToRecord", payload: { projectId: PROJECT } }],
  },
  {
    what: "a move whose file is gone, and one that would cut a dependency",
    handover: { ...ADA_SIGNED_IN, files: {} },
    device: (r) => {
      wholeShop(r);
      r.project(OTHER_PROJECT, "Staying", "STAY");
      r.item(9, { project: OTHER_PROJECT });
      r.dep(1, 9);
    },
    record: (r) => r.organisation(),
    calls: [{ channel: "projects:moveToRecord", payload: { projectId: PROJECT } }],
  },
  {
    what: "moves refused before anything is sent: signed out, busy, already moved, and a machine the record does not know",
    handover: { ...ADA_SIGNED_IN, deviceId: NOBODY },
    device: (r) => {
      r.you();
      r.shop();
      r.item(1);
      r.run(1, 1, "running");
      r.project(OTHER_PROJECT, "Moved", "MOVED", { managedAt: 5 });
      r.project(id(0x93), "Quiet", "QUIET");
    },
    record: (r) => r.organisation(),
    calls: [
      { channel: "projects:moveToRecord", payload: { projectId: PROJECT } },
      { channel: "projects:moveToRecord", payload: { projectId: OTHER_PROJECT } },
      { channel: "projects:moveToRecord", payload: { projectId: id(0x93) } },
    ],
  },
  {
    what: "a move asked of a machine that is signed out",
    handover: SIGNED_OUT,
    device: (r) => {
      r.you();
      r.project(PROJECT, "Shop", "SHOP");
    },
    record: (r) => r.organisation(),
    calls: [{ channel: "projects:moveToRecord", payload: { projectId: PROJECT } }],
  },
];

// ---------------------------------------------------------------------------------------------
// The record, the machine, and the recording.

const unexpected = (fn: string) => (): never => {
  throw new Error(`the stand-in engine was asked ${fn}`);
};

const engine: EngineHandle = {
  resumeItem: unexpected("resumeItem"),
  steerRun: unexpected("steerRun"),
  notifyStateChange: () => {},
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

let record: DbHandle;
let device: DbHandle;
let TABLES: string[] = [];
let userData = "";

beforeAll(async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
  record = openMigratedTestDb();
  device = openMigratedTestDb();
  const platform = fakePlatform();
  userData = platform.userDataPath;
  const { registerAllHandlers } = await import("../ipc/handlers.js");
  registerAllHandlers(record.db, engine, { platform });
  TABLES = record.db
    .all<{ name: string }>(sql`SELECT name FROM sqlite_master WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name`)
    .map((row) => row.name)
    .filter((name) => !name.startsWith("sqlite_") && !name.startsWith("__drizzle") && !name.startsWith("memories_fts"));
});

afterAll(() => {
  clearHandlerRegistry();
  record.close();
  device.close();
  removeScratch(userData);
});

function unplaced(value: unknown): unknown {
  if (typeof value === "string") return value.split(userData).join(USER_DATA);
  if (Array.isArray(value)) return value.map(unplaced);
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, unplaced(item)]));
  return value;
}

/** Every file under the record's `<userData>/attachments`, relative to `<userData>` and in order. */
function storedFiles(): [string, string][] {
  const found: Record<string, string> = {};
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
      else found[relative(userData, path).split("\\").join("/")] = readFileSync(path).toString("latin1");
    }
  };
  walk(join(userData, "attachments"));
  return Object.entries(found).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

/** The ids a case minted renamed in order of first appearance, so the recording is the same on every run. */
function steadied(known: Set<string>, made: unknown): unknown {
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
  return rename(made);
}

function collect(value: unknown, into: Set<string>): void {
  if (typeof value === "string") into.add(value);
  else if (Array.isArray(value)) value.forEach((item) => collect(item, into));
  else if (typeof value === "object" && value !== null) Object.values(value).forEach((item) => collect(item, into));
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

/** `announce`, and the move's own registration: what each channel's handler pushes. */
function registrationPushes(channel: Call["channel"], answer: unknown): unknown[] {
  if (channel === "projects:create") return (answer as { ok: boolean }).ok ? [{ channel: "config:changed", payload: {} }] : [];
  if (channel === "projects:moveToRecord") return [{ channel: "config:changed", payload: {} }, { channel: "items:changed", payload: {} }];
  return [];
}

async function recordCase(recordedCase: Case): Promise<unknown> {
  arrange(device.db, recordedCase.device);
  arrange(record.db, recordedCase.record);
  removeScratch(join(userData, "attachments"));
  const tables = { device: snapshot(device.db), record: unplaced(snapshot(record.db)) };

  const heard: { fired: unknown[]; pushes: unknown[] } = { fired: [], pushes: [] };
  const listening = [
    onCommentPosted(record.db, (comment, context) => heard.fired.push({ bus: "commentPosted", comment, context })),
    onCommentPinned(record.db, (pinned) => heard.fired.push({ bus: "commentPinned", pinned })),
    onMentionSettled(record.db, (settled) => heard.fired.push({ bus: "mentionSettled", settled })),
    onTransitionApplied(record.db, (transition) => heard.fired.push({ bus: "transitionApplied", transition })),
    onItemAttachmentsChanged(record.db, {
      added: (itemId, attachments) => heard.fired.push({ bus: "itemAttachmentsAdded", itemId, attachments }),
      removed: (attachment) => heard.fired.push({ bus: "itemAttachmentRemoved", attachment }),
    }),
    bridgePushChannels({ send: (wireChannel, payload) => heard.pushes.push({ channel: wireChannel.replace(/^push:/, ""), payload }) }),
  ];

  const handover = recordedCase.handover;
  let adopts: unknown[] = [];
  const files = handover.files;
  const context: KeepOrMoveContext = {
    db: device.db,
    signedIn: () => handover.signedIn,
    personId: () => handover.personId as Uuid | null,
    ...(handover.personName === undefined ? {} : { personName: () => handover.personName }),
    ...(files === undefined ? {} : { files: { read: (path: string) => Promise.resolve(files[path] === undefined ? null : Buffer.from(files[path], "latin1")) } }),
    send: async (request) => {
      const payload = JSON.parse(JSON.stringify({ deviceId: handover.deviceId, ...request })) as Record<string, unknown>;
      heard.fired = [];
      heard.pushes = [];
      const answer = (await dispatchIpc("record:adopt", payload)) as { ok: boolean; data?: { accepted: unknown; problem: string | null }; error?: { message: string } };
      await new Promise((resolve) => setImmediate(resolve));
      adopts.push({
        payload,
        result: unplaced(JSON.parse(JSON.stringify(answer))),
        fired: unplaced(JSON.parse(JSON.stringify(heard.fired))),
        pushes: unplaced(JSON.parse(JSON.stringify(heard.pushes))),
        stored: unplaced(storedFiles()),
      });
      if (!answer.ok) return { ok: false, problem: answer.error?.message ?? "" };
      if (answer.data?.problem !== null && answer.data?.problem !== undefined) return { ok: false, problem: answer.data.problem };
      return { ok: true, accepted: answer.data?.accepted } as never;
    },
  };

  const calls: Record<string, unknown>[] = [];
  try {
    for (const each of recordedCase.calls) {
      const now = each.now ?? NOW;
      adopts = [];
      vi.useFakeTimers({ toFake: ["Date"], now });
      let data: unknown;
      try {
        data =
          each.channel === "projects:create"
            ? await createProjectCommand(device.db, { repositoryIds: [], ...(each.payload as object) } as never, context)
            : each.channel === "projects:moveToRecord"
              ? await moveProjectToRecordCommand(context, each.payload as never)
              : undecidedProjectsCommand(context);
        await new Promise((resolve) => setImmediate(resolve));
      } finally {
        vi.useRealTimers();
      }
      const answered = JSON.parse(JSON.stringify(data)) as unknown;
      calls.push({
        channel: each.channel,
        ...(each.payload === undefined ? {} : { payload: each.payload }),
        now,
        result: { ok: true, data: answered },
        pushes: registrationPushes(each.channel, answered),
        adopts,
      });
    }
  } finally {
    for (const stop of listening) stop();
  }
  const known = new Set<string>();
  collect(tables, known);
  collect(recordedCase.handover, known);
  for (const each of recordedCase.calls) collect(each.payload, known);
  const made = steadied(known, { calls, after: { device: snapshot(device.db), record: unplaced(snapshot(record.db)) } }) as { calls: unknown[]; after: unknown };
  return { what: recordedCase.what, handover: recordedCase.handover, tables, calls: made.calls, after: made.after };
}

it("records a project made and moved, on the machine and on the record, as the Rust must", async () => {
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await recordCase(recordedCase));
  holdTo("ported-project-moves.json", { channels: CHANNELS, tables: TABLES, cases });
});
