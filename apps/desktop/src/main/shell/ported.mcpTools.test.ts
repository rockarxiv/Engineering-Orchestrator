import { brotliDecompressSync } from "node:zlib";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { ipcContract, type IpcChannel } from "@eo/core";
import { clearSetting, getSetting, setSetting } from "../db/repos/index.js";
import type { DbHandle } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import type * as AliasUse from "../mcpHost/aliasUse.js";
import { remoteToolAnswer } from "../mcpHost/remote.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W8 M1b (rust/W8.md): a `tools/call` as the core runs it (rust/eo-core/src/core/mcp/tools.rs)
 * against `remoteToolAnswer` — what the backend answers the core's `ask mcpTool` with today, and
 * so `answerToolCall` whole: the name and the audience, the administrative host's `refuseCall`
 * and `observeCall`, the gate, the narrowing parameters, an item's key, the old spelling, the
 * stamps, each tool's run and its refusal, the cut to the size budget, and `aliasUse.ts`' note.
 *
 * Every channel a tool reaches is answered here from a script, as the core's router answers it
 * (`core.mcp.dispatch`), and the recording says what each was asked with and answered: the Rust
 * replay, `apps/shell/tests/ported/mcp_tools.rs`, answers its own dispatches from the same script
 * and must ask the same channels with the same payloads, refuse and observe the same, and answer
 * the same result. A tool's answer is drawn, where one exists, from the corpus the renderers'
 * port is held to (`rust/desktop-mcphost-rs/cases.jsonl.br`), and written here where it is not.
 *
 * One tool per case for every tool M1b took, then the host's own branches, then M1c's: every other
 * tool (`job_create` and `job_update` since W8 LC-1), each over its channels as the case scripts them, with
 * its refusals, a tool's own schema refusing its arguments in zod's words, and the hand-built
 * tools' reads before their writes. A call whose renderer or `refuseCall` throws is recorded as
 * `throws`: the ask fails, in both.
 *
 * `aliasUse` is `recordToolCall`'s setting before and after a call, at a fixed time
 * (`tools::alias_use_after`).
 */
vi.mock("electron", () => {
  throw new Error("The MCP host loaded Electron.");
});

const noted: { client: string; tool: string }[] = [];
vi.mock("../mcpHost/aliasUse.js", async (importOriginal) => {
  const actual = await importOriginal<typeof AliasUse>();
  return {
    ...actual,
    recordToolCall: (_db: unknown, client: string, tool: string) => {
      noted.push({ client, tool });
    },
  };
});

const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

// ── Answers ──────────────────────────────────────────────────────────

interface CorpusCase {
  fn: string;
  args: unknown[];
  ok?: unknown;
}

const CORPUS = join(import.meta.dirname, "../../../../../rust/desktop-mcphost-rs/cases.jsonl.br");

let corpus: Map<string, CorpusCase[]> | null = null;

function corpusOf(fn: string): CorpusCase[] {
  if (corpus === null) {
    corpus = new Map();
    for (const line of brotliDecompressSync(readFileSync(CORPUS)).toString("utf8").split("\n")) {
      if (line === "") continue;
      const recorded = JSON.parse(line) as CorpusCase;
      if (!recorded.fn.startsWith("render")) continue;
      const cases = corpus.get(recorded.fn) ?? [];
      cases.push(recorded);
      corpus.set(recorded.fn, cases);
    }
  }
  return corpus.get(fn) ?? [];
}

/** A model's name is the recording's business, not the fixture's. */
function scrubbed(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(scrubbed);
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(Object.entries(value).map(([key, field]) => [key, key === "model" && typeof field === "string" ? "the-model" : scrubbed(field)]));
}

/** What a renderer was answered with in its port's corpus: the fullest under 2500 bytes, else the smallest. */
function fromCorpus(fn: string): unknown {
  const usable = corpusOf(fn)
    .filter((recorded) => recorded.ok !== undefined && typeof recorded.ok === "string")
    .map((recorded) => ({ data: recorded.args[0], size: JSON.stringify(recorded.args[0]).length }))
    .filter(({ data }) => data !== null && typeof data === "object" && !Array.isArray(data) && !JSON.stringify(data).includes("$undefined"));
  const under = usable.filter(({ size }) => size <= 2500).sort((a, b) => b.size - a.size);
  const over = usable.filter(({ size }) => size > 2500).sort((a, b) => a.size - b.size);
  const picked = under[0] ?? over[0];
  if (picked === undefined) throw new Error(`the corpus has no answer for ${fn}`);
  return scrubbed(picked.data);
}

/** What each tool's channel answers, where the corpus has nothing a renderer can read. */
const WRITTEN: Record<string, unknown> = {
  view_current: { view: null, absence: "nothing has been published." },
  agents_list: {
    agents: [
      { id: id(10), name: "Implementer", role: "implementer", provider: "claude", model: null, enabled: true, archivedAt: null },
      { id: id(11), name: "Reviewer", role: "reviewer", provider: "codex", model: "the-model", enabled: false, archivedAt: null },
      { id: id(12), name: "Old", role: "reviewer", provider: "claude", model: null, enabled: true, archivedAt: 1_790_000_000_000 },
    ],
  },
  pipelines_list: { pipelines: [{ id: "default", name: "Default", archivedAt: null }, { id: "old", name: "Old", archivedAt: 1_790_000_000_000 }] },
  modules_list: { modules: [] },
  module_version_get: { version: null, problem: "That module has no version 3." },
  module_tests_list: { problem: null, tests: [{ id: id(20), description: "adds one", source: "expect(run(1)).toBe(2);" }] },
  workspace_list: { workspaces: [] },
  pipeline_validate: { problems: [{ message: "Step review has no route for result approve." }], outsideReach: {} },
  pipeline_versions: { versions: [{ number: 1, createdByName: null, releaseNotes: null }], current: 1, graph: null, diff: null },
  pipeline_update_conflict: { conflict: null, problem: "There is no held template update for that pipeline." },
  comment_pin: { pinned: true, found: true },
  item_move_to_version: { queued: false, fromVersion: 1, toVersion: 2, problem: null },
  run_cancel: { cancelled: true },
  pipeline_suggest: { suggested: true, itemKey: "ORG-4", problem: null },
  pipeline_move_step_items: { problem: null, moved: 2, archived: 1, running: 0, otherVersion: 3 },
  workspace_create: { ok: false, problem: "That path is not a directory." },
  workspace_update: { ok: false, problem: null },
  item_delete: { deleted: true, deletedCount: 1, jira: null, leftoverWorktrees: [] },
  registry_get: {
    roles: [
      {
        slug: "reviewer",
        threadReuse: true,
        actions: [{ action: "review", packShipped: true, description: "Reviews the change", results: [{ key: "approve", label: "Approve" }, { key: "reject", label: "Send back", meaning: "back to work" }], usedBy: [] }],
      },
    ],
    roleActions: [],
    actionSettings: [{ role: "reviewer", action: "review", learningReview: false }],
    builtins: [{ action: "create_worktree", results: ["created", "failed"] }],
    entryRuleKinds: [],
  },
};

/** Which of `render.ts`' renderers says each tool's answer, where the corpus has one. */
const RENDERED_BY: Record<string, string> = {
  jira_connections_list: "renderJiraConnections",
  jira_test: "renderJiraCheck",
  jira_fields: "renderJiraFields",
  jira_statuses: "renderJiraStatuses",
  jira_outbox: "renderJiraOutbox",
  forge_detect: "renderForgeDetection",
  mcp_servers_list: "renderMcpServers",
  skills_list: "renderSkills",
  skill_versions_list: "renderSkillVersions",
  cli_tools_list: "renderCliTools",
  projects_list: "renderProjects",
  repositories_list: "renderRepositories",
  items_list: "renderItems",
  items_list_archived: "renderItems",
  item_get: "renderItem",
  inbox_list: "renderInbox",
  runs_list: "renderRuns",
  runs_summary: "renderRunSummary",
  memories_search: "renderMemorySearch",
  memory_get: "renderMemoryEntry",
  memory_consolidations_list: "renderMemoryConsolidations",
  engine_status: "renderEngineStatus",
  pipeline_get: "renderPipeline",
  module_versions_list: "renderModuleVersions",
  settings_read: "renderSettings",
  guardrails_get: "renderGuards",
  item_move: "renderMoved",
  item_decide: "renderDecided",
  item_hold: "renderHeld",
  item_resume: "renderResumed",
  item_archive: "renderArchived",
  engine_pause: "renderEngineStatus",
  engine_resume: "renderEngineStatus",
  settings_write: "renderSettingsWritten",
  memory_consolidate_now: "renderMemoryConsolidateNow",
  repository_create: "renderRepositoryCreated",
  repository_update: "renderRepositoryUpdated",
  mcp_server_save: "renderMcpServerSaved",
  mcp_server_set_enabled: "renderMcpServerSwitched",
  skill_set_locked: "renderSkillLocked",
  cli_tool_save: "renderCliToolSaved",
};

function dataFor(tool: string): unknown {
  if (tool in WRITTEN) return WRITTEN[tool];
  const fn = RENDERED_BY[tool];
  if (fn === undefined) throw new Error(`no answer for ${tool}`);
  return fromCorpus(fn);
}

const ok = (data: unknown): unknown => ({ ok: true, data });

// ── Calls ────────────────────────────────────────────────────────────

type Audience = "admin" | "external";

interface Ask {
  audience: Audience;
  client: string | null;
  name: string;
  arguments?: unknown;
  dangerousOperations: boolean;
  actingAgentId: string | null;
  pathsFrom: unknown;
}

interface Case {
  what: string;
  ask: Ask;
  /** What the administrative host's `refuseCall` answers; `{throws}` throws it. */
  refuses?: string | { throws: string } | null;
  /** The answers of the channels the call reaches, in order. */
  answers: unknown[];
}

interface Recorded {
  what: string;
  ask: Ask;
  refuses: string | { throws: string } | null;
  dispatches: { channel: string; payload?: unknown; defaulted?: string[]; answer: unknown }[];
  refused: { tool: string; args: unknown }[];
  observed: { tool: string; args: unknown; data: unknown }[];
  noted: { client: string; tool: string }[];
  result?: unknown;
  throws?: true;
}

function ask(name: string, args: unknown, overrides: Partial<Ask> = {}): Ask {
  const audience = overrides.audience ?? "admin";
  return {
    audience,
    client: audience === "external" ? "a client" : null,
    name,
    ...(args === undefined ? {} : { arguments: args }),
    dangerousOperations: true,
    actingAgentId: null,
    pathsFrom: audience === "external" ? { kind: "anywhere" } : { kind: "directory", directory: null },
    ...overrides,
  };
}

/** Each tool the core runs, called once with its channel answering as `dataFor` says. */
const ITEM = id(100);
const ARGUMENTS: Record<string, unknown> = {
  item_get: { itemId: ITEM },
  item_move: { itemId: ITEM, toStepId: "review" },
  item_decide: { itemId: ITEM, resultKey: "approve" },
  item_move_to_version: { itemId: ITEM, version: 2 },
  item_hold: { itemId: ITEM },
  item_resume: { itemId: ITEM },
  item_archive: { itemId: ITEM, archived: true },
  item_delete: { itemId: ITEM },
  runs_list: { itemId: ITEM },
  runs_summary: { groupBy: "action" },
  memory_get: { id: id(5) },
  comment_pin: { commentId: id(6), pinned: true },
  run_cancel: { runId: id(7) },
};
/** Where a tool is offered on one listener only. */
const AUDIENCE: Record<string, Audience> = { skill_set_locked: "external", cli_tool_save: "external" };

const NATIVE = [
  "jira_connections_list",
  "jira_test",
  "jira_fields",
  "jira_statuses",
  "jira_outbox",
  "forge_detect",
  "mcp_servers_list",
  "skills_list",
  "skill_versions_list",
  "cli_tools_list",
  "view_current",
  "projects_list",
  "repositories_list",
  "items_list",
  "items_list_archived",
  "item_get",
  "inbox_list",
  "runs_list",
  "runs_summary",
  "memories_search",
  "memory_get",
  "memory_consolidations_list",
  "engine_status",
  "registry_get",
  "agents_list",
  "pipelines_list",
  "pipeline_get",
  "modules_list",
  "module_versions_list",
  "module_version_get",
  "module_tests_list",
  "settings_read",
  "guardrails_get",
  "workspace_list",
  "pipeline_validate",
  "pipeline_versions",
  "pipeline_update_conflict",
  "comment_pin",
  "item_move",
  "item_decide",
  "item_move_to_version",
  "item_hold",
  "item_resume",
  "item_archive",
  "run_cancel",
  "engine_pause",
  "engine_resume",
  "pipeline_suggest",
  "pipeline_move_step_items",
  "settings_write",
  "memory_consolidate_now",
  "workspace_create",
  "workspace_update",
  "repository_create",
  "repository_update",
  "mcp_server_save",
  "mcp_server_set_enabled",
  "skill_set_locked",
  "cli_tool_save",
  "item_delete",
];

const perTool: Case[] = NATIVE.map((tool) => ({
  what: tool,
  ask: ask(tool, ARGUMENTS[tool] ?? {}, { audience: AUDIENCE[tool] ?? "admin" }),
  answers: [ok(dataFor(tool))],
}));

const bigItems = {
  items: Array.from({ length: 400 }, (_, n) => ({
    id: id(1000 + n),
    key: `EO-${n + 1}`,
    title: `A ticket with a long enough title to fill the budget, number ${n + 1}`,
    stepId: "review",
    stepName: "Review",
  })),
};

const host: Case[] = [
  // Names and audiences.
  { what: "a name nobody has, from an outside client", ask: ask("no_such_tool", {}, { audience: "external" }), answers: [] },
  { what: "an outside client with no name", ask: ask("engine_status", {}, { audience: "external", client: null }), answers: [ok(dataFor("engine_status"))] },
  { what: "an outside client whose name is blank", ask: ask("tickets_list", {}, { audience: "external", client: "  " }), answers: [ok(dataFor("items_list"))] },
  { what: "an admin-only tool from an outside client", ask: ask("view_current", {}, { audience: "external" }), answers: [] },
  { what: "a person-only tool on the admin host", ask: ask("skill_set_locked", { skillId: id(3), locked: true }), answers: [] },
  { what: "an external-only tool on the admin host", ask: ask("cli_tool_save", {}), answers: [] },
  { what: "no arguments at all", ask: ask("engine_status", undefined), answers: [ok(dataFor("engine_status"))] },

  // The gate, and the refusal before it.
  { what: "a destructive tool with the switch off", ask: ask("item_delete", { itemId: ITEM }, { audience: "external", dangerousOperations: false }), answers: [] },
  { what: "the old name of a destructive tool with the switch off", ask: ask("ticket_delete", { ticketId: ITEM }, { dangerousOperations: false }), answers: [] },
  {
    what: "refused by the admin host before the gate, by EO's own name",
    ask: ask("ticket_delete", { ticketId: ITEM }, { dangerousOperations: false }),
    refuses: "A module conversation may not delete tickets.",
    answers: [],
  },
  { what: "the admin host's rule throws", ask: ask("item_move", ARGUMENTS["item_move"]), refuses: { throws: "the rule failed" }, answers: [] },
  { what: "the admin host's rule is not asked of an outside client", ask: ask("item_move", ARGUMENTS["item_move"], { audience: "external" }), refuses: "never asked", answers: [ok(dataFor("item_move"))] },

  // Narrowing.
  {
    what: "a list narrowed by every parameter",
    ask: ask("tickets_list", { fields: ["tickets.key", "tickets.title"], where: [{ path: "key", op: "ne", value: "EO-2" }], sort: { path: "key", direction: "desc" }, limit: 5, offset: 1 }),
    answers: [ok(dataFor("items_list"))],
  },
  { what: "a list narrowed to some fields", ask: ask("items_list", { fields: ["tickets.key"] }), answers: [ok(dataFor("items_list"))] },
  { what: "a narrowing parameter that is not one", ask: ask("items_list", { limit: -1 }), answers: [] },
  { what: "a field list that is not one", ask: ask("projects_list", { fields: "name" }), answers: [] },
  { what: "fields on a tool without a list", ask: ask("engine_status", { fields: ["paused"] }), answers: [ok(dataFor("engine_status"))] },
  { what: "a list over the size budget", ask: ask("items_list", {}), answers: [ok(bigItems)] },
  { what: "a list over the size budget, narrowed", ask: ask("items_list", { limit: 2 }), answers: [ok(bigItems)] },

  // An item's key.
  { what: "an item by its key", ask: ask("item_get", { itemId: "EO-12" }), answers: [ok({ itemId: ITEM, problem: null }), ok(dataFor("item_get"))] },
  { what: "an item by its key, padded", ask: ask("ticket_get", { ticketId: " EO-12 " }), answers: [ok({ itemId: ITEM, problem: null }), ok(dataFor("item_get"))] },
  { what: "a key naming no item", ask: ask("item_move", { itemId: "EO-404", toStepId: "review" }), answers: [ok({ itemId: null, problem: null })] },
  { what: "a key the channel explains", ask: ask("item_get", { itemId: "ZZ-1" }), answers: [ok({ itemId: null, problem: "No project has the prefix ZZ." })] },
  { what: "neither an id nor a key", ask: ask("item_get", { itemId: "#486" }), answers: [] },
  { what: "a key whose channel fails", ask: ask("runs_list", { itemId: "EO-7" }), answers: [{ ok: false, error: { message: "The database is closed." } }] },
  { what: "both spellings of one id", ask: ask("item_get", { itemId: ITEM, ticketId: ITEM }), answers: [] },
  { what: "an upper-case id", ask: ask("item_get", { itemId: ITEM.toUpperCase() }), answers: [ok(dataFor("item_get"))] },

  // Spelling, stamps and what a client may not send.
  { what: "the old name and the old spelling", ask: ask("ticket_move", { ticketId: ITEM, toStepId: "review" }), answers: [ok(dataFor("item_move"))] },
  { what: "an answer in the old spelling", ask: ask("item_get", { itemId: ITEM }, { audience: "external" }), answers: [ok(dataFor("item_get"))] },
  {
    what: "a system agent's decision, stamped with the agent its lease names",
    ask: ask("item_decide", { itemId: ITEM, resultKey: "approve", actingAgentId: "someone else" }, { actingAgentId: id(10) }),
    answers: [ok(dataFor("item_decide"))],
  },
  {
    what: "an outside client's decision, with an agent and a device it named itself",
    ask: ask("item_decide", { itemId: ITEM, resultKey: "approve", actingAgentId: id(10), actingDeviceId: "a device" }, { audience: "external" }),
    answers: [ok(dataFor("item_decide"))],
  },
  { what: "a device named on a call that is not the actor's", ask: ask("settings_write", { doNotDisturb: true, actingDeviceId: "a device" }), answers: [ok(dataFor("settings_write"))] },
  { what: "a channel that takes nothing", ask: ask("engine_pause", { anything: 1 }), answers: [ok(dataFor("engine_pause"))] },

  // A channel's failure.
  {
    what: "a channel that fails with issues",
    ask: ask("settings_write", { doNotDisturb: "yes" }),
    answers: [{ ok: false, error: { message: 'Invalid request payload for "settings:set"', issues: ["Expected boolean, received string"] } }],
  },
  { what: "a channel that fails without issues", ask: ask("projects_list", {}), answers: [{ ok: false, error: { message: "Internal error" } }] },

  // Refusals on a successful call.
  { what: "a move to a step that is not there", ask: ask("item_move", ARGUMENTS["item_move"]), answers: [ok({ moved: false, cancelledRunId: null, blockedByActiveRun: false, commentId: null, problem: "There is no step called review." })] },
  { what: "a move an agent's run blocks", ask: ask("ticket_move", { ticketId: ITEM, toStepId: "review" }), answers: [ok({ moved: false, cancelledRunId: null, blockedByActiveRun: true, commentId: null, problem: null })] },
  { what: "a hold an agent's run blocks", ask: ask("item_hold", { itemId: ITEM }), answers: [ok({ held: false, cancelledRunId: null, blockedByActiveRun: true, commentId: null })] },
  { what: "a resume an agent's run blocks", ask: ask("item_resume", { itemId: ITEM }), answers: [ok({ resumed: false, cancelledRunId: null, blockedByActiveRun: true })] },
  { what: "a decision refused", ask: ask("item_decide", ARGUMENTS["item_decide"]), answers: [ok({ decided: false, toStepId: null, toStepName: null, toPipelineId: null, commentId: null, problem: "That result is not one this step has." })] },
  { what: "a version move refused", ask: ask("item_move_to_version", ARGUMENTS["item_move_to_version"]), answers: [ok({ queued: false, fromVersion: null, toVersion: null, problem: "There is no version 2." })] },
  { what: "a delete that would lose work", ask: ask("item_delete", ARGUMENTS["item_delete"]), answers: [ok({ deleted: false, blockedByUncommittedWork: true, blockedByActiveRun: false, problem: null })] },
  { what: "a delete an agent's run blocks", ask: ask("ticket_delete", { ticketId: ITEM }), answers: [ok({ deleted: false, blockedByUncommittedWork: false, blockedByActiveRun: true, problem: null })] },
  { what: "a delete refused", ask: ask("item_delete", ARGUMENTS["item_delete"]), answers: [ok({ deleted: false, blockedByUncommittedWork: false, blockedByActiveRun: false, problem: null })] },
  {
    what: "a delete that left things behind",
    ask: ask("item_delete", ARGUMENTS["item_delete"]),
    answers: [ok({ deleted: true, deletedCount: 2, jira: { attempted: 2, deleted: 1, problem: "403 from Jira" }, leftoverWorktrees: [{ path: "/work/a", problem: "busy" }, { path: "/work/b", problem: "gone" }] })],
  },
  { what: "a memory that is not there", ask: ask("memory_get", ARGUMENTS["memory_get"]), answers: [ok({ ok: false, problem: "No memory has that id." })] },
  { what: "a pin of a comment that is not there", ask: ask("comment_pin", ARGUMENTS["comment_pin"]), answers: [ok({ pinned: false, found: false })] },
  { what: "a skill lock refused", ask: ask("skill_set_locked", { skillId: id(3), locked: true }, { audience: "external" }), answers: [ok({ skill: null, problem: null })] },
  { what: "an MCP server switch refused", ask: ask("mcp_server_set_enabled", { id: id(4), enabled: true }), answers: [ok({ server: null, problem: "No server has that id." })] },
  { what: "an MCP server save refused", ask: ask("mcp_server_save", {}), answers: [ok({ saved: false, problem: "A server needs a name." })] },
  { what: "a CLI tool save refused", ask: ask("cli_tool_save", {}, { audience: "external" }), answers: [ok({ saved: false, problem: null })] },
  { what: "a repository attach refused", ask: ask("repository_create", {}), answers: [ok({ ok: false, problem: "That is not a git repository." })] },
  { what: "a repository change refused", ask: ask("repository_update", {}), answers: [ok({ ok: false })] },
  { what: "a consolidation refused", ask: ask("memory_consolidate_now", {}), answers: [ok({ outcome: "refused", behind: null, message: "Memory is off." })] },
  { what: "a module's version list refused", ask: ask("module_versions_list", {}), answers: [ok({ versions: [], problem: "No module has that id." })] },
  { what: "a skill's version list refused", ask: ask("skill_versions_list", {}), answers: [ok({ versions: [], problem: "No skill has that id." })] },
  { what: "a module's test list refused", ask: ask("module_tests_list", {}), answers: [ok({ tests: [], problem: "No module has that id." })] },

  // The admin host's observer, and a renderer that throws.
  { what: "observed with the arguments as sent", ask: ask("tickets_list", { fields: ["tickets.key"], projectId: id(1) }), answers: [ok(dataFor("items_list"))] },
  { what: "a renderer that throws", ask: ask("projects_list", {}), answers: [ok(null)] },
  { what: "an answer that is not an object", ask: ask("jira_outbox", {}), answers: [ok({ pending: 0, failing: 0 })] },

  // `eo_guide`.
  { what: "the guides", ask: ask("eo_guide", {}), answers: [] },
  { what: "one guide", ask: ask("eo_guide", { name: "eo_orient" }), answers: [] },
  { what: "a guide nobody wrote", ask: ask("eo_guide", { name: "eo_nothing" }), answers: [] },
];

// ── M1c: every other tool ────────────────────────────────────────────

/** A renderer's arguments from the corpus: the smallest case `pick` takes. */
function corpusArgs(fn: string, pick: (args: unknown[]) => boolean = () => true): unknown[] {
  const usable = corpusOf(fn)
    .filter((recorded) => typeof recorded.ok === "string" && pick(recorded.args) && !JSON.stringify(recorded.args).includes("$undefined"))
    .sort((a, b) => JSON.stringify(a.args).length - JSON.stringify(b.args).length);
  const picked = usable[0];
  if (picked === undefined) throw new Error(`the corpus has no case of ${fn} to use`);
  return scrubbed(picked.args) as unknown[];
}
const first = (fn: string, pick?: (args: unknown[]) => boolean): unknown => corpusArgs(fn, pick)[0];
const isObject = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);

const JOB = {
  id: id(40),
  projectId: id(1),
  name: "Nightly",
  trigger: { kind: "manual" },
  pipelineId: "default",
  template: { type: "developer:story", title: "{{job}} for {{date}}", body: null },
  ownerId: id(41),
  pausedAt: null,
  pausedReason: null,
  budgetPerOccurrenceCents: null,
  maxItemsPerHour: null,
  runsOn: "device",
  workspaceId: null,
  deletedAt: null,
  createdAt: 1_790_000_000_000,
  updatedAt: 1_790_000_000_000,
  nextRunAt: null,
  lastRunAt: null,
  lastStatus: null,
  watch: null,
  workspaceName: null,
};
const WEBHOOK = { kind: "webhook", path: "hook-one", secret: "0123456789abcdef0123456789abcdef", mapping: { title: null, body: null, eventKey: null, spec: {} } };
const MODULE = { id: id(50), name: "Lint", slug: "lint", testCount: 2, approvedAt: null, machineSpecific: [] };
const PREFLIGHT = {
  pipelineName: "Ship",
  moduleCount: 2,
  missingBinaries: [{ name: "ffmpeg", wantedBy: ["video", "audio"] }],
  missingSecrets: [],
  wantsNetwork: ["fetch"],
  collisions: [{ slug: "lint", localName: "Lint", incomingName: "Lint (theirs)" }],
  refusal: null,
  capabilities: [{ server: "web", line: "reaches example.org" }],
  itemTypes: [{ label: "Story", present: true, conflict: null }, { label: "Spike", present: false, conflict: "Spike is defined twice." }],
  roleSlots: [{ slug: "reviewer", kind: "agent", binding: null, recommendedBackend: "claude", recommendedModel: null, backendSignedIn: false }],
  connectors: [{ label: "Jira", connected: false }],
  machineSpecific: [],
};
const ENTRY = {
  id: id(60),
  scope: { kind: "project", id: id(1) },
  body: "Rerun the Windows shards once.",
  source: { type: "person" },
  retiredAt: null,
  retiredReason: null,
  createdAt: 1_790_000_000_000,
};
const GUARDS = (first("renderGuardsWritten") as { guards: Record<string, unknown> }).guards;
const AGENT = {
  id: id(10),
  name: "Implementer",
  role: "implementer",
  provider: "claude",
  model: "a-model",
  instructions: "Build it.",
  enabled: false,
  config: { allowedTools: ["mcp__eo__memory_note"], effort: "high" },
  projectId: id(1),
};
const refusedPlain = (problem: string | null): unknown => ({ ok: false, problem });

/** One call each, then the branches: a channel's answer as the case says, in order. */
const M1C: [string, string, unknown, unknown[], Partial<Ask>?][] = [
  // Filing and editing.
  ["a plan filed", "work_submit_plan", { title: "A feature", stories: [] }, [ok({ created: true, featureKey: "EO-1", storyKeys: ["EO-2", "EO-3"], warnings: ["A story has no body."], problem: null })]],
  ["a plan refused", "work_submit_plan", { title: "A feature" }, [ok({ created: false, problem: "A plan needs stories." })]],
  ["an item filed", "work_submit_item", { title: "A story" }, [ok({ created: true, key: "EO-4", warnings: [], problem: null })], { audience: "external" }],
  ["an item refused", "work_submit_item", { title: "A story" }, [ok({ created: false, problem: null })]],
  ["a comment posted", "comment_post", { itemId: ITEM, body: "Looks done.", delivery: "now" }, [ok(first("renderCommentPosted", (args) => isObject(args[0]) && args[0]["commentId"] !== null))]],
  ["a comment refused", "comment_post", { itemId: ITEM, body: "Looks done." }, [ok(first("renderCommentPosted", (args) => isObject(args[0]) && args[0]["commentId"] === null))], { audience: "external" }],
  ["an item's title edited", "item_update", { itemId: ITEM, title: "Better" }, [ok(first("renderItemUpdated", (args) => isObject(args[0]) && args[0]["problem"] === null))], { audience: "external" }],
  ["an item's edit refused", "item_update", { itemId: ITEM, title: "Better" }, [ok({ updated: false, problem: "That item is archived." })]],
  ["a message answered", "message_answer", { messageId: id(70), answer: "Yes" }, [ok(first("renderMessageHandled"))], { audience: "external" }],
  ["a message answer with nothing in it", "message_answer", { messageId: "", answer: 3 }, []],
  ["a message dismissed by EO's assistant", "message_dismiss", { messageId: id(70) }, [ok(first("renderMessageHandled"))], { actingAgentId: id(10) }],
  ["a message dismissal refused", "message_dismiss", { messageId: id(70) }, [ok({ handled: false, problem: "That message is answered already." })]],
  // Reads with a shape of their own.
  ["item types", "item_types_list", {}, [ok(first("renderItemTypes"))]],
  ["item types of no project", "item_types_list", { projectId: "" }, []],
  ["worktrees", "worktrees_list", {}, [ok(first("renderWorktrees"))]],
  ["jobs", "jobs_list", {}, [ok({ jobs: [JOB, { ...JOB, id: id(42), name: "Hook", trigger: { kind: "webhook", path: "hook", secret: "s3cret", mapping: null } }] })]],
  ["a job", "job_get", { jobId: id(40) }, [ok({ job: JOB, occurrences: [], checks: [] })]],
  ["no job", "job_get", { jobId: id(40) }, [ok({ job: null, occurrences: [], checks: [] })]],
  ["a pipeline exported", "pipeline_export", { pipelineId: "default", destination: "file" }, [ok({ document: '{"pipeline":"default"}', problem: null })]],
  ["a pipeline not exported", "pipeline_export", { pipelineId: "default" }, [ok({ document: null, problem: "No pipeline has that id." })]],
  ["an import checked", "pipeline_import_check", { document: "{}" }, [ok({ problem: null, preflight: PREFLIGHT })]],
  ["an import with nothing to check", "pipeline_import_check", { document: "{}" }, [ok({ problem: null, preflight: null })]],
  ["an import that cannot be", "pipeline_import_check", { document: "{}" }, [ok({ problem: "That is not a pipeline document.", preflight: null })]],
  ["an import check of no document", "pipeline_import_check", {}, []],
  ["a pipeline imported", "pipeline_import", { document: "{}" }, [ok({ imported: true, pipelineId: "ship", unapprovedModules: ["lint", "fmt"], keptDefinitions: [], problem: null })]],
  ["a pipeline not imported", "pipeline_import", { document: "{}" }, [ok({ imported: false, problem: "Decide the lint collision." })]],
  ["Jira pulled", "jira_pull", { itemId: ITEM }, [ok({ comments: 2, edits: 1, attachments: 0 })]],
  // Agents and roles.
  ["an agent archived", "agent_archive", { agentId: id(10), confirm: true }, [ok({ archived: true, problem: null, impact: null })]],
  ["an agent archive unconfirmed", "agent_archive", { agentId: id(10) }, [ok({ archived: false, problem: null, impact: { agentName: "Implementer", role: "implementer", steps: [], leavesStepsWithNobody: false, coveredBy: [], activeRuns: [{ runId: id(7), itemId: ITEM, itemKey: "EO-7", itemTitle: "Thing" }], lastSystemAgent: false } })]],
  ["an agent archive refused", "agent_archive", { agentId: id(10) }, [ok({ archived: false, problem: "That is EO's own agent.", impact: null })]],
  ["an agent deleted", "agent_delete", { agentId: id(10), confirm: true }, [ok({ deleted: true, problem: null, impact: null })]],
  ["an agent delete unconfirmed", "agent_delete", { agentId: id(10) }, [ok({ deleted: false, problem: null, impact: null })]],
  ["a role action saved", "role_action_save", { role: "tester", action: "test", results: [{ key: "passed", label: "Passed", meaning: "it passed" }] }, [ok({ saved: true, definition: { role: "tester", action: "test", results: [{ key: "passed" }, { key: "failed" }] }, learningReview: false, problems: [] })]],
  ["a role action's review setting saved", "role_action_save", { role: " tester ", action: "test", learningReview: true }, [ok({ saved: true, definition: null, learningReview: true, problems: [] })]],
  ["a role action refused", "role_action_save", { role: "tester", action: "test", results: [] }, [ok({ saved: false, definition: null, problems: ["No results.", "Repeated key."] })]],
  ["a role action deleted", "role_action_delete", { role: "tester", action: "test" }, [ok({ deleted: true, problem: null })]],
  ["a role action delete refused", "role_action_delete", { role: "tester", action: "test" }, [ok({ deleted: false, problem: null })]],
  // Projects.
  ["a project created", "project_create", { name: "App" }, [ok(first("renderProjectWritten", (args) => isObject(args[0]) && args[0]["ok"] === true))]],
  ["a project create refused", "project_create", { name: "App" }, [ok(refusedPlain("A project needs a name."))]],
  ["a project updated", "project_update", { id: id(1), name: "App" }, [ok(first("renderProjectWritten", (args) => isObject(args[0]) && args[0]["ok"] === true))]],
  ["a repository added", "project_add_repository", { projectId: id(1), repositoryId: id(2) }, [ok(first("renderProjectWritten", (args) => isObject(args[0]) && args[0]["ok"] === true))]],
  ["a repository removed", "project_remove_repository", { projectId: id(1), repositoryId: id(2) }, [ok(refusedPlain(null))]],
  ["a project archived", "project_archive", { id: id(1), confirm: true }, [ok({ archived: true, name: "App", unfinishedCount: 3, running: [{ itemKey: "EO-1" }, { itemKey: "EO-2" }], activeProjectId: null, problem: null })]],
  ["a project archive unconfirmed", "project_archive", { id: id(1) }, [ok({ archived: false, name: null, unfinishedCount: 3, running: [{ itemKey: "EO-1" }], activeProjectId: id(1), problem: null })]],
  ["a project archive refused", "project_archive", { id: id(1) }, [ok({ archived: false, name: "App", unfinishedCount: 0, running: [], activeProjectId: id(1), problem: "The record owns it." })]],
  ["a project restored", "project_restore", { id: id(1) }, [ok({ restored: true, name: "App", unfinishedCount: 3, problem: null })]],
  ["a project deleted", "project_delete", { id: id(1), confirm: true }, [ok({ deleted: true, name: "App", deletedCount: 4, leftoverWorktrees: [{ path: "/w/a", problem: "busy" }], problem: null })]],
  ["a project delete unconfirmed", "project_delete", { id: id(1) }, [ok({ deleted: false, name: "App", unfinishedCount: 2, itemCount: 5, running: [{ itemKey: "EO-1" }], uncommitted: [{ itemKey: "EO-2", changes: "3 files" }], problem: null })]],
  ["a project delete refused", "project_delete", { id: id(1) }, [ok({ deleted: false, name: null, unfinishedCount: 0, itemCount: 0, running: [], uncommitted: [], problem: "No project has that id." })]],
  // Jira.
  ["a status map saved", "jira_save_status_map", { repositoryId: id(2), map: {} }, [ok({ ok: true, problem: null })]],
  ["a status map refused", "jira_save_status_map", { repositoryId: id(2), map: {} }, [ok({ ok: false })]],
  ["transition fields refused", "jira_save_transition_fields", { repositoryId: id(2), fields: {} }, [ok({ ok: false, problem: "Not connected." })]],
  ["Jira disconnected", "jira_disconnect", { repositoryId: id(2) }, [ok({ ok: true, problem: null })]],
  ["a Jira site saved", "jira_connection_save", { baseUrl: "https://x.atlassian.net", email: "a@b.c", token: "t" }, [ok({ ok: true, problem: null, connection: { id: id(80), name: "  ", baseUrl: "https://x.atlassian.net" } })]],
  ["a Jira site saved, unnamed", "jira_connection_save", { baseUrl: "https://x.atlassian.net", email: "a@b.c", token: "t" }, [ok({ ok: true, problem: null })]],
  ["a Jira site refused", "jira_connection_save", { baseUrl: "https://x.atlassian.net", email: "a@b.c", token: "t" }, [ok({ ok: false, problem: "Jira said 401." })]],
  ["a Jira site removed", "jira_connection_remove", { id: id(80) }, [ok({ ok: true, problem: null })]],
  ["a repository connected to Jira", "jira_connect", { repositoryId: id(2), connectionId: id(80), projectKey: "EO" }, [ok({ ok: false, problem: "No such site." })]],
  // MCP servers, skills, CLI tools.
  ["an MCP server archived", "mcp_server_archive", { id: id(4) }, [ok({ archived: false, problem: "Agents use it." })]],
  ["a secret stored", "mcp_server_set_secret", { id: id(4), name: "TOKEN", value: "v" }, [ok({ saved: true, problem: null, keychain: { available: true, warning: null } })]],
  ["a secret refused", "mcp_server_set_secret", { id: id(4), name: "TOKEN", value: "v" }, [ok({ saved: false, problem: "No keychain.", keychain: { available: false, warning: "Install a keyring." } })]],
  ["a secret cleared", "mcp_server_clear_secret", { id: id(4), name: "TOKEN" }, [ok({ cleared: false })]],
  ["a skill saved by EO's assistant", "skill_save", { name: "Rebase", body: "Rebase first." }, [ok(first("renderSkillSaved", (args) => isObject(args[0]) && args[0]["saved"] === true))], { actingAgentId: id(10) }],
  ["a skill save refused", "skill_save", { name: "Rebase", body: "Rebase first." }, [ok(first("renderSkillSaved"))]],
  ["a skill switched", "skill_set_enabled", { skillId: id(3), enabled: true }, [ok(first("renderSkillSwitched"))]],
  ["a skill switch refused", "skill_set_enabled", { skillId: id(3), enabled: true }, [ok({ skill: null, problem: "No skill has that id." })]],
  ["a skill archived", "skill_archive", { skillId: id(3) }, [ok({ archived: true })]],
  ["a skill restored", "skill_restore_version", { skillId: id(3), version: 1 }, [ok(first("renderSkillRestored"))]],
  ["a CLI tool archived", "cli_tool_archive", { id: id(5) }, [ok({ archived: false, problem: null })], { audience: "external" }],
  // Modules.
  ["a module saved", "module_save", { name: "Lint" }, [ok({ saved: true, module: MODULE, approvalWithdrawn: false, problem: null })]],
  ["a module saved, approval withdrawn", "module_save", { name: "Lint" }, [ok({ saved: true, module: { ...MODULE, testCount: 0, approvedAt: 1 }, approvalWithdrawn: true, problem: null })]],
  ["a module saved, still approved", "module_save", { name: "Lint" }, [ok({ saved: true, module: { ...MODULE, approvedAt: 1 }, approvalWithdrawn: false, problem: null })]],
  ["a module save refused", "module_save", { name: "Lint" }, [ok({ saved: false, module: null, problem: "The code does not parse." })]],
  ["a module test saved", "module_test_save", { moduleId: id(50), description: "adds", source: "x" }, [ok({ saved: true, test: { id: id(51), description: "adds", source: "expect(1).toBe(1);" }, approvalWithdrawn: true, problem: null })]],
  ["a module test deleted", "module_test_delete", { testId: id(51) }, [ok({ deleted: true, approvalWithdrawn: false, problem: null })]],
  ["module tests not run", "module_tests_run", { moduleId: id(50) }, [ok({ run: null, problem: "No module has that id." })]],
  ["a module approved", "module_approve", { moduleId: id(50) }, [ok({ approved: true, lineCoverage: 91, machineSpecific: [], problem: null })]],
  ["a module under the coverage bar", "module_approve", { moduleId: id(50) }, [ok({ approved: false, lineCoverage: 40, coverageAcknowledgementNeeded: true, problem: null })]],
  ["a module approval refused", "module_approve", { moduleId: id(50) }, [ok({ approved: false, lineCoverage: null, coverageAcknowledgementNeeded: false, problem: "A case failed." })]],
  ["a module version restored", "module_version_restore", { moduleId: id(50), version: 2 }, [ok({ restored: true, module: MODULE, version: 2, problem: null })]],
  ["a module archive refused", "module_archive", { moduleId: id(50) }, [ok({ archived: false, usedByStepCount: 2 })]],
  ["a module's secrets", "module_secrets_list", { moduleId: id(50) }, [ok({ names: ["A", "B"], overrides: [], references: [{ name: "C", scope: "step", variable: "HOME", available: true }, { name: "D", scope: "module", variable: "NOPE", available: false }] })]],
  ["a module secret set", "module_secret_set", { moduleId: id(50), name: "A", value: "v" }, [ok({ saved: true, replaced: "reference", problem: null })]],
  ["a module secret cleared", "module_secret_clear", { moduleId: id(50), name: "A" }, [ok({ cleared: true })]],
  ["environment variables", "environment_variables_list", {}, [ok({ variables: [{ name: "A", value: "1", scope: "shared" }, { name: "B", value: "secret", scope: "step" }] })]],
  ["no environment variables", "environment_variables_list", {}, [ok({ variables: [] })]],
  ["an environment variable set", "environment_variable_set", { name: "A", value: "1" }, [ok({ saved: false, problem: null })]],
  ["an environment variable cleared", "environment_variable_clear", { name: "A" }, [ok({ cleared: true })]],
  // Deletes.
  ["comments deleted", "comment_delete", { commentId: id(6) }, [ok({ deleted: true, deletedCount: 2, problem: null })]],
  ["an attachment not there", "attachment_delete", { attachmentId: id(7) }, [ok({ deleted: false, problem: null })]],
  ["a pipeline archived", "pipeline_delete", { pipelineId: "old" }, [ok({ deleted: true, archivedItemCount: 3, blockedByActiveRun: false })]],
  ["a pipeline archive an agent's run blocks", "pipeline_delete", { pipelineId: "old" }, [ok({ deleted: false, archivedItemCount: 0, blockedByActiveRun: true })]],
  // Runtimes, disks.
  ["a runtime installed", "runtime_install", { provider: "codex" }, [ok({ ok: true, problem: null })]],
  ["automatic updates", "runtime_set_automatic_updates", { provider: "codex", automaticUpdates: true }, [ok({ ok: false, problem: "Offline." })]],
  ["a runtime removed", "runtime_remove", { provider: "codex" }, [ok({ ok: false, problem: null })]],
  ["a runtime switched", "runtime_set_enabled", { provider: "codex", enabled: false }, [ok({ ok: true })]],
  ["a repository detached", "repository_remove", { id: id(2) }, [ok({ ok: true })]],
  ["a workspace detached", "workspace_remove", { id: id(9) }, [ok({ ok: false, problem: "It holds worktrees." })]],
  ["a worktree released", "worktree_release", { itemKey: "EO-1" }, [ok({ released: false, reason: "An agent is running." })]],
  // Built by hand.
  ["every runtime", "runtime_status", {}, [ok({ runtime: (first("renderRuntimes", (args) => Array.isArray(args[0]) && args[0].length > 0) as { runtime: unknown }[])[0]!.runtime }), ok({ runtime: null })]],
  ["one runtime", "runtime_status", { provider: "codex" }, [ok({ runtime: null })]],
  ["a runtime by no name", "runtime_status", { provider: "" }, []],
  ["a runtime described", "runtime_describe", { provider: "codex" }, [ok({ runtime: corpusArgs("renderRuntimeDescription", (args) => isObject(args[0]) && "id" in args[0])[0] }), ok(corpusArgs("renderRuntimeDescription", (args) => isObject(args[0]) && "id" in args[0])[1])]],
  ["a backend with no runtime", "runtime_describe", { provider: "fake" }, [ok({ runtime: null })]],
  ["a runtime status that fails", "runtime_describe", { provider: "codex" }, [{ ok: false, error: { message: "Internal error" } }]],
  ["today's spend", "spend_read", {}, [ok({ date: "2026-11-30", costCents: 120, sideCalls: [{ group: "memory", label: "Memory notes", costCents: 4 }], trialCostCents: 0 })]],
  ["a day's and a ticket's spend", "spend_read", { ticketId: ITEM, date: "2026-02-28" }, [ok({ date: "2026-02-28", costCents: 120, sideCalls: [], trialCostCents: 30 }), ok({ itemId: ITEM, costCents: 80, sideCalls: [{ group: "memory", label: "Memory notes", costCents: 2 }] })]],
  ["spend in both spellings", "spend_read", { ticketId: ITEM, itemId: ITEM }, []],
  ["spend on a day that is not one", "spend_read", { date: "2026-02-31" }, []],
  ["spend on a day written wrong", "spend_read", { date: "2026-2-3" }, []],
  ["a run's events", "run_events", { runId: id(7) }, [ok(first("renderRunEvents"))]],
  ["a run's events from a fraction", "run_events", { runId: id(7), fromSeq: 1.5 }, []],
  ["a run's events narrowed, read whole", "run_events", { runId: id(7), fromSeq: 2, limit: 1 }, [ok({ ...(first("renderRunEvents") as object), nextSeq: 3, total: 4 }), ok({ events: [{ seq: 3, ts: 1003, type: "message", payload: { summary: "Done", tokens: 1 } }], nextSeq: null, total: 4 })]],
  ["agents' attachments", "agent_attachments_list", { agentId: id(10) }, [ok({ attachments: [{ agentId: id(10), mcpServerIds: [id(4)], skillIds: [] }] }), ok({ attachments: [{ agentId: id(10), cliToolIds: [id(5)] }, { agentId: id(11), cliToolIds: [id(5)] }, { agentId: id(12), cliToolIds: [] }] })]],
  ["an attachment ticked", "agent_attachments_set", { agentId: id(10), kind: "mcpServer", id: id(4), attached: true }, [ok(corpusArgs("renderAgentAttachmentSet")[0]), ok({ servers: corpusArgs("renderAgentAttachmentSet")[1] }), ok({ skills: corpusArgs("renderAgentAttachmentSet")[2] })]],
  ["an attachment tick refused", "agent_attachments_set", { agentId: id(10), kind: "skill", id: id(3), attached: false }, [ok({ attachments: null, problem: "No agent has that id." })]],
  ["a CLI tool ticked by EO's assistant", "agent_attachments_set", { agentId: id(10), kind: "cliTool", id: id(5), attached: true }, []],
  ["a CLI tool ticked by a person's client", "agent_attachments_set", { agentId: id(10), kind: "cliTool", id: id(5), attached: true }, [ok(corpusArgs("renderAgentCliToolSet")[0]), ok({ cliTools: corpusArgs("renderAgentCliToolSet")[1] })], { audience: "external" }],
  ["Jira settings laid over", "jira_save_config", { repositoryId: id(2), createByDefault: true }, [ok({ repositories: [{ id: id(2), name: "app", jira: { fields: { customfield_1: "x" }, featureIssueType: null, storyIssueType: "Task" } }] }), ok({ ok: true, problem: null })]],
  ["Jira settings refused", "jira_save_config", { repositoryId: id(2), fields: {} }, [ok({ repositories: [{ id: id(2), name: "app", jira: { fields: null, createByDefault: false, featureIssueType: "Epic", storyIssueType: "Story" } }] }), ok({ ok: false, problem: null })]],
  ["Jira settings for no repository", "jira_save_config", { repositoryId: id(3) }, [ok({ repositories: [] })]],
  ["Jira settings that are not", "jira_save_config", { repositoryId: 4, fields: [], featureIssueType: "" }, []],
  ["guardrails laid over", "guardrails_set", { perTicketAttemptLimit: 7, interpretReplies: false }, [ok(GUARDS), ok(first("renderGuardsWritten"))]],
  ["guardrails out of range", "guardrails_set", { globalConcurrency: 0, perItemBudgetCents: 1.5, trialsFirst: "yes" }, []],
  ["guardrails in both spellings", "guardrails_set", { perTicketAttemptLimit: 7, perItemAttemptLimit: 7 }, []],
  ["an agent created", "agent_save", { name: "Vega", role: "tester", provider: "fake", instructions: "Run it." }, [ok(first("renderAgentSaved"))]],
  ["an agent create missing fields", "agent_save", { name: "Vega" }, []],
  ["an agent edited", "agent_save", { id: id(10), name: "Builder", config: { effort: null, sandboxed: true } }, [ok({ agents: [AGENT] }), ok(first("renderAgentSaved"))]],
  ["an agent's role changed", "agent_save", { id: id(10), role: "reviewer" }, [ok({ agents: [AGENT] })]],
  ["an agent nobody has", "agent_save", { id: id(19) }, [ok({ agents: [AGENT] })]],
  ["an agent save refused", "agent_save", { id: id(10) }, [ok({ agents: [AGENT] }), ok({ saved: false, agent: null, problem: "That provider is not signed in.", warning: null })]],
  ["an agent that is not one", "agent_save", { role: "Not A Role", enabled: "yes", config: { sandboxed: "no" } }, []],
  ["a project shown", "project_set_active", { id: id(1) }, [ok({ projects: [{ id: id(1), name: "App", archivedAt: null }] }), ok({ activeProjectId: id(1) })]],
  ["an archived project shown", "project_set_active", { id: id(1) }, [ok({ projects: [{ id: id(1), name: "App", archivedAt: 5 }] })]],
  ["a project nobody has shown", "project_set_active", { id: id(2) }, [ok({ projects: [] })]],
  ["a project shown by no id", "project_set_active", {}, []],
  ["a pipeline created", "pipeline_manage", { projectId: id(1), name: "Ship", icon: "boxes" }, [ok({ pipelines: [{ id: "default", name: "Default", projectId: id(1), archivedAt: null }] }), ok({ pipeline: { id: "ship", name: "Ship" }, problem: null })]],
  ["a pipeline name taken", "pipeline_manage", { projectId: id(1), name: " default " }, [ok({ pipelines: [{ id: "default", name: "Default", projectId: id(1), archivedAt: null }] })]],
  ["a pipeline renamed", "pipeline_manage", { id: "default", name: "Main" }, [ok({ pipelines: [{ id: "default", name: "Default", projectId: id(1), archivedAt: null }] }), ok({ pipeline: { id: "default", name: "Main" } })]],
  ["a pipeline with nothing to change", "pipeline_manage", { id: "default" }, []],
  ["a pipeline with no project", "pipeline_manage", { name: "Ship" }, []],
  ["a pipeline with no name", "pipeline_manage", { name: "" }, []],
  ["a pipeline saved", "pipeline_save", { pipelineId: "default", steps: [], routes: [], entryStepId: "start", restoredFrom: 3 }, [ok(first("renderPipelineSaved", (args) => isObject(args[0]) && args[0]["saved"] === true))]],
  ["a pipeline save asking to send webhooks unread", "pipeline_save", { pipelineId: "default", webhookUnattended: true }, []],
  ["a pipeline save leaving webhooks read", "pipeline_save", { pipelineId: "default", steps: [], routes: [], entryStepId: "start", webhookUnattended: false }, [ok(first("renderPipelineSaved", (args) => isObject(args[0]) && args[0]["saved"] === false))]],
  ["a memory added", "memory_add", { scope: { kind: "project", id: id(1) }, body: "  Rerun the Windows shards once.  " }, [ok({ ok: true, entry: ENTRY })]],
  ["a memory too long", "memory_add", { scope: { kind: "project", id: id(1) }, body: "x".repeat(4001) }, []],
  ["a memory with no scope", "memory_add", { scope: { kind: "repository", id: "" }, body: " " }, []],
  ["a memory edited", "memory_edit", { id: id(60), body: "Rerun once." }, [ok({ ok: true, entry: { ...ENTRY, source: { type: "run", extracted: true }, retiredAt: 1_790_000_000_500, retiredReason: null } })]],
  ["a memory retired", "memory_retire", { id: id(60) }, [ok({ ok: true, entry: { ...ENTRY, source: { type: "run" }, retiredAt: 1_790_000_000_500, retiredReason: "edited" } })]],
  ["a memory restore refused", "memory_restore", { id: id(60) }, [ok({ ok: false, problem: "No memory has that id." })]],
  ["a consolidation restored", "memory_consolidation_restore", { consolidationId: id(61) }, [ok(first("renderMemoryConsolidationRestored", (args) => isObject(args[0]) && Array.isArray(args[0]["entries"]) && args[0]["entries"].length > 0)), ok({ entries: (first("renderMemoryConsolidationRestored", (args) => isObject(args[0]) && Array.isArray(args[0]["entries"]) && args[0]["entries"].length > 0) as { entries: unknown[] }).entries })]],
  ["a consolidation restored, not read back", "memory_consolidation_restore", { consolidationId: id(61) }, [ok(first("renderMemoryConsolidationRestored", (args) => isObject(args[0]) && Array.isArray(args[0]["entries"]) && args[0]["entries"].length > 0)), { ok: false, error: { message: "The database is closed." } }]],
  ["a consolidation restore refused", "memory_consolidation_restore", { consolidationId: id(61) }, [ok({ ok: false, problem: "Already restored." })]],
  ["a job deleted", "job_delete", { jobId: id(40), archiveItems: true }, [ok({ job: JOB, occurrences: [] }), ok({ deleted: true, archivedItemCount: 2 })], { audience: "external" }],
  ["a conversation's job not deleted", "job_delete", { jobId: id(40) }, [ok({ job: null, occurrences: [] })], { audience: "external" }],
  ["a job delete by no id", "job_delete", { jobId: "", archiveItems: 1 }, [], { audience: "external" }],
  // W8 LC-1: `job_create` and `job_update`, their own schema's refusals by path among them.
  ["a manual job created", "job_create", { projectId: id(1), name: "Nightly", trigger: { kind: "manual" }, pipelineId: "default", template: { type: "developer:story", title: "{{job}} for {{date}}" } }, [ok({ job: JOB, problem: null, notice: null })], { audience: "external" }],
  [
    "a schedule job created, with a notice",
    "job_create",
    { name: "Weekly", trigger: { kind: "schedule", schedule: { kind: "weekly", weekday: 1, hour: 9, minute: 30 }, timeZone: "Europe/London" }, pipelineId: "default", template: { type: "developer:story", title: "Week", body: null }, budgetPerOccurrenceCents: null, maxItemsPerHour: 2, runsOn: "device", workspaceId: null, extra: true },
    [ok({ job: { ...JOB, name: "Weekly" }, problem: null, notice: "Its pipeline's entry rules run on each firing." })],
    { audience: "external" },
  ],
  ["a watch job created", "job_create", { name: "Watcher", trigger: { kind: "watch", moduleId: id(50), everyMinutes: 15 }, pipelineId: "default", template: { type: "developer:story", title: "Seen" } }, [ok({ job: { ...JOB, name: "Watcher" }, problem: null })], { audience: "external" }],
  ["a job create refused by the command", "job_create", { name: "Nightly", trigger: { kind: "manual" } }, [ok({ job: null, problem: "A job needs a pipeline to file on." })], { audience: "external" }],
  ["a job create refused by the command, no problem", "job_create", { name: "Nightly", trigger: { kind: "manual" } }, [ok({ job: null, problem: null })], { audience: "external" }],
  ["a job create the channel fails", "job_create", { name: "Nightly", trigger: { kind: "manual" } }, [{ ok: false, error: { message: "The database is closed." } }], { audience: "external" }],
  ["a webhook job not made over MCP", "job_create", { name: "Hook", trigger: { kind: "webhook", path: "hook-one", secret: "s" } }, [], { audience: "external" }],
  ["a job create with no trigger", "job_create", { name: "Nightly" }, [], { audience: "external" }],
  ["a job create with a trigger that is not one", "job_create", { name: "Nightly", trigger: "manual" }, [], { audience: "external" }],
  [
    "a job create refused field by field",
    "job_create",
    { projectId: 3, name: "  ", trigger: { kind: "schedule", schedule: { kind: "daily", hour: 24, minute: 1.5 }, timeZone: "", catchUpWithinMinutes: -1 }, template: { type: "", title: 4, body: 5 }, budgetPerOccurrenceCents: -2, maxItemsPerHour: 0, runsOn: "cloud", workspaceId: 6 },
    [],
    { audience: "external" },
  ],
  ["a job create with a schedule that is not one", "job_create", { name: "N", trigger: { kind: "schedule", schedule: { kind: "hourly" }, timeZone: "UTC" } }, [], { audience: "external" }],
  ["a job create with a watch that is not one", "job_create", { name: "N", trigger: { kind: "watch", moduleId: "", inputs: [], everyMinutes: 0, waitWhileOpen: "no" } }, [], { audience: "external" }],
  ["a job create with no arguments", "job_create", undefined, [], { audience: "external" }],
  ["a job renamed", "job_update", { jobId: id(40), name: "Nightly two" }, [ok({ job: JOB, occurrences: [] }), ok({ job: { ...JOB, name: "Nightly two" }, problem: null })], { audience: "external" }],
  ["a job's trigger changed", "job_update", { jobId: id(40), trigger: { kind: "schedule", schedule: { kind: "cron", expression: "0 9 * * 1" }, timeZone: "UTC" }, runsOn: "server" }, [ok({ job: JOB, occurrences: [] }), ok({ job: JOB, problem: null, notice: "Saved." })], { audience: "external" }],
  ["a job update refused by the command", "job_update", { jobId: id(40), pipelineId: null }, [ok({ job: JOB, occurrences: [] }), ok({ job: null, problem: "That pipeline cannot run it." })], { audience: "external" }],
  ["a conversation's job not changed", "job_update", { jobId: id(40), name: "Other" }, [ok({ job: null, occurrences: [] }), ok({ job: null, problem: "That job is a conversation's." })], { audience: "external" }],
  ["a job update whose read fails", "job_update", { jobId: id(40), name: "Other" }, [{ ok: false, error: { message: "The database is closed." } }], { audience: "external" }],
  ["a job made a webhook job", "job_update", { jobId: id(40), trigger: { kind: "webhook", mapping: { title: "/title" } } }, [ok({ job: JOB, occurrences: [] })], { audience: "external" }],
  [
    "a webhook job's mapping changed",
    "job_update",
    { jobId: id(40), trigger: { kind: "webhook", path: "hook-one", mapping: { title: "/title", spec: { size: "/size" } } } },
    [ok({ job: { ...JOB, trigger: WEBHOOK }, occurrences: [] }), ok({ job: { ...JOB, trigger: WEBHOOK }, problem: null })],
    { audience: "external" },
  ],
  ["a webhook job made manual", "job_update", { jobId: id(40), trigger: { kind: "manual" } }, [ok({ job: { ...JOB, trigger: WEBHOOK }, occurrences: [] })], { audience: "external" }],
  ["a webhook job moved", "job_update", { jobId: id(40), trigger: { kind: "webhook", path: "hook-two" } }, [ok({ job: { ...JOB, trigger: WEBHOOK }, occurrences: [] })], { audience: "external" }],
  ["a webhook job's secret replaced", "job_update", { jobId: id(40), trigger: { kind: "webhook", secret: "another" } }, [ok({ job: { ...JOB, trigger: WEBHOOK }, occurrences: [] })], { audience: "external" }],
  ["a job update refused field by field", "job_update", { jobId: "", name: "", trigger: { kind: "webhook", path: 1, mapping: { title: 2, spec: { a: 3 } } }, template: null, maxItemsPerHour: 1.5 }, [], { audience: "external" }],
  ["a job update with a trigger of no kind", "job_update", { jobId: id(40), trigger: { kind: "from-discussion" } }, [], { audience: "external" }],
  ["a job create by EO's own assistant", "job_create", { name: "Nightly", trigger: { kind: "manual" } }, []],
];

const m1c: Case[] = M1C.map(([what, tool, args, answers, overrides]) => ({ what, ask: ask(tool, args, overrides ?? {}), answers }));

// ── Recording ────────────────────────────────────────────────────────

let handle: DbHandle;

beforeAll(() => {
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

/**
 * The keys of a payload its channel would have filled in itself: each one the channel's request
 * schema, given the payload without it, puts back with the same value.
 *
 * A tool whose arguments are renamed (`ticketId`) parses them with its channel's schema before it
 * dispatches, so its payload carries every `.default(...)` that schema has; the core renames the
 * keys and hands the call to the channel, whose own check fills the same defaults in (rust/CORE.md,
 * "Where W8 stands (M1b)"). The replay lets the core leave out exactly these.
 */
function defaulted(channel: string, payload: unknown): string[] {
  if (payload === null || typeof payload !== "object" || Array.isArray(payload)) return [];
  const schema = ipcContract[channel as IpcChannel].request;
  const fields = payload as Record<string, unknown>;
  return Object.keys(fields).filter((key) => {
    const without = Object.fromEntries(Object.entries(fields).filter(([other]) => other !== key));
    const parsed = schema.safeParse(without);
    return parsed.success && parsed.data !== null && typeof parsed.data === "object" && JSON.stringify((parsed.data as Record<string, unknown>)[key]) === JSON.stringify(fields[key]);
  });
}

async function record(entry: Case): Promise<Recorded> {
  const answers = [...entry.answers];
  const recorded: Recorded = {
    what: entry.what,
    ask: entry.ask,
    refuses: entry.refuses ?? null,
    dispatches: [],
    refused: [],
    observed: [],
    noted: [],
  };
  noted.length = 0;
  const answer = remoteToolAnswer({
    db: handle.db,
    callCore: (method, args) => {
      expect(method).toBe("core.mcp.dispatch");
      const { channel, payload } = args as { channel: string; payload?: unknown };
      const next = answers.shift();
      if (next === undefined) throw new Error(`${entry.what}: nothing scripted for ${channel}`);
      const sent = payload === undefined ? undefined : (JSON.parse(JSON.stringify(payload)) as unknown);
      const left = defaulted(channel, sent);
      recorded.dispatches.push({ channel, ...(sent === undefined ? {} : { payload: sent }), ...(left.length === 0 ? {} : { defaulted: left }), answer: next });
      return Promise.resolve(next);
    },
    refuseCall: (tool, args) => {
      recorded.refused.push({ tool, args });
      const refuses = entry.refuses ?? null;
      if (refuses !== null && typeof refuses === "object") throw new Error(refuses.throws);
      return refuses;
    },
    observeCall: (tool, args, data) => {
      recorded.observed.push({ tool, args, data });
    },
  });
  try {
    recorded.result = JSON.parse(JSON.stringify(await answer(entry.ask))) as unknown;
  } catch {
    recorded.throws = true;
  }
  expect(answers, `${entry.what}: answers left unasked`).toEqual([]);
  recorded.noted = [...noted];
  return recorded;
}

it("answers every tool the core runs, and every branch of the host under them, as the TypeScript does", async () => {
  const recorded: Recorded[] = [];
  for (const entry of [...perTool, ...host, ...m1c]) recorded.push(await record(entry));

  // Each tool the core runs reached its channel and answered with words, not a refusal of its arguments.
  for (const entry of recorded.slice(0, perTool.length)) {
    expect(entry.dispatches.length, `${entry.what} reached no channel`).toBeGreaterThan(0);
    expect(entry.throws, `${entry.what} threw`).toBeUndefined();
  }

  // `aliasUse`: the setting before and after one call, at a fixed time.
  const { recordToolCall } = await vi.importActual<typeof AliasUse>("../mcpHost/aliasUse.js");
  const at = Date.parse("2026-11-30T12:00:00.000Z");
  const earlier = (minutes: number): string => new Date(at - minutes * 60_000).toISOString();
  const nine = Array.from({ length: 8 }, (_, n) => ({ client: `client ${n}`, lastToolName: "items_list", lastCalledAt: earlier(n + 1), spellings: {} }));
  const transitions: { stored: unknown; client: string; tool: string; now: number }[] = [
    { stored: undefined, client: "Claude Code", tool: "ticket_get", now: at },
    { stored: undefined, client: "   ", tool: "items_list", now: at },
    { stored: [{ client: "Claude Code", lastToolName: "ticket_get", lastCalledAt: earlier(5), spellings: { item_get: "ticket_get" } }], client: " Claude Code ", tool: "item_get", now: at },
    { stored: [{ client: "Codex", lastToolName: "engine_status", lastCalledAt: earlier(5), spellings: {} }], client: "Claude Code", tool: "tickets_list", now: at },
    { stored: nine, client: "a ninth", tool: "engine_status", now: at },
    { stored: [{ client: "Codex", lastToolName: 3, lastCalledAt: earlier(5), spellings: {} }, "junk", null, { client: "Old", lastToolName: "x", lastCalledAt: earlier(9), spellings: null }], client: "Codex", tool: "engine_status", now: at },
    { stored: { not: "an array" }, client: "Codex", tool: "items_list", now: at },
    {
      stored: [
        { client: "B", lastToolName: "x", lastCalledAt: earlier(2), spellings: { item_get: "item_get" } },
        { client: "A", lastToolName: "x", lastCalledAt: earlier(1), spellings: {} },
        { client: "C", lastToolName: "x", lastCalledAt: earlier(3), spellings: ["ticket_get"] },
      ],
      client: "C",
      tool: "ticket_move",
      now: at,
    },
  ];
  const aliasUse = transitions.map((transition) => {
    if (transition.stored === undefined) clearSetting(handle.db, "mcp.aliasUse");
    else setSetting(handle.db, "mcp.aliasUse", transition.stored);
    recordToolCall(handle.db, transition.client, transition.tool, new Date(transition.now));
    return { ...transition, after: getSetting<unknown>(handle.db, "mcp.aliasUse", null) };
  });

  holdTo("ported-mcp-tools.json", { calls: recorded, aliasUse });
});
