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
 * One tool per case for every tool the core runs, then the host's own branches. A call whose
 * renderer or `refuseCall` throws is recorded as `throws`: the ask fails, in both.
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
  for (const entry of [...perTool, ...host]) recorded.push(await record(entry));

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
