import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { PublishedModuleSchema, PublishedSectionSchema, RecordAgentSchema, SectionDocumentSchema, SkillCopySchema } from "@eo/core";
import type { Db, DbHandle } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { attachArrivedTools, getAgentAttachments } from "../db/repos/agentAttachmentsRepo.js";
import { recordStampOf } from "../db/repos/agentsRepo.js";
import { upsertReplicaProjectAgent } from "../db/repos/projectMoveRepo.js";
import { publishSection } from "../db/repos/publishedSectionsRepo.js";
import { rememberLatest, settled } from "../db/repos/recordPendingRepo.js";
import { applySectionDocument } from "../managed/configuration.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { holdTo } from "../testing/portedRecorder.js";
import { json, steadied } from "../testing/unportedRecorder.js";

/**
 * W7d S12c (rust/W7D.md): what a pull carrying a published section or a record-held project's
 * own agents writes into a replica — `managed/configuration.ts`'s `applySectionDocument` (the
 * agents, the packs section's skills and the pipelines section's modules), `publishSection`,
 * `upsertReplicaProjectAgent`, `attachArrivedTools` and `getAgentAttachments` — ported in
 * rust/eo-core/src/core/record (`configuration.rs`, `replica_catalogues.rs`) and answered there by
 * `answers::RecordAnswers` when the drain asks them by name.
 *
 * Each case is a pull as the drain applies it (record/drain.ts): the rows a replica holds, then
 * the calls the drain makes for what the page carried, in its order — the publication written
 * and applied, then each agent it wrote checked for a newer copy and given the tools that have
 * arrived, the rest held — with the clock stopped. The documents and agents are parsed by the
 * contract's schemas, as a pull's are. Then every row of every table.
 * `tests/ported/section_document.rs` replays it through `RecordAnswers`.
 *
 * Invariant 11 is what most of it is about: an arriving agent's tool surface replaces the one
 * here rather than adding to it, what has not arrived is counted and attached only when it does,
 * and a project's own agent is never a system agent.
 */

const NOW = 1_790_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PERSON = id(0xa0);
const PROJECT = id(0x91);
const ABSENT_PROJECT = id(0x93);
const WORKSPACE = id(0x95);

const SERVER_ZETA = id(0xa1);
const SERVER_ALPHA = id(0xa2);
const SERVER_LATE = id(0xaf);

const SKILL_REVIEW = id(0xb1);
const SKILL_PLAN = id(0xb2);
const SKILL_LATE = id(0xbf);

// This machine's own agents.
const LOCAL_IMPLEMENTER = id(0xe1);
const LOCAL_REVIEWER = id(0xe2);
const LOCAL_OFF = id(0xe3);
const LOCAL_SCOPED = id(0xe4);
const LOCAL_ARCHIVED = id(0xe5);
const LOCAL_TESTER = id(0xe6);

// The organisation's.
const ORG_IMPLEMENTER = id(0xc1);
const ORG_SHARED = id(0xc2);
const ORG_ARCHIVED = id(0xc3);
const ORG_GONE = id(0xc4);
const ORG_NEWER_HERE = id(0xc5);

// A record-held project's own.
const PROJECT_KEPT = id(0xf1);
const PROJECT_STALE = id(0xf2);
const PROJECT_NEW = id(0xf3);
const PROJECT_SYSTEM = id(0xf4);
const PROJECT_ELSEWHERE = id(0xf5);

/** Every table a ported function reads or writes. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "workspaces",
  "agents",
  "mcp_servers",
  "cli_tools",
  "skills",
  "skill_versions",
  "held_skill_copies",
  "agent_mcp_servers",
  "agent_skills",
  "agent_cli_tools",
  "modules",
  "module_tests",
  "module_versions",
  "pipelines",
  "pipeline_steps",
  "pipeline_versions",
  "published_sections",
  "record_pending",
];

/** A row, written raw: an object or array column as its JSON, a boolean as 0 or 1. */
type Put = (table: string, row: Record<string, unknown>) => void;

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
}

interface Case {
  what: string;
  arrange: (put: Put) => void;
  calls: Call[];
}

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
}

const agent = (agentId: string, role: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: agentId,
  name: `Agent ${agentId.slice(-2)}`,
  role,
  provider: "claude",
  model: "local-model",
  instructions: "Local instructions.",
  config: "{}",
  updated_at: 1,
  ...fields,
});

const server = (serverId: string, name: string): Record<string, unknown> => ({ id: serverId, name, transport: "stdio", command: "srv", created_at: 1, updated_at: 1 });

const skillRow = (skillId: string, slug: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: skillId,
  slug,
  name: `Skill ${slug}`,
  description: "Does a thing.",
  body: "Local body.",
  files: "[]",
  created_at: 1,
  updated_at: 1,
  ...fields,
});

/** A skill as a publication carries it: `SkillCopySchema`'s. */
const skillCopy = (skillId: string, slug: string, fields: Record<string, unknown> = {}): unknown =>
  SkillCopySchema.parse({
    id: skillId,
    slug,
    name: `Skill ${slug}`,
    description: "Does a thing.",
    body: "The organisation's body.",
    files: [],
    disableModelInvocation: false,
    enabled: true,
    createdAt: 10,
    updatedAt: 400,
    archivedAt: null,
    ...fields,
  });

/** An agent as the publication carries it: `PublishedAgentSchema`'s. */
const published = (agentId: string, role: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: agentId,
  name: `Org ${agentId.slice(-2)}`,
  role,
  instructions: "The organisation's instructions.",
  config: { allowedTools: ["Read"], effort: "low" },
  recommendedProvider: "codex",
  recommendedModel: "recommended",
  revision: 4,
  ...fields,
});

/** A section's document as the pull carries it: `SectionDocumentSchema`'s. */
const doc = (fields: Record<string, unknown>): unknown => SectionDocumentSchema.parse(fields);

/** A publication as the pull carries it: `PublishedSectionSchema`'s. */
const publication = (section: string, document: unknown, fields: Record<string, unknown> = {}): unknown =>
  PublishedSectionSchema.parse({ section, publishedAt: NOW - 100, publishedBy: PERSON, publishedByName: "Ada", document, ...fields });

/** A record-held project's own agent as the sync carries it: `RecordAgentSchema`'s. */
const projectAgent = (agentId: string, role: string, fields: Record<string, unknown> = {}): unknown =>
  RecordAgentSchema.parse({ ...published(agentId, role), projectId: PROJECT, updatedAt: 50, ...fields });

/** What the drain does after a publication or a project's agent is written: its tools, attached or held. */
function tools(agentId: string, servers: string[], skills: string[], missing: { servers: string[]; skills: string[] } | null, stamp: number): Call[] {
  const attach: Call = { fn: "attachArrivedTools", args: [agentId, servers, skills] };
  if (missing === null) return [attach, { fn: "settled", args: [[`agentTools:${agentId}`]] }];
  return [
    attach,
    { fn: "getAgentAttachments", args: [agentId] },
    {
      fn: "rememberLatest",
      args: ["agentTools", agentId, { agentId, mcpServerIds: missing.servers, skillIds: missing.skills, stamp }, "the servers and skills it is attached to", NOW],
    },
  ];
}

function catalogues(put: Put): void {
  put("people", { id: PERSON, name: "Ada", created_at: 1 });
  put("projects", { id: PROJECT, name: "Scenarios", key_prefix: "SC", created_at: 1, updated_at: 1, managed_at: 5 });
  put("workspaces", { id: WORKSPACE, project_id: PROJECT, kind: "folder", config: "{}", created_at: 1, updated_at: 1 });
  put("mcp_servers", server(SERVER_ZETA, "zeta"));
  put("mcp_servers", server(SERVER_ALPHA, "alpha"));
  put("skills", skillRow(SKILL_REVIEW, "zz-review"));
  put("skills", skillRow(SKILL_PLAN, "aa-plan"));
  put("cli_tools", { id: id(0x71), name: "jq", command: "jq", created_at: 1, updated_at: 1 });
}

const AGENTS_DOCUMENT = doc({
  agents: [
    published(ORG_IMPLEMENTER, "implementer", { mcpServerIds: [SERVER_ZETA, SERVER_LATE, SERVER_ALPHA], skillIds: [SKILL_REVIEW, SKILL_LATE, SKILL_PLAN] }),
    published(ORG_SHARED, "reviewer", { mcpServerIds: [SERVER_ALPHA], skillIds: [], revision: 3, recommendedProvider: null, recommendedModel: null }),
    published(ORG_ARCHIVED, "tester", { archivedAt: 77, enabled: false, revision: 1 }),
    published(ORG_GONE, "planner", { deletedAt: 88, archivedAt: null, revision: 6, mcpServerIds: [SERVER_ZETA] }),
    published(ORG_NEWER_HERE, "implementer", { revision: 5, instructions: "Older than the copy here." }),
  ],
});

const CASES: Case[] = [
  {
    what: "a pull carrying the agents section: the organisation's agents written, their surfaces replaced, a newer copy kept, the locals for a staffed role stood down",
    arrange: (put) => {
      catalogues(put);
      put("agents", agent(LOCAL_IMPLEMENTER, "implementer"));
      put("agents", agent(LOCAL_REVIEWER, "reviewer"));
      put("agents", agent(LOCAL_OFF, "implementer", { enabled: 0 }));
      put("agents", agent(LOCAL_SCOPED, "implementer", { project_id: PROJECT }));
      put("agents", agent(LOCAL_ARCHIVED, "implementer", { archived_at: 3 }));
      put("agents", agent(LOCAL_TESTER, "tester"));
      // The organisation's reviewer, here already: its backend and model are this machine's, and
      // what was attached to it here goes.
      put("agents", agent(ORG_SHARED, "reviewer", { provider: "codex", model: "mine", record_stamp: 2, revision: 2 }));
      put("agent_mcp_servers", { agent_id: ORG_SHARED, server_id: SERVER_ZETA, created_at: 1 });
      put("agent_skills", { agent_id: ORG_SHARED, skill_id: SKILL_PLAN, created_at: 1 });
      put("agents", agent(ORG_GONE, "planner", { record_stamp: 5, revision: 5 }));
      put("agent_skills", { agent_id: ORG_GONE, skill_id: SKILL_REVIEW, created_at: 1 });
      put("agent_cli_tools", { agent_id: ORG_GONE, cli_tool_id: id(0x71), created_at: 1 });
      put("agents", agent(ORG_NEWER_HERE, "implementer", { project_id: PROJECT, record_stamp: 9, revision: 9, instructions: "Newer, from the project's list." }));
      put("agent_skills", { agent_id: LOCAL_IMPLEMENTER, skill_id: SKILL_REVIEW, created_at: 1 });
    },
    calls: [
      { fn: "publishSection", args: [publication("agents", AGENTS_DOCUMENT)] },
      { fn: "applySectionDocument", args: [AGENTS_DOCUMENT] },
      { fn: "recordStampOf", args: [ORG_IMPLEMENTER] },
      ...tools(ORG_IMPLEMENTER, [SERVER_ZETA, SERVER_LATE, SERVER_ALPHA], [SKILL_REVIEW, SKILL_LATE, SKILL_PLAN], { servers: [SERVER_LATE], skills: [SKILL_LATE] }, 4),
      { fn: "recordStampOf", args: [ORG_SHARED] },
      ...tools(ORG_SHARED, [SERVER_ALPHA], [], null, 3),
      { fn: "recordStampOf", args: [ORG_ARCHIVED] },
      ...tools(ORG_ARCHIVED, [], [], null, 1),
      { fn: "recordStampOf", args: [ORG_NEWER_HERE] },
      { fn: "getAgentAttachments", args: [ORG_GONE] },
      { fn: "getAgentAttachments", args: [LOCAL_IMPLEMENTER] },
      { fn: "getAgentAttachments", args: [ORG_IMPLEMENTER] },
      // The same publication again, a minute later: the same rows, and nobody left to stand down.
      { fn: "publishSection", args: [publication("agents", AGENTS_DOCUMENT, { publishedAt: NOW - 50 })], now: NOW + 60_000 },
      { fn: "applySectionDocument", args: [AGENTS_DOCUMENT], now: NOW + 60_000 },
      // A rollback to an older publication: the copies here are newer, and are kept.
      {
        fn: "applySectionDocument",
        args: [doc({ agents: [published(ORG_IMPLEMENTER, "implementer", { revision: 2, instructions: "Rolled back." }), published(ORG_SHARED, "reviewer", { revision: 3, enabled: false })] })],
        now: NOW + 120_000,
      },
      { fn: "getAgentAttachments", args: [ORG_SHARED] },
    ],
  },
  {
    what: "a pull carrying the packs section: skills written by the record's ids, a local slug standing aside, a person's lock refusing and holding, versions carried",
    arrange: (put) => {
      catalogues(put);
      put("skills", skillRow(id(0xb5), "deploy"));
      put("skills", skillRow(id(0xb6), "triage", { locked: 1 }));
      put("skills", skillRow(id(0xb7), "locked-here", { locked: 1 }));
      put("held_skill_copies", { skill_id: id(0xb7), copy: JSON.stringify(skillCopy(id(0xb7), "locked-here", { updatedAt: 500 })), project_id: null, problem: "Held.", held_at: 5 });
      put("skills", skillRow(id(0xb8), "locked-same", { locked: 1, body: "The organisation's body.", created_at: 10, updated_at: 400 }));
      put("held_skill_copies", { skill_id: id(0xb8), copy: JSON.stringify(skillCopy(id(0xb8), "locked-same", { updatedAt: 300 })), project_id: null, problem: "Held.", held_at: 5 });
      put("skills", skillRow(id(0xb9), "updated", { scope: "workspace", scope_id: WORKSPACE, project_id: PROJECT }));
      put("skills", skillRow(id(0xbd), "moved-ws", { scope: "workspace", scope_id: id(0x96), project_id: PROJECT }));
      put("skill_versions", { id: id(0x2001), skill_id: id(0xb9), action: "create", description: "Does a thing.", body: "Local body.", files: "[]", author_kind: "person", created_at: 1 });
    },
    calls: (() => {
      const packs = doc({
        skills: [
          skillCopy(id(0xba), "deploy", {
            files: [{ path: "notes/a.md", content: "A" }],
            scope: { kind: "workspace", workspaceId: WORKSPACE },
            versions: [
              { id: id(0x2101), skillId: id(0xba), action: "create", description: "Does a thing.", body: "v1", files: [], author: { kind: "run", runId: id(0x41) }, restoredFrom: null, report: { kind: "unused", runsWithoutLoad: 30 }, createdAt: 8 },
              { id: id(0x2102), skillId: id(0xff), action: "edit", description: "Not its own.", body: "x", files: [], author: { kind: "person" }, restoredFrom: null, report: null, createdAt: 9 },
            ],
          }),
          skillCopy(id(0xbb), "triage"),
          skillCopy(id(0xb7), "locked-here", { body: "A newer body." }),
          skillCopy(id(0xb8), "locked-same", { locked: true }),
          skillCopy(id(0xb9), "updated", { scope: { kind: "workspace", workspaceId: WORKSPACE }, createdBy: "agent" }),
          skillCopy(id(0xbd), "moved-ws", { scope: { kind: "workspace", workspaceId: id(0x96) } }),
          skillCopy(id(0xbc), "for-the-project", { scope: { kind: "project", projectId: PROJECT }, archivedAt: 70, enabled: false }),
          skillCopy(id(0xbe), "nowhere", { scope: { kind: "workspace", workspaceId: id(0x97) } }),
        ],
      });
      return [
        { fn: "publishSection", args: [publication("packs", packs)] },
        { fn: "applySectionDocument", args: [packs] },
        // Applied again: nothing a person reads changed, so no version is filed; the locks refuse
        // again, and the held copies stay as they are.
        { fn: "publishSection", args: [publication("packs", packs, { publishedAt: NOW - 20, publishedBy: null, publishedByName: null })], now: NOW + 1_000 },
        { fn: "applySectionDocument", args: [packs], now: NOW + 1_000 },
        // A newer copy of the skill locked here, held over the older one held.
        { fn: "applySectionDocument", args: [doc({ skills: [skillCopy(id(0xb7), "locked-here", { body: "Newest.", updatedAt: 900 })] })], now: NOW + 2_000 },
      ];
    })(),
  },
  {
    what: "a pull carrying the pipelines section's modules: code, cases and history the organisation's, a version filed and pruned around its pins",
    arrange: (put) => {
      catalogues(put);
      put("app_settings", { key: "modules.versionsToKeep", value: JSON.stringify({ count: 2 }), updated_at: 1 });
      const manifest = { name: "Lint", description: "Lints.", inputs: {}, results: ["done"] };
      const module = (moduleId: string, slug: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
        id: moduleId,
        slug,
        name: `Module ${slug}`,
        description: "Runs.",
        code: "export default 1",
        manifest: JSON.stringify(manifest),
        source: "user",
        created_at: 1,
        updated_at: 1,
        ...fields,
      });
      const version = (moduleId: string, number: number, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
        id: id(0x3000 + parseInt(moduleId.slice(-2), 16) * 16 + number),
        module_id: moduleId,
        number,
        name: "Module",
        description: "Runs.",
        code: `export default ${number}`,
        manifest: JSON.stringify(manifest),
        tests: "[]",
        created_at: number,
        ...fields,
      });
      put("modules", module(id(0xd5), "lint"));
      put("modules", module(id(0xd2), "same", { code: "export default 2" }));
      put("module_versions", version(id(0xd2), 1));
      put("module_versions", version(id(0xd2), 2));
      put("modules", module(id(0xd3), "changed", { code: "export default 3" }));
      put("module_versions", version(id(0xd3), 1));
      put("module_versions", version(id(0xd3), 2));
      put("module_versions", version(id(0xd3), 3));
      put("module_tests", { id: id(0x4001), module_id: id(0xd3), description: "One", source: "s1", created_at: 1, updated_at: 1 });
      put("module_tests", { id: id(0x4002), module_id: id(0xd3), description: "Two", source: "s2", created_at: 2, updated_at: 2 });
      put("modules", module(id(0xd4), "history"));
      put("module_versions", version(id(0xd4), 1, { code: "export default 1" }));
      put("pipelines", { id: id(0x51), project_id: PROJECT, name: "Delivery", position: 1, created_at: 1, updated_at: 1 });
      put("pipeline_steps", { id: id(0x61), pipeline_id: id(0x51), position: 0, name: "Lint", type: "module", entry_action: id(0xd3), module_version: 1 });
    },
    calls: (() => {
      const manifest = { name: "Lint", description: "Lints.", inputs: {}, results: ["done"] };
      const module = (moduleId: string, slug: string, fields: Record<string, unknown> = {}): unknown =>
        PublishedModuleSchema.parse({
          id: moduleId,
          slug,
          name: `Org ${slug}`,
          description: "Runs.",
          code: "export default 1",
          manifest,
          originalScript: null,
          source: "architect",
          approvedAt: null,
          createdAt: 1,
          updatedAt: 600,
          archivedAt: null,
          ...fields,
        });
      const modules = doc({
        modules: [
          module(id(0xd1), "lint", { tests: [{ id: id(0x4011), description: "Lints", source: "t", createdAt: 3, updatedAt: 3 }] }),
          module(id(0xd2), "same", { code: "export default 2", approvedAt: 650 }),
          module(id(0xd3), "changed", {
            code: "export default 4",
            approvedAt: 640,
            tests: [
              { id: id(0x4002), description: "Two, again", source: "s2b", createdAt: 2, updatedAt: 9 },
              { id: id(0x4003), description: "Three", source: "s3", createdAt: 4, updatedAt: 4 },
            ],
          }),
          module(id(0xd4), "history", {
            code: "export default 7",
            versions: [
              { id: id(0x4101), number: 6, name: "Org history", description: "Runs.", code: "export default 6", manifest, tests: [], approvedAt: 5, createdAt: 6 },
              { id: id(0x4102), number: 7, name: "Org history", description: "Runs.", code: "export default 7", manifest, tests: [{ id: id(0x4103), description: "T", source: "t", createdAt: 7, updatedAt: 7 }], approvedAt: null, createdAt: 7 },
            ],
          }),
        ],
      });
      return [
        { fn: "publishSection", args: [publication("pipelines", modules, { subjectId: id(0x51), versionId: id(0x52), versionNumber: 3 })] },
        { fn: "applySectionDocument", args: [modules] },
        // Applied again: the code is the current version's, so nothing more is filed.
        { fn: "applySectionDocument", args: [modules], now: NOW + 5_000 },
      ];
    })(),
  },
  {
    what: "a pull carrying a record-held project's own agents: refused, stale, waiting and kept, then written once the agents section is published, its late tools attached when they arrive",
    arrange: (put) => {
      catalogues(put);
      put("agents", agent(PROJECT_KEPT, "implementer", { project_id: PROJECT }));
      put("agent_skills", { agent_id: PROJECT_KEPT, skill_id: SKILL_PLAN, created_at: 1 });
      put("agents", agent(PROJECT_STALE, "reviewer", { project_id: PROJECT, record_stamp: 7, revision: 7 }));
      put("agents", agent(LOCAL_IMPLEMENTER, "implementer"));
    },
    calls: [
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_SYSTEM, "system")] },
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_STALE, "reviewer", { revision: 5 })] },
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_ELSEWHERE, "reviewer", { projectId: ABSENT_PROJECT })] },
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_KEPT, "implementer", { revision: 2 })] },
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_NEW, "planner", { mcpServerIds: [SERVER_ZETA, SERVER_LATE], skillIds: [SKILL_REVIEW] })] },
      { fn: "settled", args: [[`agent:${PROJECT_NEW}`]] },
      ...tools(PROJECT_NEW, [SERVER_ZETA, SERVER_LATE], [SKILL_REVIEW], { servers: [SERVER_LATE], skills: [] }, 4),
      // The agents section published with none of its own: the record's agent is the agent now.
      { fn: "publishSection", args: [publication("agents", doc({}))], now: NOW + 1_000 },
      { fn: "applySectionDocument", args: [doc({})], now: NOW + 1_000 },
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_KEPT, "implementer", { revision: 3, enabled: false, skillIds: [SKILL_REVIEW] })], now: NOW + 2_000 },
      ...tools(PROJECT_KEPT, [], [SKILL_REVIEW], null, 3),
      { fn: "getAgentAttachments", args: [PROJECT_KEPT] },
      // The skill it waits for arrives with the packs section, on a later page; the server, which
      // policy brings, has still not arrived.
      { fn: "publishSection", args: [publication("packs", doc({ skills: [skillCopy(SKILL_LATE, "late")] }), { publishedAt: NOW - 10 })], now: NOW + 3_000 },
      { fn: "applySectionDocument", args: [doc({ skills: [skillCopy(SKILL_LATE, "late")] })], now: NOW + 3_000 },
      { fn: "recordStampOf", args: [PROJECT_NEW], now: NOW + 3_000 },
      { fn: "getAgentAttachments", args: [PROJECT_NEW], now: NOW + 3_000 },
      { fn: "attachArrivedTools", args: [PROJECT_NEW, [SERVER_LATE], [SKILL_LATE]], now: NOW + 3_000 },
      { fn: "attachArrivedTools", args: [PROJECT_NEW, [SERVER_ZETA], [SKILL_REVIEW]], now: NOW + 3_000 },
      { fn: "getAgentAttachments", args: [PROJECT_NEW], now: NOW + 3_000 },
      // Deleted on the record: a tombstone here too, its surface gone.
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_NEW, "planner", { revision: 6, deletedAt: 90, skillIds: [SKILL_REVIEW] })], now: NOW + 4_000 },
      { fn: "getAgentAttachments", args: [PROJECT_NEW], now: NOW + 4_000 },
      // The same revision again writes (a tie is the same version of the agent).
      { fn: "upsertReplicaProjectAgent", args: [projectAgent(PROJECT_STALE, "reviewer", { revision: 7, instructions: "Re-offered on publish." })], now: NOW + 5_000 },
      { fn: "getAgentAttachments", args: [id(0xfff)] },
    ],
  },
  {
    what: "publications that carry nothing to write, and a stored document one build cannot read",
    arrange: (put) => {
      catalogues(put);
      put("agents", agent(LOCAL_IMPLEMENTER, "implementer"));
    },
    calls: [
      { fn: "applySectionDocument", args: [null] },
      { fn: "publishSection", args: [publication("connectors", null)] },
      { fn: "applySectionDocument", args: [doc({})] },
      { fn: "publishSection", args: [{ section: "policy", publishedAt: NOW - 5 }] },
      { fn: "publishSection", args: [{ section: "packs", publishedAt: NOW - 4, document: { agents: [{ id: ORG_IMPLEMENTER, role: "implementer" }] } }] },
      { fn: "publishSection", args: [{ section: "agents", subjectId: "", publishedAt: NOW - 3, document: { agents: [{ id: ORG_IMPLEMENTER, name: "Org", role: "implementer", instructions: "Do." }], extra: true } }] },
    ],
  },
];

/** The functions, by name, over the database (the drain's own companions included). */
function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  return {
    publishSection: (input: never) => publishSection(db, input),
    applySectionDocument: (document: never) => applySectionDocument(db, document),
    upsertReplicaProjectAgent: (agentRow: never) => upsertReplicaProjectAgent(db, agentRow),
    attachArrivedTools: (agentId: string, servers: string[], skills: string[]) => attachArrivedTools(db, agentId, servers, skills),
    getAgentAttachments: (agentId: string) => getAgentAttachments(db, agentId),
    recordStampOf: (agentId: string) => recordStampOf(db, agentId),
    settled: (ids: string[]) => settled(db, ids),
    rememberLatest: (kind: never, key: string, payload: unknown, waitingFor: string, now: number) => rememberLatest(db, kind, key, payload, waitingFor, now),
  };
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "log").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

/** Every row of each table, raw, in rowid order. */
function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

function record(db: Db, recordedCase: Case): unknown {
  db.run(sql`PRAGMA foreign_keys = OFF`);
  for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
  recordedCase.arrange((table, row) => {
    const columns = Object.keys(row);
    const values = Object.values(row).map((value) =>
      typeof value === "boolean" ? (value ? 1 : 0) : typeof value === "object" && value !== null ? JSON.stringify(value) : (value as string | number | null),
    );
    db.run(
      sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
        columns.map((column) => sql.identifier(column)),
        sql`, `,
      )}) VALUES (${sql.join(
        values.map((value) => sql`${value}`),
        sql`, `,
      )})`,
    );
  });
  db.run(sql`PRAGMA foreign_keys = ON`);
  const tables = snapshot(db);

  // A replica of a record it is linked to, as a device signed in is.
  const stop = markReplica(db, () => true);
  const table = functions(db);
  const calls: Recorded[] = [];
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
  try {
    for (const call of recordedCase.calls) {
      const now = call.now ?? NOW;
      vi.setSystemTime(now);
      const args = call.args ?? [];
      const fn = table[call.fn];
      if (fn === undefined) throw new Error(`no function ${call.fn}`);
      const recorded: Recorded = { fn: call.fn, args: json(args) as unknown[], now };
      try {
        const returned = (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    stop();
  }
  const steady = steadied(JSON.parse(JSON.stringify(calls)) as Recorded[], tables, snapshot(db));
  return { what: recordedCase.what, tables, calls: steady.calls, after: steady.after };
}

it("records what a pull carrying a published section or a project's agents writes, as core::record must", () => {
  const cases = CASES.map((recordedCase) => record(handle.db, recordedCase));
  const names = Object.keys(functions(handle.db));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...names].sort());
  holdTo("ported-section-document.json", { functions: names, tables: TABLES, cases });
});
