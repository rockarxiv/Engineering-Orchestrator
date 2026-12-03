import { LOCAL_PERSON_ID, MemorySelectionSchema, type Agent, type Item, type MemoryEntryView, type Run, type Skill, type SkillWriteTool } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onPush } from "../ipc/push.js";
import { consecutiveFailures, consolidationDue, containerDoneDue, failedSinceSettled, retryAt, stuckNoticeBody, stuckNoticeOwed } from "../memory/consolidation.js";
import { containerOfScope, containerScopeOf, containerWorkFinishedAt } from "../memory/containerScope.js";
import { deliverMemory, memoryReadScopes, memoryScopesFor, memoryTaskFor } from "../memory/dispatchMemory.js";
import { extractionEvent, extractionInput, extractionItem, extractionSkip, proseWords, reportedResult, runProduce } from "../memory/extraction.js";
import { applyMemoryWrite } from "../memory/memoryWrites.js";
import { quietChatReview } from "../memory/quietChats.js";
import { answerReviewSkillTool, commitHeldSkillWrites, reviewableSkills, reviewSkillState, type ReviewSkillState } from "../memory/reviewSkills.js";
import { applySkillProposals, coveringEntries, discardedSkillProposals, evidenceAgents, skillScopeOf } from "../memory/skillProposals.js";
import { holdTo } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, inUnported, json, recordTransactions, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7c, memory (rust/CORE.md, "W7 is developed in four dark sub-steps"): the synchronous
 * functions of `memory/` the core calls, recorded function by function for
 * rust/eo-core/src/core/memory, as `ported.store.test.ts` records W7a's.
 *
 * Each case arranges rows with fixed ids and times, then calls one function after another with
 * the clock stopped, and records for each call its arguments, what it returned or threw, what it
 * pushed, and every question it asked of a function that is not ported yet, with the answer
 * (`testing/unportedRecorder.ts`): the table apps/shell's `tests/ported/memory.rs` answers the
 * Rust from, holding the questions it asks to these, in order. A case answers some of them
 * itself, to reach a branch.
 *
 * What a function's callbacks are asked (`sideCall`, `reviewFor`, `runsDeliveredSince`,
 * `newEntries`) is written down the same way. A learning review's state, which its calls share
 * and change, is recorded after each call.
 *
 * Not recorded, and left for W7d (CORE.md): `extractMemory`, `writeMemoryNote` and the
 * consolidator, which make side calls or write through a record; and `closestEntries` and the
 * other duplicate finders, which need the full-text index's fold.
 */

vi.mock("../db/repos/itemsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/pipelineVersionsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/transitionsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/projectsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/workspacesRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/commentsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/runsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/runEventsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/agentsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/memoriesRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/memoryUseRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/skillsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/agentAttachmentsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/skillProposalsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/memoryConsolidationsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../agentAttachments/worktreeSkills.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../managed/locks.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../supervisor/workspaceResolution.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OTHER_PROJECT = id(0x92);
const WORKSPACE = id(0x81);
const FOLDER = id(0x82);
const TYPE = id(0x71);
const CONTAINER_TYPE = id(0x72);
const PIPE = id(0x51);
const S_BUILD = id(0x62);
const AGENT = id(0xe1);
const REVIEWER = id(0xe2);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MEMORY = (n: number): string => id(0x7000 + n);
const SKILL = (n: number): string => id(0x8000 + n);
const CONSOLIDATION = id(0x9001);
const MISSING = id(0xfff);

/** Every table the functions, and the dependencies they reach, read. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "items",
  "item_extensions",
  "comments",
  "comment_mentions",
  "runs",
  "run_events",
  "memories",
  "skills",
  "skill_versions",
  "agent_skills",
];

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES (${OTHER_PROJECT}, 'Lab', 'LAB', 1, 1)`);
      db.run(
        sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${WORKSPACE}, ${PROJECT}, 'git-worktree', '{"name":"shop","repoPath":"/repos/shop"}', 0, 10, 10)`,
      );
      db.run(sql`INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) VALUES (${FOLDER}, ${PROJECT}, 'folder', '{"path":"/notes"}', 1, 10, 10)`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${CONTAINER_TYPE}, ${PROJECT}, 'developer', 'epic', 'Epic', 'Epics', 1, '[]', '{}', 1)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, workspace_id) VALUES (${S_BUILD}, ${PIPE}, 0, 'Build', 'agent', ${WORKSPACE})`);
      this.agent(AGENT, "Builder");
      this.agent(REVIEWER, "Reviewer");
    },
    agent(agentId: string, name: string): void {
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${agentId}, ${name}, 'implementer', 'test', 'm', 'x', '{}', 1, 0)`,
      );
    },
    item(
      n: number,
      fields: { parent?: number | null; container?: boolean; projectId?: string | null; workspaceId?: string | null; previewAt?: number | null; archivedAt?: number | null; updatedAt?: number; body?: string | null; spec?: string } = {},
    ): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, workspace_id, spec, pipeline_id, step_id, parent_id, preview_at, archived_at, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${fields.container === true ? CONTAINER_TYPE : TYPE}, ${`Item ${n}`}, ${fields.body === undefined ? "Make it so." : fields.body},
                    ${fields.projectId === undefined ? PROJECT : fields.projectId}, ${fields.workspaceId ?? null}, ${fields.spec ?? '{"acceptance_criteria":["It works","  ","It is fast",3]}'},
                    ${PIPE}, ${S_BUILD}, ${fields.parent === undefined || fields.parent === null ? null : ITEM(fields.parent)}, ${fields.previewAt ?? null}, ${fields.archivedAt ?? null}, 20,
                    ${fields.updatedAt ?? 20})`,
      );
    },
    comment(n: number, itemN: number, fields: { authorType?: string; authorId?: string | null; runId?: string | null; body?: string; createdAt?: number; kind?: string } = {}): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, body, kind, attachments, pinned, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${fields.authorType ?? "human"}, ${fields.authorId ?? null}, ${fields.runId ?? null}, ${fields.body ?? `Comment ${n}`},
                    ${fields.kind ?? "note"}, '[]', 0, ${fields.createdAt ?? 30 + n})`,
      );
    },
    run(n: number, itemN: number, fields: { status?: string; agentId?: string; startedAt?: number | null; endedAt?: number | null; result?: unknown; interruption?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, result, started_at, ended_at, interruption, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${fields.agentId ?? AGENT}, 'implement', ${S_BUILD}, ${fields.status ?? "succeeded"},
                    ${fields.result === undefined ? null : JSON.stringify(fields.result)}, ${fields.startedAt === undefined ? 40 : fields.startedAt},
                    ${fields.endedAt === undefined ? 60 : fields.endedAt}, ${fields.interruption ?? null}, 60)`,
      );
    },
    event(runN: number, seq: number, type: string, payload: unknown): void {
      db.run(sql`INSERT INTO run_events (run_id, seq, ts, type, payload) VALUES (${RUN(runN)}, ${seq}, ${100 + seq}, ${type}, ${JSON.stringify(payload)})`);
    },
    skill(n: number, slug: string, fields: { body?: string; files?: unknown[]; locked?: boolean; projectId?: string | null; createdBy?: string; archivedAt?: number | null } = {}): void {
      const projectId = fields.projectId === undefined ? PROJECT : fields.projectId;
      db.run(
        sql`INSERT INTO skills (id, slug, name, description, body, files, scope, scope_id, project_id, created_at, updated_at, created_by, locked, archived_at)
            VALUES (${SKILL(n)}, ${slug}, ${slug}, ${`How to ${slug}`}, ${fields.body ?? `# ${slug}\n\nDo the ${slug} thing.\n`}, ${JSON.stringify(fields.files ?? [])},
                    ${projectId === null ? "global" : "project"}, ${projectId}, ${projectId}, 5, 5, ${fields.createdBy ?? "person"}, ${fields.locked === true ? 1 : 0},
                    ${fields.archivedAt ?? null})`,
      );
    },
    attach(agentId: string, skillN: number): void {
      db.run(sql`INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (${agentId}, ${SKILL(skillN)}, 5)`);
    },
  };
}

// ── Values the calls are handed ─────────────────────────────────────

const scope = (kind: "project" | "workspace" | "container", scopeId: string, name: string) => ({ scope: { kind, id: scopeId }, name });
const PROJECT_SCOPE = scope("project", PROJECT, "Shop");
const WORKSPACE_SCOPE = scope("workspace", WORKSPACE, "shop");
const CONTAINER_SCOPE = scope("container", ITEM(1), "SHOP-1 Item 1");

const entry = (n: number, body: string, fields: Partial<MemoryEntryView> = {}): MemoryEntryView =>
  ({
    id: MEMORY(n),
    scope: { kind: "project", id: PROJECT },
    body,
    source: { type: "run", runId: RUN(1), itemId: ITEM(9) },
    createdAt: 100 + n,
    updatedAt: 100 + n,
    retiredAt: null,
    retiredReason: null,
    consolidationId: null,
    contradictsRepositoryFile: false,
    ...fields,
  }) as unknown as MemoryEntryView;

const anItem = (n: number, fields: Record<string, unknown> = {}): Item =>
  ({
    id: ITEM(n),
    key: `SHOP-${n}`,
    typeId: TYPE,
    type: "story",
    typeLabel: "Story",
    container: false,
    parentId: null,
    workspaceId: null,
    projectId: PROJECT,
    title: `Item ${n}`,
    body: "Make it so.",
    spec: { acceptance_criteria: ["It works", "  ", "It is fast", 3] },
    pipelineId: PIPE,
    stepId: S_BUILD,
    pipelineVersionId: null,
    priority: null,
    extensions: {},
    archivedAt: null,
    heldAt: null,
    previewAt: null,
    trialAt: null,
    createdBy: null,
    assigneeId: null,
    createdAt: 20,
    updatedAt: 20,
    ...fields,
  }) as unknown as Item;

const anAgent = (agentId: string, name: string): Agent =>
  ({ id: agentId, name, role: "implementer", provider: "test", model: "m", instructions: "x", config: {}, enabled: true, archivedAt: null }) as unknown as Agent;

const aRun = (n: number, fields: Record<string, unknown> = {}): Run =>
  ({
    id: RUN(n),
    itemId: ITEM(2),
    agentId: AGENT,
    action: "implement",
    stepId: S_BUILD,
    status: "succeeded",
    result: null,
    interruption: null,
    threadId: null,
    startedAt: 40,
    endedAt: 60,
    ...fields,
  }) as unknown as Run;

const aSkill = (n: number, slug: string, fields: Partial<Skill> = {}): Skill => ({
  id: SKILL(n),
  slug,
  name: slug,
  description: `How to ${slug}`,
  body: `# ${slug}\n\nDo the ${slug} thing.\n`,
  files: [],
  disableModelInvocation: false,
  enabled: true,
  scope: { kind: "project", projectId: PROJECT },
  createdAt: 5,
  updatedAt: 5,
  archivedAt: null,
  createdBy: "person",
  locked: false,
  ...fields,
});

const DEPLOY = aSkill(1, "deploy", { files: [{ path: "references/hosts.md", content: "web-1\nweb-2\n" }] });
const LOCKED = aSkill(2, "release", { locked: true });
const TESTS = aSkill(3, "tests", { body: "Run `pnpm test`.\nRun it twice.\n", createdBy: "agent" });
const ELSEWHERE = aSkill(4, "lab-notes", { scope: { kind: "project", projectId: OTHER_PROJECT } });
const GIVEN = [DEPLOY, LOCKED, TESTS];

/** The skills the reviewed run's agent is given: answered rather than read, so each refusal is reachable. */
const given = (skills: Skill[] = GIVEN): Record<string, Answer> => ({
  resolveAgentAttachmentsForRun: () => ({ mcpServers: [], skills, cliTools: [] }),
  deliverableSkills: (all: Skill[]) => all,
});
const saved = (skill: Skill) => ({ ok: true, skill });

const STATE_IDS = { runId: RUN(7), agentId: AGENT, scope: { projectId: PROJECT, workspaceId: WORKSPACE } };

const consolidationState = (fields: Record<string, unknown> = {}) => ({ lastConsolidatedAt: null, settled: null, failuresSince: [], running: false, ...fields });
const failure = (n: number, finishedAt: number, reason: string | null, fields: Record<string, unknown> = {}) => ({
  id: id(0x9100 + n),
  trigger: "schedule",
  finishedAt,
  reason,
  note: null,
  stuckNoticed: false,
  ...fields,
});
const tally = (fields: Record<string, unknown> = {}) => ({
  scope: { kind: "project", id: PROJECT },
  agentEntries: 4,
  agentChars: 1200,
  personEntries: 1,
  personChars: 34567,
  oldestAgentAt: NOW - 3 * 24 * 60 * 60 * 1000,
  ...fields,
});

// ── The cases ───────────────────────────────────────────────────────

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
  /** Answers for unported functions and callbacks, for this call only. */
  answers?: Record<string, Answer>;
}

interface Case {
  what: string;
  arrange: (rows: Rows) => void;
  answers?: Record<string, Answer>;
  calls: Call[];
}

const CASES: Case[] = [
  {
    what: "a container's scope, its end, and the item a scope names",
    arrange: (r) => {
      r.base();
      r.item(1, { container: true });
      r.item(2, { parent: 1 });
      r.item(3, { parent: 1, archivedAt: 70, updatedAt: 90 });
      r.item(4, { parent: 2 });
      r.item(5, { container: true, projectId: null });
      r.item(6, { parent: 5 });
      r.item(7, { container: true });
      r.item(8);
    },
    calls: [
      { fn: "containerScopeOf", args: [anItem(2, { parentId: ITEM(1) })] },
      { fn: "containerScopeOf", args: [anItem(8)] },
      { fn: "containerScopeOf", args: [anItem(4, { parentId: ITEM(2) })] },
      { fn: "containerScopeOf", args: [anItem(6, { parentId: ITEM(5) })] },
      { fn: "containerScopeOf", args: [anItem(9, { parentId: MISSING })] },
      { fn: "containerWorkFinishedAt", args: [ITEM(7)] },
      {
        fn: "containerWorkFinishedAt",
        args: [ITEM(1)],
        answers: { finishedItemIds: () => new Set([ITEM(2)]) },
      },
      {
        fn: "containerWorkFinishedAt",
        args: [ITEM(1)],
        answers: { finishedItemIds: () => new Set([ITEM(2), ITEM(3)]), stepEntryTimes: () => new Map([[ITEM(2), 75]]) },
      },
      {
        fn: "containerWorkFinishedAt",
        args: [ITEM(1)],
        answers: { finishedItemIds: () => new Set([ITEM(2), ITEM(3)]), stepEntryTimes: () => new Map([[ITEM(2), 95], [ITEM(3), 80]]) },
      },
      { fn: "containerOfScope", args: [ITEM(1)] },
      { fn: "containerOfScope", args: [ITEM(2)] },
      { fn: "containerOfScope", args: [MISSING] },
    ],
  },
  {
    what: "the scopes a dispatch draws from, as the eo server is told them",
    arrange: (r) => {
      r.base();
      r.item(1, { container: true });
      r.item(2, { parent: 1 });
      r.item(3, { projectId: null });
      r.item(4, { workspaceId: FOLDER });
      r.item(5, { container: true, projectId: null });
      r.item(6, { parent: 5, projectId: null });
    },
    calls: [
      { fn: "memoryScopesFor", args: [anItem(2, { parentId: ITEM(1) }), { worksInWorkspace: true }] },
      { fn: "memoryScopesFor", args: [anItem(2, { parentId: ITEM(1) }), { worksInWorkspace: false }] },
      { fn: "memoryScopesFor", args: [anItem(3, { projectId: null }), { worksInWorkspace: true }] },
      { fn: "memoryScopesFor", args: [anItem(4, { workspaceId: FOLDER }), { worksInWorkspace: true }] },
      { fn: "memoryScopesFor", args: [anItem(6, { parentId: ITEM(5), projectId: null }), { worksInWorkspace: true }] },
      {
        fn: "memoryScopesFor",
        args: [anItem(4), { worksInWorkspace: true }],
        answers: { skillRunScope: () => ({ projectId: MISSING, workspaceId: MISSING }) },
      },
      { fn: "memoryReadScopes", args: [[PROJECT_SCOPE, WORKSPACE_SCOPE, CONTAINER_SCOPE]] },
      { fn: "memoryReadScopes", args: [[]] },
    ],
  },
  {
    what: "what a selection is told the task is",
    arrange: (r) => {
      r.base();
      r.item(2);
      r.comment(1, 2, { body: "Please make it fast.", createdAt: 30 });
      r.comment(2, 2, { authorType: "agent", authorId: AGENT, body: "On it.", createdAt: 40 });
      r.comment(3, 2, { authorType: "agent", authorId: REVIEWER, body: "Needs a test.", createdAt: 60 });
      r.comment(4, 2, { authorType: "engine", body: "Moved.", createdAt: 61 });
      r.comment(5, 2, { authorType: "agent", authorId: MISSING, body: "Who am I?", createdAt: 62 });
      r.comment(6, 2, { authorType: "agent", body: "Nobody.", createdAt: 63 });
      r.comment(7, 2, { authorType: "module", body: "Deployed.", createdAt: 64 });
      r.comment(8, 2, { body: "And a test.", createdAt: 65 });
      r.run(1, 2, { endedAt: 60 });
      r.run(2, 2, { endedAt: null, startedAt: 70, status: "running" });
      r.item(3);
      r.comment(9, 3, { authorType: "agent", authorId: REVIEWER, body: "Hello.", createdAt: 30 });
      r.item(4);
    },
    calls: [
      { fn: "memoryTaskFor", args: [anItem(2), anAgent(AGENT, "Builder"), "implement", false] },
      { fn: "memoryTaskFor", args: [anItem(2), anAgent(REVIEWER, "Reviewer"), "review", false] },
      { fn: "memoryTaskFor", args: [anItem(2), anAgent(AGENT, "Builder"), "reply", true] },
      { fn: "memoryTaskFor", args: [anItem(3), anAgent(AGENT, "Builder"), "reply", true] },
      { fn: "memoryTaskFor", args: [anItem(4, { body: null }), anAgent(AGENT, "Builder"), "reply", true] },
      { fn: "memoryTaskFor", args: [anItem(4, { body: null }), anAgent(AGENT, "Builder"), "implement", false] },
    ],
  },
  {
    what: "the memory a dispatch is given: none, all, a selection, and a fallback",
    arrange: (r) => {
      r.base();
      r.item(2);
      r.comment(1, 2, { body: "Make the export faster." });
    },
    calls: [
      {
        fn: "deliverMemory",
        args: [{ item: anItem(2), agent: anAgent(AGENT, "Builder"), action: "implement", runId: RUN(5), backend: "claude", scopes: [PROJECT_SCOPE], conversation: false, thresholdChars: 100, now: NOW }],
        answers: { activeMemoriesIn: () => [entry(1, "Mine", { source: { type: "run", runId: RUN(1), itemId: ITEM(2) } })] },
      },
      {
        fn: "deliverMemory",
        args: [{ item: anItem(2), agent: anAgent(AGENT, "Builder"), action: "implement", runId: RUN(5), backend: "claude", scopes: [PROJECT_SCOPE, WORKSPACE_SCOPE], conversation: false, thresholdChars: 100, now: NOW }],
        answers: { activeMemoriesIn: () => [entry(1, "Builds run with `make`."), entry(2, "A person said so.", { source: { type: "person", personId: null }, scope: { kind: "workspace", id: WORKSPACE } })] },
      },
      {
        fn: "deliverMemory",
        args: [{ item: anItem(2), agent: anAgent(AGENT, "Builder"), action: "implement", runId: RUN(5), backend: "codex", scopes: [PROJECT_SCOPE], conversation: false, thresholdChars: 30, now: NOW }],
        answers: {
          activeMemoriesIn: () => [entry(1, "Builds run with `make` and nothing else."), entry(2, "Exports are streamed, never buffered."), entry(3, "Retired since.")],
          lastDeliveredAt: () => new Map([[MEMORY(2), 50]]),
          sideCall: () => ({ ok: true, value: { ids: [MEMORY(3), MEMORY(2), MISSING] } }),
        },
      },
      {
        fn: "deliverMemory",
        args: [{ item: anItem(2), agent: anAgent(AGENT, "Builder"), action: "reply", runId: RUN(5), backend: "claude", scopes: [WORKSPACE_SCOPE, PROJECT_SCOPE], conversation: true, thresholdChars: 45, now: NOW }],
        answers: {
          activeMemoriesIn: () => [entry(1, "Builds run with `make` and nothing else."), entry(2, "Exports are streamed, never buffered."), entry(3, "Old.")],
          lastDeliveredAt: () => new Map([[MEMORY(2), 50], [MEMORY(3), 50]]),
          sideCall: () => ({ ok: false, reason: "timeout", message: "no answer in 20s" }),
        },
      },
      {
        fn: "deliverMemory",
        args: [{ item: anItem(2), agent: anAgent(AGENT, "Builder"), action: "implement", runId: RUN(5), backend: "claude", scopes: [PROJECT_SCOPE], conversation: false, thresholdChars: 10, now: NOW }],
        answers: {
          activeMemoriesIn: () => [entry(1, "Builds run with `make` and nothing else."), entry(2, "Short.")],
          lastDeliveredAt: () => new Map(),
          sideCall: () => {
            throw new Error("the backend is gone");
          },
        },
      },
    ],
  },
  {
    what: "what a run produced, and whether extraction is asked about it",
    arrange: (r) => {
      r.base();
      r.item(2);
      r.run(1, 2, { result: { raw: "{}", parsed: { result: "done", summary: "Wrote the exporter and its tests, which stream every row." } } });
      r.event(1, 0, "tool_call", { name: "Read" });
      r.event(1, 1, "tool_call", { name: "Edit" });
      r.event(1, 2, "tool_call", { name: "Read" });
      r.event(1, 3, "tool_call", { name: "" });
      r.event(1, 4, "tool_call", "Bash");
      r.event(1, 5, "output", { text: "First." });
      r.event(1, 6, "output", { text: "   " });
      r.event(1, 7, "output", { text: "Last thing said." });
      r.event(1, 8, "stdout", { text: "noise" });
      r.comment(1, 2, { authorType: "agent", authorId: AGENT, runId: RUN(1), body: "I've streamed the export — it's O(1) memory now." });
      r.comment(2, 2, { authorType: "agent", authorId: AGENT, runId: RUN(2), body: "Another run." });
      r.comment(3, 2, { authorType: "human", runId: RUN(1), body: "A person." });
      r.run(2, 2, { result: null });
      r.event(2, 0, "output", { text: "Only this." });
      r.event(2, 1, "tool_call", { name: "memory_note" });
      r.run(3, 2, { result: { raw: "x", parsed: "plain words here" } });
      r.run(4, 2, { result: null });
    },
    calls: [
      { fn: "runProduce", args: [aRun(1, { result: { raw: "{}", parsed: { result: "done", summary: "Wrote the exporter and its tests, which stream every row." } } })] },
      { fn: "runProduce", args: [aRun(2)] },
      { fn: "runProduce", args: [aRun(3, { result: { raw: "x", parsed: "plain words here" } })] },
      { fn: "runProduce", args: [aRun(4)] },
      {
        fn: "proseWords",
        args: [aRun(1, { result: { raw: "{}", parsed: { result: "done", nested: ["it's ok", { deep: "über-fast_mode-2 x"}], n: 3 } } }), { finalAnswer: "ignored", comments: ["One two — three.", "四 五"], toolNames: [], calledMemoryNote: false }],
      },
      { fn: "proseWords", args: [aRun(2), { finalAnswer: "Said it all here.", comments: [], toolNames: [], calledMemoryNote: false }] },
      { fn: "proseWords", args: [aRun(2), { finalAnswer: null, comments: [], toolNames: [], calledMemoryNote: false }] },
      { fn: "extractionSkip", args: [aRun(1, { interruption: "stopped" }), anItem(2), { finalAnswer: null, comments: [], toolNames: [], calledMemoryNote: false }, [PROJECT_SCOPE]] },
      { fn: "extractionSkip", args: [aRun(1, { status: "running" }), anItem(2), { finalAnswer: null, comments: [], toolNames: [], calledMemoryNote: false }, [PROJECT_SCOPE]] },
      { fn: "extractionSkip", args: [aRun(1, { status: "awaiting_input" }), anItem(2, { previewAt: 5 }), { finalAnswer: null, comments: [], toolNames: [], calledMemoryNote: false }, [PROJECT_SCOPE]] },
      { fn: "extractionSkip", args: [aRun(1, { status: "failed" }), anItem(2), { finalAnswer: null, comments: [], toolNames: ["memory_note"], calledMemoryNote: true }, [PROJECT_SCOPE]] },
      { fn: "extractionSkip", args: [aRun(1), anItem(2), { finalAnswer: null, comments: [], toolNames: [], calledMemoryNote: false }, []] },
      { fn: "extractionSkip", args: [aRun(1), anItem(2), { finalAnswer: "Too short.", comments: [], toolNames: [], calledMemoryNote: false }, [PROJECT_SCOPE]] },
      { fn: "extractionSkip", args: [aRun(1), anItem(2), { finalAnswer: "word ".repeat(50), comments: [], toolNames: [], calledMemoryNote: false }, [PROJECT_SCOPE]] },
      { fn: "extractionEvent", args: [{ kind: "skipped", reason: "preview" }] },
      { fn: "extractionEvent", args: [{ kind: "failed", reason: "timeout", message: "60s" }] },
      { fn: "extractionEvent", args: [{ kind: "nothing_to_save" }] },
      { fn: "extractionEvent", args: [{ kind: "written", entryIds: [MEMORY(1)], dropped: ["too long"] }] },
      { fn: "extractionItem", args: [anItem(2)] },
      { fn: "extractionItem", args: [anItem(2, { body: "   ", spec: { acceptance_criteria: "not a list" } })] },
      { fn: "extractionItem", args: [anItem(2, { body: null, spec: { acceptance_criteria: ["Shaped"] } }), { type: "object", properties: {}, required: [] }] },
      { fn: "reportedResult", args: [aRun(1, { result: { raw: "", parsed: { result: "done" } } })] },
      { fn: "reportedResult", args: [aRun(1, { result: { raw: "", parsed: { result: "  " } } })] },
      { fn: "reportedResult", args: [aRun(1, { result: { raw: "", parsed: ["done"] } })] },
      { fn: "reportedResult", args: [aRun(1, { result: null })] },
      {
        fn: "extractionInput",
        args: [
          {
            agentName: "Builder",
            action: "implement",
            status: "succeeded",
            resultKey: "done",
            item: { title: "Export", description: "Stream it.", acceptanceCriteria: ["Streams", "Is tested"] },
            produce: { finalAnswer: "Streamed.", comments: ["Done it."], toolNames: ["Read", "Edit"], calledMemoryNote: false },
            humanComments: ["a person: faster please"],
            scopes: [PROJECT_SCOPE, WORKSPACE_SCOPE, CONTAINER_SCOPE],
            existing: [
              entry(1, "Builds run with make."),
              entry(2, "A person's.", { source: { type: "person", personId: null }, scope: { kind: "workspace", id: WORKSPACE } }),
              entry(3, "Elsewhere.", { scope: { kind: "workspace", id: FOLDER } }),
            ],
          },
        ],
      },
      {
        fn: "extractionInput",
        args: [
          {
            agentName: "Builder",
            action: "implement",
            status: "failed",
            resultKey: null,
            item: { title: "Export", description: null, acceptanceCriteria: [] },
            produce: { finalAnswer: null, comments: [], toolNames: [], calledMemoryNote: false },
            humanComments: [],
            scopes: [PROJECT_SCOPE],
            existing: [],
          },
        ],
      },
    ],
  },
  {
    what: "a write to memory, each kind",
    arrange: (r) => {
      r.base();
      r.item(2);
    },
    calls: [
      { fn: "applyMemoryWrite", args: [{ op: "note", scope: { kind: "project", id: PROJECT }, body: "Builds run with make.", runId: RUN(1), item: { id: ITEM(2), projectId: PROJECT }, id: MEMORY(1), now: NOW }, { type: "person", personId: null }] },
      {
        fn: "applyMemoryWrite",
        args: [
          { op: "note", scope: { kind: "project", id: PROJECT }, body: "Builds run with make -j.", runId: RUN(1), item: { id: ITEM(2), projectId: null }, extracted: true, replaces: [MEMORY(1)], scopes: [{ kind: "project", id: PROJECT }] },
          { type: "person", personId: null },
        ],
      },
      { fn: "applyMemoryWrite", args: [{ op: "add", scope: { kind: "project", id: PROJECT }, body: "A person's fact." }, { type: "person", personId: null }, PROJECT] },
      { fn: "applyMemoryWrite", args: [{ op: "add", scope: { kind: "project", id: PROJECT }, body: "Another." }, { type: "person", personId: "p1" }] },
      { fn: "applyMemoryWrite", args: [{ op: "edit", id: MEMORY(1), body: "Edited." }, { type: "person", personId: null }] },
      { fn: "applyMemoryWrite", args: [{ op: "retire", id: MISSING }, { type: "person", personId: null }] },
      { fn: "applyMemoryWrite", args: [{ op: "restore", id: MISSING }, { type: "person", personId: null }] },
      {
        fn: "applyMemoryWrite",
        args: [{ op: "retire", id: MEMORY(1) }, { type: "person", personId: null }],
        answers: {
          retireMemory: () => {
            throw new Error("database is locked");
          },
        },
      },
    ],
  },
  {
    what: "a learning review reads the skills its run's agent is given, and refuses what it may not",
    arrange: (r) => r.base(),
    answers: given(),
    calls: [
      { fn: "reviewSkillState", args: [STATE_IDS] },
      { fn: "reviewableSkills", args: [] },
      { fn: "answerReviewSkillTool", args: ["skill_view", null] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "deploy", extra: 1 }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "   " }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "nope" }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: " deploy " }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "deploy", file: "references/hosts.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "deploy", file: "references/missing.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "tests", file: "x.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "release" }] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "nope" }], answers: given([]) },
    ],
  },
  {
    what: "a learning review creates a skill, and every refusal of one",
    arrange: (r) => r.base(),
    answers: given(),
    calls: [
      { fn: "reviewSkillState", args: [STATE_IDS] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "x" }] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "release", description: "d", body: "b" }], answers: { getSkillBySlug: () => LOCKED } },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "deploy", description: "d", body: "b" }], answers: { getSkillBySlug: () => DEPLOY } },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "lab-notes", description: "d", body: "b" }], answers: { getSkillBySlug: () => ELSEWHERE } },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "d", body: "b" }], answers: { sectionLockFor: () => ({ section: "Skills", publishedBy: "Ada" }) } },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "d", body: "x".repeat(12_001) }], now: NOW + 1 },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "d", body: "x".repeat(101) }, NOW + 2, 100] },
      {
        fn: "answerReviewSkillTool",
        args: ["skill_create", { slug: "fresh", description: "Ship it", body: "# Fresh\n" }, NOW + 3],
        answers: { saveSkill: () => ({ ok: false, problems: ["The slug is reserved.", "Try another."] }) },
      },
      {
        fn: "answerReviewSkillTool",
        args: ["skill_create", { slug: " fresh ", description: "Ship it", body: "# Fresh\n" }, NOW + 4],
        answers: { saveSkill: () => saved(aSkill(10, "fresh", { createdBy: "agent" })), setAgentAttachment: () => ({ ok: true }) },
      },
      {
        fn: "answerReviewSkillTool",
        args: ["skill_create", { slug: "other", description: "Ship it", body: "# Other\n" }, NOW + 5],
        answers: { saveSkill: () => saved(aSkill(11, "other", { createdBy: "agent" })), setAgentAttachment: () => ({ ok: false, problem: "That agent is archived." }) },
      },
    ],
  },
  {
    what: "a learning review with no project to create a skill in",
    arrange: (r) => r.base(),
    answers: given(),
    calls: [
      { fn: "reviewSkillState", args: [{ runId: RUN(7), agentId: AGENT, scope: { projectId: null, workspaceId: null } }] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "d", body: "b" }] },
    ],
  },
  {
    what: "a learning review patches a skill it read, edit by edit",
    arrange: (r) => r.base(),
    answers: given(),
    calls: [
      { fn: "reviewSkillState", args: [STATE_IDS] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", old_text: "a" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", old_text: "a", new_text: "b", edits: [{ old_text: "c", new_text: "d" }] }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", edits: [] }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", edits: [{ old_text: "", new_text: "d" }] }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "nope", description: "d" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "release", description: "d" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", description: "d" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", description: "d" }], answers: { sectionLockFor: (channel: string) => (channel === "agentAttachments:set" ? { section: "Agents", publishedBy: null } : null) } },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "tests" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", old_text: "Run it", new_text: "x" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", old_text: "absent", new_text: "x" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", edits: [{ old_text: "twice", new_text: "Run" }, { old_text: "Run", new_text: "x" }] }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", edits: [{ old_text: "twice", new_text: "once" }, { old_text: "absent", new_text: "x" }] }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", old_text: "twice", new_text: "y".repeat(200) }, NOW, 100] },
      {
        fn: "answerReviewSkillTool",
        args: ["skill_patch", { slug: "tests", old_text: "twice", new_text: "$& once" }, NOW + 1],
        answers: { saveSkill: (draft: Record<string, unknown>) => saved({ ...TESTS, ...(draft as Partial<Skill>), id: TESTS.id, slug: "tests", updatedAt: NOW + 1 }) },
      },
      {
        fn: "answerReviewSkillTool",
        args: ["skill_patch", { slug: "tests", description: "Testing, properly" }, NOW + 2],
        answers: { saveSkill: (draft: Record<string, unknown>) => saved({ ...TESTS, ...(draft as Partial<Skill>), id: TESTS.id, slug: "tests" }) },
      },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", description: "Again" }, NOW + 3], answers: { saveSkill: () => ({ ok: false, problems: ["It changed."] }) } },
    ],
  },
  {
    what: "a body already over the limit may be made shorter",
    arrange: (r) => r.base(),
    answers: given([aSkill(5, "long", { body: "z".repeat(150) })]),
    calls: [
      { fn: "reviewSkillState", args: [STATE_IDS] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "long" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "long", old_text: "z".repeat(150), new_text: "z".repeat(140) }, NOW, 1200.5] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "long", old_text: "z".repeat(150), new_text: "z".repeat(160) }, NOW, 100] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "long", old_text: "z".repeat(150), new_text: "z".repeat(1500) }, NOW, 1200.5] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "long", old_text: "z".repeat(150), new_text: "z".repeat(120) }, NOW, 100], answers: { saveSkill: (draft: Record<string, unknown>) => saved({ ...aSkill(5, "long"), body: String(draft["body"]) }) } },
    ],
  },
  {
    what: "a learning review writes and removes a skill's files",
    arrange: (r) => r.base(),
    answers: { ...given(), saveSkill: (draft: Record<string, unknown>) => saved({ ...DEPLOY, files: draft["files"] as Skill["files"] }) },
    calls: [
      { fn: "reviewSkillState", args: [STATE_IDS] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "deploy", path: "a.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "nope", path: "a.md", content: "x" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "release", path: "a.md", content: "x" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "deploy", path: "references/hosts.md", content: "web-3\n" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "deploy", path: " references/new.md ", content: "new\n" }, NOW + 1] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "deploy", file: "references/hosts.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "deploy", path: "references/hosts.md", content: "web-3\n" }, NOW + 2] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "deploy", path: "b.md", content: "x" }, NOW + 3], answers: { saveSkill: () => ({ ok: false, problems: ["Too many files."] }) } },
      { fn: "answerReviewSkillTool", args: ["skill_file_remove", { slug: "deploy" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_remove", { slug: "deploy", path: "missing.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_remove", { slug: "release", path: "missing.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_remove", { slug: "nope", path: "missing.md" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_remove", { slug: "deploy", path: "references/hosts.md" }, NOW + 4] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "tests" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "tests", path: "a.md", content: "x" }, NOW + 5], answers: { saveSkill: (draft: Record<string, unknown>) => saved({ ...TESTS, files: draft["files"] as Skill["files"] }) } },
      { fn: "answerReviewSkillTool", args: ["skill_file_remove", { slug: "tests", path: "a.md" }, NOW + 6] },
    ],
  },
  {
    what: "a learning review against the rows: skills attached to the agent, saved as versions",
    arrange: (r) => {
      r.base();
      r.skill(1, "deploy", { files: [{ path: "notes.md", content: "n" }] });
      r.skill(2, "release", { locked: true });
      r.skill(3, "lab", { projectId: OTHER_PROJECT });
      r.skill(4, "old", { archivedAt: 3 });
      r.skill(5, "everywhere", { projectId: null });
      r.attach(AGENT, 1);
      r.attach(AGENT, 2);
      r.attach(AGENT, 3);
      r.attach(AGENT, 4);
      r.attach(AGENT, 5);
    },
    calls: [
      { fn: "reviewSkillState", args: [STATE_IDS] },
      { fn: "reviewableSkills", args: [] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "deploy" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "deploy", old_text: "Do the", new_text: "Always do the" }, NOW + 1] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "release", description: "Mine now" }, NOW + 2] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "deploy", description: "d", body: "b" }, NOW + 3] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "lab", description: "d", body: "b" }, NOW + 4] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "rollback", description: "Roll back a release", body: "# Rollback\n\nRevert the tag.\n" }, NOW + 5] },
      { fn: "reviewableSkills", args: [] },
      { fn: "commitHeldSkillWrites", args: [NOW + 6] },
    ],
  },
  {
    what: "a quiet chat's review holds its writes, then saves what still can be",
    arrange: (r) => r.base(),
    answers: given(),
    calls: [
      { fn: "reviewSkillState", args: [{ ...STATE_IDS, hold: true }] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "Ship it", body: "# Fresh\n" }, NOW + 1] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "Again", body: "# Fresh\n" }, NOW + 2] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "Bad Slug!", description: "x", body: "y" }, NOW + 3] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "fresh", description: "Ship it well" }, NOW + 4] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "tests" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", old_text: "twice", new_text: "once" }, NOW + 5] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", description: "Testing" }, NOW + 6] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "deploy" }] },
      { fn: "answerReviewSkillTool", args: ["skill_file_write", { slug: "deploy", path: "new.md", content: "x" }, NOW + 7] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "deploy", description: "" }, NOW + 8] },
      { fn: "reviewableSkills", args: [] },
      {
        fn: "commitHeldSkillWrites",
        args: [NOW + 9],
        answers: {
          saveSkill: (draft: Record<string, unknown>) => (draft["slug"] === "fresh" ? saved(aSkill(12, "fresh", { createdBy: "agent" })) : saved({ ...TESTS, ...(draft as Partial<Skill>), slug: "tests", id: TESTS.id })),
          setAgentAttachment: () => ({ ok: false, problem: "The agent is gone." }),
          getSkill: (skillId: string) => (skillId === DEPLOY.id ? { ...DEPLOY, body: "A person changed it." } : skillId === TESTS.id ? TESTS : undefined),
        },
      },
      { fn: "commitHeldSkillWrites", args: [NOW + 10] },
    ],
  },
  {
    what: "a held review whose writes can no longer be saved",
    arrange: (r) => r.base(),
    answers: given(),
    calls: [
      { fn: "reviewSkillState", args: [{ ...STATE_IDS, hold: true }] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "Ship it", body: "# Fresh\n" }, NOW + 1] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "second", description: "Two", body: "# Two\n" }, NOW + 2] },
      { fn: "answerReviewSkillTool", args: ["skill_view", { slug: "tests" }] },
      { fn: "answerReviewSkillTool", args: ["skill_patch", { slug: "tests", description: "Testing" }, NOW + 3] },
      { fn: "commitHeldSkillWrites", args: [NOW + 4], answers: { sectionLockFor: () => ({ section: "Skills", publishedBy: null }), saveSkill: () => ({ ok: false, problems: ["Locked by a person."] }) } },
      { fn: "commitHeldSkillWrites", args: [NOW + 5] },
    ],
  },
  {
    what: "a review that holds nothing has nothing to commit",
    arrange: (r) => r.base(),
    answers: given(),
    calls: [
      { fn: "reviewSkillState", args: [{ ...STATE_IDS, hold: false }] },
      { fn: "commitHeldSkillWrites", args: [NOW] },
      { fn: "answerReviewSkillTool", args: ["skill_create", { slug: "fresh", description: "d", body: "b" }, NOW + 1], answers: { saveSkill: () => saved(aSkill(10, "fresh")), setAgentAttachment: () => ({ ok: true }) } },
      { fn: "commitHeldSkillWrites", args: [NOW + 2] },
    ],
  },
  {
    what: "skill proposals: the scope, the evidence, and what a person discarded",
    arrange: (r) => {
      r.base();
      r.item(2);
      r.run(1, 2, { agentId: AGENT });
      r.run(2, 2, { agentId: REVIEWER });
      r.run(3, 2, { agentId: MISSING });
    },
    answers: {
      getMemory: (entryId: string) =>
        ({
          [MEMORY(1)]: entry(1, "a", { source: { type: "run", runId: RUN(1), itemId: ITEM(2) } }),
          [MEMORY(2)]: entry(2, "b", { source: { type: "run", runId: RUN(2), itemId: ITEM(2) } }),
          [MEMORY(3)]: entry(3, "c", { source: { type: "run", runId: RUN(1), itemId: ITEM(2) } }),
          [MEMORY(4)]: entry(4, "d", { source: { type: "person", personId: null } }),
          [MEMORY(5)]: entry(5, "e", { source: { type: "run", runId: null, itemId: null } }),
          [MEMORY(6)]: entry(6, "f", { source: { type: "run", runId: MISSING, itemId: null } }),
          [MEMORY(7)]: entry(7, "g", { source: { type: "run", runId: RUN(3), itemId: null } }),
        })[entryId],
    },
    calls: [
      { fn: "skillScopeOf", args: [{ kind: "project", id: PROJECT }] },
      { fn: "skillScopeOf", args: [{ kind: "workspace", id: WORKSPACE }] },
      { fn: "skillScopeOf", args: [{ kind: "container", id: ITEM(1) }] },
      { fn: "coveringEntries", args: [[MEMORY(1), MEMORY(2), MEMORY(1), MEMORY(3)], [MEMORY(2)]] },
      { fn: "coveringEntries", args: [[], []] },
      { fn: "evidenceAgents", args: [[MEMORY(1), MEMORY(2), MEMORY(3), MEMORY(4), MEMORY(5), MEMORY(6), MEMORY(7), MISSING]] },
      {
        fn: "discardedSkillProposals",
        args: [{ kind: "project", id: PROJECT }],
        answers: {
          listSkills: () => [
            aSkill(1, "made", { archivedAt: 10, createdBy: "agent" }),
            aSkill(2, "made-later", { archivedAt: 20, createdBy: "agent" }),
            aSkill(3, "by-agent-review", { archivedAt: 30, createdBy: "agent" }),
            aSkill(4, "not-archived", { createdBy: "agent" }),
            aSkill(5, "a-person-made", { archivedAt: 5 }),
            aSkill(6, "elsewhere", { archivedAt: 5, createdBy: "agent", scope: { kind: "workspace", workspaceId: WORKSPACE } }),
            aSkill(7, "aged-out", { archivedAt: 5, createdBy: "agent" }),
            aSkill(8, "global", { archivedAt: 5, createdBy: "agent", scope: { kind: "global" } }),
          ],
          listSkillVersions: (skillId: string) =>
            skillId === SKILL(3)
              ? [{ action: "archive", author: { kind: "agent", agentId: AGENT } }, { action: "create", author: { kind: "run", runId: RUN(1) } }]
              : skillId === SKILL(7)
                ? [{ action: "archive", author: { kind: "system" } }, { action: "create", author: { kind: "consolidation", consolidationId: CONSOLIDATION } }]
                : [
                    { action: "archive", author: { kind: "person" } },
                    { action: "update", author: { kind: "person" } },
                    { action: "create", author: { kind: "consolidation", consolidationId: CONSOLIDATION } },
                  ],
          listDiscardedSkillProposals: () => [
            { slug: "made", description: "older words" },
            { slug: "turned-down", description: "A proposal a person discarded" },
          ],
        },
      },
    ],
  },
  {
    what: "skill proposals applied, held back and refused",
    arrange: (r) => {
      r.base();
      r.item(2);
      r.run(1, 2, { agentId: AGENT });
    },
    answers: {
      getConsolidation: () => ({ id: CONSOLIDATION, status: "succeeded" }),
      getMemory: (entryId: string) => (entryId === MISSING ? undefined : entry(1, `Entry ${entryId.slice(-2)}`, { id: entryId, source: { type: "run", runId: RUN(1), itemId: ITEM(2) } })),
      listSkillVersions: () => [{ action: "create", author: { kind: "person" } }],
      skillProposalDiscarded: (_scope: unknown, slug: string) => slug === "discarded" || slug === "old-target",
      retireMemory: (entryId: string) => (entryId === MEMORY(3) ? { ok: false, problem: "already retired" } : { ok: true }),
      recordSkillProposal: (input: Record<string, unknown>) => ({ ...input, id: id(0x9300 + String(input["slug"]).length), status: "proposed", skillId: null, movedEntryIds: [], decidedAt: null }),
      decideSkillProposal: () => undefined,
      setAgentAttachment: () => ({ ok: true }),
    },
    calls: [
      {
        fn: "applySkillProposals",
        args: [
          {
            consolidationId: CONSOLIDATION,
            scope: { kind: "project", id: PROJECT },
            proposals: [
              { scope: { kind: "project", id: PROJECT }, kind: "new", slug: "discarded", name: "Discarded", description: "d", body: "b", evidence: { entryIds: [MEMORY(1)], itemIds: [] } },
              { scope: { kind: "project", id: PROJECT }, kind: "new", slug: "archived-made", name: "A", description: "d", body: "b", evidence: { entryIds: [MEMORY(1)], itemIds: [] } },
              { scope: { kind: "project", id: PROJECT }, kind: "improvement", slug: "renamed-to", target: "old-target", name: "I", description: "d", body: "b", evidence: { entryIds: [MEMORY(1)], itemIds: [] } },
              { scope: { kind: "project", id: PROJECT }, kind: "new", slug: "taken", name: "T", description: "d", body: "b", evidence: { entryIds: [MEMORY(1)], itemIds: [] } },
              { scope: { kind: "project", id: PROJECT }, kind: "new", slug: "taken-archived", name: "T", description: "d", body: "b", evidence: { entryIds: [MEMORY(1)], itemIds: [] } },
              { scope: { kind: "project", id: PROJECT }, kind: "new", slug: "too-long", name: "L", description: "d", body: "x".repeat(101), evidence: { entryIds: [MEMORY(1)], itemIds: [] } },
              {
                scope: { kind: "project", id: PROJECT },
                kind: "new",
                slug: "rollback",
                name: "Rollback",
                description: "Roll a release back",
                body: "# Rollback\n\nRevert the tag.\n",
                evidence: { entryIds: [MEMORY(1), MEMORY(2), MEMORY(1), MEMORY(3), MISSING], itemIds: [ITEM(2), ITEM(2), MISSING] },
              },
              { scope: { kind: "project", id: PROJECT }, kind: "new", slug: "save-refused", name: "S", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "project", id: PROJECT }, kind: "new", slug: "throws", name: "Throws", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
            ],
            folded: [MEMORY(2)],
            maxBodyChars: 100,
            now: NOW,
          },
        ],
        answers: {
          getSkillBySlug: (slug: string) =>
            slug === "archived-made"
              ? aSkill(20, "archived-made", { archivedAt: 9, createdBy: "agent" })
              : slug === "taken"
                ? aSkill(21, "taken")
                : slug === "taken-archived"
                  ? aSkill(22, "taken-archived", { archivedAt: 3 })
                  : undefined,
          listSkillVersions: (skillId: string) =>
            skillId === SKILL(20)
              ? [{ action: "archive", author: { kind: "person" } }, { action: "create", author: { kind: "consolidation", consolidationId: CONSOLIDATION } }]
              : [{ action: "create", author: { kind: "person" } }],
          saveSkill: (draft: Record<string, unknown>) => {
            if (draft["slug"] === "save-refused") return { ok: false, problems: ["No.", "Never."] };
            if (draft["slug"] === "throws") throw new Error("disk full");
            return saved(aSkill(30, String(draft["slug"]), { createdBy: "agent" }));
          },
        },
      },
      {
        fn: "applySkillProposals",
        args: [
          {
            consolidationId: CONSOLIDATION,
            scope: { kind: "workspace", id: WORKSPACE },
            proposals: [
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "deploy", target: "deploy", name: "Deploy", description: "d", body: "# deploy\n\nDo the deploy thing, then check.\n", evidence: { entryIds: [MEMORY(1)], itemIds: [ITEM(2)] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "gone", target: "gone", name: "G", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "made-meanwhile", target: "made-meanwhile", name: "M", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "archived-since", target: "archived-since", name: "A", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "archived", target: "archived", name: "A", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "renamed", target: "renamed", name: "R", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "locked", target: "locked", name: "L", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "other-scope", target: "other-scope", name: "O", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
              { scope: { kind: "workspace", id: WORKSPACE }, kind: "improvement", slug: "global", target: "global", name: "G", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } },
            ],
            folded: [],
            shown: new Map([
              ["deploy", SKILL(1)],
              ["archived", SKILL(4)],
              ["renamed", SKILL(5)],
              ["locked", SKILL(6)],
              ["other-scope", SKILL(7)],
              ["global", SKILL(8)],
              ["archived-since", MISSING],
            ]),
            now: NOW,
          },
        ],
        answers: {
          getSkill: (skillId: string) =>
            ({
              [SKILL(1)]: aSkill(1, "deploy", { scope: { kind: "workspace", workspaceId: WORKSPACE }, files: [{ path: "a.md", content: "a" }] }),
              [SKILL(4)]: aSkill(4, "archived", { archivedAt: 3, scope: { kind: "workspace", workspaceId: WORKSPACE } }),
              [SKILL(5)]: aSkill(5, "renamed-since"),
              [SKILL(6)]: aSkill(6, "locked", { locked: true }),
              [SKILL(7)]: aSkill(7, "other-scope"),
              [SKILL(8)]: aSkill(8, "global", { scope: { kind: "global" } }),
            })[skillId],
          getSkillBySlug: (slug: string) =>
            slug === "made-meanwhile" ? aSkill(40, "made-meanwhile") : slug === "archived-since" ? aSkill(41, "archived-since", { archivedAt: 8, createdBy: "agent", scope: { kind: "workspace", workspaceId: WORKSPACE } }) : undefined,
          listSkillVersions: (skillId: string) =>
            skillId === SKILL(41)
              ? [{ action: "archive", author: { kind: "agent", agentId: AGENT } }, { action: "create", author: { kind: "consolidation", consolidationId: CONSOLIDATION } }]
              : [{ action: "create", author: { kind: "person" } }],
          saveSkill: (draft: Record<string, unknown>) => saved({ ...aSkill(0, String(draft["name"]), { body: String(draft["body"]) }), id: String(draft["id"]) }),
        },
      },
      {
        fn: "applySkillProposals",
        args: [{ consolidationId: CONSOLIDATION, scope: { kind: "project", id: PROJECT }, proposals: [{ scope: { kind: "project", id: PROJECT }, kind: "new", slug: "late", name: "L", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } }], folded: [], now: NOW }],
        answers: { getConsolidation: () => ({ id: CONSOLIDATION, status: "restored" }) },
      },
      {
        fn: "applySkillProposals",
        args: [{ consolidationId: CONSOLIDATION, scope: { kind: "project", id: PROJECT }, proposals: [{ scope: { kind: "project", id: PROJECT }, kind: "new", slug: "late", name: "L", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } }], folded: [], now: NOW }],
        answers: { sectionLockFor: (channel: string) => (channel === "skills:save" ? { section: "Skills", publishedBy: "Ada" } : null) },
      },
      {
        fn: "applySkillProposals",
        args: [{ consolidationId: CONSOLIDATION, scope: { kind: "project", id: PROJECT }, proposals: [{ scope: { kind: "project", id: PROJECT }, kind: "new", slug: "late", name: "L", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } }], folded: [], now: NOW }],
        answers: { sectionLockFor: (channel: string) => (channel === "agentAttachments:set" ? { section: "Agents", publishedBy: null } : null), getConsolidation: () => undefined },
      },
      {
        fn: "applySkillProposals",
        args: [{ consolidationId: CONSOLIDATION, scope: { kind: "workspace", id: MISSING }, proposals: [{ scope: { kind: "project", id: PROJECT }, kind: "new", slug: "late", name: "L", description: "d", body: "b", evidence: { entryIds: [], itemIds: [] } }], folded: [], now: NOW }],
      },
      { fn: "applySkillProposals", args: [{ consolidationId: CONSOLIDATION, scope: { kind: "project", id: PROJECT }, proposals: [], folded: [], now: NOW }] },
    ],
  },
  {
    what: "a quiet chat's reviews: settled, waiting and due",
    arrange: (r) => r.base(),
    calls: [
      {
        fn: "quietChatReview",
        args: [{ runs: [aRun(1, { threadId: "t1" }), aRun(2, { threadId: null })], reviewedThrough: RUN(1), now: NOW, idleMs: 1000 }],
        answers: { reviewFor: () => "full" },
      },
      {
        fn: "quietChatReview",
        args: [
          {
            runs: [
              aRun(1, { threadId: "t1", endedAt: NOW - 5000 }),
              aRun(2, { threadId: "t2", endedAt: NOW - 4000 }),
              aRun(3, { threadId: "t1", endedAt: NOW - 3000 }),
              aRun(4, { threadId: "t3", endedAt: NOW - 2000 }),
              aRun(5, { threadId: "t2", endedAt: NOW - 1500 }),
            ],
            reviewedThrough: null,
            skipped: new Set([RUN(4)]),
            now: NOW,
            idleMs: 1000,
          },
        ],
        answers: { reviewFor: (run: Run) => (run.id === RUN(1) ? "full" : run.id === RUN(2) ? null : "light") },
      },
      {
        fn: "quietChatReview",
        args: [{ runs: [aRun(1, { threadId: "t1", endedAt: NOW - 500 }), aRun(2, { threadId: "t1", endedAt: null, startedAt: null })], reviewedThrough: null, now: NOW, idleMs: 1000 }],
        answers: { reviewFor: () => "light" },
      },
      {
        fn: "quietChatReview",
        args: [{ runs: [aRun(1, { threadId: "t1", endedAt: NOW - 500 }), aRun(2, { threadId: null, status: "running", endedAt: null })], reviewedThrough: null, now: NOW, idleMs: 1000 }],
        answers: { reviewFor: () => "light" },
      },
      {
        fn: "quietChatReview",
        args: [{ runs: [aRun(1, { threadId: "t1", endedAt: null, startedAt: null })], reviewedThrough: null, now: 999, idleMs: 1000 }],
        answers: { reviewFor: () => "light" },
      },
      { fn: "quietChatReview", args: [{ runs: [], reviewedThrough: null, now: NOW, idleMs: 1000 }] },
    ],
  },
  {
    what: "when a scope is consolidated, backs off, and is stuck",
    arrange: (r) => r.base(),
    calls: [
      { fn: "consecutiveFailures", args: [consolidationState({ failuresSince: [failure(1, 900, "budget"), failure(2, 800, "error"), failure(3, 700, "changed"), failure(4, 600, null)] })] },
      { fn: "retryAt", args: [consolidationState()] },
      { fn: "retryAt", args: [consolidationState({ failuresSince: [failure(1, 900, "budget")] })] },
      { fn: "retryAt", args: [consolidationState({ failuresSince: [failure(1, 900, "paused")] })] },
      { fn: "retryAt", args: [consolidationState({ failuresSince: [failure(1, 900, "error")] })] },
      { fn: "retryAt", args: [consolidationState({ failuresSince: [failure(1, 900, "schema"), failure(2, 800, null)] })] },
      { fn: "retryAt", args: [consolidationState({ failuresSince: [failure(1, 900, "error"), failure(2, 800, "error"), failure(3, 700, "error"), failure(4, 600, "error")] })] },
      { fn: "stuckNoticeOwed", args: [consolidationState({ failuresSince: [failure(1, 900, "error"), failure(2, 800, "deferred"), failure(3, 700, "error")] })] },
      { fn: "stuckNoticeOwed", args: [consolidationState({ failuresSince: [failure(1, 900, "error"), failure(2, 800, "error"), failure(3, 700, "error")] })] },
      { fn: "stuckNoticeOwed", args: [consolidationState({ failuresSince: [failure(1, 900, "error"), failure(2, 800, "error", { stuckNoticed: true }), failure(3, 700, "error")] })] },
      { fn: "stuckNoticeBody", args: [{ scopeLabel: "the project Shop", tally: tally(), failures: 3, last: { reason: "schema", note: "it named an entry it was not given" }, retryAt: 1_750_086_400_000 }] },
      { fn: "stuckNoticeBody", args: [{ scopeLabel: "the workspace shop", tally: tally({ agentChars: 12, personChars: 0 }), failures: 4, last: { reason: null, note: null }, retryAt: null }] },
      { fn: "failedSinceSettled", args: [consolidationState()] },
      { fn: "failedSinceSettled", args: [consolidationState({ failuresSince: [failure(1, 900, "error")] })] },
      { fn: "failedSinceSettled", args: [consolidationState({ failuresSince: [failure(1, 900, "error")], settled: { at: 900 } })] },
      { fn: "failedSinceSettled", args: [consolidationState({ failuresSince: [failure(1, 800, "error")], settled: { at: 900 } })] },
      { fn: "consolidationDue", args: [{ tally: tally(), state: consolidationState({ running: true }), now: NOW }] },
      { fn: "consolidationDue", args: [{ tally: tally(), state: consolidationState({ failuresSince: [failure(1, NOW - 1000, "error")] }), now: NOW }] },
      { fn: "consolidationDue", args: [{ tally: tally({ agentEntries: 0 }), state: consolidationState(), now: NOW }] },
      {
        fn: "consolidationDue",
        args: [{ tally: tally(), state: consolidationState({ failuresSince: [failure(1, 100, "error", { trigger: "manual" })], settled: { at: 50 } }), now: NOW }],
      },
      {
        fn: "consolidationDue",
        args: [{ tally: tally(), state: consolidationState({ failuresSince: [failure(1, 100, "error")], settled: { at: 50 } }), now: NOW }],
        answers: { newEntries: () => 0 },
      },
      {
        fn: "consolidationDue",
        args: [{ tally: tally(), state: consolidationState({ failuresSince: [failure(1, 100, "error")], settled: { at: 50 } }), now: NOW }],
        answers: { newEntries: () => 2 },
      },
      {
        fn: "consolidationDue",
        args: [{ tally: tally(), state: consolidationState({ failuresSince: [failure(1, 100, "error", { trigger: "cap" })], settled: { at: 50 }, lastConsolidatedAt: NOW - 1000 }), now: NOW }],
      },
      { fn: "consolidationDue", args: [{ tally: tally({ oldestAgentAt: null }), state: consolidationState(), now: NOW }] },
      { fn: "consolidationDue", args: [{ tally: tally(), state: consolidationState({ lastConsolidatedAt: NOW - 24 * 60 * 60 * 1000 }), now: NOW }] },
      { fn: "consolidationDue", args: [{ tally: tally(), state: consolidationState(), now: NOW }], answers: { runsDeliveredSince: () => 4 } },
      { fn: "consolidationDue", args: [{ tally: tally(), state: consolidationState(), now: NOW }], answers: { runsDeliveredSince: () => 5, newEntries: () => 0 } },
      { fn: "consolidationDue", args: [{ tally: tally(), state: consolidationState({ lastConsolidatedAt: 0 }), now: NOW }], answers: { runsDeliveredSince: () => 9, newEntries: () => 1 } },
      { fn: "containerDoneDue", args: [{ tally: tally(), state: consolidationState(), finishedAt: null, restoredAt: null, now: NOW }] },
      { fn: "containerDoneDue", args: [{ tally: tally({ agentEntries: 0 }), state: consolidationState(), finishedAt: 5, restoredAt: null, now: NOW }] },
      { fn: "containerDoneDue", args: [{ tally: tally(), state: consolidationState({ running: true }), finishedAt: 5, restoredAt: null, now: NOW }] },
      { fn: "containerDoneDue", args: [{ tally: tally(), state: consolidationState(), finishedAt: 5, restoredAt: 5, now: NOW }] },
      { fn: "containerDoneDue", args: [{ tally: tally(), state: consolidationState(), finishedAt: 6, restoredAt: 5, now: NOW }] },
      { fn: "containerDoneDue", args: [{ tally: tally(), state: consolidationState({ failuresSince: [failure(1, NOW - 10, "error")] }), finishedAt: 6, restoredAt: null, now: NOW }] },
      { fn: "containerDoneDue", args: [{ tally: tally(), state: consolidationState({ failuresSince: [failure(1, NOW - 60 * 60 * 1000, "error")] }), finishedAt: 6, restoredAt: null, now: NOW }] },
    ],
  },
];

// ── The recording ───────────────────────────────────────────────────

/** A case's shared values: the learning review's state its calls change. */
interface Held {
  state: ReviewSkillState | undefined;
}

type Fn = (db: Db, held: Held, args: unknown[], answers: Record<string, Answer>) => unknown;

const reviewState = (held: Held): ReviewSkillState => {
  if (held.state === undefined) throw new Error("no review state");
  return held.state;
};

/** Every function the memory port holds, called as the recording calls it. */
const FUNCTIONS: Record<string, Fn> = {
  containerScopeOf: (db, _held, [item]) => containerScopeOf(db, item as Item),
  containerWorkFinishedAt: (db, _held, [containerId]) => containerWorkFinishedAt(db, containerId as string),
  containerOfScope: (db, _held, [containerId]) => containerOfScope(db, containerId as string),
  memoryScopesFor: (db, _held, [item, options]) => memoryScopesFor(db, item as Item, options as { worksInWorkspace: boolean }),
  memoryReadScopes: (_db, _held, [scopes]) => memoryReadScopes(scopes as Parameters<typeof memoryReadScopes>[0]),
  memoryTaskFor: (db, _held, [item, agent, action, conversation]) => memoryTaskFor(db, item as Item, agent as Agent, action as string, conversation as boolean),
  deliverMemory: (db, _held, [input], answers) => {
    const asked = askedOf("sideCall", (request: unknown) => {
      const answer = answers["sideCall"];
      if (answer === undefined) throw new Error("no side call answer");
      return (answer as (request: unknown) => unknown)(request);
    });
    // Asked as the selection asks it, at once; answered a turn later, as a side call is.
    const sideCall = (request: Record<string, unknown>): Promise<unknown> => {
      try {
        const answer = asked({ ...request, schema: request["schema"] === MemorySelectionSchema ? "MemorySelectionSchema" : "another schema" });
        return Promise.resolve().then(() => answer);
      } catch (error) {
        return Promise.reject(error instanceof Error ? error : new Error(String(error)));
      }
    };
    return deliverMemory({
      ...(input as Omit<Parameters<typeof deliverMemory>[0], "db" | "sideCall">),
      db,
      sideCall: sideCall as unknown as Parameters<typeof deliverMemory>[0]["sideCall"],
    });
  },
  runProduce: (db, _held, [run]) => runProduce(db, run as Run),
  proseWords: (_db, _held, [run, produce]) => proseWords(run as Run, produce as Parameters<typeof proseWords>[1]),
  extractionSkip: (_db, _held, [run, item, produce, scopes]) => extractionSkip(run as Run, item as Item, produce as Parameters<typeof extractionSkip>[2], scopes as Parameters<typeof extractionSkip>[3]),
  extractionEvent: (_db, _held, [outcome]) => extractionEvent(outcome as Parameters<typeof extractionEvent>[0]),
  extractionItem: (_db, _held, args) => extractionItem(args[0] as Item, ...(args.length > 1 ? [args[1] as Parameters<typeof extractionItem>[1]] : [])),
  reportedResult: (_db, _held, [run]) => reportedResult(run as Run),
  extractionInput: (_db, _held, [input]) => extractionInput(input as Parameters<typeof extractionInput>[0]),
  applyMemoryWrite: (db, _held, args) =>
    applyMemoryWrite(db, args[0] as Parameters<typeof applyMemoryWrite>[1], args[1] as Parameters<typeof applyMemoryWrite>[2], ...(args.length > 2 ? [args[2] as string] : [])),
  reviewSkillState: (_db, held, [input]) => {
    held.state = reviewSkillState(input as Parameters<typeof reviewSkillState>[0]);
    return held.state;
  },
  reviewableSkills: (db, held) => reviewableSkills(db, reviewState(held)),
  answerReviewSkillTool: (db, held, args) =>
    answerReviewSkillTool(db, reviewState(held), args[0] as SkillWriteTool, args[1], ...((args.length > 2 ? args.slice(2) : []) as [number?, number?])),
  commitHeldSkillWrites: (db, held, [now]) => commitHeldSkillWrites(db, reviewState(held), now as number),
  skillScopeOf: (_db, _held, [scope]) => skillScopeOf(scope as Parameters<typeof skillScopeOf>[0]),
  coveringEntries: (_db, _held, [evidence, folded]) => coveringEntries(evidence as string[], folded as string[]),
  evidenceAgents: (db, _held, [entryIds]) => evidenceAgents(db, entryIds as string[]),
  discardedSkillProposals: (db, _held, [scope]) => discardedSkillProposals(db, scope as Parameters<typeof discardedSkillProposals>[1]),
  applySkillProposals: (db, _held, [input]) => applySkillProposals({ ...(input as Omit<Parameters<typeof applySkillProposals>[0], "db">), db }),
  quietChatReview: (_db, _held, [input], answers) =>
    quietChatReview({
      ...(input as Omit<Parameters<typeof quietChatReview>[0], "reviewFor">),
      reviewFor: askedOf("reviewFor", (run: Run) => (answers["reviewFor"] as (run: Run) => ReturnType<Parameters<typeof quietChatReview>[0]["reviewFor"]>)(run)),
    }),
  consecutiveFailures: (_db, _held, [state]) => consecutiveFailures(state as Parameters<typeof consecutiveFailures>[0]),
  retryAt: (_db, _held, [state]) => retryAt(state as Parameters<typeof retryAt>[0]),
  stuckNoticeOwed: (_db, _held, [state]) => stuckNoticeOwed(state as Parameters<typeof stuckNoticeOwed>[0]),
  stuckNoticeBody: (_db, _held, [input]) => stuckNoticeBody(input as Parameters<typeof stuckNoticeBody>[0]),
  failedSinceSettled: (_db, _held, [state]) => failedSinceSettled(state as Parameters<typeof failedSinceSettled>[0]),
  consolidationDue: (_db, _held, [input], answers) =>
    consolidationDue({
      ...(input as Omit<Parameters<typeof consolidationDue>[0], "runsDeliveredSince" | "newEntries">),
      runsDeliveredSince: askedOf("runsDeliveredSince", (since: number) => (answers["runsDeliveredSince"] as ((since: number) => number) | undefined)?.(since) ?? 6),
      newEntries: askedOf("newEntries", () => (answers["newEntries"] as (() => number) | undefined)?.() ?? 3),
    }),
  containerDoneDue: (_db, _held, [input]) => containerDoneDue(input as Parameters<typeof containerDoneDue>[0]),
};

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  asked: Asked[];
  pushes: unknown[];
  /** The learning review's state after the call, where the case has one. */
  state?: unknown;
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange(rows(db));
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);
  const pushes: unknown[] = [];
  const stops = [onPush("config:changed", (payload) => (inUnported() ? undefined : pushes.push({ channel: "config:changed", payload }))), recordTransactions(db)];
  const held: Held = { state: undefined };
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = FUNCTIONS[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      const answers = { ...recordedCase.answers, ...call.answers };
      pushes.length = 0;
      const recorded: Recorded = { fn: call.fn, args: json(args) as unknown[], now, asked: [], pushes: [] };
      beginRecording(db, answers);
      try {
        const returned = await fn(db, held, structuredClone(args), answers);
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      } finally {
        recorded.asked = endRecording();
      }
      recorded.pushes = [...pushes];
      if (held.state !== undefined) recorded.state = json(held.state);
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    for (const stop of stops) stop();
  }
  const steady = steadied(calls, tables, {});
  return { what: recordedCase.what, tables, calls: steady.calls };
}

it("records what each of memory's synchronous functions does, as apps/shell's core/memory must", async () => {
  const cases = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  // Every function the port holds is called by some case, and nothing else is.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual(Object.keys(FUNCTIONS).sort());
  holdTo("ported-memory.json", { functions: Object.keys(FUNCTIONS), tables: TABLES, cases });
});
