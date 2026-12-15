import { sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Db, DbHandle } from "../db/client.js";
import { markReplica } from "../db/recordRole.js";
import { setAgentAttachment } from "../db/repos/agentAttachmentsRepo.js";
import { decideSkillProposal, listDiscardedSkillProposals, recordSkillProposal, skillProposalDiscarded } from "../db/repos/skillProposalsRepo.js";
import {
  archiveSkill,
  getSkill,
  getSkillBySlug,
  holdSkillCopy,
  listSkills,
  listSkillVersions,
  releaseHeldSkillCopies,
  saveSkill,
  skillOwner,
  skillVersionOf,
  upsertReplicaSkill,
} from "../db/repos/skillsRepo.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { sectionLockFor } from "../managed/locks.js";
import { archiveUnusedSkills } from "../skills/archival.js";
import { tellHeldSkillCopies } from "../skills/heldSkills.js";
import { holdTo } from "../testing/portedRecorder.js";
import { json, steadied } from "../testing/unportedRecorder.js";

/**
 * W7d S10d (rust/W7D.md): the skills repository — `skillsRepo.ts`, `setAgentAttachment`,
 * `skillProposalsRepo.ts`, `skills/heldSkills.ts`'s telling and `skills/archival.ts`'s pass, and
 * `sectionLockFor` for the three channels a skill write is asked under — recorded function by
 * function for the Rust core's `core/repo/skills.rs` into `ported-skills-repo.json`, replayed by
 * `apps/shell/tests/ported/skills_repo.rs`.
 *
 * As `ported.memoryConsolidationsRepo.test.ts` records its repository: each case arranges rows
 * with fixed ids and times, calls one function after another with the clock stopped, and records
 * each call's arguments and what it returned or threw; then every row of every table. A case that
 * is a replica (`markReplica`) says so, and the replay's store answers `isReplica` the same. Ids
 * either side mints are renamed by first appearance.
 */

const NOW = 1_790_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const P1 = id(0x91);
const P2 = id(0x92);
const MOVED = id(0x93);
const WS = id(0x81);
const TYPE = id(0x71);
const AGENT = id(0xe1);
const OTHER_AGENT = id(0xe2);
const SERVER = id(0xd1);
const ITEM = id(0x1001);
const RUN = (n: number): string => id(0x4000 + n);
const SKILL = (n: number): string => id(0x8000 + n);
const VERSION = (n: number): string => id(0x9000 + n);
const PROPOSAL = (n: number): string => id(0xa000 + n);
const CONSOLIDATION = id(0xb001);
const MISSING = id(0xfff);

const TABLES = [
  "app_settings",
  "people",
  "projects",
  "workspaces",
  "item_types",
  "agents",
  "items",
  "runs",
  "run_events",
  "mcp_servers",
  "skills",
  "skill_versions",
  "agent_skills",
  "agent_mcp_servers",
  "held_skill_copies",
  "skill_proposals",
  "messages",
  "published_sections",
];

type Put = (table: string, row: Record<string, unknown>) => void;

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
}

interface Case {
  what: string;
  /** Whether this desktop is an organisation's replica (`isReplica(db)`). */
  replica?: boolean;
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

function base(put: Put): void {
  put("projects", { id: P1, name: "Shop", key_prefix: "SHOP", created_at: 1, updated_at: 1 });
  put("projects", { id: P2, name: "Ops", key_prefix: "OPS", created_at: 2, updated_at: 2 });
  put("projects", { id: MOVED, name: "Moved", key_prefix: "MOV", created_at: 3, updated_at: 3, managed_at: 50 });
  put("workspaces", { id: WS, project_id: P1, kind: "git-worktree", config: '{"name":"shop","repoPath":"/repos/shop"}', position: 0, created_at: 10, updated_at: 10 });
  put("item_types", { id: TYPE, project_id: P1, pack_slug: "developer", slug: "story", label: "Story", plural: "Stories", created_at: 1 });
  put("agents", { id: AGENT, name: "Builder", role: "implementer", provider: "claude", model: "m", instructions: "Build.", config: "{}", updated_at: 1 });
  put("agents", { id: OTHER_AGENT, name: "Checker", role: "reviewer", provider: "claude", model: "m", instructions: "Check.", config: "{}", updated_at: 1 });
  put("items", { id: ITEM, key: "SHOP-1", type_id: TYPE, title: "Item 1", body: "Body", project_id: P1, spec: "{}", created_at: 21, updated_at: 21 });
}

/** A skill row: project P1's, by a person, unless `fields` says otherwise. */
const skill = (put: Put, n: number, slug: string, fields: Record<string, unknown> = {}): void =>
  put("skills", {
    id: SKILL(n),
    slug,
    name: slug,
    description: `How to ${slug}`,
    body: `# ${slug}\n\nDo the ${slug} thing.\n`,
    files: [],
    created_at: 5,
    updated_at: 5,
    scope: "project",
    scope_id: P1,
    project_id: P1,
    local_changed_at: 0,
    created_by: "person",
    locked: 0,
    ...fields,
  });

/** A `Skill` as the record sends one: `skill(n)`'s columns, as fields. */
const copy = (n: number, slug: string, fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  id: SKILL(n),
  slug,
  name: slug,
  description: `How to ${slug}`,
  body: `# ${slug}\n\nDo the ${slug} thing.\n`,
  files: [],
  disableModelInvocation: false,
  enabled: true,
  scope: { kind: "project", projectId: P1 },
  createdAt: 5,
  updatedAt: 5,
  archivedAt: null,
  createdBy: "person",
  locked: false,
  ...fields,
});

const person = { kind: "person" };
const run = { kind: "run", runId: RUN(1) };
const consolidation = { kind: "consolidation", consolidationId: CONSOLIDATION };
const report = { kind: "consolidation", evidence: [{ entryId: id(0x7001), body: "Seed first.", itemKey: "SHOP-1" }], itemKeys: ["SHOP-1"], diff: null };

const draft = (fields: Record<string, unknown> = {}): Record<string, unknown> => ({
  slug: null,
  name: "Deploy steps",
  description: "How to deploy",
  body: "Deploy carefully.",
  files: [],
  ...fields,
});

const delivered = (put: Put, runN: number, seq: number, ts: number, skillIds: string[]): void =>
  put("run_events", { run_id: RUN(runN), seq, ts, type: "skills_delivered", payload: { type: "skills_delivered", skillIds, slugs: skillIds.map(() => "s") } });
const settled = (put: Put, runN: number, seq: number, ts: number): void =>
  put("run_events", { run_id: RUN(runN), seq, ts, type: "skills_settled", payload: { type: "skills_settled" } });
const loaded = (put: Put, runN: number, seq: number, ts: number, skillId: string): void =>
  put("run_events", { run_id: RUN(runN), seq, ts, type: "skill_loaded", payload: { type: "skill_loaded", skillId } });

const CASES: Case[] = [
  {
    what: "a skill read by id and slug, the catalogue, and its versions",
    arrange: (put) => {
      base(put);
      skill(put, 1, "deploy", { files: [{ path: "notes.md", content: "n" }, { path: 3 }, "x"] });
      skill(put, 2, "release", { locked: 1, created_by: "agent" });
      skill(put, 3, "everywhere", { scope: "global", scope_id: null, project_id: null });
      skill(put, 4, "old", { archived_at: 3 });
      skill(put, 5, "in-shop", { scope: "workspace", scope_id: WS });
      skill(put, 6, "odd", { scope: "galaxy", scope_id: null, created_by: "robot" });
      const version = (n: number, skillN: number, fields: Record<string, unknown>): void =>
        put("skill_versions", { id: VERSION(n), skill_id: SKILL(skillN), action: "create", description: "d", body: "b", files: [], author_kind: "person", author_id: null, restored_from: null, report: null, created_at: 10 + n, ...fields });
      version(1, 1, {});
      version(2, 1, { action: "edit", author_kind: "run", author_id: RUN(1), report });
      version(3, 1, { action: "teleport", author_kind: "consolidation", author_id: CONSOLIDATION, report: { kind: "mystery" } });
      version(4, 1, { action: "archive", author_kind: "eo", report: { kind: "unused", runsWithoutLoad: 7 }, created_at: 14 });
      version(5, 1, { action: "restore", author_kind: "agent", author_id: AGENT, restored_from: VERSION(1), created_at: 14 });
      version(6, 1, { action: "sync", author_kind: "run", author_id: null, files: [{ path: "a.md", content: "a" }] });
      version(7, 2, { author_kind: "record" });
    },
    calls: [
      { fn: "getSkill", args: [SKILL(1)] },
      { fn: "getSkill", args: [SKILL(6)] },
      { fn: "getSkill", args: [MISSING] },
      { fn: "getSkillBySlug", args: ["in-shop"] },
      { fn: "getSkillBySlug", args: ["nothing"] },
      { fn: "listSkills" },
      { fn: "listSkills", args: [true] },
      { fn: "listSkillVersions", args: [SKILL(1)] },
      { fn: "listSkillVersions", args: [MISSING] },
      { fn: "skillVersionOf", args: [SKILL(1), VERSION(2)] },
      { fn: "skillVersionOf", args: [SKILL(2), VERSION(2)] },
      { fn: "skillVersionOf", args: [SKILL(1), MISSING] },
      { fn: "skillOwner", args: [SKILL(5)] },
      { fn: "skillOwner", args: [MISSING] },
    ],
  },
  {
    what: "saveSkill: created and edited, each a version, and every refusal",
    arrange: (put) => {
      base(put);
      skill(put, 1, "deploy-steps", { disable_model_invocation: 1, enabled: 0 });
      skill(put, 2, "release", { locked: 1 });
      skill(put, 3, "gone", { archived_at: 4, scope: "workspace", scope_id: id(0x8f), project_id: P2 });
    },
    calls: [
      // A name whose slug is taken is numbered; one a person typed is theirs.
      { fn: "saveSkill", args: [draft(), NOW] },
      { fn: "saveSkill", args: [draft({ slug: "hand-typed", name: "Anything" }), NOW + 1, person] },
      // An agent's, with what EO reports about it.
      { fn: "saveSkill", args: [draft({ name: "Rollback", scope: { kind: "project", projectId: P1 } }), NOW + 2, run, report] },
      { fn: "saveSkill", args: [draft({ name: "Proposed", scope: { kind: "workspace", workspaceId: WS }, disableModelInvocation: true, enabled: false }), NOW + 3, consolidation] },
      // An edit keeps the slug, the switches and the scope it says nothing about.
      { fn: "saveSkill", args: [{ id: SKILL(1), slug: null, name: "Deploy steps", description: "How to deploy, again", body: "New body.", files: [{ path: "references/a.md", content: "A" }] }, NOW + 4, run] },
      { fn: "saveSkill", args: [{ id: SKILL(1), slug: "deploy", name: "Deploy", description: "d", body: "b", files: [], scope: { kind: "global" }, enabled: true }, NOW + 5] },
      // A workspace this database does not have keeps the project the row says.
      { fn: "saveSkill", args: [{ id: SKILL(3), slug: null, name: "gone", description: "d", body: "b", files: [] }, NOW + 6, person] },
      // A lock refuses every author but a person.
      { fn: "saveSkill", args: [{ id: SKILL(2), slug: null, name: "release", description: "d", body: "b", files: [] }, NOW + 7, run] },
      { fn: "saveSkill", args: [{ id: SKILL(2), slug: null, name: "release", description: "d", body: "b", files: [] }, NOW + 8, consolidation] },
      { fn: "saveSkill", args: [{ id: SKILL(2), slug: null, name: "release", description: "By hand", body: "b", files: [] }, NOW + 9, person] },
      { fn: "saveSkill", args: [{ id: MISSING, slug: null, name: "x", description: "d", body: "b", files: [] }, NOW + 10] },
      { fn: "saveSkill", args: [draft({ slug: "release" }), NOW + 11] },
      { fn: "saveSkill", args: [draft({ slug: "Not A Slug", name: " ", description: "", body: "  ", files: [{ path: "../x", content: "" }, { path: "SKILL.md", content: "" }, { path: "a.md", content: "1" }, { path: "a.md", content: "2" }] }), NOW + 12] },
      { fn: "saveSkill", args: [draft({ slug: "  ", name: "Ünïcode  Name!" }), NOW + 13] },
      { fn: "saveSkill", args: [draft({ name: "Late" })] },
      { fn: "listSkills", args: [true] },
    ],
  },
  {
    what: "archived and attached: archiveSkill and setAgentAttachment",
    arrange: (put) => {
      base(put);
      skill(put, 1, "deploy");
      skill(put, 2, "release", { locked: 1 });
      put("mcp_servers", { id: SERVER, name: "files", transport: "stdio", created_at: 1, updated_at: 1 });
      put("agent_skills", { agent_id: OTHER_AGENT, skill_id: SKILL(2), created_at: 2 });
    },
    calls: [
      { fn: "archiveSkill", args: [SKILL(1), NOW, { kind: "eo" }, { kind: "unused", runsWithoutLoad: 5 }] },
      { fn: "archiveSkill", args: [SKILL(2), NOW + 1, run] },
      { fn: "archiveSkill", args: [SKILL(2), NOW + 2] },
      { fn: "archiveSkill", args: [MISSING, NOW + 3] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "skill", id: SKILL(1), attached: true }, NOW + 4] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "skill", id: SKILL(1), attached: true }, NOW + 5] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "skill", id: SKILL(2), attached: true }, NOW + 6] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "mcpServer", id: SERVER, attached: true }, NOW + 7] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "skill", id: SKILL(1), attached: false }, NOW + 8] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "skill", id: MISSING, attached: true }, NOW + 9] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "mcpServer", id: MISSING, attached: true }, NOW + 10] },
      { fn: "setAgentAttachment", args: [{ agentId: MISSING, kind: "skill", id: SKILL(1), attached: true }, NOW + 11] },
      { fn: "setAgentAttachment", args: [{ agentId: AGENT, kind: "skill", id: MISSING, attached: false }, NOW + 12] },
    ],
  },
  {
    what: "copies from the record: written, held by a lock, released and told of",
    arrange: (put) => {
      base(put);
      skill(put, 1, "deploy", { locked: 1 });
      skill(put, 2, "local-release", { slug: "release" });
      skill(put, 3, "mine", { locked: 1 });
      skill(put, 4, "unlocked-now");
      skill(put, 5, "moved", { project_id: MOVED, scope_id: MOVED, locked: 1 });
      put("held_skill_copies", { skill_id: SKILL(4), copy: copy(4, "unlocked-now", { body: "Held body." }), project_id: null, problem: "Held for a lock.", held_at: 10, told_at: null });
      put("held_skill_copies", { skill_id: SKILL(6), copy: { id: SKILL(6) }, project_id: null, problem: "Unreadable.", held_at: 11, told_at: null });
    },
    calls: [
      // A new copy, carrying its reported versions.
      {
        fn: "upsertReplicaSkill",
        args: [
          {
            ...copy(10, "fresh", { createdBy: "agent", updatedAt: 20 }),
            versions: [
              { id: VERSION(10), skillId: SKILL(10), action: "create", description: "d", body: "b", files: [], author: run, restoredFrom: null, report, createdAt: 18 },
              { id: VERSION(11), skillId: SKILL(99), action: "edit", description: "d", body: "b", files: [], author: person, restoredFrom: null, report: null, createdAt: 19 },
            ],
          },
          P1,
        ],
      },
      // The same again writes nothing new; a change is a sync.
      { fn: "upsertReplicaSkill", args: [copy(10, "fresh", { createdBy: "agent", updatedAt: 20 }), P1] },
      { fn: "upsertReplicaSkill", args: [copy(10, "fresh", { createdBy: "agent", updatedAt: 21, body: "Changed." })] },
      // A lock here keeps the copy out, unless it is the same.
      { fn: "upsertReplicaSkill", args: [copy(1, "deploy", { body: "Theirs." }), P1] },
      { fn: "upsertReplicaSkill", args: [copy(1, "deploy", { locked: true })] },
      // A local skill holding the slug stands aside; a locked one keeps it.
      { fn: "upsertReplicaSkill", args: [copy(11, "release"), null] },
      { fn: "upsertReplicaSkill", args: [copy(12, "mine")] },
      // Held, a newer copy replacing an older, never the other way round.
      { fn: "holdSkillCopy", args: [copy(1, "deploy", { updatedAt: 30 }), P1, "Locked here.", NOW] },
      { fn: "holdSkillCopy", args: [copy(1, "deploy", { updatedAt: 29 }), P1, "Older.", NOW + 1] },
      { fn: "holdSkillCopy", args: [copy(1, "deploy", { updatedAt: 31 }), undefined, "Newer.", NOW + 2] },
      { fn: "holdSkillCopy", args: [copy(12, "mine"), undefined, "Slug kept.", NOW + 3] },
      { fn: "holdSkillCopy", args: [copy(5, "moved", { body: "x" }), undefined, "On a moved project.", NOW + 4] },
      { fn: "releaseHeldSkillCopies" },
      { fn: "tellHeldSkillCopies", args: [NOW + 5] },
      { fn: "tellHeldSkillCopies", args: [NOW + 6] },
    ],
  },
  {
    what: "a consolidation's proposals recorded, decided and remembered as discarded",
    arrange: (put) => {
      base(put);
      const proposal = (n: number, fields: Record<string, unknown>): void =>
        put("skill_proposals", {
          id: PROPOSAL(n),
          consolidation_id: CONSOLIDATION,
          scope_kind: "project",
          scope_id: P1,
          kind: "new",
          slug: "flaky",
          name: "flaky",
          description: "Old words",
          body: "b",
          fingerprint: "f",
          status: "discarded",
          created_at: 1,
          decided_at: 10 + n,
          ...fields,
        });
      proposal(1, {});
      proposal(2, { description: "Newer words" });
      proposal(3, { slug: "other", status: "saved" });
      proposal(4, { slug: "elsewhere", scope_id: P2 });
    },
    calls: [
      {
        fn: "recordSkillProposal",
        args: [
          {
            id: PROPOSAL(10),
            consolidationId: CONSOLIDATION,
            scope: { kind: "project", id: P1 },
            kind: "improvement",
            targetSlug: "deploy",
            targetSkillId: SKILL(1),
            slug: "deploy",
            name: "deploy",
            description: "d",
            body: "b",
            evidenceEntryIds: [id(0x7001)],
            evidenceItemIds: [ITEM],
            coveringEntryIds: [id(0x7001)],
            fingerprint: "fp",
            unsaveable: null,
            commentId: null,
            createdAt: NOW,
          },
        ],
      },
      {
        fn: "recordSkillProposal",
        args: [
          {
            consolidationId: CONSOLIDATION,
            scope: { kind: "workspace", id: WS },
            kind: "new",
            targetSlug: null,
            targetSkillId: null,
            slug: "seed",
            name: "seed",
            description: "d",
            body: "b",
            evidenceEntryIds: [],
            evidenceItemIds: [],
            coveringEntryIds: [],
            fingerprint: "fp2",
            unsaveable: null,
            commentId: null,
            createdAt: NOW + 1,
          },
        ],
      },
      { fn: "decideSkillProposal", args: [PROPOSAL(10), { status: "saved", skillId: SKILL(1), movedEntryIds: [id(0x7001)], now: NOW + 2 }] },
      { fn: "decideSkillProposal", args: [PROPOSAL(10), { status: "saved", now: NOW + 3 }] },
      { fn: "decideSkillProposal", args: [MISSING, { status: "discarded", now: NOW + 3 }] },
      { fn: "listDiscardedSkillProposals", args: [{ kind: "project", id: P1 }] },
      { fn: "listDiscardedSkillProposals", args: [{ kind: "workspace", id: WS }] },
      { fn: "skillProposalDiscarded", args: [{ kind: "project", id: P1 }, "flaky"] },
      { fn: "skillProposalDiscarded", args: [{ kind: "project", id: P1 }, "other"] },
      { fn: "skillProposalDiscarded", args: [{ kind: "project", id: P2 }, "flaky"] },
    ],
  },
  {
    what: "the agent skills nobody loads archived, each after its runs without a load",
    arrange: (put) => {
      base(put);
      skill(put, 1, "unused", { created_by: "agent" });
      skill(put, 2, "loaded", { created_by: "agent" });
      skill(put, 3, "persons");
      skill(put, 4, "locked-agents", { created_by: "agent", locked: 1 });
      skill(put, 5, "global-agents", { created_by: "agent", scope: "global", scope_id: null, project_id: null });
      skill(put, 6, "others", { created_by: "agent", project_id: P2, scope_id: P2 });
      skill(put, 7, "in-flight", { created_by: "agent" });
      for (const n of [1, 2, 3, 4, 5, 6]) put("runs", { id: RUN(n), item_id: ITEM, agent_id: AGENT, action: "implement", status: "succeeded", synced_seq: -1, updated_at: n });
      const all = [SKILL(1), SKILL(2), SKILL(3), SKILL(4), SKILL(5), SKILL(6)];
      for (const n of [1, 2, 3, 4, 5]) {
        delivered(put, n, 1, 100 * n, all);
        settled(put, n, 3, 100 * n + 2);
      }
      loaded(put, 2, 2, 201, SKILL(2));
      delivered(put, 6, 1, 600, [SKILL(7)]);
    },
    calls: [
      { fn: "archiveUnusedSkills", args: [{ projectId: P1, reach: "global", ageing: { staleAfterRuns: 2, archiveAfterRuns: 3 } }] },
      { fn: "archiveUnusedSkills", args: [{ projectId: P1, reach: "all", ageing: { staleAfterRuns: 2, archiveAfterRuns: 3 } }] },
      { fn: "archiveUnusedSkills", args: [{ projectId: P1, reach: "all", ageing: { staleAfterRuns: 2, archiveAfterRuns: 3 } }] },
      { fn: "archiveUnusedSkills", args: [{ projectId: P2, reach: "all", ageing: { staleAfterRuns: 2, archiveAfterRuns: 9 } }] },
    ],
  },
  {
    what: "on a replica, a published section keeps skills from being archived, said once",
    replica: true,
    arrange: (put) => {
      base(put);
      skill(put, 1, "unused", { created_by: "agent" });
      skill(put, 2, "also-unused", { created_by: "agent" });
      put("runs", { id: RUN(1), item_id: ITEM, agent_id: AGENT, action: "implement", status: "succeeded", synced_seq: -1, updated_at: 1 });
      delivered(put, 1, 1, 100, [SKILL(1)]);
      settled(put, 1, 2, 101);
      put("published_sections", { section: "packs", subject_id: "", published_at: 5, published_by: id(0xa1), published_by_name: "Ada" });
      put("published_sections", { section: "agents", subject_id: "", published_at: 6, published_by: id(0xa1) });
    },
    calls: [
      { fn: "sectionLockFor", args: ["skills:save"] },
      { fn: "sectionLockFor", args: ["skills:archive"] },
      { fn: "sectionLockFor", args: ["agentAttachments:set"] },
      { fn: "archiveUnusedSkills", args: [{ projectId: P1, reach: "all", ageing: { staleAfterRuns: 1, archiveAfterRuns: 1 } }] },
      { fn: "archiveUnusedSkills", args: [{ projectId: P1, reach: "all", ageing: { staleAfterRuns: 1, archiveAfterRuns: 1 } }] },
      { fn: "archiveUnusedSkills", args: [{ projectId: P1, reach: "all", ageing: { staleAfterRuns: 1, archiveAfterRuns: 0 } }] },
    ],
  },
  {
    what: "not a replica, no section locks",
    arrange: (put) => {
      base(put);
      put("published_sections", { section: "packs", subject_id: "", published_at: 5, published_by: id(0xa1) });
    },
    calls: [
      { fn: "sectionLockFor", args: ["skills:save"] },
      { fn: "sectionLockFor", args: ["agentAttachments:set"] },
    ],
  },
];

function functions(db: Db): Record<string, (...args: never[]) => unknown> {
  return {
    getSkill: (skillId: string) => getSkill(db, skillId),
    getSkillBySlug: (slug: string) => getSkillBySlug(db, slug),
    listSkills: (...args: [boolean?]) => listSkills(db, ...args),
    listSkillVersions: (skillId: string) => listSkillVersions(db, skillId),
    skillVersionOf: (skillId: string, versionId: string) => skillVersionOf(db, skillId, versionId),
    skillOwner: (skillId: string) => skillOwner(db, skillId),
    saveSkill: (...args: [never, number?, never?, never?]) => saveSkill(db, ...args),
    archiveSkill: (...args: [string, number?, never?, never?]) => archiveSkill(db, ...args),
    setAgentAttachment: (...args: [never, number?]) => setAgentAttachment(db, ...args),
    upsertReplicaSkill: (...args: [never, (string | null)?]) => upsertReplicaSkill(db, ...args),
    holdSkillCopy: (copied: never, projectId: string | undefined, problem: string, at: number) => holdSkillCopy(db, copied, projectId, problem, at),
    releaseHeldSkillCopies: () => releaseHeldSkillCopies(db),
    tellHeldSkillCopies: (at: number) => tellHeldSkillCopies(db, at),
    archiveUnusedSkills: (input: { projectId: never; reach: never; ageing: never }) => archiveUnusedSkills({ db, ...input }),
    recordSkillProposal: (input: never) => recordSkillProposal(db, input),
    decideSkillProposal: (proposalId: string, decision: never) => decideSkillProposal(db, proposalId, decision),
    listDiscardedSkillProposals: (scope: never) => listDiscardedSkillProposals(db, scope),
    skillProposalDiscarded: (scope: never, slug: string) => skillProposalDiscarded(db, scope, slug),
    sectionLockFor: (channel: never) => sectionLockFor(db, channel),
  };
}

let handle: DbHandle;

beforeAll(() => {
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

/** Every row of each table, raw, in rowid order. */
function snapshot(db: Db): Record<string, unknown[]> {
  return Object.fromEntries(TABLES.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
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
  const table = functions(db);
  const calls: Recorded[] = [];
  const unmark = recordedCase.replica === true ? markReplica(db, () => true) : undefined;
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
        const returned = await (fn as (...rest: unknown[]) => unknown)(...(structuredClone(args) as unknown[]));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      calls.push(recorded);
    }
  } finally {
    vi.useRealTimers();
    unmark?.();
  }
  const steady = steadied(JSON.parse(JSON.stringify(calls)) as Recorded[], tables, snapshot(db));
  return { what: recordedCase.what, ...(recordedCase.replica === true ? { replica: true } : {}), tables, calls: steady.calls, after: steady.after };
}

it("records what the skills repository does, as core::repo::skills must", async () => {
  const cases = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  const names = Object.keys(functions(handle.db));
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual([...names].sort());
  holdTo("ported-skills-repo.json", { functions: names, tables: TABLES, cases });
});
