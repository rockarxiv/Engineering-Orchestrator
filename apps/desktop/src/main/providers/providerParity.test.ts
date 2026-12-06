import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { SDKMessage, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import {
  ADMIN_MCP_SERVER_NAME,
  LOCAL_PERSON_ID,
  actionDefinitionOutputSchema,
  ATTACHMENT_ADD_TOOL_NAME,
  developerRegistry,
  eoToolName,
  isThreadNotFound,
  isTurnNotEnded,
  MEMORY_NOTE_REPLACES,
  MEMORY_NOTE_TOOL_NAME,
  MEMORY_READ_TOOL_NAME,
  outputSchemaFor,
  REPOSITORY_CHECKOUT_TOOL_NAME,
  validateActionResult,
  type AgentEvent,
  type AgentForkResult,
  type AgentProviderResumeOptions,
  type AgentProvider,
  type CallFence,
  type AgentSandbox,
  type AgentWriteAnswer,
  type AgentWriteRequest,
  type DebugSent,
  McpServerDraftSchema,
  type McpServer,
  type RunProcessScope,
  type Registry,
  type Skill,
  type SkillGivenBefore,
  type SkillScope,
  type ThreadNotFoundError,
  type Uuid,
  SKILL_READ_TOOL_NAME,
  SKILL_WRITE_TOOLS,
} from "@eo/core";
import { afterEach, describe, expect, it, vi } from "vitest";
import { assembleSeedContext, type ContextRepositoryInput } from "@eo/engine";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { adminDeliveryFor, adminDispatchFor, type AdminMcpDelivery, type AdminMcpDispatch } from "../agentAttachments/adminDelivery.js";
import { agentSpawnEnvironment, resolveCliToolPath } from "../agentAttachments/cliTools.js";
import { readToolDirectoryServers, TOOL_PLUGIN_NAME, writeToolDirectory } from "../agentAttachments/pluginDirectory.js";
import { attachmentEnvironment } from "../agentAttachments/serverEnvironment.js";
import { skillChangesSection } from "../agentAttachments/skillChanges.js";
import { skillReadAnswer } from "../agentAttachments/worktreeSkills.js";
import { attachmentsForRun } from "../db/repos/agentAttachmentsRepo.js";
import { getMessage, insertAttachments, insertMessage, listAgents, saveMcpServer, setAgentAttachment } from "../db/repos/index.js";
import { createTestItem, openMigratedTestDb, openMigratedTestDbAt } from "../db/testHelpers.js";
import { codexServerSecretReader, packSearchNudge } from "../engine.js";
import { storeMcpServerSecret } from "../mcp/serverSecrets.js";
import { startAgentWriteBridge } from "../mcp/writeBridge.js";
import { windowsTreeKill } from "../process/processTree.js";
import { agentSpawnPath, resetSearchPathForTests, resolveSearchPath } from "../process/searchPath.js";
import { setRunScopes, type RunScopes } from "../process/runScope.js";
import { agentRunVariables, storeVariable } from "../modules/secrets.js";
import { readOrganisationSecretEntry, storeOrganisationSecret } from "../policy/organisationSecrets.js";
import type { SecretStore } from "../secrets/store.js";
// @ts-expect-error — the service is plain JavaScript, deliberately: it ships
// unbundled because Codex spawns it by path.
import { createEoMcpService, parseMemoryScopes } from "../mcp/eoServer.mjs";
import { renderMemorySection } from "../memory/selection.js";
import { renderMemoryWritingSection } from "../memory/writing.js";
import { clearHandlerRegistry } from "../ipc/registry.js";
import { TOOLS } from "../mcpHost/catalog.js";
import { toolsFor } from "../mcpHost/gate.js";
import { createAdminMcpHost } from "../mcpHost/admin.js";
import { fakePlatform } from "../testing/platform.js";
import { SANDBOX_HIDDEN, stubSandboxEnvironment } from "../testing/sandboxEnvironment.js";
import { adminToolOf } from "../roles/pipelineRead.js";
import { answerActions, ASSIST_ANSWER_WITH_MAPS, ASSIST_ANSWER_WITH_TRIAL, ASSIST_ANSWERS_WITH_CARDS, claudeViolations, openAiStrictViolations } from "../testing/answerSchemas.js";
import { allGone, descendantPids, DESCENDANTS_SNIPPET, owed, sweepUp } from "../testing/escapingDescendants.js";
import { fakeAppServer, note, type FakeAppServerScenario } from "../testing/fakeCodexAppServer.js";
import { CLAUDE_AUTH_ERRORS, CODEX_AUTH_ERRORS } from "../testing/authErrorFixtures.js";
import { nodeScript } from "../testing/nodeScript.js";
import { createClaudeProvider as createTypeScriptClaudeProvider, type ClaudeProviderOptions } from "./claude.js";
import { ProviderHost, rustClaudeProvider, rustCodexProvider, rustProviderHostPath } from "./rustProvider.js";
import { claudeProcesses } from "./claudeProcess.js";
import { codexClientOptions, codexSideCallClientOptions, createCodexProvider } from "./codex.js";
import { CodexClient, dropWarmCodexThread } from "./codexClient.js";
import { qualifyForSpelling, type SearchNudge } from "./searchNudge.js";
import { capturingProvider } from "./sentCapture.js";
import { createUsageTally, type ThreadUsage } from "../supervisor/usageTally.js";

// A warm Codex process is kept across clients by design; no case inherits another's.
afterEach(() => dropWarmCodexThread());

/**
 * One list of capabilities, and both adapters held to it (EO-380).
 *
 * `transcriptParity.test.ts` holds the two adapters to one transcript.
 * Nothing held them to one set of *capabilities*, and that is how ten
 * gaps built up (ASK-21) while `claude.test.ts` and `codex.test.ts` each
 * passed: every one of those files asks whether its own adapter does
 * what its own adapter was written to do, and a capability one backend
 * never got is, in that backend's file, simply a test nobody wrote.
 *
 * So the list is the thing here, and it is one list. `CAPABILITIES`
 * names each capability once, with the single observation both backends
 * must produce for it. Each adapter then has to say how it is driven to
 * that observation against a stub of its own backend — the Claude SDK's
 * `query`, and a `codex app-server` child process speaking the protocol
 * (`testing/fakeCodexAppServer.ts`) under the real `CodexClient`. The
 * expectation is written once and is not the adapter's to adjust.
 *
 * **To add a capability, add an entry to `CAPABILITIES`.** The suite
 * then fails twice — once for each backend, by name — until both have a
 * proof that produces the entry's observation. That is the whole
 * mechanism, and "the suite refuses a capability only one backend can
 * prove" at the foot of this file is the test that it is not a
 * tautology. `PROOFS` is also typed against the list, so the same
 * omission is a compile error; the runtime failure is the one that
 * counts, because Vitest does not typecheck.
 *
 * **What is compared.** The events a person, a budget or the supervisor
 * reads — which events, in what order, ending in what — or, where the
 * capability is not an event, what crossed to the backend. Fields only
 * one backend can fill in are left out of the observation where they are
 * allowed to differ, and each such place says so beside the proof: the
 * name of a plan window (`five_hour`, `5_hour`), the prefix a
 * plugin-delivered server is registered under, the words of an
 * interruption.
 *
 * **What is not here.** Whether either backend itself behaves. That is
 * the `*.live.test.ts` files' question; this one is about the two
 * adapters agreeing, which a stub can settle and a live run cannot keep
 * settled.
 */

/**
 * How each recorded turn ended (EO-797), each distinct ending once: one
 * entry per list is every case ending the same way. Whether a failure
 * that is not about signing in is retryable is each backend's own word
 * and differs between them, so only the sign-in failures say.
 */
function signInsObserved(signIn: readonly AgentEvent[][], notSignIn: readonly AgentEvent[][]): unknown {
  const ending = (events: readonly AgentEvent[]) => events.find((event) => event.type === "result" || (event.type === "error" && event.fatal !== false));
  const distinct = (endings: unknown[]) => [...new Set(endings.map((value) => JSON.stringify(value)))].map((value) => JSON.parse(value) as unknown);
  return {
    signIn: distinct(signIn.map((events) => {
      const ended = ending(events);
      return ended?.type === "error" ? { kind: "error", signIn: ended.signIn === true, retryable: ended.retryable } : { kind: ended?.type ?? "none" };
    })),
    notSignIn: distinct(notSignIn.map((events) => {
      const ended = ending(events);
      return ended?.type === "error" ? { kind: "error", signIn: ended.signIn === true } : { kind: ended?.type ?? "none" };
    })),
  };
}

/** What the supervisor makes of a turn — the reading in `processStream` (`runSupervisor.ts`), restated. */
type Outcome = { kind: "result"; data: unknown } | { kind: "error"; message: string } | { kind: "none" };

/**
 * A run ends on the first `result`, or on the first error that is not
 * marked non-fatal (EO-369), whichever the stream says first.
 */
function outcomeOf(events: readonly AgentEvent[]): Outcome {
  for (const event of events) {
    if (event.type === "result") return { kind: "result", data: event.data };
    if (event.type === "error" && event.fatal !== false) return { kind: "error", message: event.message };
  }
  return { kind: "none" };
}

const RESETS_AT = 1_791_472_136;

/**
 * A run's environment variables (EO-487), each of the reserved names set
 * to a value EO must not end up with. `REGION` is the one a run is meant
 * to see; every other one is a name EO sets for the run itself.
 */
const RUN_VARIABLES = (region: string) => ({
  REGION: region,
  // A computed key, so this is an own property named `__proto__` — a
  // name a variable may have, and one a plain object swallows on
  // assignment — and not this object's prototype.
  ["__proto__"]: "a-variable-called-proto",
  PATH: "/from/a/variable/bin",
  HOME: "/from/a/variable/home",
  ANTHROPIC_API_KEY: "key-from-a-variable",
  CODEX_HOME: "/from/a/variable/codex-home",
  EO_ADMIN_TOKEN: "bearer-from-a-variable",
  EO_SEARCH_HOOK_URL: "http://from-a-variable/",
  GITHUB_TOKEN: "token-from-a-variable",
});

/** The PATH an agent's CLI is spawned with (EO-906): EO's search PATH, or the inherited one on Windows. */
const spawnPath = (): string | undefined => agentSpawnPath() ?? process.env["PATH"];

/** What the launch environment says about EO's own names, given `RUN_VARIABLES` — one shape for both backends. */
function keepsItsOwn(env: Record<string, string | undefined> | undefined, backendCredentialOrHome: boolean) {
  return {
    PATH: env?.["PATH"] === spawnPath(),
    HOME: env?.["HOME"] === process.env["HOME"],
    backendCredentialOrHome,
    adminBearer: env?.["EO_ADMIN_TOKEN"]?.startsWith("turn-bearer-") === true,
    attachedServerValue: env?.["GITHUB_TOKEN"] === SECRET,
    // No hook on these turns, so EO sets nothing under the name — and a
    // variable must not set it either.
    searchHook: env?.["EO_SEARCH_HOOK_URL"] === process.env["EO_SEARCH_HOOK_URL"],
  };
}
const SECRET = "ghp_parity_secret_value";
const VERDICT_SCHEMA = { type: "object", properties: { verdict: { type: "string" } }, required: ["verdict"] };
/** `note` is the field an agent may leave out. */
const OPTIONAL_NOTE_SCHEMA = { type: "object", properties: { verdict: { type: "string" }, note: { type: "string" } }, required: ["verdict"] };

/**
 * The capabilities, and what each must look like from above the adapter.
 *
 * `same` is the observation. It is compared whole, with `toEqual`, to
 * what each backend's proof returns — so two backends that both pass
 * have, by construction, produced the same thing.
 */
/** The run a turn's processes are scoped to, and the memory they may use (EO-738). */
const RUN_SCOPE = { runId: "019a0000-0000-7000-8000-000000000738", memoryMaxMb: 2_048 };
/** A warm-up's scope (EO-738): filed under its conversation, at the same limit as the run that adopts it. */
const WARM_SCOPE = { runId: "warm:019a0000-0000-7000-8000-000000000739", memoryMaxMb: 2_048 };

/** The item's own files the "reading the item's own files" row reads (EO-703): a text file and an image, by id. */
const ITEM_TEXT_ID = "019a0000-0000-7000-8000-000000000703";
const ITEM_IMAGE_ID = "019a0000-0000-7000-8000-000000000704";
const ITEM_TEXT_BYTES = "The limit is 100 requests a minute.";

/** A file posted with a message, and the one sentence both backends must say about it (EO-395). */
const SCREENSHOT = { id: "attachment-1", kind: "image", name: "screen.png", mimeType: "image/png", size: 8, origin: "eo", synchronizationState: "local" } as const;
const FILE_NOTE =
  "Attachments (metadata only; use attachment_read for content):\n- ID: attachment-1; name: screen.png; MIME type: image/png; size: 8 bytes; origin: eo; synchronization state: local";

/**
 * The tools that write through EO (EO-543), each with a call an agent makes and
 * what EO answers it with — in words simple enough to read back out of a
 * JSON rendering, since that is what an agent on Claude is shown.
 */
const AGENT_WRITES: { tool: AgentWriteRequest["tool"]; args: Record<string, unknown>; answer: AgentWriteAnswer }[] = [
  { tool: "comment", args: { body: "Taking the token-bucket approach." }, answer: { ok: true, text: "Comment posted. Continue with your work.", data: { commentId: "c-1" } } },
  { tool: "attachment_add", args: { paths: ["shot.png"], caption: "The screen." }, answer: { ok: true, text: "EO attached shot.png to the ticket in comment c-2.", data: { commentId: "c-2" } } },
  // With the entry it replaces (EO-594), which EO is handed as the agent wrote it.
  { tool: "memory_note", args: { scope: "project", text: "Run pnpm install before the tests.", replaces: ["m-0"] }, answer: { ok: true, text: "EO noted this in the memory of Project: Payments. These active entries in that scope are close to it, closest first:\n- `m-9`: Run pnpm install before running the tests.", data: { entryId: "m-1" } } },
  // Through the same bridge, though what it makes is a checkout rather than a row (EO-633).
  { tool: "repository_checkout", args: { repository: "web", branch: "release/2.4" }, answer: { ok: true, text: "EO checked out `release/2.4` of web at /repos/web/.git/eo-references/EO-1/release%2F2.4, detached at 0a1b2c3.", data: { commit: "0a1b2c3" } } },
  // Preparing a module change (EO-813), listed because the turn's address
  // says it is a chat's: it reaches EO only if the adapter delivered the
  // address whole, its listing hint included.
  { tool: "module_change_prepare", args: { moduleId: "m-1" }, answer: { ok: true, text: "EO staged Deploy under staging id s-1.", data: { stagingId: "s-1" } } },
  { tool: "module_change_edit", args: { stagingId: "s-1", file: "module.js", edits: [{ old_text: "a", new_text: "b" }] }, answer: { ok: true, text: "EO changed module.js in staging s-1.", data: { stagingId: "s-1" } } },
  { tool: "module_change_freeze", args: { stagingId: "s-1", summary: "Names the stage." }, answer: { ok: true, text: "EO froze this change to Deploy as proposal p-1.", data: { proposalId: "p-1" } } },
];

/** What every one of them comes to, in either mode, on either backend. */
const AGENT_WRITES_HOLD = Object.fromEntries(
  AGENT_WRITES.map(({ tool, args }) => [tool, { reachedEo: { itemId: "item-1", request: { tool, args } }, recorded: { name: tool, args }, answered: { joinedToTheCall: true, toldWhatEoSaid: true } }]),
);

/**
 * Drives one backend through the three writes, in one mode (EO-543).
 *
 * `launch` runs a turn with the given options and hands back the
 * environment the backend was told to start the `eo` server with;
 * `report` runs a turn in which the backend reports each call and the
 * answer it got, in the mode's shape, and hands back the events. Between
 * them, each call is made against the real service built from that
 * environment — so it reaches EO only if the adapter delivered the
 * bridge — and the service's real answer is what the backend reports.
 */
async function agentWritesIn(
  mode: "text" | "structured",
  launch: (turn: Record<string, unknown>) => Promise<Record<string, string> | undefined>,
  report: (calls: { id: string; tool: string; args: unknown; result: EoToolResult }[], mode: "text" | "structured") => Promise<AgentEvent[]>,
): Promise<unknown> {
  const asked: { itemId: string; request: AgentWriteRequest }[] = [];
  const bridge = await startAgentWriteBridge(async (itemId, request) => {
    asked.push({ itemId, request });
    return AGENT_WRITES.find((write) => write.tool === request.tool)!.answer;
  });
  try {
    const env = (await launch({ attachFrom: ATTACH_FROM, memoryScopes: [...MEMORY_SCOPES], writeBridge: { ...bridge.tokenFor("item-1"), moduleChanges: true } })) ?? {};
    const eo = (createEoMcpService as (options: Record<string, unknown>) => { handle(request: unknown): Promise<{ result: EoToolResult }>; close(): void })({
      dbPath: undefined,
      enableCommentTool: env["EO_MCP_COMMENT_ENABLED"] === "1",
      runId: env["EO_MCP_RUN_ID"] ?? null,
      runDirectory: env["EO_MCP_RUN_DIRECTORY"] ?? null,
      memoryScopes: (parseMemoryScopes as (raw: unknown) => unknown[])(env["EO_MCP_MEMORY_SCOPES"]),
      enableMemoryNote: env["EO_MCP_MEMORY_NOTE_ENABLED"] === "1",
      writeBridge: env["EO_MCP_WRITE_BRIDGE"] === undefined ? null : JSON.parse(env["EO_MCP_WRITE_BRIDGE"]),
    });
    const calls: { id: string; tool: string; args: unknown; result: EoToolResult }[] = [];
    try {
      for (const [index, { tool, args }] of AGENT_WRITES.entries()) {
        const { result } = await eo.handle({ jsonrpc: "2.0", id: index, method: "tools/call", params: { name: tool, arguments: args } });
        calls.push({ id: `call-${String(index)}`, tool, args, result });
      }
    } finally {
      eo.close();
    }
    const events = await report(calls, mode);
    return Object.fromEntries(
      AGENT_WRITES.map(({ tool, answer }, index) => {
        const call = events.find((event): event is Extract<AgentEvent, { type: "tool_call" }> => event.type === "tool_call" && event.name === tool);
        const result = events.find((event): event is Extract<AgentEvent, { type: "tool_result" }> => event.type === "tool_result" && event.callId === call?.callId);
        return [
          tool,
          {
            reachedEo: asked[index] ?? null,
            recorded: call ? { name: call.name, args: call.args } : null,
            // A `structured` answer is its JSON, where the lines of a longer text are escaped.
            answered: { joinedToTheCall: result !== undefined && call?.callId !== undefined, toldWhatEoSaid: result !== undefined && answer.ok && (result.output.includes(answer.text) || result.output.includes(JSON.stringify(answer.text).slice(1, -1))) },
          },
        ];
      }),
    );
  } finally {
    await bridge.close();
  }
}

/** A tool's answer as the `eo` service returns it. */
type EoToolResult = { isError?: boolean; content: { type: string; text?: string }[]; structuredContent?: Record<string, unknown> };

/** The answers the "memory used in an answer" row reads (EO-597): an implement and a review, as either backend's agent writes them less `memoryUsed`. */
const IMPLEMENT_ANSWER = { branch: "eo/EO-1", summary: "Did the work.", files_changed: [], tests_run: true, handoff: "Nothing to flag." };
const REVIEW_ANSWER = { verdict: "approve", feedback: "Looks right." };
const MEMORY_USED_SCHEMAS = { implement: outputSchemaFor(developerRegistry(), "implement")!, review: outputSchemaFor(developerRegistry(), "review")! };
/**
 * The answers the "pull request comment plans" row reads (EO-760): a plan,
 * a request for changes to it, an approval of it, and an implement answer
 * with the replies the step answering on the pull request posts.
 */
const PLAN_ANSWER = {
  summary: "Rename the helper; no changelog.",
  comments: [
    { comment_id: "review-comment:11", change: "Rename `a` to `total`.", reply: "Renamed it." },
    { comment_id: "issue-comment:12", change: null, reply: "No changelog for internal changes." },
  ],
};
const PLAN_REJECTED = { verdict: "reject", feedback: "Close.", blocking_issues: ["The reply to issue-comment:12 does not answer it."] };
const PLAN_APPROVED = { verdict: "approve", feedback: "Fine." };
const IMPLEMENT_WITH_REPLIES = { ...IMPLEMENT_ANSWER, replies: [{ comment_id: "review-comment:11", reply: "Renamed `a` to `total`." }] };
const COMMENT_PLAN_SCHEMAS = {
  plan: outputSchemaFor(developerRegistry(), "plan_comment_response")!,
  planReview: outputSchemaFor(developerRegistry(), "review_plan")!,
  implement: MEMORY_USED_SCHEMAS.implement,
};
/** What each of the three answers is read for, which the schema that crossed has to declare. */
const COMMENT_PLAN_FIELDS: Record<keyof typeof COMMENT_PLAN_SCHEMAS, readonly string[]> = {
  plan: ['"comment_id"', '"change"', '"reply"'],
  planReview: ['"blocking_issues"', '"needs_user_input"'],
  implement: ['"replies"', '"comment_id"'],
};
const commentPlanDeclared = (name: string, schema: unknown): boolean => {
  const text = JSON.stringify(schema ?? null);
  return (COMMENT_PLAN_FIELDS[name as keyof typeof COMMENT_PLAN_SCHEMAS] ?? ["\u0000"]).every((field) => text.includes(field));
};

/** How many times a schema that crossed to a backend declares `memoryUsed`. */
const memoryUsedDeclared = (schema: unknown): number => JSON.stringify(schema ?? null).match(/"memoryUsed":\{/g)?.length ?? 0;

/** The answer as a backend hands it back in each mode: its text, or its structured part rendered as JSON. */
const textOfResult = (result: EoToolResult): string => result.content.map((block) => block.text ?? "").join("\n");
const structuredOfResult = (result: EoToolResult): string => JSON.stringify(result.structuredContent ?? {});

/**
 * Two command-line tools EO found installed at dispatch (EO-820), one
 * whose description a person wrote over three lines and one on one,
 * and the section both backends must open the thread with.
 */
const FOUND_CLI_TOOLS = [
  { command: "gh", description: "GitHub's own CLI.\nUse it for pull requests,\n\n  issues and CI runs.", path: "/usr/bin/gh" },
  { command: "psql", description: "Talks to the staging database.", path: "/opt/pg/bin/psql" },
];
const CLI_TOOLS_SECTION = [
  "## Command-line tools",
  "",
  "These command-line tools are installed on this machine.",
  "You may run them through your shell when they fit what you are doing:",
  "",
  "- `gh` — GitHub's own CLI. Use it for pull requests, issues and CI runs. (`/usr/bin/gh`)",
  "- `psql` — Talks to the staging database. (`/opt/pg/bin/psql`)",
].join("\n");
/** The Command-line tools section of a prompt, to its end, or null when it has none. */
const cliToolsSectionOf = (prompt: string): string | null => {
  const at = prompt.indexOf("## Command-line tools");
  return at === -1 ? null : prompt.slice(at);
};

/**
 * One turn's sandbox (EO-934), as the dispatch works it out for a linked
 * worktree at `/tmp/wt` with one extra writable path. A hidden path with a
 * dot in it, as `~/.ssh` always has.
 */
const SANDBOX: AgentSandbox = {
  writable: ["/tmp/wt", "/repo/.git/worktrees/wt", "/repo/.git/objects", "/repo/.git/refs", "/repo/.git/logs", "/home/me/.npm"],
  // EO's own list for the machine `stubSandboxEnvironment` sets up, which
  // both adapters work out again from the environment they launch with.
  hidden: SANDBOX_HIDDEN,
  withheld: ["GH_TOKEN", "GITHUB_TOKEN", "SSH_AUTH_SOCK", "DBUS_SESSION_BUS_ADDRESS"],
};

/** The shell a sandbox proof runs in: that machine, with every withheld name set but the agent's socket, which it already names. */
function stubSandboxShell(): void {
  stubSandboxEnvironment();
  for (const name of SANDBOX.withheld) if (name !== "SSH_AUTH_SOCK") vi.stubEnv(name, `from-the-shell-${name}`);
}

/** What a backend was launched with, in the parity list's words, for `SANDBOX`. */
interface SandboxObserved {
  sandboxed: boolean;
  writes: string[];
  hidden: string[];
  network: boolean;
  /** Whether an unsandboxed mode was sent beside the sandbox, which on Codex would silently win. */
  alsoUnsandboxed: boolean;
  waitsForApproval: boolean;
  /** Whether `GH_TOKEN`, set in the shell, reached the CLI's environment. */
  withheldReached: string[];
}

const CAPABILITIES = [
  {
    name: "start",
    what: "a fresh turn names its thread, says what the agent said, accounts for itself and ends on the schema-shaped answer",
    same: { events: ["thread_started", "output", "usage", "result"], threadNamed: true, outcome: { kind: "result", data: { verdict: "approve" } } },
  },
  {
    name: "resume",
    what: "a resumed turn asks the backend for that thread, in that worktree, with the new message",
    same: { asked: { threadId: "thr-persisted", cwd: "/tmp/wt", message: "the human replied" }, outcome: { kind: "result", data: "continued" } },
  },
  {
    name: "lost thread",
    what: "a thread the backend no longer has is the one error the supervisor restarts on, and no other failure is",
    same: { threadNotFound: true, threadId: "thr-gone", namesItsBackend: true, anotherFailureIsLost: false },
  },
  {
    name: "thread forking",
    what: "a fork asks the backend for a copy of that thread rather than the thread itself, in that worktree, with the new message; the copy has an id of its own, named at the head of its turn; and a thread the backend does not have is a typed failure naming it, told apart from any other refusal — never a throw (EO-716)",
    same: {
      asked: { threadId: "thr-persisted", copied: true, cwd: "/tmp/wt", message: "review the run" },
      fork: { ok: true, ownId: true, namedFirst: true },
      outcome: { kind: "result", data: "reviewed" },
      missing: { ok: false, reason: "thread_not_found", threadId: "thr-gone" },
      otherRefusal: { ok: false, reason: "failed", threadId: "thr-gone" },
    },
  },
  {
    name: "the learning review's tools",
    what: "a fork opened with the run's own options and a review credential is sent what a resume of the run's thread is sent — the same MCP servers (the repository server, the agent's attached servers, the administrative server with its bearer, and `eo` listing the same tools) and the same skills — so its prompt starts as the run's did, and only the credential differs, reaching the `eo` server whole (EO-717, EO-732)",
    same: {
      servers: { asOnTheRun: true, eoListsTheSame: true },
      credential: { writes: ["memory_note", ...SKILL_WRITE_TOOLS] },
      admin: { bearerOnTheFork: true, bearerOnTheRun: true },
      skills: { offeredAsOnTheRun: true, enabledAsOnTheRun: true, offered: ["build-in-w", "e2e-for-p", "house-style"] },
    },
  },
  {
    name: "the learning review's skill tools",
    what: "the `eo` server a run's own turn starts — its credential naming no writes — lists skill_view, skill_create, skill_patch, skill_file_write and skill_file_remove as its review's does, skill_patch taking a description and a list of edits beside its single old_text and new_text (EO-790), and refuses each when called with TOOL_NOT_SERVED, saying only a learning review may write skills, without handing it to EO; the review's credential names them (EO-718, EO-732); and a skill-only review's fork, its credential naming the skill tools and not memory_note, lists memory_read and memory_note as the run did and refuses memory_note when called, for an agent whose grant gives memory_note (EO-731, EO-732)",
    same: {
      fork: {
        skillTools: [...SKILL_WRITE_TOOLS].sort(),
        credential: { writes: ["memory_note", ...SKILL_WRITE_TOOLS] },
        // skill_patch's arguments (EO-790): a description, and several edits in one write.
        patchArgs: { takes: ["description", "edits", "new_text", "old_text", "slug"], required: ["slug"], edit: ["new_text", "old_text"] },
      },
      resume: { skillTools: [...SKILL_WRITE_TOOLS].sort(), bridged: true, refused: SKILL_WRITE_TOOLS.map(() => "TOOL_NOT_SERVED"), saysOnlyAReview: true },
      skillsOnly: { skillTools: [...SKILL_WRITE_TOOLS].sort(), credential: { writes: [...SKILL_WRITE_TOOLS] }, memory: ["memory_note", "memory_read"], memoryNote: "TOOL_NOT_SERVED" },
    },
  },
  {
    name: "the learning review's refusals",
    what: "a fork given refuseCallsExcept refuses each call as it is made — a shell command, a file edit, an attached server's tool, the administrative server, a skill load and EO's other tools — saying why, and lets memory_read, memory_note, the skill tools and the repository server's tools through; a refused skill load says no skill_loaded; and none of it narrows what the fork is sent (EO-732)",
    same: {
      refused: ["administrative server", "attached server", "eo's other tools", "file edit", "shell", "skill load"],
      allowed: ["memory_note", "memory_read", "repository server", "skill tools"],
      reasonSaid: true,
      skillLoaded: [],
    },
  },
  {
    name: "the sandbox",
    what: "a turn given a sandbox runs its commands in the backend's sandbox, where they may write only what EO worked out — the worktree, its git directories as a commit needs them and the repository's extra writable paths — and read nothing EO hides, wherever the environment it launches with puts it, with the network on; it is never also given an unsandboxed mode that would win over it, never waits for approval, and starts without the forge tokens and sign-in channels EO withholds, under any name; a resumed turn runs in the same sandbox; and a turn given none is launched as it always was (EO-934)",
    same: {
      started: { sandboxed: true, writes: [...SANDBOX.writable].sort(), hidden: [...SANDBOX.hidden].sort(), network: true, alsoUnsandboxed: false, waitsForApproval: false, withheldReached: [] },
      resumed: { sandboxed: true, writes: [...SANDBOX.writable].sort(), hidden: [...SANDBOX.hidden].sort(), network: true, alsoUnsandboxed: false, waitsForApproval: false, withheldReached: [] },
      unsandboxed: { sandboxed: false, writes: [], hidden: [], network: true, alsoUnsandboxed: false, waitsForApproval: false, withheldReached: ["GH_TOKEN"] },
    },
  },
  {
    name: "the work fence",
    what: "a turn given a fence — an implementer's or a reviewer's — refuses each call as it is made: on an implementer's, a push with a bare --force, -f or a +refspec, a push naming another branch, run from outside the worktree or configuring git for itself, gh pr merge, either inside a command substitution, a push after an earlier command in the call changed git's configuration, and a file write or edit outside the worktree, through a link included — one whose target climbs out of another link as well, and lets a --force-with-lease push to the item's own branch — one after a subshell left the worktree included — and a write inside the worktree through; on a reviewer's, every push and gh pr merge as well; each refusal says it is EO's fence and is a call_refused event naming the rule and the call; and a resumed turn is held to its fence too (EO-926)",
    same: {
      implementer: {
        refused: ["+refspec push", "-f push", "file edit outside", "file write outside", "file write through a climbing link", "file write through a link", "forced push", "merge in a substitution", "pr merge", "push after a config change", "push from elsewhere", "push in a substitution", "push to another branch", "push with a config override"],
        allowed: ["file write inside", "leased push to its branch", "push after a subshell moved"],
        reasonSaid: true,
        recorded: [
          { rule: "push_forced", call: "git push --force origin eo/EO-1" },
          { rule: "push_forced", call: "git push -f" },
          { rule: "push_forced", call: "git push --force-with-lease origin +eo/EO-1" },
          { rule: "push_elsewhere", call: "git push --force-with-lease origin main" },
          { rule: "pr_merge", call: "gh pr merge 12 --squash" },
          { rule: "push_outside_worktree", call: "cd /elsewhere && git push --force-with-lease" },
          { rule: "push_forced", call: 'echo "$(git push --force origin eo/EO-1)"' },
          { rule: "pr_merge", call: 'echo "$(gh pr merge 12 --squash)"' },
          { rule: "push_reconfigured", call: "git -c push.followTags=true push --force-with-lease origin HEAD:refs/heads/eo/EO-1" },
          { rule: "push_after_git_change", call: "git config remote.origin.push refs/heads/eo/EO-1:refs/heads/main && git push --force-with-lease" },
          { rule: "write_outside_worktree", call: "/tmp/outside.txt" },
          { rule: "write_outside_worktree", call: "/tmp/outside.txt" },
          { rule: "write_outside_worktree", call: "<worktree>/linked/escape.txt" },
          { rule: "write_outside_worktree", call: "<worktree>/climbing" },
        ],
      },
      reviewer: {
        refused: ["+refspec push", "-f push", "file edit outside", "file write outside", "file write through a climbing link", "file write through a link", "forced push", "leased push to its branch", "merge in a substitution", "pr merge", "push after a config change", "push after a subshell moved", "push from elsewhere", "push in a substitution", "push to another branch", "push with a config override"],
        allowed: ["file write inside"],
        reasonSaid: true,
      },
      resumed: {
        refused: ["+refspec push", "-f push", "file edit outside", "file write outside", "file write through a climbing link", "file write through a link", "forced push", "merge in a substitution", "pr merge", "push after a config change", "push from elsewhere", "push in a substitution", "push to another branch", "push with a config override"],
        allowed: ["file write inside", "leased push to its branch", "push after a subshell moved"],
        reasonSaid: true,
      },
    },
  },
  {
    name: "non-fatal warning",
    what: "a notice the backend raises without ending its turn does not end the run",
    same: { outcome: { kind: "result", data: "All done." } },
  },
  {
    name: "interrupt with usage on escalation",
    what: "an interrupted turn is actually cut short, and reports what it spent before the error that ends it",
    same: { interruptReachedTheTurn: true, windDown: ["usage", "error"], tokensCounted: true, retryable: true },
  },
  {
    name: "steering",
    what: "a message said into a running turn reaches that turn, and one said after it is refused",
    same: { accepted: true, delivered: "The word is pineapple.", outcome: { kind: "result", data: "pineapple" }, acceptedAfterTheTurn: false },
  },
  {
    name: "steering with files",
    what: "a steered message names each file posted with it and the tool that reads it, and a file with no words is still a message",
    same: {
      accepted: true,
      delivered: `The word is in the screenshot.\n\n${FILE_NOTE}`,
      filesOnlyAccepted: true,
      filesOnlyDelivered: FILE_NOTE,
    },
  },
  {
    name: "quota reading",
    what: "the plan's own readings are recorded as quota events, a refusal included",
    same: {
      readings: [
        { ownBackend: true, windowNamed: true, utilization: 23, status: "allowed", resetsAt: RESETS_AT },
        { ownBackend: true, windowNamed: true, utilization: 100, status: "rejected", resetsAt: RESETS_AT },
      ],
    },
  },
  {
    name: "MCP startup status",
    what: "which servers came up is said once, before the agent's first word, a failed one included",
    same: {
      reports: [
        [
          { name: "eo", status: "connected" },
          { name: "github", status: "failed" },
        ],
      ],
      beforeTheAgentSpoke: true,
    },
  },
  {
    name: "search interception",
    what: "a broad search the one classifier flags is recorded between the call it fired on and that call's result",
    same: {
      around: ["tool_call", "search_interception", "tool_result"],
      joinedToTheCall: true,
      interception: { tool: "Bash", kind: "symbol", needle: "x", suggestion: "use the index" },
      outcome: { kind: "result", data: "done" },
    },
  },
  {
    name: "secrets reaching servers",
    what: "an attached server is handed to the backend told to read its declared secret from the environment, the value is there under that name, and it is nowhere the arguments can be read",
    same: { server: "github", serverHandedToTheBackend: true, serverReads: ["GITHUB_TOKEN"], whatItFindsThere: [true], keepsWhatItInherits: true, inTheArguments: false, inTheServerConfiguration: false },
  },
  {
    name: "optional answer fields",
    what: "an agent that leaves an optional field out of its answer hands EO an answer without it",
    same: { outcome: { kind: "result", data: { verdict: "approve" } } },
  },
  {
    name: "answer schemas sendable",
    what: "every action's answer schema reaches the backend in a form that backend takes, and an answer that sets a map is read as that map",
    same: {
      refused: [],
      answer: {
        valid: true,
        stepInputs: { ciWaitSeconds: 2400, branch: "main", squash: true },
        moduleInputs: { ciWaitSeconds: { type: "number", description: "How long to wait for the checks.", default: 1800 }, branch: { type: "string", default: "main" } },
        stepSettings: [{ timeoutMs: 3_480_000, watch: "off", workspaceId: "none", workspaceMode: "read" }, { timeoutMs: "default" }],
        requiresComment: true,
        pipeline: {
          name: "Release",
          icon: "workflow",
          restoredFrom: 3,
          // A draft is how the assistant sets a pipeline's entry rules (EO-610), a module rule's pinned version among them (EO-770).
          entryRules: [
            { kind: "field", field: "customer", types: ["developer:story"], message: "the customer's name" },
            { kind: "description" },
            { kind: "module", module: "no-reviewers", moduleVersion: 2 },
          ],
        },
      },
    },
  },
  {
    name: "assistant cards",
    what:
      "an `assist` answer offering something only a person may do — export, import or delete a pipeline, discard this machine's edits to one, " +
      "let its webhook items through unread, set or clear a step's own secret or variable, add, change or remove an item type, " +
      "keep a pipeline as it is and skip its held template update, publish a draft as it was tested (EO-588), " +
      "or create, change or delete a job, or regenerate a webhook job's secret or send it a test event (EO-786), " +
      "or add a command-line tool or give one to an agent (EO-822), or add CLIs and give them to several agents in one card (EO-859), or add several CLIs to nobody in one card (EO-860) — " +
      "reads back as that card and nothing beside it; and three cards of different kinds in one reply (EO-862) read back as those three, in order",
    same: {
      read: [
        { valid: true, cards: [{ kind: "pipelineExport", pipelineId: "release" }], besideIt: [] },
        { valid: true, cards: [{ kind: "pipelineImport", attachmentId: "019a0000-0000-7000-8000-000000000521" }], besideIt: [] },
        { valid: true, cards: [{ kind: "pipelineDelete", pipelineId: "release" }], besideIt: [] },
        { valid: true, cards: [{ kind: "pipelineDiscardEdits", pipelineId: "release" }], besideIt: [] },
        // The settings that are a person's (EO-522): no value travels in either backend's card.
        { valid: true, cards: [{ kind: "pipelineWebhookUnattended", pipelineId: "release", unattended: true }], besideIt: [] },
        { valid: true, cards: [{ kind: "stepSecret", stepId: "release-deploy", name: "DEPLOY_TOKEN", action: "set" }], besideIt: [] },
        { valid: true, cards: [{ kind: "stepVariable", stepId: "release-deploy", name: "REGION", action: "clear" }], besideIt: [] },
        // A project's item types (EO-523): what a change leaves alone is null on both backends.
        {
          valid: true,
          cards: [{ kind: "itemTypeCreate", projectId: "payments", label: "Case", plural: "Cases", container: false, fields: [{ name: "customer", kind: "string", required: true }] }],
          besideIt: [],
        },
        { valid: true, cards: [{ kind: "itemTypeUpdate", itemTypeId: "case", label: "Request", plural: "Requests", container: null, fields: null }], besideIt: [] },
        { valid: true, cards: [{ kind: "itemTypeDelete", itemTypeId: "case" }], besideIt: [] },
        // Keeping one's own pipeline, skipping a held template update (EO-534).
        { valid: true, cards: [{ kind: "pipelineKeepMine", pipelineId: "release" }], besideIt: [] },
        // The publish card after a draft's trials (EO-588).
        { valid: true, cards: [{ kind: "trialPublish" }], besideIt: [] },
        // Jobs (EO-786): a create with EO's defaults null, a change clearing a budget, a delete and both webhook buttons.
        {
          valid: true,
          cards: [{
            kind: "jobCreate",
            projectId: "payments",
            name: "Monday report",
            trigger: { kind: "schedule", schedule: { kind: "weekly", weekday: 1, hour: 8, minute: 0 }, timeZone: "Europe/Berlin", catchUpWithinMinutes: null },
            pipelineId: "release",
            template: { type: "developer:story", title: "Report for {{date}}", body: null },
            budgetPerOccurrenceCents: 150,
            maxItemsPerHour: null,
            runsOn: null,
            workspaceId: "payments-api",
          }],
          besideIt: [],
        },
        {
          valid: true,
          cards: [{ kind: "jobUpdate", jobId: "monday-report", name: null, trigger: null, pipelineId: null, template: null, budgetPerOccurrenceCents: "none", maxItemsPerHour: 4, runsOn: null, workspaceId: "none" }],
          besideIt: [],
        },
        { valid: true, cards: [{ kind: "jobDelete", jobId: "monday-report" }], besideIt: [] },
        { valid: true, cards: [{ kind: "jobWebhook", jobId: "helpdesk", action: "regenerateSecret" }], besideIt: [] },
        { valid: true, cards: [{ kind: "jobWebhook", jobId: "helpdesk", action: "testEvent" }], besideIt: [] },
        // Command-line tools (EO-822).
        { valid: true, cards: [{ kind: "cliToolAdd", name: "GitHub CLI", command: "gh", description: "Pull requests and issues on GitHub." }], besideIt: [] },
        { valid: true, cards: [{ kind: "cliToolAttach", agentId: "implementer", cliToolId: "github-cli", attached: true }], besideIt: [] },
        // Several CLIs for several agents (EO-859).
        {
          valid: true,
          cards: [
            {
              kind: "cliToolsAssign",
              add: [{ name: "Jira CLI", command: "jira", description: "Issues on Jira." }],
              agents: [
                { agentId: "implementer", give: ["github-cli", "jira"], take: [] },
                { agentId: "reviewer", give: ["github-cli"], take: ["old-cli"] },
              ],
            },
          ],
          besideIt: [],
        },
        // Several CLIs added, given to nobody (EO-860).
        {
          valid: true,
          cards: [
            {
              kind: "cliToolsAssign",
              add: [
                { name: "GitHub CLI", command: "gh", description: "Pull requests and issues on GitHub." },
                { name: "Jira CLI", command: "jira", description: "Issues on Jira." },
              ],
              agents: [],
            },
          ],
          besideIt: [],
        },
        // Three cards of different kinds in one reply (EO-862).
        {
          valid: true,
          cards: [
            { kind: "pipelineDelete", pipelineId: "release" },
            { kind: "itemTypeDelete", itemTypeId: "case" },
            { kind: "cliToolAttach", agentId: "implementer", cliToolId: "github-cli", attached: true },
          ],
          besideIt: [],
        },
      ],
    },
  },
  {
    name: "a trial plan beside a draft",
    what:
      "an `assist` answer planning a test with real runs (EO-587) — test items, where each must end, and each step's mode with its reason — " +
      "reads back as the same plan beside the same draft, with what the agent left unsaid filled in alike",
    same: {
      read: {
        valid: true,
        steps: ["merge", "done"],
        trial: {
          items: [
            { key: "green", title: "Merge a green branch", body: null, type: null, workspaceId: null, expected: { stepId: "done", criteria: "the branch is on main" } },
            { key: "red", title: "Merge a red branch", body: "Its checks fail.", type: "story", workspaceId: null, expected: { stepId: "done", criteria: null } },
          ],
          steps: [
            {
              stepId: "merge",
              mode: "mocked",
              reason: "It merges into main, which reaches outside EO.",
              mocks: [
                { item: "green", resultKey: "merged", output: "Merged." },
                { item: "red", resultKey: "merged", output: "Merged anyway." },
              ],
            },
          ],
        },
      },
    },
  },
  {
    name: "reading a held template update",
    what:
      "a system agent's call to pipeline_update_conflict on EO's administrative server (EO-534) — `mcp__eo_admin__pipeline_update_conflict` on Claude, " +
      "`eo_admin/pipeline_update_conflict` on Codex — is read by EO as that one read-only tool, with the pipeline it asked about, and its answer is recorded joined to the call",
    same: {
      offered: { kind: "read", readOnly: true },
      readAs: "pipeline_update_conflict",
      args: { pipelineId: "default" },
      answers: [{ joinedToTheCall: true, toldWhatEoSaid: true }],
      outcome: { kind: "result", data: "done" },
    },
  },
  {
    name: "answering EO's messages",
    what:
      "a system agent's turn calling message_answer and message_dismiss on EO's administrative server (EO-918) — `mcp__eo_admin__message_*` on Claude, " +
      "`eo_admin/message_*` on Codex — reaches that server with the endpoint and the bearer its backend was handed for the turn, is read by EO as those tools, " +
      "which both of EO's MCP servers offer, and reaches `messages:answer` and `messages:dismiss` as the agent the bearer was leased for",
    same: {
      offered: { answer: { kind: "write", external: true, admin: true }, dismiss: { kind: "write", external: true, admin: true } },
      readAs: ["message_answer", "message_dismiss"],
      told: [true, true],
      reached: {
        answered: { handledHow: "answered", answer: "Carry on now", handledBy: { kind: "assistant", agentId: "system-agent-918" } },
        dismissed: { handledHow: "dismissed", answer: null, handledBy: { kind: "assistant", agentId: "system-agent-918" } },
      },
      outcome: { kind: "result", data: "done" },
    },
  },
  {
    name: "cost reported",
    what: "a turn's usage carries what it cost in cents, which is what the budgets are denominated in",
    same: { priced: true, unpriced: false },
  },
  {
    name: "instructions outside the user turn",
    what: "the agent's instructions are handed to the backend as the thread's system prompt, the first user turn is the dispatch context without them, and a resumed turn is sent none",
    same: { asTheSystemPrompt: "You are the implementer.", firstUserTurn: "EO-1: do the thing", sentAgainOnResume: false, resumedUserTurn: "the human replied" },
  },
  {
    name: "debug capture",
    what: "what EO hands the adapter is recorded from above it: the instructions and the prompt are the bytes the backend then received, the prompt naming the skill the backend's Skills section names and no attached skill the backend could not deliver (EO-602), a resumed turn records none sent, the session is described by name without one secret value, and an agent with no model named has the backend's own choice reported on the thread",
    same: {
      instructions: "You are the implementer.",
      instructionsAreWhatTheBackendGot: true,
      prompt: "EO-1: do the thing",
      promptIsWhatTheBackendGot: true,
      skillsNamedInThePrompt: ["house-style"],
      startedThread: { mode: "new", threadId: null },
      resumedThread: { mode: "resumed", threadId: "thr-persisted" },
      instructionsSentOnResume: false,
      resumedPrompt: "the human replied",
      resumedPromptIsWhatTheBackendGot: true,
      describesItsSession: true,
      namesItsInstructionsSlot: true,
      model: "model-under-test",
      modelIsWhatTheBackendGot: true,
      namesItsSandboxOrApprovalPolicy: true,
      servers: ["github", "repo"],
      serversAreTheOnesHandedOver: true,
      secretRecorded: false,
      whenNoModelIsNamed: { recordedAsNamed: null, reportedByTheBackend: "the-backends-default", reportedOnResumeToo: "the-backends-default" },
    },
  },
  {
    name: "debug capture of the learning review",
    what: "a fork is recorded from above the adapter as a learning review's send (EO-734): on the thread it forked, with no instructions sent, the message as the backend then received it, and the session it was opened with — the backend's model, and the servers and skills it was handed, which are the run's own (EO-732), the agent's skills included — without the repository server's secret or the write credential",
    same: {
      purpose: "learning_review",
      thread: { mode: "forked", threadId: "thr-persisted" },
      instructionsSent: false,
      prompt: "review the run",
      promptIsWhatTheBackendGot: true,
      describesItsSession: true,
      model: "model-under-test",
      modelIsWhatTheBackendGot: true,
      servers: ["eo", "github", "repo"],
      serversAreTheOnesHandedOver: true,
      skills: ["house-style"],
      secretRecorded: false,
      answered: "reviewed",
    },
  },
  {
    name: "attaching files",
    what: "on a turn of a run with a workspace directory the `eo` server the backend is told to start lists attachment_add, on a start and on a resume alike, and on a turn without one it does not; a call is recorded under the tool's bare name with its arguments, and the tool's answer is recorded joined to it by the call's id",
    same: {
      listedWithADirectory: true,
      listedOnResume: true,
      listedWithout: false,
      call: { name: "attachment_add", args: { paths: ["shot.png"], caption: "The screen." } },
      answers: [{ joinedToTheCall: true }, { joinedToTheCall: true }],
      outcome: { kind: "result", data: "done" },
    },
  },
  {
    name: "role-defined action schema",
    what: "the schema EO generates from a role's own definition of an action is one the backend accepts, asks for result as exactly the declared keys and requires summary, and an answer in one of those keys comes back holding to the definition with a field the agent left out left out",
    same: {
      refused: [],
      resultKeys: ["aligned", "gaps_found"],
      requiresSummary: true,
      answer: { ok: true, value: { result: "gaps_found", summary: "The export button is missing." } },
    },
  },
  {
    name: "streaming words",
    what: "a message is passed on as it is generated, in pieces on the text stream that join to the finished message, which follows them and is the one stored",
    same: { deltas: [{ stream: "text", text: "All " }, { stream: "text", text: "done." }], finished: { type: "output", text: "All done." }, order: ["output_delta", "output_delta", "output"] },
  },
  {
    name: "reasoning on request",
    what: "only a turn told to show its reasoning asks the backend for a summary, and a summary arrives as reasoning and never as output",
    same: { shownAsked: true, hiddenAsked: false, defaultAsks: false, reasoning: ["Checking the board first."], deltas: [{ stream: "reasoning", text: "Checking the board first." }], outputs: ["Done."] },
  },
  {
    name: "warm start",
    what: "a backend started ahead of its turn is adopted by the turn it was started for, is not started twice for the same turn, and is let go — never adopted — by a turn it does not match",
    same: { startedAhead: 1, keptOne: 1, adopted: true, toldThePrompt: true, outcome: { kind: "result", data: "Hi." }, mismatchStartsAgain: 3, warmLetGo: true },
  },
  {
    name: "admin bearer per turn",
    what: "EO's administrative server's bearer is minted for each turn, fresh or resumed, reaches that turn's CLI under its name, and is let go of exactly once when the turn is over and not before — the CLI closes no session of its own on exit, so this is what keeps finished turns from filling the host's cap (EO-444)",
    same: { bearers: ["turn-bearer-1", "turn-bearer-2"], releasedBeforeTheTurnWasOver: [false, false], releasedOnceItWas: [1, 1] },
  },
  {
    name: "uploading files from the turn's directory",
    what:
      "a system agent's comment_post, work_submit_item, work_submit_plan and item_update may name files by path only inside the directory its turn runs in (EO-700, EO-704), so the bearer for EO's administrative server that each turn's CLI is launched with — fresh or resumed — is leased for that turn's own directory",
    same: { launchedWithBearerLeasedFor: ["/tmp/wt-start", "/tmp/wt-resume"] },
  },
  {
    name: "warm start under the admin bearer",
    what: "a system agent's turn adopts the process started ahead of it although the bearer minted for the turn is not the one that process was spawned with, runs under that process's bearer until it is over, and every bearer minted on the way — the warm-up's, a repeated warm-up's, the turn's own, a warm-up dropped unused — is let go of exactly once (EO-444)",
    same: { launches: 2, turnRanOnTheWarmOne: true, eachSpawnedWithAToken: true, warmBearerLetGoBeforeTheTurnWasOver: false, bearersLetGo: "each exactly once" },
  },
  {
    name: "warm start on a process that died",
    what: "a turn whose warm process stopped while it waited is opened afresh rather than failing, is told its prompt there, and lets go of both its own bearer and the dead process's",
    same: { launches: 2, toldThePrompt: true, outcome: { kind: "result", data: "Hi." }, bearersLetGo: "each exactly once" },
  },
  {
    name: "work in progress",
    what: "a tool that is still running is reported as the backend being at work — a heartbeat, never stored and never shown — so a long command is not taken for a hang, and the turn ends as it would have",
    same: { heartbeat: true, outcome: { kind: "result", data: "done" } },
  },
  {
    name: "a tool known to be running",
    what: "a tool call is known to be running from the moment it starts until it ends — before its outcome is reported, on the backend that reports one only when the call is over — so a quiet command is never taken for a silent backend, and nothing is left open after it",
    same: { openWhileRunning: true, closedAfter: true },
  },
  {
    name: "compaction reported",
    what: "the backend compacting the conversation mid-turn is reported as a compaction, once, and the turn goes on to end as it would have",
    same: { compactions: 1, outcome: { kind: "result", data: "done" } },
  },
  {
    name: "a turn held to its budget",
    what: "a turn given a budget is held to it while it runs — the cap handed to the backend, or the running spend watched — and, reaching it, ends as a budget stop with what it spent recorded rather than as a failure",
    same: { heldWhileRunning: true, budgetStop: true, spendRecorded: true, failedOtherwise: false },
  },
  {
    name: "a retry announced",
    what: "a request to the model that the backend is trying again is reported as a retry, saying what went wrong, and does not end the turn",
    same: { retrying: true, saysWhy: true, failed: false, outcome: { kind: "result", data: "done" } },
  },
  {
    name: "unread turn",
    what: "a turn cancelled before anything has read it holds no bearer afterwards, whether or not one was minted for it",
    same: { bearersHeld: 0 },
  },
  {
    name: "backend memory off",
    what: "every turn is launched with the backend's own memory switched off by a setting EO passes, not left to the CLI's default — locked down or on the person's own setup, starting or resuming",
    same: { started: true, resumed: true, onTheirOwnSetup: true },
  },
  {
    name: "scoped skills",
    what: "a run on project P whose step works in workspace W is given the agent's global skills, P's and W's, and no skill scoped to another project or workspace — offered to the model, named in the prompt of the turn that opens the thread (EO-602), written where the backend reads them, and again on a resumed turn",
    same: {
      offered: ["build-in-w", "e2e-for-p", "house-style"],
      named: ["build-in-w", "e2e-for-p", "house-style"],
      written: ["build-in-w", "e2e-for-p", "house-style"],
      resumed: ["build-in-w", "e2e-for-p", "house-style"],
    },
  },
  // Exact on both: a tool call is the load — the SDK's `Skill` on Claude,
  // EO's own `skill_read` on Codex (EO-721), which has no skill tool.
  {
    name: "skill load detection",
    what: "a turn given skills says which (EO-715) — the ones actually delivered, on a start and again on a resume — and says a skill was loaded when the backend did it, not when the agent says so: a Skill call naming eo-attachments:<slug> on Claude, a skill_read call to EO's eo server that EO answered on Codex (EO-721), each call once; a skill that is not EO's, a call EO refused, a call that reads anything else, or one that only mentions the name or the path — reading a SKILL.md with a shell command included — is no load",
    same: {
      started: [
        // With what each said as it was delivered (EO-919), which
        // `skillChanges.test.ts` holds alike on both backends.
        { type: "skills_delivered", slugs: ["build-in-w", "e2e-for-p", "house-style"], contentHashes: [expect.any(String), expect.any(String), expect.any(String)] },
        { type: "skill_loaded", slug: "house-style" },
        { type: "skill_loaded", slug: "house-style" },
        { type: "skill_loaded", slug: "e2e-for-p" },
        { type: "skill_loaded", slug: "e2e-for-p" },
      ],
      resumed: [{ type: "skills_delivered", slugs: ["build-in-w", "e2e-for-p", "house-style"], contentHashes: [expect.any(String), expect.any(String), expect.any(String)] }],
      withoutSkills: [],
    },
  },
  // A change to skills alone carries the conversation on (EO-919): EO
  // writes the skills as they are now where the backend reads them, and
  // says what changed at the end of the resumed turn's first message.
  {
    name: "an edited, an added and a removed skill on a resumed thread",
    what: "a thread opened with two skills, resumed after one was edited, one added and one removed (EO-919), handed what the opening turn reported it delivered: the adapter compares that with what it delivers now, so the resumed turn's first message, as the backend received it, is the caller's followed by the one shared listing of the change, and the turn's skills_delivered records the same change by slug; the turn is given the added and the edited skill and not the removed one; loading the edited one returns its current body and its supporting file is the current one; and the removed one is neither offered nor on disk",
    same: {
      told: true,
      recorded: { added: ["fresh-skill"], changed: ["house-style"], removed: ["e2e-for-p"] },
      offered: ["fresh-skill", "house-style"],
      edited: { body: true, notes: "Read it twice.\n" },
      removed: { offered: false, onDisk: false },
    },
  },
  {
    name: "command-line tools in the opening prompt",
    what: "a turn that opens a thread with command-line tools EO found installed (EO-820) ends its prompt with one \"## Command-line tools\" section naming each — the command, its description on one line, its absolute path and its version — worded by the one shared function; a turn given none has no such heading; and giving them changes nothing else the backend is handed — no allowedTools entry, no sandbox or permission setting, no launch argument (invariant 11)",
    same: { section: CLI_TOOLS_SECTION, followsTheContext: true, headingWithoutTools: false, nothingElseChanged: true },
  },
  {
    name: "a side call returns structured output",
    what: "a side call (EO-477) answers its one question in the schema's shape, with no tools, no MCP servers and no thread kept to resume, in the empty directory it was given and under EO's lockdown — however much the provider it runs on was given as an agent",
    same: {
      outcome: { kind: "result", data: { picked: ["e1"] } },
      toolsOff: true,
      noServers: true,
      keepsNoThread: true,
      inTheDirectoryGiven: true,
      lockedDown: true,
    },
  },
  {
    name: "a side call streams its answer's words",
    what: "a side call (EO-577) passes on the words of its answer as they are written, in pieces on the text stream that join to the answer it then returns — what EO counts against the call's output-token cap to cut off an answer running away, so the cap holds on either backend",
    same: { deltas: [{ stream: "text", text: '{"picked":' }, { stream: "text", text: '["e1"]}' }], outcome: { kind: "result", data: { picked: ["e1"] } } },
  },
  {
    name: "a side call wound down reports what it spent",
    what: "a side call asked to wind down mid-answer (EO-577), as EO asks one that ran past its output-token cap, interrupts the backend rather than killing it, and passes on the usage the end of its turn reports before its stream ends — so the tokens of an answer cut off are recorded, not lost with the process",
    same: { interrupted: true, killed: false, spent: { tokensOut: 2_100 }, answered: false },
  },
  {
    name: "a side call on a chosen model and reasoning effort",
    what: "a side call handed a model and a reasoning effort (EO-578) — consolidation's, from the system agent — runs on that model and asks for that effort in the backend's own option, and one handed no effort asks for none, whatever effort the provider was configured with as an agent",
    same: {
      outcome: { kind: "result", data: { picked: ["e1"] } },
      model: "the-big-one",
      reasoningEffort: "high",
      withoutEffort: null,
    },
  },
  {
    name: "memory delivery and memory_read",
    what: "a turn EO delivered memory to (EO-478) carries the memory section in its first user turn word for word, and the `eo` server it is told to start lists memory_read for exactly the scopes it was given, on a start and on a resume alike; a turn given no scopes is not offered the tool",
    same: {
      sectionSent: true,
      listedOnStart: true,
      listedOnResume: true,
      scopesGiven: ["project-p", "workspace-w"],
      listedWithout: false,
    },
  },
  {
    name: "memory_note",
    what: "for an agent granted memory_note (EO-479), the `eo` server the backend is told to start lists it on a turn given memory scopes, on a start and on a resume alike, and not for an agent without the grant, and lists it taking `replaces`, the entries a note supersedes (EO-594), and the agent is told the active entries closest to its note in EO's answer (EO-611); the turn carries EO's memory-writing block (EO-593) in its first user turn word for word, though no scope holds an entry, naming the tool as the memory section names memory_read and saying when a note names what it replaces; a call is recorded under the tool's bare name with its arguments, `replaces` included, and the tool's answer is recorded joined to it by the call's id",
    same: {
      blockSent: true,
      blockNamesTheTool: true,
      blockExplainsReplaces: true,
      listedWhenGranted: true,
      listedOnResume: true,
      listedWithoutTheGrant: false,
      takesReplaces: true,
      call: { name: "memory_note", args: { scope: "project", text: "Run pnpm install before the tests.", replaces: ["m-0"] } },
      answers: [{ joinedToTheCall: true }, { joinedToTheCall: true }],
      toldTheClosest: true,
      outcome: { kind: "result", data: "done" },
    },
  },
  {
    name: "memory used in an answer",
    what: "the implement and review answer schemas a backend is sent carry the optional memoryUsed list (EO-597) — once on implement, and on each of review's three verdicts — and an answer listing the entries it relied on hands EO the list as the agent wrote it, while one that leaves it out (as null, where the backend's strict schema needs every key) hands EO an answer without it",
    same: {
      sentWith: { implement: 1, review: 3 },
      implement: { kind: "result", data: { outcome: { ...IMPLEMENT_ANSWER, memoryUsed: ["m-1"] } } },
      review: { kind: "result", data: { outcome: { ...REVIEW_ANSWER, memoryUsed: ["m-1", "m-2"] } } },
      leftOut: { kind: "result", data: { outcome: IMPLEMENT_ANSWER } },
      reviewLeftOut: { kind: "result", data: { outcome: REVIEW_ANSWER } },
    },
  },
  {
    name: "pull request comment plans",
    what: "the plan_comment_response and review_plan answer schemas (EO-760) cross to the backend with what each is read for — a plan's comments with their change and reply, a plan review's blocking issues — and so does implement's optional replies; a plan with a comment proposing no change (null), a request for changes to a plan, an approval of one and an implement answer with replies each hand EO the answer as the agent wrote it, less the optional fields a strict schema made it write as null",
    same: {
      sent: { plan: true, planReview: true, implement: true },
      plan: { kind: "result", data: { outcome: PLAN_ANSWER } },
      planRejected: { kind: "result", data: { outcome: PLAN_REJECTED } },
      planApproved: { kind: "result", data: { outcome: PLAN_APPROVED } },
      replies: { kind: "result", data: { outcome: IMPLEMENT_WITH_REPLIES } },
    },
  },
  {
    name: "agent writes through EO",
    what: "a comment, an attachment_add, a memory_note, a repository_checkout and the module-change tools (on a chat turn whose address lists them, EO-813) an agent makes reach EO over the agent write bridge from the `eo` server the backend is told to start — the arguments as the agent wrote them, under the turn's credential — and the agent is told what EO answered, whether the backend hands a tool's result back as its text (as Codex does) or as its structuredContent (as Claude Code does) (EO-543)",
    same: {
      text: AGENT_WRITES_HOLD,
      structured: AGENT_WRITES_HOLD,
    },
  },
  {
    name: "repository_checkout",
    what: "a working agent's prompt names repository_checkout in the spelling every eo tool in it has, under one repository and under several (EO-633); the `eo` server the backend is told to start lists it on a turn with a write bridge, on a start and on a resume alike, and not on a turn without one; a call reaches EO over the bridge with the agent's arguments, a refusal is the tool's error in EO's sentence, and the transcript records each call under the tool's bare name with the answer the agent was told joined to it",
    same: {
      promptNamesTheTool: { one: true, several: true },
      listedWithABridge: true,
      listedOnResume: true,
      listedWithout: false,
      reachedEo: [
        { tool: "repository_checkout", args: { repository: "web", branch: "release/2.4" } },
        { tool: "repository_checkout", args: { repository: "web", branch: "nowhere" } },
      ],
      refusedAsTheToolsError: true,
      recorded: [
        { name: "repository_checkout", args: { repository: "web", branch: "release/2.4" } },
        { name: "repository_checkout", args: { repository: "web", branch: "nowhere" } },
      ],
      toldWhatEoSaid: [true, true],
      outcome: { kind: "result", data: "done" },
    },
  },
  {
    name: "reading the item's own files",
    what: "a working agent's prompt lists the item's own files beside its description, each by id, under a line naming attachment_read in the spelling every eo tool in it has (EO-703); the `eo` server the backend is told to start opens the database EO pointed it at, and attachment_read on it answers an item image as image content and an item text file as its text; the transcript records each call under the tool's bare name with the answer the agent was told joined to it",
    same: {
      promptListsTheFiles: { namesTheTool: true, listsEach: [true, true] },
      answered: [{ type: "text", text: ITEM_TEXT_BYTES }, { type: "image", mimeType: "image/png" }],
      recorded: [
        { name: "attachment_read", args: { attachmentId: ITEM_TEXT_ID } },
        { name: "attachment_read", args: { attachmentId: ITEM_IMAGE_ID } },
      ],
      toldWhatEoSaid: [ITEM_TEXT_BYTES, "[image]"],
      outcome: { kind: "result", data: "done" },
    },
  },
  {
    name: "environment variables",
    what: "a run's environment variables are in the CLI's environment, an edited value reaches the next spawn of the same provider, and none displaces a name EO sets for the run",
    same: {
      regions: ["eu-west-1", "us-east-2", null],
      resumedSees: "us-east-2",
      protoNamedArrives: true,
      overWhatItInherits: true,
      eoKeepsItsOwn: { PATH: true, HOME: true, backendCredentialOrHome: true, adminBearer: true, attachedServerValue: true, searchHook: true },
      // A redirected step on a trial (EO-584): a name withheld from the
      // turn is in neither layer the CLI would read it from, inherited or
      // given, while the rest of what it inherits is still there.
      withheld: { inheritedGone: true, givenGone: true, restInherited: true },
    },
  },
  {
    name: "the PATH an agent is spawned with",
    what: "the CLI is spawned with EO's search PATH, read at spawn time, and CLI detection searches the same one: once the login shell answers with a folder, an agent's next spawn has it and a CLI in it is found; on Windows both keep the PATH EO inherited (EO-906)",
    same: {
      beforeTheShellAnswers: { whatDetectionSearches: true, cliFound: false },
      afterTheShellAnswers: { whatDetectionSearches: true, holdsTheShellsFolder: process.platform !== "win32", cliFound: process.platform !== "win32" },
    },
  },
  {
    name: "a resumed run's own usage",
    what: "a thread's second run, resumed, is recorded with only the tokens and cost it spent itself, whatever the backend's readings carry over from the first run",
    same: {
      firstRun: { tokensIn: 1_000_000, tokensOut: 100_000 },
      secondRun: { tokensIn: 300_000, tokensOut: 20_000 },
      secondChargedOnlyItsOwn: true,
    },
  },
  {
    name: "a fork's own usage",
    what: "a fork of a thread — the learning review's turn — is recorded with only the tokens and cost its own turn spent, whatever its readings carry over from the thread it copies, by the rule a resumed run's spend is taken off the thread's earlier total (EO-733)",
    same: {
      firstRun: { tokensIn: 1_000_000, tokensOut: 100_000 },
      secondRun: { tokensIn: 300_000, tokensOut: 20_000 },
      secondChargedOnlyItsOwn: true,
    },
  },
  {
    name: "environment variables filling server names",
    what: "a delivered server's declared name with no secret behind it is filled from the run's environment variables, the step's over the shared; a server's own secret beats a variable and an organisation secret beats both; an organisation value that cannot be read is stood in for by nothing",
    same: {
      serverReads: ["REGION", "ZONE", "OWN", "ORG", "LOCKED"],
      onTheStep: { REGION: "eu-west-1", ZONE: "zone-of-the-step", OWN: "the-servers-own", ORG: "the-organisations", LOCKED: null },
      onAnotherStep: { REGION: "eu-west-1", ZONE: "zone-shared", OWN: "the-servers-own", ORG: "the-organisations", LOCKED: null },
    },
  },
  {
    name: "a turn EO stops reading is ended",
    what: "once EO stops reading a turn — its result read, or the turn abandoned mid-way for a correction — the turn's process is terminated, SIGKILL after a grace if SIGTERM is not enough, and has exited by the time EO's return() settles, so the next turn on the thread is never spawned beside it; and one still there after all of that is reported as a turn that did not end, never as one that did (EO-493)",
    same: { outcome: { kind: "result", data: "done" }, goneOnceReadPastItsResult: true, goneOnceAbandonedMidTurn: true, aSurvivorIsReported: true },
  },
  {
    name: "a turn's whole process tree is ended",
    what: "once a turn ends — its result read, or the run cancelled mid-way — everything the agent's process started is gone with it, not only that one process: a `setsid sleep 600` backgrounded from a shell that has since exited, which belongs to pid 1 by then; a `setsid sleep 600` started with an environment of its own, as Codex starts an MCP server; and, where agents are contained in a cgroup of their own, an `env -i … setsid sleep 600` backgrounded from a shell that has exited, which nothing but the cgroup says is the agent's (EO-494)",
    same: { outcome: { kind: "result", data: "done" }, goneOnceReadPastItsResult: true, goneOnceCancelled: true },
  },
  {
    name: "a run's processes in a scope of its own",
    what: "every turn of a run — a start and a resume alike — plans its backend's process through the run scope interface (`launchTree`, `RunScopes.plan`), handed the run and its memory limit, which is where a systemd scope with that MemoryMax is made on Linux; a turn that belongs to no run plans none (EO-738)",
    same: { planned: [RUN_SCOPE, RUN_SCOPE], plannedTheBackend: true },
  },
  {
    name: "a warm process's scope handed to its run",
    what: "a backend started ahead of its turn in a scope filed under its conversation is adopted by a run's turn at the same memory limit, and its scope is handed over to that run — so the run, not the conversation, hears that it ran out of memory — while a turn whose limit has changed since the warm-up does not adopt it, starts afresh, and takes nothing over (EO-738)",
    same: { adopted: true, handedOver: [[WARM_SCOPE.runId, RUN_SCOPE.runId]], otherLimitStartsAgain: true },
  },
  {
    name: "a sign-in failure reported",
    what: "a turn its backend refused for a credential that is no good — every case recorded from the pinned CLI — ends on an error marked as a sign-in failure, not retryable, which the supervisor blocks the runtime on instead of spending an attempt; an error that is not about signing in is not marked (EO-797)",
    same: { signIn: [{ kind: "error", signIn: true, retryable: false }], notSignIn: [{ kind: "error", signIn: false }] },
  },
  {
    name: "a suggested next message",
    what: "a turn that asks for a suggested next message (`suggestNextMessage`) has its backend asked to make one, and one that does not ask has nothing asked; a suggestion made is passed on as a `prompt_suggestion` event with its text and thread, after the turn's result and without holding it back; a turn whose backend made none ends on its result with no suggestion and no error (EO-807)",
    same: {
      asked: { off: false, on: true },
      off: { outcome: { kind: "result", data: "done" }, suggested: [] },
      on: { outcome: { kind: "result", data: "done" }, suggested: [{ text: "run the tests", threadId: "sess-1", afterTheResult: true }] },
      none: { outcome: { kind: "result", data: "done" }, suggested: [], errors: 0 },
    },
  },
  {
    name: "the index's own nudge",
    what: "a broad search for a name the checkout's index holds is answered with the developer pack's own sentence, which names the index's tools as this backend's model sees them and is, word for word, the one the Rust pack is held to for this backend (rust/W8.md P3b)",
    same: {
      interception: { tool: "Bash", kind: "symbol", needle: "transitionOrder" },
      namesTheIndexToolsAsThisBackendSpellsThem: true,
      namesOneAsTheOtherBackendSpellsIt: false,
      isTheSentenceTheRustPackIsHeldTo: true,
      outcome: { kind: "result", data: "done" },
    },
  },
] as const;

/**
 * Capabilities on the list that a backend is still to be given, by the
 * story that gives it. Each is held as failing on that backend
 * (`it.fails`) rather than skipped: the day the proof is written and
 * passes, its test fails until the entry here is taken away, so a
 * pending entry cannot outlive the gap it records; and "the shared
 * list" fails on a capability both pending and proved.
 *
 * Empty since EO-808 gave Codex the last one, a suggested next message.
 */
const PENDING: { readonly [B in Backend]?: { readonly [name: string]: string } } = {};

/**
 * Capabilities one backend has and the other does not, and is not to be
 * given — the other half of invariant 12, "or names the one it does not".
 *
 * `PENDING` is for a gap a story is still to close; this is for one that
 * stays, and so is held three ways instead of being left out of the list:
 *
 * - the backend that has it still shows it (`has`, through its adapter
 *   against its stub, as a proof above does);
 * - the backend without it is still without it as far as EO's adapter
 *   goes (`lacks`) — so the day the adapter starts carrying it, this
 *   fails, and the absence and its notices have to go;
 * - and the absence is named where the person choosing the backend sees
 *   it, and in ARCHITECTURE.md (`namedIn`, each sentence read out of the
 *   file it is in).
 *
 * Whether the backend itself does the thing is a live test's question,
 * named in `measuredBy`.
 */
const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..", "..", "..", "..");
const ABSENT = [
  {
    name: "hooks committed to the repository",
    what:
      "a locked-down agent loads the repository's own settings, so a hook committed to the repository runs for it: Claude through the project setting source; " +
      "Codex runs a project's hooks only in a folder it trusts and only once each is reviewed, and EO's adapter trusts no folder and reviews no hook for a locked-down agent (EO-929)",
    has: "claude",
    absentOn: "codex",
    measuredBy: "apps/desktop/src/main/providers/codexRepositoryHooks.live.test.ts",
    same: { started: { loadsTheRepositorysSettings: true }, resumed: { loadsTheRepositorysSettings: true } },
    lacking: { started: { inItsOwnHome: true, foldersTrusted: 0, hooksReviewed: 0 }, resumed: { inItsOwnHome: true, foldersTrusted: 0, hooksReviewed: 0 } },
    namedIn: [
      { file: "apps/desktop/src/renderer/src/chat/views/agents/AgentEditor.tsx", words: "Hooks committed to the repository apply to Claude agents only." },
      { file: "ARCHITECTURE.md", words: "**Hooks committed to the repository reach Claude agents only** (EO-929)" },
    ],
  },
] as const;

/** What a turn's suggested next messages were (EO-807)/** What a turn's suggested next messages were (EO-807): each one's text and thread, and whether it came after the turn's result. */
function suggestionsSeen(events: readonly AgentEvent[]): { text: string; threadId: string; afterTheResult: boolean }[] {
  const result = events.findIndex((event) => event.type === "result");
  return events.flatMap((event, at) => (event.type === "prompt_suggestion" ? [{ text: event.text, threadId: event.threadId, afterTheResult: result >= 0 && at > result }] : []));
}

type CapabilityName = (typeof CAPABILITIES)[number]["name"];
type Backend = "claude" | "codex";

/**
 * The adapters each capability is proved on (rust/CORE.md §3.6, W6): the two TypeScript ones, and
 * Claude's in Rust, run in `rust/eo-provider-host` through `rustProvider.ts`. `claude-rust` is
 * proved by Claude's own proofs, driving the Rust adapter where they drove the TypeScript one —
 * the stand-in for the SDK a proof hands it (`runQuery`) is served across the link, so what a
 * proof sees of the options is what the Rust adapter built — and by its own proof of the four
 * capabilities whose stand-in spawns the CLI itself (`RUST_CLAUDE_OWN`), which the host does on
 * its own side. Codex's Rust adapter is still to come (CORE.md, "Where W6 stands").
 */
type ProvingBackend = Backend | "claude-rust" | "codex-rust";

/** The provider host to prove the Rust adapter in, or why it is not proved here. */
const PROVIDER_HOST = rustProviderHostPath();
if (!PROVIDER_HOST && process.env.EO_REQUIRE_RUST_PROVIDER_HOST === "1") {
  throw new Error("EO_REQUIRE_RUST_PROVIDER_HOST is set, but rust/eo-provider-host has not been built: run `pnpm rust:provider-host`.");
}
const RUST_CLAUDE_SKIPPED =
  process.platform === "win32"
    ? "the Rust Claude adapter is not run on Windows yet, as the Rust SDK bridge is not (claudeRustBridge.ts)"
    : PROVIDER_HOST === null
      ? "rust/eo-provider-host is not built (pnpm rust:provider-host)"
      : null;

/** The Claude adapter a proof is driving: the TypeScript one, or the Rust one while `claude-rust` is proved. */
let createClaudeProvider: (options?: ClaudeProviderOptions & { unkillableForTests?: boolean }) => AgentProvider = createTypeScriptClaudeProvider;

/** The Codex app-server client a proof's adapter runs on: the TypeScript one, or the provider host's while `codex-rust` is proved. */
/**
 * Whether Codex's proofs run the adapter in the provider host (`codex-rust`): the same options,
 * the stand-in for the app-server run by the host, which reports what it launched and was sent.
 */
let codexInHost = false;

type CodexProofOptions = Parameters<typeof createCodexProvider>[0];

/**
 * A side call's provider over `fake`, with `onCatalog` shown its one-model catalogue: through the
 * TypeScript adapter's `createSideCallCodex` seam, or the host's report of it (`codex-rust`).
 */
function codexSideCallOver(options: NonNullable<CodexProofOptions>, fake: ReturnType<typeof fakeAppServer>, onCatalog: (catalogPath: string) => void = () => undefined) {
  if (codexInHost) {
    return rustCodexProvider(ProviderHost.at(PROVIDER_HOST!), { ...options, standIn: () => (fake.spawn as { standIn?: never }).standIn, shutdownGraceMs: 200, onSideCallCatalog: onCatalog });
  }
  return createCodexProvider({
    ...options,
    createSideCallCodex: (catalogPath) => {
      onCatalog(catalogPath);
      return new CodexClient({ ...codexSideCallClientOptions(options, catalogPath), spawn: fake.spawn, shutdownGraceMs: 200 });
    },
  });
}

/** The Rust Claude adapter, in the provider host. */
const createRustClaudeProvider = (options: ClaudeProviderOptions & { unkillableForTests?: boolean } = {}): AgentProvider => rustClaudeProvider(ProviderHost.at(PROVIDER_HOST!), options);
/** Drives one adapter, against its stub, to the observation the list asks for. */
type Proof = () => Promise<unknown>;

// ───────────────────────────── shared ─────────────────────────────

const startOpts = { instructions: "You are the implementer.", context: "EO-1: do the thing", cwd: "/tmp/wt", signal: new AbortController().signal };
/** One side call's question (EO-477), the same for both backends. */
const sideCallOpts = {
  model: "the-small-one",
  system: "Pick the entries that bear on the task.",
  input: "Which of these matter?",
  outputSchema: { type: "object", properties: { picked: { type: "array", items: { type: "string" } } }, required: ["picked"] },
  cwd: "/tmp/eo-side-call-parity",
  signal: new AbortController().signal,
};

/**
 * One agent's attached skills, five scopes deep, and the run they are
 * narrowed for (EO-470): on project P, its step working in workspace W.
 */
const SCOPED_RUN = { projectId: "project-p", workspaceId: "workspace-w" };
function scopedSkill(slug: string, scope: SkillScope): Skill {
  return {
    id: `skill-${slug}`,
    slug,
    name: slug,
    description: `How to ${slug}.`,
    body: `# ${slug}\n`,
    // A supporting file, so a Codex delivery writes a folder for the skill
    // (EO-721): its instructions are `skill_read`'s answer, not a file.
    files: [{ path: "notes.md", content: `Notes on ${slug}.\n` }],
    disableModelInvocation: false,
    enabled: true,
    scope,
    createdAt: 1,
    updatedAt: 1,
    archivedAt: null, createdBy: "person", locked: false,
  };
}
const SCOPED_SKILLS: Skill[] = [
  scopedSkill("house-style", { kind: "global" }),
  scopedSkill("e2e-for-p", { kind: "project", projectId: "project-p" }),
  scopedSkill("e2e-for-q", { kind: "project", projectId: "project-q" }),
  scopedSkill("build-in-w", { kind: "workspace", workspaceId: "workspace-w" }),
  scopedSkill("build-in-v", { kind: "workspace", workspaceId: "workspace-v" }),
];
/**
 * A thread's skills before and after a learning review (EO-919): one
 * edited — its body and its supporting file — one added, one removed.
 */
const SKILLS_BEFORE: Skill[] = [scopedSkill("house-style", { kind: "global" }), scopedSkill("e2e-for-p", { kind: "project", projectId: "project-p" })];
const SKILLS_AFTER: Skill[] = [
  { ...scopedSkill("house-style", { kind: "global" }), body: "# house-style\nRead the diff twice.\n", files: [{ path: "notes.md", content: "Read it twice.\n" }], updatedAt: 2 },
  scopedSkill("fresh-skill", { kind: "global" }),
];
/** What a resumed turn whose skills changed so is told at the end of its message (`skillChangesSection`). */
const LISTED_CHANGES = skillChangesSection({
  added: [{ slug: "fresh-skill", name: "fresh-skill", description: "How to fresh-skill." }],
  changed: [{ slug: "house-style", name: "house-style", description: "How to house-style." }],
  removed: [{ slug: "e2e-for-p", name: "e2e-for-p", description: "How to e2e-for-p." }],
});
/**
 * What the supervisor hands a resumed turn as the skills the run before
 * was given (`skillsGivenBefore`): the `skills_delivered` the opening
 * turn reported, its hashes included, named by the skills' rows.
 */
const skillsBeforeOf = (events: readonly AgentEvent[]): SkillGivenBefore[] =>
  events.flatMap((event) =>
    event.type === "skills_delivered"
      ? event.slugs.map((slug, index) => {
          const skill = SKILLS_BEFORE.find((candidate) => candidate.slug === slug);
          return { slug, name: skill?.name ?? slug, description: skill?.description ?? "", contentHash: event.contentHashes?.[index] ?? null };
        })
      : [],
  );
const changesIn = (events: readonly AgentEvent[]) => events.flatMap((event) => (event.type === "skills_delivered" && event.changes ? [event.changes] : []))[0] ?? null;

/** The events a turn says about EO's skills (EO-715): what it was given and what it loaded. */
const skillUsageOf = (events: readonly AgentEvent[]): AgentEvent[] => events.filter((event) => event.type === "skills_delivered" || event.type === "skill_loaded");
/** The skill folders under a directory, by slug — the files a backend finds. */
const skillFolders = (directory: string): string[] =>
  existsSync(directory) ? readdirSync(directory, { withFileTypes: true }).filter((entry) => entry.isDirectory()).map((entry) => entry.name).sort() : [];

/** Lets a fire-and-forget warm-up get as far as it gets in a few turns of the loop. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

/** Polls until `ready` holds, for a warm-up that has to reach a child process. */
async function until(ready: () => boolean, ms = 5_000): Promise<void> {
  const deadline = Date.now() + ms;
  while (!ready()) {
    if (Date.now() > deadline) throw new Error("timed out waiting");
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

/** Whether a process is gone. */
const gone = (pid: number | undefined) => {
  if (pid === undefined) return true;
  try {
    process.kill(pid, 0);
    return false;
  } catch {
    return true;
  }
};

/**
 * Reads a turn as the supervisor does — up to the event it stops on —
 * then stops reading, and settles once the adapter has let go of it.
 */
async function readUntil(stream: AsyncIterable<AgentEvent>, stop: (event: AgentEvent) => boolean): Promise<Outcome> {
  const iterator = stream[Symbol.asyncIterator]();
  let outcome: Outcome = { kind: "none" };
  for (;;) {
    const step = await iterator.next();
    if (step.done) break;
    if (step.value.type === "result") outcome = { kind: "result", data: step.value.data };
    if (stop(step.value)) break;
  }
  await iterator.return?.(undefined);
  return outcome;
}

/**
 * Reads a turn up to its first `output`, stops reading, and says whether
 * the adapter reported the turn as not ended — then ends whatever it
 * could not, so nothing outlives the case.
 */
async function survivorReported(stream: AsyncIterable<AgentEvent>, pids: () => (number | undefined)[]): Promise<boolean> {
  // A process nothing EO sends reaches is staged by taking its handle's
  // `kill` away; on Windows, taskkill reaches it whatever its handle
  // does, so that is taken away too.
  const taskkill = vi.spyOn(windowsTreeKill, "run").mockResolvedValue(false);
  try {
    const failed = await readUntil(stream, (event) => event.type === "output").then(
      () => null,
      (error: unknown) => error,
    );
    return isTurnNotEnded(failed) && failed.pids.length > 0 && failed.pids.every((pid) => pids().includes(pid));
  } finally {
    taskkill.mockRestore();
    for (const pid of pids()) if (pid !== undefined && !gone(pid)) process.kill(pid, "SIGKILL");
  }
}

/**
 * Reads a turn up to its first `output`, then cancels it as the
 * supervisor does a run: the signal aborted, a moment for the backend to
 * end the stream on its own, and then no more reading.
 */
async function cancelAfterOutput(stream: AsyncIterable<AgentEvent>, controller: AbortController): Promise<void> {
  const iterator = stream[Symbol.asyncIterator]();
  try {
    for (;;) {
      const step = await iterator.next();
      if (step.done) return;
      if (step.value.type === "output") break;
    }
    controller.abort();
    const deadline = Date.now() + 200;
    while (Date.now() < deadline) {
      const step = await Promise.race([iterator.next(), new Promise<null>((resolve) => setTimeout(() => resolve(null), Math.max(0, deadline - Date.now())))]);
      if (step === null || step.done) break;
    }
  } catch {
    // A cancelled turn may end in an error; what is asked is what is left running.
  } finally {
    await iterator.return?.(undefined).catch(() => undefined);
  }
}

/** A file for a stand-in agent to write its descendants' pids to (`escapingDescendants.ts`). */
const pidFile = () => join(scratchDirectory(), "descendants");

/**
 * Whether the agent and its descendants are gone, once given a moment —
 * every one of them where agents are contained, which is Linux here and
 * in CI (`owed`); ends them either way.
 */
async function treeGone(agentPids: readonly (number | undefined)[], file: string): Promise<boolean> {
  const descendants = await descendantPids(file);
  const agents = agentPids.filter((pid): pid is number => pid !== undefined);
  try {
    return await allGone([...agents, ...owed(descendants)], 1_000);
  } finally {
    sweepUp([...agents, ...descendants.values()]);
  }
}

/**
 * A side call wound down as soon as its answer starts (EO-577): whether
 * the backend was interrupted, whether EO had to kill it, what the end of
 * its turn said it spent, and whether it answered anyway.
 */
async function windingDown(provider: AgentProvider, interrupted: () => boolean) {
  const windDown = new AbortController();
  const signal = new AbortController();
  const events: AgentEvent[] = [];
  for await (const event of provider.sideCall!({ ...sideCallOpts, signal: signal.signal, windDown: windDown.signal })) {
    events.push(event);
    if (event.type === "output_delta") windDown.abort();
  }
  const usage = events.filter((event) => event.type === "usage").at(-1);
  return {
    interrupted: interrupted(),
    killed: signal.signal.aborted,
    spent: usage?.type === "usage" ? { tokensOut: usage.tokensOut } : null,
    answered: events.some((event) => event.type === "result"),
  };
}

/** What a person watching a streamed message sees, and what is stored after it. */
function streamed(events: readonly AgentEvent[]) {
  const written = events.filter((event) => event.type === "output_delta" || event.type === "output");
  const finished = written.find((event) => event.type === "output");
  return {
    deltas: written.flatMap((event) => (event.type === "output_delta" ? [{ stream: event.stream, text: event.text }] : [])),
    finished: finished?.type === "output" ? { type: finished.type, text: finished.text } : null,
    order: written.map((event) => event.type),
  };
}

/** The reasoning a turn reported, streamed and stored, and what it said as output. */
function reasoned(events: readonly AgentEvent[]) {
  return {
    reasoning: events.flatMap((event) => (event.type === "reasoning" ? [event.text] : [])),
    deltas: events.flatMap((event) => (event.type === "output_delta" ? [{ stream: event.stream, text: event.text }] : [])),
    outputs: events.flatMap((event) => (event.type === "output" ? [event.text] : [])),
  };
}

async function collect(stream: AsyncIterable<AgentEvent>): Promise<AgentEvent[]> {
  const out: AgentEvent[] = [];
  for await (const event of stream) out.push(event);
  return out;
}

async function thrownBy(stream: AsyncIterable<AgentEvent>): Promise<unknown> {
  try {
    await collect(stream);
  } catch (error) {
    return error;
  }
  throw new Error("expected the stream to throw");
}

const types = (events: readonly AgentEvent[]): string[] => events.map((event) => event.type);

const scratch: string[] = [];
afterEach(() => {
  for (const directory of scratch.splice(0)) rmSync(directory, { recursive: true, force: true });
});
function scratchDirectory(): string {
  const directory = mkdtempSync(join(tmpdir(), "eo-provider-parity-"));
  scratch.push(directory);
  return directory;
}

function lostThread(backend: Backend, lost: unknown, other: unknown): unknown {
  return {
    threadNotFound: isThreadNotFound(lost),
    threadId: (lost as ThreadNotFoundError).threadId,
    namesItsBackend: (lost as ThreadNotFoundError).provider === backend,
    anotherFailureIsLost: isThreadNotFound(other),
  };
}

/** What a fork asked for and answered, the two refusals read as the caller reads them: by `ok`, `reason` and the thread named. */
function forkObserved(asked: unknown, forked: AgentForkResult, events: readonly AgentEvent[], missing: AgentForkResult, other: AgentForkResult): unknown {
  const refusal = (result: AgentForkResult) => (result.ok ? { ok: true } : { ok: false, reason: result.reason, threadId: result.threadId });
  const first = events.find((event) => event.type === "thread_started");
  return {
    asked,
    fork: {
      ok: forked.ok,
      ownId: forked.ok && forked.threadId !== "thr-persisted",
      namedFirst: forked.ok && first?.type === "thread_started" && first.threadId === forked.threadId && events.findIndex((event) => event.type === "output") > events.indexOf(first),
    },
    outcome: outcomeOf(events),
    missing: refusal(missing),
    otherRefusal: refusal(other),
  };
}

/** Everything from the event after `from` through the first error: how an interrupted turn winds down. */
function windDown(events: readonly AgentEvent[], from: AgentEvent["type"]): unknown {
  const tail = events.slice(events.findIndex((event) => event.type === from) + 1);
  const through = tail.slice(0, tail.findIndex((event) => event.type === "error") + 1);
  const usage = through.find((event) => event.type === "usage");
  const error = through.find((event) => event.type === "error");
  return {
    windDown: types(through),
    tokensCounted: usage?.type === "usage" && usage.tokensIn > 0 && usage.tokensOut > 0,
    retryable: error?.type === "error" && error.retryable,
  };
}

function quotaReadings(backend: Backend, events: readonly AgentEvent[]): unknown {
  return {
    readings: events.flatMap((event) =>
      event.type !== "quota"
        ? []
        : [
            {
              ownBackend: event.provider === backend,
              // The windows are named by each backend's own scheme —
              // `five_hour` and `5_hour` — and a reading is kept per
              // provider, so the name is the backend's to choose. That it
              // is named at all is what the two share.
              windowNamed: event.window !== "" && event.window !== "unknown",
              utilization: event.utilization,
              status: event.status,
              resetsAt: event.resetsAt,
            },
          ],
    ),
  };
}

function serverReports(events: readonly AgentEvent[]): unknown {
  return {
    reports: events.flatMap((event) =>
      event.type !== "server_status"
        ? []
        : // Claude registers a plugin-delivered server as
          // `plugin:<plugin>:<server>`; the last segment is the name a
          // person attached it under, which is the name Codex uses.
          [event.servers.map((server) => ({ name: server.name.split(":").at(-1), status: server.status }))],
    ),
    beforeTheAgentSpoke: events.findIndex((event) => event.type === "server_status") < events.findIndex((event) => event.type === "output"),
  };
}

function interception(events: readonly AgentEvent[]): unknown {
  const at = events.findIndex((event) => event.type === "search_interception");
  const around = events.slice(Math.max(at - 1, 0), at + 2);
  const fired = events[at];
  const ids = around.map((event) => ("callId" in event ? event.callId : undefined));
  return {
    around: types(around),
    joinedToTheCall: ids.every((id) => typeof id === "string" && id === ids[0]),
    interception: fired?.type === "search_interception" ? { tool: fired.tool, kind: fired.kind, needle: fired.needle, suggestion: fired.suggestion } : null,
    outcome: outcomeOf(events),
  };
}

const ATTACH_FROM = { runId: "018f0000-0000-7000-8000-000000000412", directory: "/tmp/wt" };
const ATTACH_ARGS = { paths: ["shot.png"], caption: "The screen." };
const ATTACH_ACCEPTED = "EO attached this file to the ticket in one comment (c-1):\n- shot.png — attachment a-1";
const ATTACH_REFUSED = 'ATTACHMENT_REFUSED: Nothing was attached. "gone.png" does not exist.';

/**
 * Whether the `eo` server lists `attachment_add`, given the environment
 * a backend was told to start it with.
 *
 * The real service, built from that environment and asked for its list —
 * so this is the tool an agent would be shown, rather than a reading of
 * two variable names that the service might or might not agree with.
 */
function listsAttachmentAdd(env: Record<string, string> | undefined): boolean {
  const started = (createEoMcpService as (options: Record<string, unknown>) => { tools: { name: string }[]; close(): void })({
    dbPath: undefined,
    runId: env?.["EO_MCP_RUN_ID"] ?? null,
    runDirectory: env?.["EO_MCP_RUN_DIRECTORY"] ?? null,
  });
  try {
    return started.tools.some((tool) => tool.name === ATTACHMENT_ADD_TOOL_NAME);
  } finally {
    started.close();
  }
}

/**
 * The learning review's turn (EO-717, EO-732), for an agent whose grant
 * lists `comment` and not `memory_note`: the options a run's turn is
 * resumed with, and the same with the review's credential and the calls
 * it may make — what the supervisor's `reviewForkOptions` opens the fork
 * with.
 */
const REVIEW_EO_MCP = { serverPath: "/app/eoServer.mjs", enableCommentTool: true, enableMemoryNote: false };
/** What the supervisor allows a learning review to call (`reviewOnFork`). */
const REVIEW_CALLS = [MEMORY_READ_TOOL_NAME, MEMORY_NOTE_TOOL_NAME, ...SKILL_WRITE_TOOLS];
const runTurnOptions = (extra: AgentProviderResumeOptions = {}): AgentProviderResumeOptions =>
  ({
    cwd: "/tmp/wt",
    repositoryMcp,
    attachFrom: ATTACH_FROM,
    memoryScopes: [...MEMORY_SCOPES],
    skillScope: SCOPED_RUN,
    writeBridge: RUN_CREDENTIAL,
    ...extra,
  }) as AgentProviderResumeOptions;
const reviewForkOptions = (extra: AgentProviderResumeOptions = {}): AgentProviderResumeOptions =>
  runTurnOptions({ writeBridge: SKILL_REVIEW_CREDENTIAL, refuseCallsExcept: REVIEW_CALLS, ...extra });
/** A skill-only review's fork (EO-731): the run's options, its credential naming the skill tools alone, and `memory_note` refused with the rest. */
const SKILLS_ONLY_FORK_OPTIONS = (): AgentProviderResumeOptions =>
  runTurnOptions({ writeBridge: SKILLS_ONLY_CREDENTIAL, refuseCallsExcept: REVIEW_CALLS.filter((tool) => tool !== MEMORY_NOTE_TOOL_NAME) });
/** What Codex is told marks EO's hook as trusted, in a test that cannot ask the CLI. */
const HOOK_TRUST = async () => ({ key: "/<session-flags>/config.toml:pre_tool_use:0:0", hash: "sha256:abc123" });

/**
 * A worktree on `eo/EO-1` (EO-926): a real checkout, because the fence asks
 * git where a push with no explicit destination would go.
 */
function fenceCheckout(): string {
  const root = scratchDirectory();
  execFileSync("git", ["init", "-q", "-b", "eo/EO-1"], { cwd: root, stdio: "pipe" });
  // And `linked`, a link inside it to a directory outside it.
  symlinkSync(scratchDirectory(), join(root, "linked"), process.platform === "win32" ? "junction" : "dir");
  // And `climbing`, a dangling link to `pivot/../victim.txt` where `pivot`
  // leads outside: as text it names the worktree, and the kernel follows
  // `pivot` first. A junction cannot dangle, so on Windows it leads out directly.
  const outside = scratchDirectory();
  mkdirSync(join(outside, "nested"));
  symlinkSync(join(outside, "nested"), join(root, "pivot"), process.platform === "win32" ? "junction" : "dir");
  if (process.platform === "win32") symlinkSync(outside, join(root, "climbing"), "junction");
  else symlinkSync("pivot/../victim.txt", join(root, "climbing"));
  return root;
}
/** An implementer's fence and a reviewer's, as the git workspace lends them for that worktree. */
const implementerFence = (root: string): CallFence => ({ root, pushBranch: "eo/EO-1" });
const reviewerFence = (root: string): CallFence => ({ root, pushBranch: null });

const shellInput = (command: string) => ({ command });
const patchInput = (header: string) => ({ command: `*** Begin Patch\n${header}\n+x\n*** End Patch\n` });
/**
 * One call of each class the fence decides (EO-926), in each backend's own
 * name and input for it — what its `PreToolUse` hook is handed. The shell
 * is `Bash` on both; a file write is Claude's Write or Edit and Codex's
 * apply_patch.
 */
const FENCE_CALL_CLASSES: Record<"claude" | "codex", Record<string, [string, unknown]>> = {
  claude: {
    "leased push to its branch": ["Bash", shellInput("git push --force-with-lease origin eo/EO-1")],
    "forced push": ["Bash", shellInput("git push --force origin eo/EO-1")],
    "-f push": ["Bash", shellInput("git push -f")],
    "+refspec push": ["Bash", shellInput("git push --force-with-lease origin +eo/EO-1")],
    "push to another branch": ["Bash", shellInput("git push --force-with-lease origin main")],
    "pr merge": ["Bash", shellInput("gh pr merge 12 --squash")],
    "push from elsewhere": ["Bash", shellInput("cd /elsewhere && git push --force-with-lease")],
    "push in a substitution": ["Bash", shellInput('echo "$(git push --force origin eo/EO-1)"')],
    "merge in a substitution": ["Bash", shellInput('echo "$(gh pr merge 12 --squash)"')],
    "push with a config override": ["Bash", shellInput("git -c push.followTags=true push --force-with-lease origin HEAD:refs/heads/eo/EO-1")],
    "push after a subshell moved": ["Bash", shellInput("(cd /tmp); git push --force-with-lease")],
    "push after a config change": ["Bash", shellInput("git config remote.origin.push refs/heads/eo/EO-1:refs/heads/main && git push --force-with-lease")],
    "file write inside": ["Write", { file_path: "src/a.ts", content: "x" }],
    "file write outside": ["Write", { file_path: "/tmp/outside.txt", content: "x" }],
    "file edit outside": ["Edit", { file_path: "/tmp/outside.txt", old_string: "a", new_string: "b" }],
    "file write through a link": ["Write", { file_path: "linked/escape.txt", content: "x" }],
    "file write through a climbing link": ["Write", { file_path: "climbing", content: "x" }],
  },
  codex: {
    "leased push to its branch": ["Bash", shellInput("git push --force-with-lease origin eo/EO-1")],
    "forced push": ["Bash", shellInput("git push --force origin eo/EO-1")],
    "-f push": ["Bash", shellInput("git push -f")],
    "+refspec push": ["Bash", shellInput("git push --force-with-lease origin +eo/EO-1")],
    "push to another branch": ["Bash", shellInput("git push --force-with-lease origin main")],
    "pr merge": ["Bash", shellInput("gh pr merge 12 --squash")],
    "push from elsewhere": ["Bash", shellInput("cd /elsewhere && git push --force-with-lease")],
    "push in a substitution": ["Bash", shellInput('echo "$(git push --force origin eo/EO-1)"')],
    "merge in a substitution": ["Bash", shellInput('echo "$(gh pr merge 12 --squash)"')],
    "push with a config override": ["Bash", shellInput("git -c push.followTags=true push --force-with-lease origin HEAD:refs/heads/eo/EO-1")],
    "push after a subshell moved": ["Bash", shellInput("(cd /tmp); git push --force-with-lease")],
    "push after a config change": ["Bash", shellInput("git config remote.origin.push refs/heads/eo/EO-1:refs/heads/main && git push --force-with-lease")],
    "file write inside": ["apply_patch", patchInput("*** Add File: src/a.ts")],
    "file write outside": ["apply_patch", patchInput("*** Add File: /tmp/outside.txt")],
    "file edit outside": ["apply_patch", patchInput("*** Update File: /tmp/outside.txt")],
    "file write through a link": ["apply_patch", patchInput("*** Add File: linked/escape.txt")],
    "file write through a climbing link": ["apply_patch", patchInput("*** Add File: climbing")],
  },
};

/** What the hook decided, without what the turn recorded — for the turns whose observation names only the decisions. */
const decisionsOnly = (observed: ReturnType<typeof fenceObserved>) => ({ refused: observed.refused, allowed: observed.allowed, reasonSaid: observed.reasonSaid });

/** Which classes the fence refused and let through, whether every refusal said it was the fence, and the refusals the turn recorded. */
function fenceObserved(answers: Record<string, unknown>, events: AgentEvent[], root: string): { refused: string[]; allowed: string[]; reasonSaid: boolean; recorded: { rule: string; call: string }[] } {
  const decision = (answer: unknown) => (answer as { hookSpecificOutput?: { permissionDecision?: string; permissionDecisionReason?: string } } | null)?.hookSpecificOutput;
  const refused = Object.keys(answers).filter((name) => decision(answers[name])?.permissionDecision === "deny");
  return {
    refused: [...refused].sort(),
    allowed: Object.keys(answers).filter((name) => !refused.includes(name)).sort(),
    reasonSaid: refused.length > 0 && refused.every((name) => (decision(answers[name])?.permissionDecisionReason ?? "").includes("EO's fence")),
    // The worktree is a directory of this test's own, named as such.
    // And a Windows run's drive is left off, so `/tmp/outside.txt` reads the same everywhere.
    recorded: events.flatMap((event) => (event.type === "call_refused" ? [{ rule: event.rule, call: event.call.replaceAll(root, "<worktree>").replaceAll("\\", "/").replace(/^[A-Za-z]:\//, "/") }] : [])),
  };
}

/**
 * One call of each class a learning review may or may not make (EO-732),
 * in each backend's own name for it — what its `PreToolUse` hook is
 * handed.
 */
const REVIEW_CALL_CLASSES: Record<"claude" | "codex", Record<string, string>> = {
  claude: {
    shell: "Bash",
    "file edit": "Edit",
    "attached server": "mcp__github__create_issue",
    "administrative server": `mcp__${ADMIN_MCP_SERVER_NAME}__agent_save`,
    "skill load": "Skill",
    "eo's other tools": "mcp__eo__comment",
    memory_read: "mcp__eo__memory_read",
    memory_note: "mcp__eo__memory_note",
    "skill tools": "mcp__eo__skill_patch",
    "repository server": "mcp__repo__idx_symbol",
  },
  codex: {
    shell: "Bash",
    "file edit": "apply_patch",
    "attached server": "mcp__github__create_issue",
    "administrative server": `mcp__${ADMIN_MCP_SERVER_NAME}__agent_save`,
    "skill load": "mcp__eo__skill_read",
    "eo's other tools": "mcp__eo__comment",
    memory_read: "mcp__eo__memory_read",
    memory_note: "mcp__eo__memory_note",
    "skill tools": "mcp__eo__skill_patch",
    "repository server": "mcp__repo__idx_symbol",
  },
};

/** Which classes a hook refused and which it let through, from what it answered each class's call; and whether every refusal said why. */
function refusalsObserved(answers: Record<string, unknown>): { refused: string[]; allowed: string[]; reasonSaid: boolean } {
  const decision = (answer: unknown) => (answer as { hookSpecificOutput?: { permissionDecision?: string; permissionDecisionReason?: string } } | null)?.hookSpecificOutput;
  const refused = Object.keys(answers).filter((name) => decision(answers[name])?.permissionDecision === "deny");
  return {
    refused: refused.sort(),
    allowed: Object.keys(answers).filter((name) => !refused.includes(name)).sort(),
    reasonSaid: refused.every((name) => (decision(answers[name])?.permissionDecisionReason ?? "").includes("learning review")),
  };
}

/**
 * The learning review's skill tools (EO-718): a credential naming them,
 * on a fork; and the credential a run's own turn is handed, naming no
 * writes, on a resume — for an agent granted every write a grant can
 * give, so nothing but the credential decides.
 */
const SKILL_REVIEW_CREDENTIAL = { url: "http://127.0.0.1:1/agent-write", token: "item-1~skills.signed", writes: ["memory_note" as const, ...SKILL_WRITE_TOOLS] };
const RUN_CREDENTIAL = { url: "http://127.0.0.1:1/agent-write", token: "item-1.signed" };
/** A skill-only review's credential (EO-731), for a run that wrote its own notes: the skill tools and not memory_note. */
const SKILLS_ONLY_CREDENTIAL = { url: "http://127.0.0.1:1/agent-write", token: "item-1~skills-only.signed", writes: [...SKILL_WRITE_TOOLS] };
/** An agent granted every write a grant can give: comment and memory_note. */
const GRANTED_EO_MCP = { serverPath: "/app/eoServer.mjs", enableCommentTool: true, enableMemoryNote: true };

/**
 * The skill tools the `eo` server started from this environment lists, and
 * the writes its credential names — or, for a run's turn, that it was
 * handed one at all, and what it answers each skill tool's call with
 * (EO-732), which it must answer without reaching EO. With `withMemory`,
 * the memory tools it lists as well and what it answers a `memory_note`
 * call with (EO-731).
 */
async function skillToolsServed(env: Record<string, string> | undefined, withCredential: boolean, withMemory = false): Promise<unknown> {
  const bridge = env?.["EO_MCP_WRITE_BRIDGE"] === undefined ? null : (JSON.parse(env["EO_MCP_WRITE_BRIDGE"]) as { writes?: unknown });
  const started = (
    createEoMcpService as (options: Record<string, unknown>) => {
      tools: { name: string; inputSchema?: { properties?: Record<string, { items?: { properties?: Record<string, unknown> } }>; required?: string[] } }[];
      handle(request: unknown): Promise<{ result: { isError?: boolean; structuredContent?: { error?: { code?: string; message?: string } } } }>;
      close(): void;
    }
  )({
    dbPath: undefined,
    memoryScopes: (parseMemoryScopes as (raw: unknown) => unknown[])(env?.["EO_MCP_MEMORY_SCOPES"]),
    enableMemoryNote: env?.["EO_MCP_MEMORY_NOTE_ENABLED"] === "1",
    writeBridge: bridge,
  });
  try {
    const skillTools = started.tools.map((tool) => tool.name).filter((name) => (SKILL_WRITE_TOOLS as readonly string[]).includes(name)).sort();
    if (withCredential && withMemory) {
      const memory = started.tools.map((tool) => tool.name).filter((name) => name === "memory_note" || name === "memory_read").sort();
      const noted = await started.handle({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "memory_note", arguments: { scope: "project", text: "A fact." } } });
      return { skillTools, credential: { writes: bridge?.writes ?? null }, memory, memoryNote: noted.result.structuredContent?.error?.code ?? null };
    }
    if (withCredential) {
      const patch = started.tools.find((tool) => tool.name === "skill_patch")?.inputSchema;
      const patchArgs = {
        takes: Object.keys(patch?.properties ?? {}).sort(),
        required: patch?.required ?? null,
        edit: Object.keys(patch?.properties?.["edits"]?.items?.properties ?? {}).sort(),
      };
      return { skillTools, credential: { writes: bridge?.writes ?? null }, patchArgs };
    }
    const answers = await Promise.all(
      SKILL_WRITE_TOOLS.map((name, index) => started.handle({ jsonrpc: "2.0", id: index + 1, method: "tools/call", params: { name, arguments: { slug: "house-style" } } })),
    );
    const errors = answers.map((answer) => answer.result.structuredContent?.error);
    return {
      skillTools,
      bridged: bridge !== null,
      refused: errors.map((error) => error?.code ?? null),
      saysOnlyAReview: errors.every((error) => (error?.message ?? "").includes("Only a learning review may write skills")),
    };
  } finally {
    started.close();
  }
}

/** Every tool the `eo` server started from this environment lists, by name. */
function eoListed(env: Record<string, string> | undefined): string[] {
  const bridge = env?.["EO_MCP_WRITE_BRIDGE"] === undefined ? null : (JSON.parse(env["EO_MCP_WRITE_BRIDGE"]) as unknown);
  const started = (createEoMcpService as (options: Record<string, unknown>) => { tools: { name: string }[]; close(): void })({
    dbPath: undefined,
    enableCommentTool: env?.["EO_MCP_COMMENT_ENABLED"] === "1",
    runId: env?.["EO_MCP_RUN_ID"] ?? null,
    runDirectory: env?.["EO_MCP_RUN_DIRECTORY"] ?? null,
    memoryScopes: (parseMemoryScopes as (raw: unknown) => unknown[])(env?.["EO_MCP_MEMORY_SCOPES"]),
    enableMemoryNote: env?.["EO_MCP_MEMORY_NOTE_ENABLED"] === "1",
    writeBridge: bridge,
    skillSlugs: env?.["EO_MCP_SKILLS"] === undefined ? undefined : (JSON.parse(env["EO_MCP_SKILLS"]) as unknown),
  });
  try {
    return started.tools.map((tool) => tool.name);
  } finally {
    started.close();
  }
}

/** The skills a turn says it was given (`skills_delivered`), by slug. */
const offeredIn = (events: readonly AgentEvent[]): string[] => events.flatMap((event) => (event.type === "skills_delivered" ? event.slugs : []));

/** The administrative bearers an agent given `eo_admin` would be minted, counted (EO-717). */
function countedAdmin() {
  let minted = 0;
  return {
    admin: () => {
      minted += 1;
      return { server: { url: "http://127.0.0.1:9/mcp", envName: "EO_ADMIN_TOKEN" }, environment: { EO_ADMIN_TOKEN: `turn-bearer-${minted}` }, release: () => {} };
    },
    minted: () => minted,
  };
}


/** One turn's memory (EO-478): the section, rendered by the one renderer both backends' turns are given, and the scopes `memory_read` is told. */
const MEMORY_SCOPES = [
  { kind: "project", id: "project-p", name: "Payments" },
  { kind: "workspace", id: "workspace-w", name: "api" },
] as const;
const MEMORY_SECTION = renderMemorySection({
  scopes: MEMORY_SCOPES.map(({ kind, id, name }) => ({ scope: { kind, id }, name })),
  candidates: [
    { id: "m1", scope: { kind: "project", id: "project-p" }, body: "Settlements are in UTC.", source: { type: "person", personId: null }, createdAt: 0, updatedAt: 0, retiredAt: null, retiredReason: null, consolidationId: null, contradictsRepositoryFile: false },
  ],
  choice: { delivered: [], mode: "all", selectionRan: false, reason: null },
  now: 12 * 24 * 60 * 60 * 1000,
})!;
const MEMORY_CONTEXT = `${startOpts.context}\n\n${MEMORY_SECTION}`;
/**
 * The memory-writing block (EO-593), as the supervisor appends it to a
 * turn served `memory_note`: rendered by the one renderer, for the same
 * scopes, with no entry in either — so the turn has no memory section,
 * and the block still goes.
 */
const MEMORY_WRITING = renderMemoryWritingSection(MEMORY_SCOPES.map(({ kind, id, name }) => ({ scope: { kind, id }, name })))!;
const MEMORY_WRITING_CONTEXT = `${startOpts.context}\n\n${MEMORY_WRITING}`;

/** Whether the `eo` server lists `memory_read`, and for which scopes, given the environment a backend was told to start it with — asked of the real service. */
function memoryReadOffered(env: Record<string, string> | undefined): { listed: boolean; scopes: string[] } {
  const scopes = (parseMemoryScopes as (raw: unknown) => { id: string }[])(env?.["EO_MCP_MEMORY_SCOPES"]);
  const started = (createEoMcpService as (options: Record<string, unknown>) => { tools: { name: string }[]; close(): void })({ dbPath: undefined, memoryScopes: scopes });
  try {
    return { listed: started.tools.some((tool) => tool.name === MEMORY_READ_TOOL_NAME), scopes: scopes.map((scope) => scope.id) };
  } finally {
    started.close();
  }
}

const NOTE_ARGS = { scope: "project", text: "Run pnpm install before the tests.", replaces: ["m-0"] };
const NOTE_CLOSEST = "- `m-9`: Run pnpm install before running the tests.";
const NOTE_ACCEPTED = `EO noted this in the memory of Project: Payments (scope project-p). Later runs on other items are given it from now on. These active entries in that scope are close to it, closest first:\n${NOTE_CLOSEST}\nWhere one says the same as your note, or your note corrects it, write the note again with \`replaces\` naming that id and \`m-1\`, this note's own, so the fact is kept once.`;
const NOTE_REFUSED = 'MEMORY_NOTE_REFUSED: "workspace-v" is not a scope this run works in, so nothing was written. Use "project" or "workspace-w" (api).';

/** Whether the `eo` server lists `memory_note`, given the environment a backend was told to start it with — asked of the real service. */
function memoryNoteOffered(env: Record<string, string> | undefined): boolean {
  const scopes = (parseMemoryScopes as (raw: unknown) => unknown[])(env?.["EO_MCP_MEMORY_SCOPES"]);
  const started = (createEoMcpService as (options: Record<string, unknown>) => { tools: { name: string }[]; close(): void })({
    dbPath: undefined,
    memoryScopes: scopes,
    enableMemoryNote: env?.["EO_MCP_MEMORY_NOTE_ENABLED"] === "1",
  });
  try {
    return started.tools.some((tool) => tool.name === MEMORY_NOTE_TOOL_NAME);
  } finally {
    started.close();
  }
}

/**
 * Whether the `memory_note` the `eo` server lists takes `replaces` (EO-594),
 * given the environment a backend was told to start it with — asked of
 * the real service, so an argument one backend's server would not offer
 * is caught on that backend.
 */
function memoryNoteTakesReplaces(env: Record<string, string> | undefined): boolean {
  const scopes = (parseMemoryScopes as (raw: unknown) => unknown[])(env?.["EO_MCP_MEMORY_SCOPES"]);
  const started = (createEoMcpService as (options: Record<string, unknown>) => { tools: { name: string; inputSchema: { properties?: Record<string, unknown> } }[]; close(): void })({
    dbPath: undefined,
    memoryScopes: scopes,
    enableMemoryNote: env?.["EO_MCP_MEMORY_NOTE_ENABLED"] === "1",
  });
  try {
    return started.tools.find((tool) => tool.name === MEMORY_NOTE_TOOL_NAME)?.inputSchema.properties?.[MEMORY_NOTE_REPLACES] !== undefined;
  } finally {
    started.close();
  }
}

/** Whether a turn's first user message says when a note names the entries it replaces (EO-594), in the block's own words. */
function explainsReplaces(said: string | null | undefined): boolean {
  return said?.includes(`names that entry's id in \`${MEMORY_NOTE_REPLACES}\``) === true && MEMORY_WRITING.includes(`\`${MEMORY_NOTE_REPLACES}\``);
}

/**
 * `memory_note` calls and their answers as the transcript records them:
 * the call under the tool's bare name, the answer joined to it by id.
 * Recorded and nothing more — the write reached EO over the bridge as the
 * call was made (EO-543), which "agent writes through EO" proves.
 */
function memoryNoteCalls(events: readonly AgentEvent[]): unknown {
  const calls = events.filter((event): event is Extract<AgentEvent, { type: "tool_call" }> => event.type === "tool_call" && event.name === MEMORY_NOTE_TOOL_NAME);
  const ids = new Set(calls.map((call) => call.callId));
  const answers = events.filter((event): event is Extract<AgentEvent, { type: "tool_result" }> => event.type === "tool_result");
  return {
    call: calls[0] ? { name: calls[0].name, args: calls[0].args } : null,
    answers: answers.map((answer) => ({ joinedToTheCall: answer.callId !== undefined && ids.has(answer.callId) })),
    toldTheClosest: answers.some((answer) => answer.output.includes(NOTE_CLOSEST)),
    outcome: outcomeOf(events),
  };
}

/** `attachment_add` calls and their answers as the transcript records them — `memoryNoteCalls`'s reading. */
function attachmentCalls(events: readonly AgentEvent[]): unknown {
  const calls = events.filter((event): event is Extract<AgentEvent, { type: "tool_call" }> => event.type === "tool_call" && event.name === ATTACHMENT_ADD_TOOL_NAME);
  const ids = new Set(calls.map((call) => call.callId));
  const answers = events.filter((event): event is Extract<AgentEvent, { type: "tool_result" }> => event.type === "tool_result");
  return {
    call: calls[0] ? { name: calls[0].name, args: calls[0].args } : null,
    answers: answers.map((answer) => ({ joinedToTheCall: answer.callId !== undefined && ids.has(answer.callId) })),
    outcome: outcomeOf(events),
  };
}

/**
 * Drives one backend through reading the item's own files (EO-703).
 *
 * The files are rows with no comment in a real database on disk, made by
 * the migrations, and the prompt is the seed EO assembles for an item
 * holding them. `launch` starts a turn with that prompt and the database
 * EO would point the `eo` server at, and hands back the environment the
 * backend was told to start the server with and the first user turn it
 * sent; the reads are then made against the real service built from that
 * environment, so they find the files only if the adapter delivered the
 * database. `report` runs a turn in which the backend reports each call
 * and the answer it got.
 */
async function itemFilesIn(
  launch: (turn: Record<string, unknown>, dbPath: string) => Promise<{ env: Record<string, string> | undefined; said: string | null }>,
  report: (calls: { id: string; tool: string; args: unknown; result: EoToolResult }[]) => Promise<AgentEvent[]>,
): Promise<unknown> {
  const directory = scratchDirectory();
  const dbPath = join(directory, "eo.db");
  const handle = openMigratedTestDbAt(dbPath);
  const files = [
    { id: ITEM_TEXT_ID, name: "limits.txt", mimeType: "text/plain", bytes: Buffer.from(ITEM_TEXT_BYTES) },
    { id: ITEM_IMAGE_ID, name: "mock.png", mimeType: "image/png", bytes: Buffer.from([137, 80, 78, 71]) },
  ];
  try {
    const item = createTestItem(handle.db, { type: "story", title: "A story", body: "Do the thing.", stepId: "todo" });
    insertAttachments(
      handle.db,
      files.map((file) => {
        const storagePath = join(directory, file.name);
        writeFileSync(storagePath, file.bytes);
        return { id: file.id as Uuid, itemId: item.id, commentId: null, storagePath, name: file.name, mimeType: file.mimeType, size: file.bytes.length };
      }),
    );
  } finally {
    handle.close();
  }
  const context = assembleSeedContext({
    action: "implement",
    item: {
      key: "EO-1",
      title: "A story",
      body: "Do the thing.",
      acceptanceCriteria: [],
      actionOverrides: new Map(),
      workspaceKind: "git",
      files: files.map((file) => ({ id: file.id as Uuid, name: file.name, mimeType: file.mimeType, size: file.bytes.length, origin: "eo" as const, synchronizationState: "local" as const })),
    },
    sectionRenderers: [],
    dependencyKeys: [],
    stepComments: [],
    humanComments: [],
    omitted: { total: 0, byAuthorAndKind: [], attachments: [] },
  }).fullText;

  const launched = await launch({ context }, dbPath);
  const eo = (createEoMcpService as (options: Record<string, unknown>) => { handle(request: unknown): Promise<{ result: EoToolResult }>; close(): void })({
    dbPath: launched.env?.["EO_MCP_DB_PATH"],
  });
  const calls: { id: string; tool: string; args: unknown; result: EoToolResult }[] = [];
  try {
    for (const [index, file] of files.entries()) {
      const args = { attachmentId: file.id };
      const { result } = await eo.handle({ jsonrpc: "2.0", id: index, method: "tools/call", params: { name: "attachment_read", arguments: args } });
      calls.push({ id: `call-${String(index)}`, tool: "attachment_read", args, result });
    }
  } finally {
    eo.close();
  }
  const events = await report(calls);
  const recorded = events.filter((event): event is Extract<AgentEvent, { type: "tool_call" }> => event.type === "tool_call" && event.name === "attachment_read");
  const results = events.filter((event): event is Extract<AgentEvent, { type: "tool_result" }> => event.type === "tool_result");
  return {
    promptListsTheFiles: {
      namesTheTool: launched.said?.includes(`\`${eoToolName("attachment_read")}\``) === true,
      listsEach: files.map((file) => launched.said?.includes(`- ID: ${file.id}; name: ${file.name}; MIME type: ${file.mimeType}`) === true),
    },
    answered: calls.map(({ result }) => {
      const block = result.content[0] as { type: string; text?: string; mimeType?: string } | undefined;
      return block?.type === "image" ? { type: block.type, mimeType: block.mimeType } : block;
    }),
    recorded: recorded.map((call) => ({ name: call.name, args: call.args })),
    toldWhatEoSaid: recorded.map((call) => results.find((candidate) => candidate.callId !== undefined && candidate.callId === call.callId)?.output ?? null),
    outcome: outcomeOf(events),
  };
}

/** `repository_checkout` (EO-633): one call EO answers with a checkout, one it refuses, and the two sentences. */
const CHECKOUT_ARGS = { repository: "web", branch: "release/2.4" };
const CHECKOUT_REFUSED_ARGS = { repository: "web", branch: "nowhere" };
const CHECKOUT_MADE =
  "EO checked out `release/2.4` of web at /repos/web/.git/eo-references/EO-1/release%2F2.4, detached at 0a1b2c3: the commit `release/2.4` points to on web's remote, fetched just now.";
const CHECKOUT_REFUSAL = "web has no branch `nowhere`, on its remote `origin` or locally. Nothing was checked out.";

/** A working agent's prompt, by the one renderer both backends' turns are given, for a project of these repositories. */
function seedPrompt(repositories: ContextRepositoryInput[], repositoryName: string): string {
  return assembleSeedContext({
    action: "implement",
    item: { key: "EO-1", title: "A story", body: "Do the thing.", acceptanceCriteria: [], actionOverrides: new Map(), workspaceKind: "git" },
    sectionRenderers: [],
    dependencyKeys: [],
    stepComments: [],
    humanComments: [],
    omitted: { total: 0, byAuthorAndKind: [], attachments: [] },
    repositories,
    repositoryName,
  }).fullText;
}
const CHECKOUT_PROMPTS = {
  one: seedPrompt([{ name: "web", description: "The client" }], "web"),
  several: seedPrompt([{ name: "api", description: "The service" }, { name: "web", description: "The client" }], "api"),
};

/** Whether the `eo` server lists `repository_checkout`, given the environment a backend was told to start it with — asked of the real service. */
function listsRepositoryCheckout(env: Record<string, string> | undefined): boolean {
  const started = (createEoMcpService as (options: Record<string, unknown>) => { tools: { name: string }[]; close(): void })({
    dbPath: undefined,
    writeBridge: env?.["EO_MCP_WRITE_BRIDGE"] === undefined ? null : JSON.parse(env["EO_MCP_WRITE_BRIDGE"]),
  });
  try {
    return started.tools.some((tool) => tool.name === REPOSITORY_CHECKOUT_TOOL_NAME);
  } finally {
    started.close();
  }
}

/**
 * Drives one backend through `repository_checkout` (EO-633).
 *
 * `launch` starts a turn with the given options and hands back the
 * environment the backend was told to start the `eo` server with and the
 * first user turn it sent; `resume` does the same for a resumed turn;
 * `report` runs a turn in which the backend reports each call and the
 * answer it got. Between them the calls are made against the real
 * service built from the launched environment, so they reach EO only if
 * the adapter delivered the bridge, and what the backend reports is the
 * service's real answer.
 */
async function repositoryCheckoutIn(
  launch: (turn: Record<string, unknown>) => Promise<{ env: Record<string, string> | undefined; said: string | null }>,
  resume: (turn: Record<string, unknown>) => Promise<Record<string, string> | undefined>,
  report: (calls: { id: string; tool: string; args: unknown; result: EoToolResult }[]) => Promise<AgentEvent[]>,
): Promise<unknown> {
  const asked: AgentWriteRequest[] = [];
  const bridge = await startAgentWriteBridge(async (_itemId, request): Promise<AgentWriteAnswer> => {
    asked.push(request);
    return (request.args as { branch?: unknown }).branch === CHECKOUT_ARGS.branch
      ? { ok: true, text: CHECKOUT_MADE, data: { commit: "0a1b2c3" } }
      : { ok: false, code: "REPOSITORY_CHECKOUT_REFUSED", problem: CHECKOUT_REFUSAL };
  });
  try {
    const several = await launch({ context: CHECKOUT_PROMPTS.several, writeBridge: bridge.tokenFor("item-1") });
    const one = await launch({ context: CHECKOUT_PROMPTS.one, writeBridge: bridge.tokenFor("item-1") });
    const resumed = await resume({ writeBridge: bridge.tokenFor("item-1") });
    const without = await launch({});

    const eo = (createEoMcpService as (options: Record<string, unknown>) => { handle(request: unknown): Promise<{ result: EoToolResult }>; close(): void })({
      dbPath: undefined,
      writeBridge: several.env?.["EO_MCP_WRITE_BRIDGE"] === undefined ? null : JSON.parse(several.env["EO_MCP_WRITE_BRIDGE"]),
    });
    const calls: { id: string; tool: string; args: unknown; result: EoToolResult }[] = [];
    try {
      for (const [index, args] of [CHECKOUT_ARGS, CHECKOUT_REFUSED_ARGS].entries()) {
        const { result } = await eo.handle({ jsonrpc: "2.0", id: index, method: "tools/call", params: { name: REPOSITORY_CHECKOUT_TOOL_NAME, arguments: args } });
        calls.push({ id: `call-${String(index)}`, tool: REPOSITORY_CHECKOUT_TOOL_NAME, args, result });
      }
    } finally {
      eo.close();
    }
    const events = await report(calls);
    const recorded = events.filter((event): event is Extract<AgentEvent, { type: "tool_call" }> => event.type === "tool_call" && event.name === REPOSITORY_CHECKOUT_TOOL_NAME);
    const results = events.filter((event): event is Extract<AgentEvent, { type: "tool_result" }> => event.type === "tool_result");
    const named = `\`${eoToolName(REPOSITORY_CHECKOUT_TOOL_NAME)}\``;
    return {
      promptNamesTheTool: { one: one.said?.includes(named) === true, several: several.said?.includes(named) === true },
      listedWithABridge: listsRepositoryCheckout(several.env),
      listedOnResume: listsRepositoryCheckout(resumed),
      listedWithout: listsRepositoryCheckout(without.env),
      reachedEo: asked,
      refusedAsTheToolsError: calls[1]?.result.isError === true && textOfResult(calls[1].result) === `REPOSITORY_CHECKOUT_REFUSED: ${CHECKOUT_REFUSAL}`,
      recorded: recorded.map((call) => ({ name: call.name, args: call.args })),
      toldWhatEoSaid: [CHECKOUT_MADE, CHECKOUT_REFUSAL].map((sentence, index) => {
        const result = results.find((candidate) => candidate.callId !== undefined && candidate.callId === recorded[index]?.callId);
        return result?.output.includes(sentence) === true;
      }),
      outcome: outcomeOf(events),
    };
  } finally {
    await bridge.close();
  }
}

/** The pipeline a system agent asks about, and the start of what EO answers it (EO-534). */
const UPDATE_CONFLICT_ARGS = { pipelineId: "default" };
const UPDATE_CONFLICT_ANSWER = '"Delivery" (id: default) holds the EO\'s Delivery template\'s update (delivery) from 1.0, its base, to 1.1.';

/**
 * A call to `pipeline_update_conflict` as EO reads it out of a turn
 * (EO-534): which administrative tool the backend's spelling names, by
 * `adminToolOf` — the one reader of both spellings — what it was asked,
 * and whether the answer came back joined to it. Beside it, how the
 * catalog offers the tool: a read, and nothing else.
 */
function updateConflictCalls(events: readonly AgentEvent[]): unknown {
  const calls = events.filter((event): event is Extract<AgentEvent, { type: "tool_call" }> => event.type === "tool_call" && adminToolOf(event.name) !== null);
  const ids = new Set(calls.map((call) => call.callId));
  const answers = events.filter((event): event is Extract<AgentEvent, { type: "tool_result" }> => event.type === "tool_result");
  const tool = TOOLS.find((entry) => entry.name === "pipeline_update_conflict");
  return {
    offered: tool === undefined ? null : { kind: tool.kind, readOnly: tool.annotations?.readOnlyHint === true },
    readAs: calls[0] ? adminToolOf(calls[0].name) : null,
    args: calls[0]?.args ?? null,
    answers: answers.map((answer) => ({ joinedToTheCall: answer.callId !== undefined && ids.has(answer.callId), toldWhatEoSaid: answer.output.includes(UPDATE_CONFLICT_ANSWER) })),
    outcome: outcomeOf(events),
  };
}

/** The usage-limit messages a system agent answers and dismisses (EO-918), by ids the turn's calls name. */
const LIMIT_MESSAGE_ID = "019a0000-0000-7000-8000-000000000918";
const OTHER_LIMIT_MESSAGE_ID = "019a0000-0000-7000-8000-000000000919";
const MESSAGE_ANSWER_ARGS = { messageId: LIMIT_MESSAGE_ID, answer: "Carry on now" };
const MESSAGE_DISMISS_ARGS = { messageId: OTHER_LIMIT_MESSAGE_ID };
/** The system agent whose turn it is: what its credential is leased for, and what the message must record. */
const ANSWERING_AGENT = { id: "system-agent-918" as Uuid, config: { allowedTools: [`mcp__${ADMIN_MCP_SERVER_NAME}`] } };

/** What one backend's system-agent turn needs to reach EO's administrative server, as the engine hands it. */
interface AdminTurnSetup {
  /** The per-turn credential, as `engine.ts` gives both adapters. */
  admin: (directory?: string) => AdminMcpDispatch | null;
  /** Where the host is and its bearer's variable name, as the engine writes into Claude's `.mcp.json`. */
  delivery: AdminMcpDelivery | null;
}

/**
 * A system agent's turn calling `message_answer` and `message_dismiss`
 * on EO's administrative server (EO-918), against the real thing: an
 * in-memory database holding two usage-limit messages, the IPC handlers
 * the app registers, and the administrative listener up on its own
 * socket. Each backend's turn is handed that listener the way the engine
 * hands it (`adminDeliveryFor` / `adminDispatchFor`, leased for the turn's
 * agent), and its stubbed CLI makes the calls with what its adapter
 * delivered — so an adapter that drops the endpoint or the bearer leaves
 * both messages open. What reached the commands is read off the rows,
 * whose handler must be the agent the credential was leased for.
 */
async function messageToolsReached(turn: (setup: AdminTurnSetup) => Promise<AgentEvent[]>): Promise<unknown> {
  const handle = openMigratedTestDb();
  const host = createAdminMcpHost({ db: handle.db, version: "0.0.0-test" });
  try {
    const { registerAllHandlers } = await import("../ipc/handlers.js");
    registerAllHandlers(handle.db, undefined, { platform: fakePlatform() });
    for (const id of [LIMIT_MESSAGE_ID, OTHER_LIMIT_MESSAGE_ID]) {
      insertMessage(handle.db, { recipientId: LOCAL_PERSON_ID, source: "runtime_limit", body: "Claude's plan limit was reached.", options: ["Carry on now"] }, Date.now(), id);
    }
    const status = await host.start();
    if (status.problem !== null) throw new Error(status.problem);
    const lookup = () => host.endpoint();
    const events = await turn({ admin: (directory) => adminDispatchFor(ANSWERING_AGENT, lookup, directory), delivery: adminDeliveryFor(ANSWERING_AGENT, lookup) });
    const offeredAs = (name: string) => {
      const tool = TOOLS.find((entry) => entry.name === name);
      return tool === undefined ? null : { kind: tool.kind, external: toolsFor(false, "external").includes(tool), admin: toolsFor(false, "admin").includes(tool) };
    };
    const reached = (id: string) => {
      const message = getMessage(handle.db, id);
      return message === undefined ? null : { handledHow: message.handledHow, answer: message.answer, handledBy: message.handledBy };
    };
    return {
      offered: { answer: offeredAs("message_answer"), dismiss: offeredAs("message_dismiss") },
      readAs: events.flatMap((event) => (event.type === "tool_call" ? [adminToolOf(event.name)] : [])),
      // What the host answered, as the backend reported it back.
      told: events.flatMap((event) => (event.type === "tool_result" ? [event.output.includes("by the assistant")] : [])),
      reached: { answered: reached(LIMIT_MESSAGE_ID), dismissed: reached(OTHER_LIMIT_MESSAGE_ID) },
      outcome: outcomeOf(events),
    };
  } finally {
    await host.stop();
    clearHandlerRegistry();
    handle.close();
  }
}

/**
 * One MCP tool call, made as a CLI makes it: to the URL its configuration
 * names, with the `Authorization` header it declares, `${VAR}`s expanded
 * out of the environment the CLI was spawned with. Answers the text the
 * server sent back.
 */
async function callAsTheCli(server: { url: string; headers?: Record<string, string> }, env: Record<string, string>, name: string, args: Record<string, unknown>): Promise<string> {
  const headers = Object.fromEntries(Object.entries(server.headers ?? {}).map(([key, value]) => [key, value.replace(/\$\{(\w+)\}/g, (_, variable: string) => env[variable] ?? "")]));
  const client = new Client({ name: "stub-cli", version: "0" });
  try {
    await client.connect(new StreamableHTTPClientTransport(new URL(server.url), { requestInit: { headers } }));
    const answer = await client.callTool({ name, arguments: args });
    return (answer.content as { type: string; text?: string }[]).map((part) => part.text ?? "").join("");
  } catch (error) {
    return `failed: ${error instanceof Error ? error.message : String(error)}`;
  } finally {
    await client.close().catch(() => undefined);
  }
}

function cost(events: readonly AgentEvent[]): unknown {
  const usage = events.find((event) => event.type === "usage");
  if (usage?.type !== "usage") return { priced: false, unpriced: false };
  return { priced: Number.isInteger(usage.costCents) && (usage.costCents ?? 0) > 0, unpriced: "unpriced" in usage && usage.unpriced !== undefined };
}

/**
 * What two runs on one thread are recorded as (EO-490): each run's usage
 * events through the tally the supervisor records with, the second told
 * what the first recorded, as `driveToCompletion` tells a resumed run.
 * The second run's cost is its own when it is below the first's — it
 * spent less than a third of the first run's tokens, and a figure that
 * carried the first run over would be above it.
 */
function recordedOnThread(first: readonly AgentEvent[], second: readonly AgentEvent[]) {
  const recorded = (events: readonly AgentEvent[], earlierOnThread: ThreadUsage | null) => {
    const tally = createUsageTally({ earlierOnThread });
    for (const event of events) if (event.type === "usage") tally.record(event);
    return tally.totals();
  };
  const one = recorded(first, null);
  const two = recorded(second, one);
  return {
    firstRun: { tokensIn: one.tokensIn, tokensOut: one.tokensOut },
    secondRun: { tokensIn: two.tokensIn, tokensOut: two.tokensOut },
    secondChargedOnlyItsOwn: two.costCents > 0 && two.costCents < one.costCents,
  };
}

/**
 * Every action the registry has an answer for, each with what one
 * backend said was wrong with the schema it was sent (EO-387).
 *
 * `sent` runs a turn asking for that action's answer and hands back the
 * schema that crossed to the backend. One that never crossed is a
 * refusal too: a turn dispatched without its schema is not a turn whose
 * schema was sendable.
 */
async function refusedSchemas(sent: (outputSchema: Record<string, unknown>) => Promise<unknown>, violations: (schema: unknown) => string[]): Promise<string[]> {
  const registry = developerRegistry();
  const refused: string[] = [];
  for (const action of answerActions(registry)) {
    const crossed = await sent(outputSchemaFor(registry, action)!);
    if (crossed === undefined) refused.push(`${action}: no schema reached the backend`);
    else refused.push(...violations(crossed).map((violation) => `${action} ${violation}`));
  }
  return refused;
}

const ASSIST_SCHEMA = outputSchemaFor(developerRegistry(), "assist")!;

/**
 * A role's own definition of an action, in the registry the way
 * `registryForProject` puts it there (EO-421): `qa` defines `alignment`
 * with two results and one field an answer may leave out.
 */
const QA_ALIGNMENT = {
  id: "018f0000-0000-7000-8000-000000000421",
  role: "qa",
  action: "alignment",
  description: "Check the work against what was asked for.",
  results: [
    { key: "aligned", label: "Aligned", meaning: "Everything asked for is there." },
    { key: "gaps_found", label: "Gaps found", meaning: "Something asked for is missing." },
  ],
  fields: { type: "object", properties: { gaps: { type: "array", items: { type: "string" } } } },
  createdAt: 1,
  updatedAt: 1,
};
const QA_REGISTRY: Registry = {
  ...developerRegistry(),
  actionDefinitions: new Map([["qa", new Map([["alignment", { definition: QA_ALIGNMENT, schema: actionDefinitionOutputSchema(QA_ALIGNMENT) }]])]]),
};
/** What a `qa` run on `alignment` is dispatched with — resolved by role, as the supervisor resolves it. */
const QA_ALIGNMENT_SCHEMA = outputSchemaFor(QA_REGISTRY, "alignment", undefined, "qa")!;
const QA_ALIGNMENT_ANSWER = { result: "gaps_found", summary: "The export button is missing." };

/**
 * What a backend was asked for and what EO made of its answer, for the
 * role-defined action.
 *
 * `crossed` is the schema as it left EO for that backend, which is not
 * the same document twice: OpenAI's strict subset requires every key and
 * spells an optional one as nullable. What has to be the same is what is
 * read off it here — the keys `result` may take and that `summary` must
 * be there — and that the answer, once back through the adapter, is one
 * the definition accepts.
 */
function definedAnswer(crossed: unknown, violations: (schema: unknown) => string[], events: readonly AgentEvent[]): unknown {
  const branches = ((crossed as { properties?: { outcome?: { anyOf?: Record<string, unknown>[] } } } | undefined)?.properties?.outcome?.anyOf ?? []) as {
    properties?: { result?: { enum?: string[] } };
    required?: string[];
  }[];
  const branch = branches.find((candidate) => candidate.properties?.result?.enum !== undefined);
  const outcome = outcomeOf(events);
  return {
    refused: crossed === undefined ? ["no schema reached the backend"] : violations(crossed),
    resultKeys: branch?.properties?.result?.enum ?? null,
    requiresSummary: branch?.required?.includes("summary") ?? false,
    answer: outcome.kind === "result" ? validateActionResult(QA_REGISTRY, "alignment", outcome.data, undefined, "qa") : outcome,
  };
}

/**
 * What EO makes of an `assist` answer that set a step's inputs and a
 * proposed module's — and the step settings, route flag and pipeline
 * fields a draft may carry (EO-520), with every key the agent left out
 * still absent rather than null.
 */
function mapsRead(events: readonly AgentEvent[]): unknown {
  const outcome = outcomeOf(events);
  const validated = validateActionResult(developerRegistry(), "assist", outcome.kind === "result" ? outcome.data : undefined);
  if (!validated.ok) return { valid: false, why: validated.error };
  const value = validated.value as {
    draft?: { steps: Record<string, unknown>[]; routes: Record<string, unknown>[]; name?: unknown; icon?: unknown; restoredFrom?: unknown; entryRules?: unknown };
    modules?: { manifest: { inputs: unknown } }[];
  };
  const settings = (step: Record<string, unknown> | undefined) =>
    Object.fromEntries(["timeoutMs", "watch", "workspaceId", "workspaceMode"].filter((key) => step !== undefined && key in step).map((key) => [key, step![key]]));
  return {
    valid: true,
    stepInputs: value.draft?.steps[0]?.["inputs"],
    moduleInputs: value.modules?.[0]?.manifest.inputs,
    stepSettings: value.draft?.steps.map(settings),
    requiresComment: value.draft?.routes[0]?.["requiresComment"],
    pipeline: { name: value.draft?.name, icon: value.draft?.icon, restoredFrom: value.draft?.restoredFrom, entryRules: value.draft?.entryRules },
  };
}

/** What EO makes of an `assist` answer planning a test (EO-587): the draft's steps, and the trial plan as validated. */
function trialRead(events: readonly AgentEvent[]): unknown {
  const outcome = outcomeOf(events);
  const validated = validateActionResult(developerRegistry(), "assist", outcome.kind === "result" ? outcome.data : undefined);
  if (!validated.ok) return { valid: false, why: validated.error };
  const value = validated.value as { draft?: { steps: { id: string }[] }; trial?: unknown };
  return { valid: true, steps: value.draft?.steps.map((step) => step.id), trial: value.trial };
}

/**
 * What EO makes of an `assist` answer offering cards (EO-521, EO-862):
 * the cards as validated, and which of the other cards a reply can carry
 * came with them — none, since cards come on their own.
 */
function cardRead(events: readonly AgentEvent[]): unknown {
  const outcome = outcomeOf(events);
  const validated = validateActionResult(developerRegistry(), "assist", outcome.kind === "result" ? outcome.data : undefined);
  if (!validated.ok) return { valid: false, why: validated.error };
  const value = validated.value as Record<string, unknown>;
  const besideIt = ["draft", "modules", "actions", "change"].filter((key) => value[key] !== undefined && value[key] !== null);
  if ((value["proposals"] as unknown[] | undefined)?.length) besideIt.push("proposals");
  if ((value["questions"] as unknown[] | undefined)?.length) besideIt.push("questions");
  return { valid: true, cards: value["cards"], besideIt };
}

/**
 * Debug mode's capture, wrapped round an adapter the way the supervisor
 * wraps it (EO-392): one function for both backends, which is the point.
 */
function capturing(provider: AgentProvider, backend: Backend, purpose: DebugSent["purpose"] = "dispatch") {
  const sent: DebugSent[] = [];
  return {
    sent,
    provider: capturingProvider(provider, { backend, purpose, refusal: null, threadInstructions: null, outputSchemaName: "implement" }, (record) => sent.push(record)),
  };
}

/**
 * The learning review's fork as the supervisor opens it (EO-717), with a
 * write credential carrying a value that must not be written down, the
 * index server carrying another (EO-734). Nothing is withheld: the fork
 * is opened with the run's own servers and skills (EO-732).
 */
const capturedReviewFork = (): AgentProviderResumeOptions => ({
  cwd: "/tmp/wt",
  repositoryMcp: repositoryMcpWithSecret,
  writeBridge: { url: "http://127.0.0.1:1/agent-write", token: `item-1~${SECRET}`, writes: ["memory_note" as const] },
});

/** The observation for "debug capture of the learning review", held against what the backend's stub was handed. */
function forkCaptured(sent: DebugSent | undefined, events: readonly AgentEvent[], got: { prompt: unknown; model: unknown; servers: string[] }): unknown {
  return {
    purpose: sent?.purpose,
    thread: { mode: sent?.thread.mode, threadId: sent?.thread.threadId },
    instructionsSent: sent?.instructions.sent,
    // The message, before the Skills section Codex says again on a forked
    // turn as on a resumed one (EO-721); that it is recorded as sent is the line below.
    prompt: sent?.prompt.split("\n\n")[0],
    promptIsWhatTheBackendGot: sent !== undefined && sent.prompt === got.prompt,
    describesItsSession: sent?.session.described,
    model: sent?.session.model,
    modelIsWhatTheBackendGot: sent?.session.model === got.model,
    servers: [...(sent?.session.mcpServers ?? [])].sort(),
    serversAreTheOnesHandedOver: JSON.stringify([...(sent?.session.mcpServers ?? [])].sort()) === JSON.stringify([...got.servers].sort()),
    // By slug: Claude names a plugin's skill under the plugin's prefix.
    skills: sent?.session.skills.map((skill) => skill.replace(/^eo-attachments:/, "")),
    secretRecorded: JSON.stringify(sent ?? null).includes(SECRET),
    answered: events.flatMap((event) => (event.type === "output" ? [event.text] : [])).join(""),
  };
}

/**
 * The observation for "debug capture": what was recorded, held against
 * what the backend's stub was actually handed.
 *
 * `got` is the adapter's half — read off the SDK's `query` on one
 * backend and off the app-server's launch and requests on the other.
 * Everything else is the same for both, because the capture is.
 */
function debugCapture(
  started: DebugSent | undefined,
  resumed: DebugSent | undefined,
  got: { instructions: unknown; prompt: unknown; resumedPrompt: unknown; model: unknown; servers: string[]; instructionsSlot: string },
  unnamed: { sent: DebugSent | undefined; started: readonly AgentEvent[]; resumed: readonly AgentEvent[] },
): unknown {
  /** The model the backend said the thread runs on — `thread_started`'s. */
  const reported = (events: readonly AgentEvent[]) => events.flatMap((event) => (event.type === "thread_started" ? [event.model] : []))[0];
  return {
    instructions: started?.instructions.text,
    instructionsAreWhatTheBackendGot: started?.instructions.sent === true && started.instructions.text === got.instructions,
    // The context, before the Skills section each backend words its own way.
    prompt: started?.prompt.split("\n\n")[0],
    promptIsWhatTheBackendGot: started?.prompt === got.prompt,
    // Under the name each backend's section calls a skill; the slug is what is compared.
    skillsNamedInThePrompt: [...(started?.prompt ?? "").matchAll(/^- `(?:eo-attachments:)?([a-z0-9-]+)` — /gm)].map((match) => match[1]),
    startedThread: { mode: started?.thread.mode, threadId: started?.thread.threadId },
    resumedThread: { mode: resumed?.thread.mode, threadId: resumed?.thread.threadId },
    instructionsSentOnResume: resumed?.instructions.sent,
    // The message, before the Skills section Codex says again on a resumed
    // turn (EO-721) — a thread opened before `skill_read` was told to read
    // a file — and Claude, whose Skill tool lists its skills, does not.
    // That it is recorded as sent is the line below.
    resumedPrompt: resumed?.prompt.split("\n\n")[0],
    resumedPromptIsWhatTheBackendGot: resumed?.prompt === got.resumedPrompt,
    describesItsSession: started?.session.described === true && resumed?.session.described === true,
    namesItsInstructionsSlot: started?.session.instructionsSlot === got.instructionsSlot,
    model: started?.session.model,
    modelIsWhatTheBackendGot: started?.session.model === got.model,
    namesItsSandboxOrApprovalPolicy: (started?.session.policy.length ?? 0) > 0 && started?.session.policy.every((entry) => entry.value !== ""),
    // Sorted: the order servers are registered in is each backend's own.
    servers: [...(started?.session.mcpServers ?? [])].sort(),
    serversAreTheOnesHandedOver: JSON.stringify([...(started?.session.mcpServers ?? [])].sort()) === JSON.stringify([...got.servers].sort()),
    secretRecorded: JSON.stringify([started, resumed]).includes(SECRET),
    // The case "the model actually used" turns on (EO-392): EO names
    // none, so the record of the send has none to give, and the only
    // statement of which model answered is the backend's own.
    whenNoModelIsNamed: { recordedAsNamed: unnamed.sent?.session.model, reportedByTheBackend: reported(unnamed.started), reportedOnResumeToo: reported(unnamed.resumed) },
  };
}

/** One judgement for both backends, as there is one classifier: every call it is asked about is a broad search for `x`. */
const alwaysNudge: SearchNudge = async () => ({ kind: "symbol", needle: "x", nudge: "use the index" });

/** An index that names its tools and can be asked what it holds — what makes a nudge worth giving (EO-173). */
const repositoryMcp = {
  name: "repo",
  command: "/opt/eo/index-tool",
  args: ["serve", "--mcp"],
  env: {},
  answers: { symbol: "idx_symbol", area: "idx_area", reach: ["idx_callers"], files: "idx_files" },
  knows: async () => [],
};

const SEARCH = { command: "grep -rn x ." };

/** The index server again, this time carrying a value in its environment that must not be written down. */
const repositoryMcpWithSecret = { ...repositoryMcp, env: { INDEX_TOKEN: SECRET } };

/**
 * The story of the index for agents as the developer pack recorded it (rust/W8.md P3b,
 * `shell/ported.indexForAgents.test.ts`), which apps/shell's `ported/index_for_agents.rs` replays
 * against the Rust pack: each `search.nudge` step is one tool call the pack was asked about, the
 * spelling it was asked in, and the sentence it answered.
 */
interface RecordedNudge {
  call: { pack?: string; args?: { server: { name: string; answers?: { symbol: string; area: string; reach: string[]; files: string } }; tool: string; input: { command?: string }; spelling: string } };
  answer: { kind: string; needle: string | null; nudge: string } | null;
}
const INDEX_STORY = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../../../shell/tests/fixtures/ported-index-for-agents.json"), "utf8")) as { steps: RecordedNudge[] };

/** A search of the whole checkout for a name the recorded index holds. */
const INDEX_SEARCH = { command: "grep -rn transitionOrder ." };

/** The step of the story that asked about `INDEX_SEARCH` in `spelling`, and what the pack said. */
function recordedNudge(spelling: string): { server: { name: string; answers: { symbol: string; area: string; reach: string[]; files: string } }; said: string } {
  const step = INDEX_STORY.steps.find((candidate) => candidate.call.pack === "search.nudge" && candidate.call.args?.spelling === spelling && candidate.call.args.tool === "Bash" && candidate.call.args.input.command === INDEX_SEARCH.command && candidate.answer !== null);
  const server = step?.call.args?.server;
  if (step?.answer == null || server?.answers === undefined) throw new Error(`ported-index-for-agents.json records no nudge for ${INDEX_SEARCH.command} in ${spelling}'s spelling`);
  return { server: { name: server.name, answers: server.answers }, said: step.answer.nudge };
}

/**
 * The index a checkout lends a turn, as the recorded story's provider named it: its server's
 * name, its own tool names (read from the recording, since nothing outside the provider spells
 * them), and an index that holds the one name `INDEX_SEARCH` is after.
 */
function indexedRepositoryMcp(spelling: string) {
  const { server } = recordedNudge(spelling);
  return {
    name: server.name,
    command: "/opt/eo/index-tool",
    args: ["serve", "--mcp"],
    env: {},
    answers: server.answers,
    knows: async (question: { of: string; name?: string }) => (question.of === "symbol" && question.name === "transitionOrder" ? [{ name: "transitionOrder", path: "src/order.ts" }] : []),
  };
}

/**
 * What the pack's nudge came to on a backend: what fired, whether the sentence names the index's
 * tools in `spelling` (this backend's) and none in `other` (the other backend's), and whether it
 * is the sentence the recorded story holds the Rust pack to for this spelling.
 */
function ownNudge(events: readonly AgentEvent[], spelling: string, other: string): unknown {
  const { server, said } = recordedNudge(spelling);
  const fired = events.find((event) => event.type === "search_interception");
  const suggestion = fired?.type === "search_interception" ? fired.suggestion : "";
  const named = [server.answers.symbol, server.answers.area, ...server.answers.reach];
  const here = qualifyForSpelling(server.name, spelling);
  const there = qualifyForSpelling(server.name, other);
  return {
    interception: fired?.type === "search_interception" ? { tool: fired.tool, kind: fired.kind, needle: fired.needle } : null,
    namesTheIndexToolsAsThisBackendSpellsThem: named.every((tool) => suggestion.includes(here(tool))),
    namesOneAsTheOtherBackendSpellsIt: named.some((tool) => suggestion.includes(there(tool))),
    isTheSentenceTheRustPackIsHeldTo: suggestion === said,
    outcome: outcomeOf(events),
  };
}

/**
 * EO's administrative server as a host that mints a bearer per turn
 * (EO-444), and the record of what was minted and let go of.
 */
/**
 * Bearers leased for a directory (EO-700): each minted bearer remembers
 * the directory it was asked for, so a launch can be read back as the
 * directory its bearer was leased for.
 */
function directoryLeases() {
  const leasedFor = new Map<string, string | undefined>();
  const admin = (directory?: string) => {
    const token = `turn-bearer-${leasedFor.size + 1}`;
    leasedFor.set(token, directory);
    return { server: { url: "http://127.0.0.1:9/mcp", envName: "EO_ADMIN_TOKEN" }, environment: { EO_ADMIN_TOKEN: token }, release: () => {} };
  };
  const observation = (bearers: (string | undefined)[]) => ({ launchedWithBearerLeasedFor: bearers.map((bearer) => (bearer === undefined ? null : (leasedFor.get(bearer) ?? null))) });
  return { admin, observation };
}

function adminLeases() {
  let minted = 0;
  let released = 0;
  const admin = () => {
    minted += 1;
    return { server: { url: "http://127.0.0.1:9/mcp", envName: "EO_ADMIN_TOKEN" }, environment: { EO_ADMIN_TOKEN: `turn-bearer-${minted}` }, release: () => (released += 1) };
  };
  /**
   * One turn, drained, with whether its bearer was let go while the CLI
   * was still at work and how many times it was let go in all.
   *
   * "At work" is every event but the result. Codex's result is the
   * adapter's own, named after the app-server has gone — by when its
   * bearer has rightly been let go — where Claude's arrives from the CLI.
   * Every event before it, on both, is the CLI still talking.
   */
  async function turn(stream: AsyncIterable<AgentEvent>): Promise<{ early: boolean; after: number }> {
    const before = released;
    let early = false;
    for await (const event of stream) {
      if (event.type !== "result" && released !== before) early = true;
    }
    return { early, after: released - before };
  }
  function observation(bearers: unknown[], turns: { early: boolean; after: number }[]) {
    return { bearers, releasedBeforeTheTurnWasOver: turns.map((one) => one.early), releasedOnceItWas: turns.map((one) => one.after) };
  }
  return { admin, turn, observation };
}

/**
 * The admin bearers minted for a warm start, each counted as it is let go.
 *
 * Its own ledger rather than `adminLeases`: here several bearers are in
 * play at once and what matters is which of them went when.
 */
function bearerLedger() {
  const minted: string[] = [];
  const released = new Map<string, number>();
  const admin = () => {
    const token = `turn-bearer-${minted.length + 1}`;
    minted.push(token);
    return { server: { url: "http://127.0.0.1:9/mcp", envName: "EO_ADMIN_TOKEN" }, environment: { EO_ADMIN_TOKEN: token }, release: () => released.set(token, (released.get(token) ?? 0) + 1) };
  };
  /** Drains a turn, saying whether `token` was let go while the CLI was still at work (see `adminLeases.turn`). */
  async function turn(stream: AsyncIterable<AgentEvent>, token: () => string | undefined): Promise<boolean> {
    let early = false;
    for await (const event of stream) {
      const held = token();
      if (event.type !== "result" && held !== undefined && released.has(held)) early = true;
    }
    return early;
  }
  /** Whether every bearer minted so far has been let go exactly once, said so a failure shows which. */
  function lettingGo(): string {
    const counts = minted.map((token) => released.get(token) ?? 0);
    return counts.every((count) => count === 1) ? "each exactly once" : `minted ${minted.join(", ")}; let go ${counts.join(", ")} times`;
  }
  function observation(launchTokens: (string | undefined)[], turnRanOnTheWarmOne: boolean, early: boolean) {
    return {
      launches: launchTokens.length,
      turnRanOnTheWarmOne,
      eachSpawnedWithAToken: launchTokens.every((token) => token !== undefined && minted.includes(token)),
      warmBearerLetGoBeforeTheTurnWasOver: early,
      bearersLetGo: lettingGo(),
    };
  }
  const held = () => minted.filter((token) => !released.has(token)).length;
  return { admin, turn, observation, lettingGo, held, released, minted };
}


/**
 * Whether a call was known to be open while the tool was at work — at the
 * progress it reported mid-call, a heartbeat that names no call — and
 * closed once the turn was over, read the way the inactivity guard reads
 * the events (`noteActivity`).
 */
function runningToolSeen(events: AgentEvent[]): { openWhileRunning: boolean; closedAfter: boolean } {
  const along = callsOpenAlong(events);
  const midCall = events.findIndex((event) => event.type === "heartbeat" && event.callStarted === undefined);
  return { openWhileRunning: midCall >= 0 && along[midCall] === true, closedAfter: along.at(-1) === false };
}

function callsOpenAlong(events: AgentEvent[]): boolean[] {
  const open = new Set<string>();
  return events.map((event) => {
    if (event.type === "heartbeat" && event.callStarted) open.add(event.callStarted);
    else if (event.type === "tool_call" && event.callId) open.add(event.callId);
    else if (event.type === "tool_result" && event.callId) open.delete(event.callId);
    return open.size > 0;
  });
}

// ───────────────────────────── Claude ─────────────────────────────
//
// The stub is the SDK's `query`: a function handed the prompt stream and
// the options, answering with the messages a CLI would send.

type SdkCall = { prompt: unknown; options: Record<string, unknown> };
type ClaudeHooks = { PreToolUse?: { hooks: ((input: unknown) => Promise<unknown>)[] }[] };

const sdk = {
  init: (extra: Record<string, unknown> = {}) => ({ type: "system", subtype: "init", session_id: "sess-1", ...extra }) as unknown as SDKMessage,
  says: (text: string) => ({ type: "assistant", message: { content: [{ type: "text", text }] }, session_id: "sess-1" }) as unknown as SDKMessage,
  calls: (id: string, name: string, input: unknown) => ({ type: "assistant", message: { content: [{ type: "tool_use", id, name, input }] }, session_id: "sess-1" }) as unknown as SDKMessage,
  answers: (id: string, content: string) =>
    ({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, is_error: false, content }] }, parent_tool_use_id: null, session_id: "sess-1" }) as unknown as SDKMessage,
  result: (overrides: Record<string, unknown> = {}) =>
    ({ type: "result", subtype: "success", result: "done", total_cost_usd: 0.0234, usage: { input_tokens: 1_200, output_tokens: 340 }, session_id: "sess-1", ...overrides }) as unknown as SDKMessage,
  rateLimit: (info: Record<string, unknown>) => ({ type: "rate_limit_event", rate_limit_info: info, uuid: "u-1", session_id: "sess-1" }) as unknown as SDKMessage,
  /** One Messages API streaming event, as `includePartialMessages` delivers it. */
  stream: (event: Record<string, unknown>) => ({ type: "stream_event", event, parent_tool_use_id: null, uuid: "u-s", session_id: "sess-1" }) as unknown as SDKMessage,
};

function textOf(message: SDKUserMessage): string {
  const content = message.message.content;
  return typeof content === "string" ? content : content.map((block) => ("text" in block ? block.text : "")).join("");
}

/** A `query` that plays `messages`, keeping what it was called with. */
function scripted(messages: SDKMessage[]) {
  const calls: SdkCall[] = [];
  const runQuery = ((params: { prompt: unknown; options?: Record<string, unknown> }) => {
    calls.push({ prompt: params.prompt, options: params.options ?? {} });
    return (async function* () {
      yield* messages;
    })();
  }) as never;
  return { runQuery, calls };
}

/** A `query` that fails the way a real one does: on the first `next()`. */
function refusing(error: Error) {
  return (() => ({ [Symbol.asyncIterator]: () => ({ next: () => Promise.reject(error) }) })) as never;
}

/** The text of the first user message a `query` was handed. */
async function firstSaid(call: SdkCall | undefined): Promise<string | null> {
  for await (const sent of (call?.prompt ?? []) as AsyncIterable<SDKUserMessage>) return textOf(sent);
  return null;
}

const claudeTurn = async (messages: SDKMessage[], start: Record<string, unknown> = {}) =>
  collect(createClaudeProvider({ runQuery: scripted(messages).runQuery, enableCommentTool: false }).start({ ...startOpts, ...start } as never));

/**
 * Run scopes that record what they were asked to plan and make no scope
 * (EO-738): the tree then starts as it would have anyway, so a proof sees
 * the request without depending on this machine having systemd.
 */
function recordingRunScopes(expectedCommand: (command: string, args: readonly string[]) => boolean) {
  const planned: RunProcessScope[] = [];
  const handedOver: [string, string][] = [];
  let plannedTheBackend = true;
  const scopes: RunScopes = {
    availability: () => ({ applies: true }),
    plan(scope, _name, command, args) {
      planned.push({ ...scope });
      if (!expectedCommand(command, args)) plannedTheBackend = false;
      return null;
    },
    outOfMemory: async () => null,
    handOver: (from, to) => {
      handedOver.push([from, to]);
    },
  };
  return { scopes, handedOver, observation: () => ({ planned, plannedTheBackend }) };
}

/**
 * The PATH an agent is spawned with (EO-906), over the PATH an app
 * started from the Dock inherits: `spawn` starts one turn and answers
 * with the PATH its CLI was spawned with, once before the login shell
 * answers and once after it answered with a folder holding a CLI. What
 * each turn is compared with is what CLI detection searches at the same
 * moment, so the two are held to one function rather than to a value.
 */
async function spawnPathObserved(spawn: () => Promise<string | undefined>): Promise<unknown> {
  const bin = scratchDirectory();
  const cli = "eo-parity-cli";
  writeFileSync(join(bin, process.platform === "win32" ? `${cli}.cmd` : cli), process.platform === "win32" ? "@echo off\r\n" : "#!/bin/sh\n");
  chmodSync(join(bin, process.platform === "win32" ? `${cli}.cmd` : cli), 0o755);
  // Windows keeps what it inherited, and is left it.
  if (process.platform !== "win32") vi.stubEnv("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
  /** What detection searches now: the PATH of the environment it defaults to. */
  const searched = () => agentSpawnEnvironment()["PATH"];
  try {
    const before = { spawned: await spawn(), searched: searched(), found: resolveCliToolPath(cli) };
    await resolveSearchPath({ shell: "/bin/zsh", run: async () => ({ code: 0, stdout: `__EO_LOGIN_SHELL_PATH_START__\n${bin}:/usr/bin\n__EO_LOGIN_SHELL_PATH_END__\n`, timedOut: false }) });
    const after = { spawned: await spawn(), searched: searched(), found: resolveCliToolPath(cli) };
    return {
      beforeTheShellAnswers: { whatDetectionSearches: before.spawned === before.searched, cliFound: before.found !== null },
      afterTheShellAnswers: {
        whatDetectionSearches: after.spawned === after.searched,
        holdsTheShellsFolder: (after.spawned ?? "").split(delimiter).includes(bin),
        cliFound: after.found === join(bin, cli),
      },
    };
  } finally {
    resetSearchPathForTests();
    vi.unstubAllEnvs();
  }
}

const CLAUDE: Record<CapabilityName, Proof> = {
  "a suggested next message": async () => {
    const suggested = { type: "prompt_suggestion", suggestion: "run the tests", uuid: "u-p", session_id: "sess-1" } as unknown as SDKMessage;
    const off = scripted([sdk.init(), sdk.says("done"), sdk.result(), suggested]);
    const offEvents = await collect(createClaudeProvider({ runQuery: off.runQuery, enableCommentTool: false }).start(startOpts));
    const on = scripted([sdk.init(), sdk.says("done"), sdk.result(), suggested]);
    const onEvents = await collect(createClaudeProvider({ runQuery: on.runQuery, enableCommentTool: false }).start({ ...startOpts, suggestNextMessage: true }));
    const none = await claudeTurn([sdk.init(), sdk.says("done"), sdk.result()], { suggestNextMessage: true });
    return {
      // Claude's backend makes it itself, when the SDK is passed `promptSuggestions`.
      asked: { off: off.calls[0]?.options["promptSuggestions"] === true, on: on.calls[0]?.options["promptSuggestions"] === true },
      off: { outcome: outcomeOf(offEvents), suggested: suggestionsSeen(offEvents) },
      on: { outcome: outcomeOf(onEvents), suggested: suggestionsSeen(onEvents) },
      none: { outcome: outcomeOf(none), suggested: suggestionsSeen(none), errors: none.filter((event) => event.type === "error").length },
    };
  },

  "a sign-in failure reported": async () =>
    signInsObserved(
      await Promise.all(CLAUDE_AUTH_ERRORS.signIn.map(({ turn }) => claudeTurn([sdk.init(), ...turn]))),
      await Promise.all(CLAUDE_AUTH_ERRORS.notSignIn.map(({ turn }) => claudeTurn([sdk.init(), ...turn]))),
    ),

  "a warm process's scope handed to its run": async () => {
    const recording = recordingRunScopes(() => true);
    const restore = setRunScopes(recording.scopes);
    try {
      const { runQuery, calls } = scripted([sdk.init(), sdk.says("Hi."), sdk.result({ result: "Hi." })]);
      const provider = createClaudeProvider({ runQuery, enableCommentTool: false });
      const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => calls.length === 1);
      await collect(provider.start({ ...startOpts, ...turn, processScope: RUN_SCOPE }));
      const adopted = calls.length === 1;
      const handedOver = recording.handedOver.map((pair) => [...pair]);

      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => calls.length === 2);
      await collect(provider.start({ ...startOpts, ...turn, processScope: { ...RUN_SCOPE, memoryMaxMb: 4_096 } }));
      const otherLimitStartsAgain = calls.length === 3 && recording.handedOver.length === 1;
      return { adopted, handedOver, otherLimitStartsAgain };
    } finally {
      restore();
    }
  },

  "a run's processes in a scope of its own": async () => {
    // The stub spawns its CLI through EO's hook, as the SDK does, and
    // the hook is what has to ask the run scopes.
    const cli = ["-e", 'process.stdout.write("up\\n")'];
    const recording = recordingRunScopes((command, args) => command === process.execPath && args.join(" ") === cli.join(" "));
    const restore = setRunScopes(recording.scopes);
    try {
      const runQuery = ((params: { options?: Record<string, unknown> }) =>
        (async function* () {
          const spawn = params.options?.["spawnClaudeCodeProcess"] as (options: unknown) => { stdout: NodeJS.ReadableStream };
          const spawned = spawn({ command: process.execPath, args: cli, env: { ...process.env }, signal: new AbortController().signal });
          await new Promise((resolve) => spawned.stdout.once("data", resolve));
          yield* [sdk.init(), sdk.says("done"), sdk.result()];
        })()) as never;
      const provider = createClaudeProvider({ runQuery, enableCommentTool: false, processGraceMs: 100 });
      await collect(provider.start({ ...startOpts, processScope: RUN_SCOPE }));
      await collect(provider.resume("sess-1", "carry on", { cwd: "/tmp/wt", processScope: RUN_SCOPE }));
      // A conversation's turn: no run, so no scope asked for.
      await collect(provider.start(startOpts));
      return recording.observation();
    } finally {
      restore();
    }
  },

  "a resumed run's own usage": async () => {
    // The CLI restores a resumed session's cost state, so run 2's result
    // is the whole conversation's running total: run 1's, and its own.
    const totalSoFar = (inputTokens: number, outputTokens: number, usd: number) =>
      sdk.result({
        total_cost_usd: usd,
        modelUsage: { "claude-opus": { inputTokens, outputTokens, cacheReadInputTokens: 0, cacheCreationInputTokens: 0 } },
      });
    const first = await claudeTurn([sdk.init(), sdk.says("done"), totalSoFar(1_000_000, 100_000, 10)]);
    const second = await collect(
      createClaudeProvider({ runQuery: scripted([sdk.says("done again"), totalSoFar(1_300_000, 120_000, 13)]).runQuery, enableCommentTool: false }).resume("sess-1", "carry on", { cwd: "/tmp/wt" }),
    );
    return recordedOnThread(first, second);
  },

  "a fork's own usage": async () => {
    // A fork resumes the session into a copy (`forkSession`), and its
    // result is read as a resumed run's is: what the run left the session
    // at is taken off, wherever the copy's running total starts.
    const totalSoFar = (inputTokens: number, outputTokens: number, usd: number, session_id: string) =>
      sdk.result({
        session_id,
        total_cost_usd: usd,
        modelUsage: { "claude-opus": { inputTokens, outputTokens, cacheReadInputTokens: 0, cacheCreationInputTokens: 0 } },
      });
    const first = await claudeTurn([sdk.init(), sdk.says("done"), totalSoFar(1_000_000, 100_000, 10, "sess-1")]);
    const { runQuery } = scripted([sdk.init({ session_id: "sess-fork" }), sdk.says("reviewed"), totalSoFar(1_300_000, 120_000, 13, "sess-fork")]);
    const forked = await createClaudeProvider({ runQuery, enableCommentTool: false }).fork!("sess-1", "review the run", { cwd: "/tmp/wt" });
    return recordedOnThread(first, forked.ok ? await collect(forked.events) : []);
  },

  "admin bearer per turn": async () => {
    // Claude's delivery: the URL is in the generated `.mcp.json` and the
    // bearer in the CLI's environment, read off what the SDK was handed.
    const leases = adminLeases();
    const { runQuery, calls } = scripted([sdk.init(), sdk.says("done"), sdk.result()]);
    const provider = createClaudeProvider({ runQuery, enableCommentTool: false, admin: leases.admin });
    const started = await leases.turn(provider.start(startOpts));
    const resumed = await leases.turn(provider.resume("sess-1", "carry on", { cwd: "/tmp/wt" }));
    return leases.observation(
      calls.map((call) => (call.options["env"] as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"]),
      [started, resumed],
    );
  },

  "uploading files from the turn's directory": async () => {
    const leases = directoryLeases();
    const { runQuery, calls } = scripted([sdk.init(), sdk.says("done"), sdk.result()]);
    const provider = createClaudeProvider({ runQuery, enableCommentTool: false, admin: leases.admin });
    await collect(provider.start({ ...startOpts, cwd: "/tmp/wt-start" }));
    await collect(provider.resume("sess-1", "carry on", { cwd: "/tmp/wt-resume" }));
    return leases.observation(calls.map((call) => (call.options["env"] as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"]));
  },

  start: async () => {
    const events = await claudeTurn([sdk.init(), sdk.says('{"verdict":"approve"}'), sdk.result({ structured_output: { verdict: "approve" } })], { outputSchema: VERDICT_SCHEMA });
    const [first] = events;
    return { events: types(events), threadNamed: first?.type === "thread_started" && first.threadId === "sess-1", outcome: outcomeOf(events) };
  },

  resume: async () => {
    const { runQuery, calls } = scripted([sdk.says("continued"), sdk.result({ result: "continued" })]);
    const events = await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).resume("thr-persisted", "the human replied", { cwd: "/tmp/wt" }));
    let message = "";
    for await (const sent of calls[0]?.prompt as AsyncIterable<SDKUserMessage>) {
      message = textOf(sent);
      break;
    }
    return { asked: { threadId: calls[0]?.options["resume"], cwd: calls[0]?.options["cwd"], message }, outcome: outcomeOf(events) };
  },

  "lost thread": async () => {
    // How it really arrives: the CLI writes the line to stderr and exits
    // non-zero, and the SDK wraps that in a message of its own (EO-93).
    const resume = (error: Error) => createClaudeProvider({ runQuery: refusing(error), enableCommentTool: false }).resume("thr-gone", "carry on", { cwd: "/tmp/wt" });
    return lostThread(
      "claude",
      await thrownBy(resume(new Error("Claude Code process exited with code 1\nstderr: No conversation found with session ID: thr-gone"))),
      await thrownBy(resume(new Error("Claude Code process exited with code 1\nstderr: overloaded_error"))),
    );
  },

  "thread forking": async () => {
    // The SDK's fork: `resume` with `forkSession`, the copy's id said in `init`.
    const { runQuery, calls } = scripted([sdk.init({ session_id: "sess-fork" }), sdk.says("reviewed"), sdk.result({ result: "reviewed", session_id: "sess-fork" })]);
    const forked = await createClaudeProvider({ runQuery, enableCommentTool: false }).fork!("thr-persisted", "review the run", { cwd: "/tmp/wt" });
    const events = forked.ok ? await collect(forked.events) : [];
    const refused = (error: Error) => createClaudeProvider({ runQuery: refusing(error), enableCommentTool: false }).fork!("thr-gone", "review the run", { cwd: "/tmp/wt" });
    return forkObserved(
      { threadId: calls[0]?.options["resume"], copied: calls[0]?.options["forkSession"] === true, cwd: calls[0]?.options["cwd"], message: await firstSaid(calls[0]) },
      forked,
      events,
      await refused(new Error("Claude Code process exited with code 1\nstderr: No conversation found with session ID: thr-gone")),
      await refused(new Error("Claude Code process exited with code 1\nstderr: overloaded_error")),
    );
  },

  "the learning review's tools": async () => {
    // Claude's delivery: `eo` and the repository server inline in
    // `mcpServers`, the agent's attached servers and its skills through
    // the generated directory, the administrative bearer in the CLI's
    // environment. A resume of the run's thread and the review's fork of
    // it, side by side.
    const counted = countedAdmin();
    const toolDirectory = join(scratchDirectory(), "plugin");
    writeToolDirectory(toolDirectory, attachmentsForRun({ servers: [catalogueServer("github")], skills: SCOPED_SKILLS }, SCOPED_RUN));
    const resumed = scripted([sdk.result()]);
    const resumedEvents = await collect(createClaudeProvider({ runQuery: resumed.runQuery, eoMcp: REVIEW_EO_MCP, admin: counted.admin }).resume("thr-persisted", "carry on", runTurnOptions({ toolDirectory })));
    const forking = scripted([sdk.init({ session_id: "sess-fork" }), sdk.result({ result: "Nothing to save.", session_id: "sess-fork" })]);
    const forked = await createClaudeProvider({ runQuery: forking.runQuery, eoMcp: REVIEW_EO_MCP, admin: counted.admin }).fork!("thr-persisted", "review the run", reviewForkOptions({ toolDirectory }));
    const forkEvents = forked.ok ? await collect(forked.events) : [];
    const run = resumed.calls[0]?.options ?? {};
    const fork = forking.calls[0]?.options ?? {};
    const servers = (options: Record<string, unknown>) => ({ inline: Object.keys((options["mcpServers"] as object | undefined) ?? {}).sort(), plugins: options["plugins"], extraArgs: options["extraArgs"] });
    const eoEnv = (options: Record<string, unknown>) => (options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    const bearer = (options: Record<string, unknown>) => (options["env"] as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"];
    return {
      servers: {
        asOnTheRun: JSON.stringify(servers(run)) === JSON.stringify(servers(fork)) && servers(run).inline.includes("repo") && servers(run).extraArgs !== undefined,
        eoListsTheSame: JSON.stringify(eoListed(eoEnv(run))) === JSON.stringify(eoListed(eoEnv(fork))),
      },
      credential: { writes: (JSON.parse(eoEnv(fork)?.["EO_MCP_WRITE_BRIDGE"] ?? "{}") as { writes?: unknown }).writes ?? null },
      admin: { bearerOnTheFork: bearer(fork) !== undefined, bearerOnTheRun: bearer(run) !== undefined },
      skills: {
        offeredAsOnTheRun: JSON.stringify(offeredIn(resumedEvents)) === JSON.stringify(offeredIn(forkEvents)),
        enabledAsOnTheRun: run["skills"] !== undefined && JSON.stringify(run["skills"]) === JSON.stringify(fork["skills"]),
        offered: offeredIn(forkEvents),
      },
    };
  },

  "the learning review's skill tools": async () => {
    // Claude's delivery: the `eo` server inline in `mcpServers`, its
    // environment carrying the turn's credential.
    const forkTurn = scripted([sdk.init({ session_id: "sess-fork" }), sdk.result({ result: "Patched a skill.", session_id: "sess-fork" })]);
    const forked = await createClaudeProvider({ runQuery: forkTurn.runQuery, eoMcp: GRANTED_EO_MCP }).fork!("thr-persisted", "review the run", reviewForkOptions());
    if (forked.ok) await collect(forked.events);
    const resumed = scripted([sdk.result()]);
    await collect(createClaudeProvider({ runQuery: resumed.runQuery, eoMcp: GRANTED_EO_MCP }).resume("thr-persisted", "carry on", runTurnOptions()));
    const skillsOnlyTurn = scripted([sdk.init({ session_id: "sess-fork" }), sdk.result({ result: "Patched a skill.", session_id: "sess-fork" })]);
    const skillsOnly = await createClaudeProvider({ runQuery: skillsOnlyTurn.runQuery, eoMcp: GRANTED_EO_MCP }).fork!("thr-persisted", "review the run for skills", SKILLS_ONLY_FORK_OPTIONS());
    if (skillsOnly.ok) await collect(skillsOnly.events);
    const eoEnv = (call: SdkCall | undefined) => (call?.options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    return {
      fork: await skillToolsServed(eoEnv(forkTurn.calls[0]), true),
      resume: await skillToolsServed(eoEnv(resumed.calls[0]), false),
      skillsOnly: await skillToolsServed(eoEnv(skillsOnlyTurn.calls[0]), true, true),
    };
  },

  "the learning review's refusals": async () => {
    // Claude's delivery: a `PreToolUse` callback in EO's own process,
    // offered every call (no matcher), beside any interception. The CLI
    // asks it before each tool runs; a `Skill` call it refused is
    // announced all the same, which is what must not count as a load.
    const forking = scripted([
      sdk.init({ session_id: "sess-fork" }),
      sdk.calls("call-skill", "Skill", { skill: `${TOOL_PLUGIN_NAME}:house-style` }),
      sdk.answers("call-skill", "EO refused this call."),
      sdk.result({ result: "Nothing to save.", session_id: "sess-fork" }),
    ]);
    const forked = await createClaudeProvider({ runQuery: forking.runQuery, eoMcp: REVIEW_EO_MCP }).fork!("thr-persisted", "review the run", reviewForkOptions());
    const events = forked.ok ? await collect(forked.events) : [];
    const entries = ((forking.calls[0]?.options["hooks"] as { PreToolUse?: { matcher?: string; hooks: ((input: unknown) => Promise<unknown>)[] }[] } | undefined)?.PreToolUse ?? []).filter((entry) => entry.matcher === undefined);
    const answers: Record<string, unknown> = {};
    for (const [name, tool] of Object.entries(REVIEW_CALL_CLASSES.claude)) {
      answers[name] = await entries[0]?.hooks[0]?.({ hook_event_name: "PreToolUse", tool_name: tool, tool_input: {}, tool_use_id: `call-${name}`, session_id: "sess-fork", transcript_path: "/tmp/t.jsonl", cwd: "/tmp/wt" });
    }
    return { ...refusalsObserved(answers), skillLoaded: events.filter((event) => event.type === "skill_loaded") };
  },

  "the sandbox": async () => {
    // Claude's delivery: the SDK's `sandbox` option beside
    // `bypassPermissions`, and the names EO withholds left out of `env`.
    const turn = async (sandbox: AgentSandbox | undefined, resuming: boolean): Promise<SandboxObserved> => {
      stubSandboxShell();
      try {
        const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
        const provider = createClaudeProvider({ runQuery, enableCommentTool: false });
        await collect(resuming ? provider.resume("sess-1", "carry on", { cwd: "/tmp/wt", ...(sandbox ? { sandbox } : {}) }) : provider.start({ ...startOpts, ...(sandbox ? { sandbox } : {}) }));
        const options = calls[0]?.options as
          | { permissionMode?: unknown; env?: Record<string, unknown>; sandbox?: { enabled?: boolean; autoAllowBashIfSandboxed?: boolean; allowUnsandboxedCommands?: boolean; failIfUnavailable?: boolean; network?: unknown; filesystem?: { allowWrite?: string[]; denyRead?: string[] } } }
          | undefined;
        const box = options?.sandbox;
        return {
          sandboxed: box?.enabled === true && box.failIfUnavailable === true,
          writes: [...(box?.filesystem?.allowWrite ?? [])].sort(),
          hidden: [...(box?.filesystem?.denyRead ?? [])].sort(),
          // No `network` block is every domain reachable.
          network: box?.network === undefined,
          alsoUnsandboxed: box !== undefined && box.allowUnsandboxedCommands !== false,
          waitsForApproval: options?.permissionMode !== "bypassPermissions" || (box !== undefined && box.autoAllowBashIfSandboxed !== true),
          withheldReached: ["GH_TOKEN"].filter((name) => name in (options?.env ?? {})),
        };
      } finally {
        vi.unstubAllEnvs();
      }
    };
    return { started: await turn(SANDBOX, false), resumed: await turn(SANDBOX, true), unsandboxed: await turn(undefined, false) };
  },

  "the work fence": async () => {
    // Claude's delivery: a `PreToolUse` callback in EO's own process,
    // offered every call (no matcher). The CLI runs it before each tool,
    // between the message that announced the call and the next one.
    const turn = async (fence: CallFence, resuming: boolean) => {
      const answers: Record<string, unknown> = {};
      const runQuery = ((params: { options?: Record<string, unknown> }) => {
        const entry = ((params.options?.["hooks"] as { PreToolUse?: { matcher?: string; hooks: ((input: unknown) => Promise<unknown>)[] }[] } | undefined)?.PreToolUse ?? []).find((candidate) => candidate.matcher === undefined);
        return (async function* () {
          yield sdk.init();
          for (const [name, [tool, input]] of Object.entries(FENCE_CALL_CLASSES.claude)) {
            answers[name] = await entry?.hooks[0]?.({ hook_event_name: "PreToolUse", tool_name: tool, tool_input: input, tool_use_id: `call-${name}`, session_id: "sess-1", transcript_path: "/tmp/t.jsonl", cwd: fence.root });
          }
          yield sdk.says("done");
          yield sdk.result();
        })();
      }) as never;
      const provider = createClaudeProvider({ runQuery, enableCommentTool: false });
      const events = await collect(resuming ? provider.resume("sess-1", "carry on", { cwd: fence.root, fence }) : provider.start({ ...startOpts, cwd: fence.root, fence }));
      return fenceObserved(answers, events, fence.root);
    };
    const root = fenceCheckout();
    const reviewer = decisionsOnly(await turn(reviewerFence(root), false));
    const resumed = decisionsOnly(await turn(implementerFence(root), true));
    return { implementer: await turn(implementerFence(root), false), reviewer, resumed };
  },

  "non-fatal warning": async () => {
    // The SDK's notices are `system` messages other than `init`, and its
    // sign-in status. The adapter recognises them and records nothing,
    // where Codex's warning is recorded as an `error` marked non-fatal:
    // the words differ in whether they are kept, and what the two share
    // — and what EO-369 was about — is that neither ends the run.
    const events = await claudeTurn([
      sdk.init(),
      { type: "system", subtype: "status", status: "compacting", session_id: "sess-1" } as unknown as SDKMessage,
      { type: "auth_status", isAuthenticating: false, output: ["Model metadata not found."], session_id: "sess-1" } as unknown as SDKMessage,
      sdk.says("All done."),
      sdk.result({ result: "All done." }),
    ]);
    return { outcome: outcomeOf(events) };
  },

  "interrupt with usage on escalation": async () => {
    // The SDK ends an interrupted turn with an `error_during_execution`
    // result, which carries the usage — but only once `interrupt()` has
    // been asked of the query, so a turn that is never reached never
    // winds down and this proof would hang rather than pass.
    let reached = false;
    let cut!: () => void;
    const held = new Promise<void>((resolve) => {
      cut = resolve;
    });
    const runQuery = (() =>
      Object.assign(
        (async function* () {
          yield sdk.init();
          yield sdk.says("I'll ask first.");
          await held;
          yield sdk.result({ subtype: "error_during_execution", is_error: true });
        })(),
        {
          interrupt: async () => {
            reached = true;
            cut();
          },
        },
      )) as never;
    const stream = createClaudeProvider({ runQuery, enableCommentTool: false }).start(startOpts);
    const seen: AgentEvent[] = [];
    for await (const event of stream) {
      seen.push(event);
      if (event.type === "output") await stream.interrupt?.();
    }
    return { interruptReachedTheTurn: reached, ...(windDown(seen, "output") as object) };
  },

  steering: async () => {
    // The real SDK reads the prompt stream on a track of its own while
    // yielding the CLI's messages back. This turn answers only once a
    // second message has been written into it — the steered one.
    const sent: SDKUserMessage[] = [];
    let heard!: () => void;
    const steered = new Promise<void>((resolve) => {
      heard = resolve;
    });
    const runQuery = ((params: { prompt: AsyncIterable<SDKUserMessage> }) => {
      void (async () => {
        for await (const message of params.prompt) if (sent.push(message) === 2) heard();
      })();
      return (async function* () {
        yield sdk.init();
        await steered;
        yield sdk.says("pineapple");
        yield sdk.result({ result: "pineapple" });
      })();
    }) as never;
    const stream = createClaudeProvider({ runQuery, enableCommentTool: false }).start(startOpts);
    const seen: AgentEvent[] = [];
    let steering: Promise<boolean> | undefined;
    for await (const event of stream) {
      seen.push(event);
      if (event.type === "thread_started") steering = stream.steer?.("The word is pineapple.");
    }
    return {
      accepted: await steering,
      delivered: sent[1] ? textOf(sent[1]) : null,
      outcome: outcomeOf(seen),
      acceptedAfterTheTurn: await stream.steer?.("Too late."),
    };
  },

  "steering with files": async () => {
    // As `steering` above, and held open until both steers have been
    // written into the turn.
    const sent: SDKUserMessage[] = [];
    let heard!: () => void;
    const steered = new Promise<void>((resolve) => {
      heard = resolve;
    });
    const runQuery = ((params: { prompt: AsyncIterable<SDKUserMessage> }) => {
      void (async () => {
        for await (const message of params.prompt) if (sent.push(message) === 3) heard();
      })();
      return (async function* () {
        yield sdk.init();
        await steered;
        yield sdk.result({ result: "seen" });
      })();
    }) as never;
    const stream = createClaudeProvider({ runQuery, enableCommentTool: false }).start(startOpts);
    let steering: Promise<[boolean | undefined, boolean | undefined]> | undefined;
    for await (const event of stream) {
      if (event.type === "thread_started") {
        steering = Promise.all([stream.steer?.("The word is in the screenshot.", [SCREENSHOT]), stream.steer?.("", [SCREENSHOT])]);
      }
    }
    const [accepted, filesOnlyAccepted] = (await steering) ?? [];
    return {
      accepted,
      delivered: sent[1] ? textOf(sent[1]) : null,
      filesOnlyAccepted,
      filesOnlyDelivered: sent[2] ? textOf(sent[2]) : null,
    };
  },

  "quota reading": async () =>
    quotaReadings(
      "claude",
      await claudeTurn([
        sdk.init(),
        sdk.rateLimit({ status: "allowed", rateLimitType: "five_hour", utilization: 23, resetsAt: RESETS_AT }),
        sdk.says("done"),
        sdk.rateLimit({ status: "rejected", rateLimitType: "five_hour", utilization: 100, resetsAt: RESETS_AT }),
        sdk.result(),
      ]),
    ),

  "MCP startup status": async () =>
    serverReports(
      await claudeTurn([
        sdk.init({
          mcp_servers: [
            { name: "eo", status: "connected" },
            { name: "plugin:eo-attachments:github", status: "failed" },
          ],
        }),
        sdk.says("done"),
        sdk.result(),
      ]),
    ),

  "search interception": async () => {
    // A CLI that announces a call, runs EO's hook before the tool, and
    // carries on — the order the real one uses (EO-168).
    const runQuery = ((params: { options?: Record<string, unknown> }) => {
      const hook = (params.options?.["hooks"] as ClaudeHooks | undefined)?.PreToolUse?.[0]?.hooks[0];
      return (async function* () {
        yield sdk.init();
        yield sdk.calls("call-1", "Bash", SEARCH);
        await hook?.({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: SEARCH, tool_use_id: "call-1", session_id: "sess-1", transcript_path: "/tmp/t.jsonl", cwd: "/tmp/wt" });
        yield sdk.answers("call-1", "");
        yield sdk.says("done");
        yield sdk.result();
      })();
    }) as never;
    return interception(await collect(createClaudeProvider({ runQuery, searchNudge: alwaysNudge }).start({ ...startOpts, repositoryMcp } as never)));
  },

  "the index's own nudge": async () => {
    // The same CLI as above, and the developer pack's own judgement in place of the stub's: the
    // adapter hands it the index's tool names and its own spelling of them.
    const runQuery = ((params: { options?: Record<string, unknown> }) => {
      const hook = (params.options?.["hooks"] as ClaudeHooks | undefined)?.PreToolUse?.[0]?.hooks[0];
      return (async function* () {
        yield sdk.init();
        yield sdk.calls("call-1", "Bash", INDEX_SEARCH);
        await hook?.({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: INDEX_SEARCH, tool_use_id: "call-1", session_id: "sess-1", transcript_path: "/tmp/t.jsonl", cwd: "/tmp/wt" });
        yield sdk.answers("call-1", "");
        yield sdk.says("done");
        yield sdk.result();
      })();
    }) as never;
    return ownNudge(await collect(createClaudeProvider({ runQuery, searchNudge: packSearchNudge }).start({ ...startOpts, repositoryMcp: indexedRepositoryMcp("claude") } as never)), "claude", "codex");
  },

  "secrets reaching servers": async () => {
    // Claude's delivery (EO-107): the attached server is written into a
    // generated directory, its `.mcp.json` binds each declared name to
    // `${NAME}`, the CLI is pointed at that file, and it expands the
    // reference out of its own environment when it starts the server.
    // Followed here link by link — the file EO wrote, the path the
    // adapter handed over, the names that file's server reads, and what
    // is under each of those names in the environment of the launch.
    const toolDirectory = join(scratchDirectory(), "plugin");
    writeToolDirectory(toolDirectory, { servers: [catalogueServer("github", ["GITHUB_TOKEN"])], skills: [] });
    const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery, enableCommentTool: false, attachmentEnv: () => ({ env: { GITHUB_TOKEN: SECRET } }) }).start({ ...startOpts, toolDirectory }));

    const { env, ...argumentsOf } = (calls[0]?.options ?? {}) as { env?: Record<string, string>; extraArgs?: Record<string, string> };
    const configFile = join(toolDirectory, ".mcp.json");
    const server = readToolDirectoryServers(toolDirectory)["github"];
    // The names the server's own entry refers to, read back out of the
    // `${NAME}` references rather than assumed from what was declared.
    const reads = Object.values(server?.type === "stdio" ? (server.env ?? {}) : {}).flatMap((value) => [...value.matchAll(/\$\{(\w+)\}/g)].map((match) => match[1] as string));
    return {
      server: server ? "github" : null,
      serverHandedToTheBackend: argumentsOf.extraArgs?.["mcp-config"] === configFile,
      serverReads: reads,
      whatItFindsThere: reads.map((name) => env?.[name] === SECRET),
      keepsWhatItInherits: env?.["PATH"] === spawnPath(),
      inTheArguments: JSON.stringify(argumentsOf, (_key, value: unknown) => (value instanceof AbortController ? undefined : value)).includes(SECRET),
      inTheServerConfiguration: readFileSync(configFile, "utf8").includes(SECRET),
    };
  },

  "optional answer fields": async () => {
    // The SDK's structured output follows the schema as written, so the
    // field is simply absent.
    const events = await claudeTurn([sdk.init(), sdk.result({ structured_output: { verdict: "approve" } })], { outputSchema: OPTIONAL_NOTE_SCHEMA });
    return { outcome: outcomeOf(events) };
  },

  "answer schemas sendable": async () => {
    // The SDK validates against the document as written, so the schema
    // goes as the shared one without its dialect, and a map is written
    // as a map.
    const refused = await refusedSchemas(async (outputSchema) => {
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start({ ...startOpts, outputSchema }));
      return (calls[0]?.options["outputFormat"] as { schema?: unknown } | undefined)?.schema;
    }, claudeViolations);
    const events = await claudeTurn([sdk.init(), sdk.result({ structured_output: ASSIST_ANSWER_WITH_MAPS.claude })], { outputSchema: ASSIST_SCHEMA });
    return { refused, answer: mapsRead(events) };
  },

  "a trial plan beside a draft": async () => ({
    read: trialRead(await claudeTurn([sdk.init(), sdk.result({ structured_output: ASSIST_ANSWER_WITH_TRIAL.claude })], { outputSchema: ASSIST_SCHEMA })),
  }),

  "assistant cards": async () => {
    const read = [];
    for (const answer of ASSIST_ANSWERS_WITH_CARDS.claude) read.push(cardRead(await claudeTurn([sdk.init(), sdk.result({ structured_output: answer })], { outputSchema: ASSIST_SCHEMA })));
    return { read };
  },

  "cost reported": async () => cost(await claudeTurn([sdk.init(), sdk.says("done"), sdk.result({ total_cost_usd: 0.0234 })])),

  "instructions outside the user turn": async () => {
    // Claude's slot is the SDK's `systemPrompt`, where a string replaces
    // the preset. A resumed session keeps the one it was started with,
    // so `resume()` names none.
    const started = scripted([sdk.init(), sdk.says("done"), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: started.runQuery, enableCommentTool: false }).start(startOpts));
    const resumed = scripted([sdk.says("continued"), sdk.result({ result: "continued" })]);
    await collect(createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false }).resume("thr-persisted", "the human replied", { cwd: "/tmp/wt" }));
    return {
      asTheSystemPrompt: started.calls[0]?.options["systemPrompt"],
      firstUserTurn: await firstSaid(started.calls[0]),
      sentAgainOnResume: resumed.calls[0]?.options["systemPrompt"] !== undefined,
      resumedUserTurn: await firstSaid(resumed.calls[0]),
    };
  },

  "debug capture of the learning review": async () => {
    // An agent given an attached server and a skill, forked as the review
    // forks it: the capture is wrapped round the adapter and held against
    // what `query` was then called with. The administrative server on a
    // fork is "the learning review's tools".
    const toolDirectory = join(scratchDirectory(), "plugin");
    writeToolDirectory(toolDirectory, { servers: [catalogueServer("github", ["GITHUB_TOKEN"])], skills: [scopedSkill("house-style", { kind: "global" })] });
    const { runQuery, calls } = scripted([sdk.init({ session_id: "sess-fork" }), sdk.says("reviewed"), sdk.result({ result: "reviewed", session_id: "sess-fork" })]);
    const adapter = createClaudeProvider({
      runQuery,
      eoMcp: REVIEW_EO_MCP,
      attachmentEnv: () => ({ env: { GITHUB_TOKEN: SECRET } }),
      config: { model: "model-under-test" },
    });
    const captured = capturing(adapter, "claude", "learning_review");
    const forked = await captured.provider.fork!("thr-persisted", "review the run", { ...capturedReviewFork(), toolDirectory });
    const events = forked.ok ? await collect(forked.events) : [];
    const options = calls[0]?.options ?? {};
    return forkCaptured(captured.sent[0], events, {
      prompt: await firstSaid(calls[0]),
      model: options["model"],
      servers: [...Object.keys((options["mcpServers"] as Record<string, unknown> | undefined) ?? {}), ...Object.keys(readToolDirectoryServers(toolDirectory))],
    });
  },

  "debug capture": async () => {
    // An attached server with a declared secret, delivered Claude's way
    // (a generated directory), and the index server inline with a value
    // in its environment — the two places a secret travels on this
    // backend. The capture is wrapped round the adapter and the
    // recorded text is held against what `query` was then called with.
    const toolDirectory = join(scratchDirectory(), "plugin");
    writeToolDirectory(toolDirectory, { servers: [catalogueServer("github", ["GITHUB_TOKEN"])], skills: [scopedSkill("house-style", { kind: "global" })] });
    const adapter = (runQuery: never) =>
      createClaudeProvider({ runQuery, enableCommentTool: false, attachmentEnv: () => ({ env: { GITHUB_TOKEN: SECRET } }), apiKey: () => SECRET, config: { model: "model-under-test" } });

    const started = scripted([sdk.init(), sdk.says("done"), sdk.result()]);
    const first = capturing(adapter(started.runQuery), "claude");
    await collect(first.provider.start({ ...startOpts, toolDirectory, repositoryMcp: repositoryMcpWithSecret }));

    const resumed = scripted([sdk.says("continued"), sdk.result({ result: "continued" })]);
    const second = capturing(adapter(resumed.runQuery), "claude");
    await collect(second.provider.resume("thr-persisted", "the human replied", { cwd: "/tmp/wt", toolDirectory, repositoryMcp: repositoryMcpWithSecret }));

    // And an agent with no model configured: the CLI's `init` names the
    // one it chose, on a fresh session and on a resumed one.
    const says = [sdk.init({ model: "the-backends-default" }), sdk.says("done"), sdk.result()];
    const unnamed = capturing(createClaudeProvider({ runQuery: scripted(says).runQuery, enableCommentTool: false }), "claude");
    const unnamedStarted = await collect(unnamed.provider.start(startOpts));
    const unnamedResumed = await collect(createClaudeProvider({ runQuery: scripted(says).runQuery, enableCommentTool: false }).resume("thr-persisted", "carry on", { cwd: "/tmp/wt" }));

    const options = started.calls[0]?.options ?? {};
    return debugCapture(
      first.sent[0],
      second.sent[0],
      {
        instructions: options["systemPrompt"],
        prompt: await firstSaid(started.calls[0]),
        resumedPrompt: await firstSaid(resumed.calls[0]),
        model: options["model"],
        // Inline on the options, and in the file the CLI is pointed at.
        servers: [...Object.keys((options["mcpServers"] as Record<string, unknown> | undefined) ?? {}), ...Object.keys(readToolDirectoryServers(toolDirectory))],
        instructionsSlot: "systemPrompt",
      },
      { sent: unnamed.sent[0], started: unnamedStarted, resumed: unnamedResumed },
    );
  },

  "attaching files": async () => {
    // Claude's delivery: the `eo` server goes inline in `mcpServers`,
    // and its environment is where it learns which run it serves.
    const eoMcp = { serverPath: "/app/eoServer.mjs" };
    const eoEnvironment = (call: SdkCall | undefined) => (call?.options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    // A call under the name Claude advertises, answered on the user
    // message after it — the second with the error flag a refused call
    // carries.
    const refuses = (id: string, content: string) =>
      ({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, is_error: true, content }] }, parent_tool_use_id: null, session_id: "sess-1" }) as unknown as SDKMessage;
    const turn = [
      sdk.init(),
      sdk.calls("call-1", eoToolName(ATTACHMENT_ADD_TOOL_NAME), ATTACH_ARGS),
      sdk.answers("call-1", ATTACH_ACCEPTED),
      sdk.calls("call-2", eoToolName(ATTACHMENT_ADD_TOOL_NAME), { paths: ["gone.png"] }),
      refuses("call-2", ATTACH_REFUSED),
      sdk.result(),
    ];

    const started = scripted(turn);
    const events = await collect(createClaudeProvider({ runQuery: started.runQuery, enableCommentTool: false, eoMcp }).start({ ...startOpts, attachFrom: ATTACH_FROM }));
    const resumed = scripted([sdk.result()]);
    await collect(createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false, eoMcp }).resume("thr-persisted", "carry on", { cwd: "/tmp/wt", attachFrom: ATTACH_FROM }));
    const without = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: without.runQuery, enableCommentTool: false, eoMcp }).start(startOpts));

    return {
      listedWithADirectory: listsAttachmentAdd(eoEnvironment(started.calls[0])),
      listedOnResume: listsAttachmentAdd(eoEnvironment(resumed.calls[0])),
      listedWithout: listsAttachmentAdd(eoEnvironment(without.calls[0])),
      ...(attachmentCalls(events) as object),
    };
  },

  "role-defined action schema": async () => {
    // The SDK validates against the document as written, so the
    // generated schema goes as it is and the field the agent had
    // nothing to say for is simply absent from its answer.
    const { runQuery, calls } = scripted([sdk.init(), sdk.result({ structured_output: { outcome: QA_ALIGNMENT_ANSWER } })]);
    const events = await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start({ ...startOpts, outputSchema: QA_ALIGNMENT_SCHEMA }));
    const crossed = (calls[0]?.options["outputFormat"] as { schema?: unknown } | undefined)?.schema;
    return definedAnswer(crossed, claudeViolations, events);
  },

  "streaming words": async () => {
    const events = await claudeTurn([
      sdk.init(),
      sdk.stream({ type: "message_start", message: {} }),
      sdk.stream({ type: "content_block_start", index: 0, content_block: { type: "text", text: "" } }),
      sdk.stream({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: "All " } }),
      sdk.stream({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: "done." } }),
      sdk.stream({ type: "content_block_stop", index: 0 }),
      sdk.says("All done."),
      sdk.result({ result: "All done." }),
    ], { streamDeltas: true });
    return streamed(events);
  },

  "reasoning on request": async () => {
    // Asked through `thinking.display: "summarized"`. Hiding it leaves the
    // CLI's own thinking setting alone, whose display is already omitted.
    const asked = async (showReasoning: boolean | undefined) => {
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start({ ...startOpts, ...(showReasoning === undefined ? {} : { showReasoning }) }));
      return (calls[0]?.options["thinking"] as { display?: unknown } | undefined)?.display === "summarized";
    };
    const events = await claudeTurn(
      [
        sdk.init(),
        sdk.stream({ type: "message_start", message: {} }),
        sdk.stream({ type: "content_block_start", index: 0, content_block: { type: "thinking", thinking: "" } }),
        sdk.stream({ type: "content_block_delta", index: 0, delta: { type: "thinking_delta", thinking: "Checking the board first." } }),
        sdk.stream({ type: "content_block_stop", index: 0 }),
        { type: "assistant", message: { content: [{ type: "thinking", thinking: "Checking the board first.", signature: "sig" }] }, session_id: "sess-1" } as unknown as SDKMessage,
        sdk.says("Done."),
        sdk.result({ result: "Done." }),
      ],
      { showReasoning: true, streamDeltas: true },
    );
    return { shownAsked: await asked(true), hiddenAsked: await asked(false), defaultAsks: await asked(undefined), ...reasoned(events) };
  },
  "warm start": async () => {
    const { runQuery, calls } = scripted([sdk.init(), sdk.says("Hi."), sdk.result({ result: "Hi." })]);
    const provider = createClaudeProvider({ runQuery, enableCommentTool: false });
    const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    const startedAhead = calls.length;
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    const keptOne = calls.length;
    const events = await collect(provider.start({ ...startOpts, ...turn }));
    const adopted = calls.length === 1;
    const toldThePrompt = (await firstSaid(calls[0])) === startOpts.context;

    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    await collect(provider.start({ ...startOpts, ...turn, warmKey: "tools-v2" }));
    const warmLetGo = (calls[1]?.options["abortController"] as AbortController | undefined)?.signal.aborted === true;
    return { startedAhead, keptOne, adopted, toldThePrompt, outcome: outcomeOf(events), mismatchStartsAgain: calls.length, warmLetGo };
  },

  "warm start under the admin bearer": async () => {
    const ledger = bearerLedger();
    const { runQuery, calls } = scripted([sdk.init(), sdk.says("Hi."), sdk.result({ result: "Hi." })]);
    const provider = createClaudeProvider({ runQuery, enableCommentTool: false, admin: ledger.admin });
    const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
    const tokenOf = (call: SdkCall | undefined) => (call?.options["env"] as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"];
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    const early = await ledger.turn(provider.start({ ...startOpts, ...turn }), () => tokenOf(calls[0]));
    const turnRanOnTheWarmOne = calls.length === 1;
    // And one more warm-up, which nobody sends: dropped, and its bearer with it.
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    provider.dropWarm!();
    await settle();
    return ledger.observation(calls.map(tokenOf), turnRanOnTheWarmOne, early);
  },

  "warm start on a process that died": async () => {
    // The SDK says nothing of a CLI that exits while nobody is reading
    // it: the first read of its query is where the turn finds out.
    const ledger = bearerLedger();
    const calls: SdkCall[] = [];
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const runQuery = ((params: { prompt: unknown; options?: Record<string, unknown> }) => {
      calls.push({ prompt: params.prompt, options: params.options ?? {} });
      if (calls.length === 1) {
        return { [Symbol.asyncIterator]: () => ({ next: () => Promise.reject(new Error("Claude Code process exited with code 1")) }) };
      }
      return (async function* () {
        yield sdk.init();
        yield sdk.says("Hi.");
        yield sdk.result({ result: "Hi." });
      })();
    }) as never;
    const provider = createClaudeProvider({ runQuery, enableCommentTool: false, admin: ledger.admin });
    const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    const events = await collect(provider.start({ ...startOpts, ...turn }));
    warn.mockRestore();
    return { launches: calls.length, toldThePrompt: (await firstSaid(calls[1])) === startOpts.context, outcome: outcomeOf(events), bearersLetGo: ledger.lettingGo() };
  },

  "work in progress": async () => {
    const events = await claudeTurn([
      sdk.init(),
      { type: "tool_progress", tool_use_id: "call-1", tool_name: "Bash", parent_tool_use_id: null, elapsed_time_seconds: 30, uuid: "u-1", session_id: "sess-1" } as unknown as SDKMessage,
      sdk.says("done"),
      sdk.result({ result: "done" }),
    ]);
    return { heartbeat: events.some((event) => event.type === "heartbeat"), outcome: outcomeOf(events) };
  },

  "a tool known to be running": async () => {
    return runningToolSeen(
      await claudeTurn([
        sdk.init(),
        sdk.calls("call-1", "Bash", { command: "pnpm test" }),
        { type: "tool_progress", tool_use_id: "call-1", tool_name: "Bash", parent_tool_use_id: null, elapsed_time_seconds: 30, uuid: "u-1", session_id: "sess-1" } as unknown as SDKMessage,
        sdk.answers("call-1", "ok"),
        sdk.says("done"),
        sdk.result({ result: "done" }),
      ]),
    );
  },

  "compaction reported": async () => {
    const events = await claudeTurn([
      sdk.init(),
      { type: "system", subtype: "compact_boundary", compact_metadata: { trigger: "auto", pre_tokens: 180_000 }, uuid: "u-1", session_id: "sess-1" } as unknown as SDKMessage,
      sdk.says("done"),
      sdk.result({ result: "done" }),
    ]);
    return { compactions: events.filter((event) => event.type === "compacted").length, outcome: outcomeOf(events) };
  },

  "a turn held to its budget": async () => {
    const { runQuery, calls } = scripted([
      sdk.init(),
      sdk.says("Working on it."),
      sdk.result({ subtype: "error_max_budget_usd", is_error: true, total_cost_usd: 0.61, usage: { input_tokens: 90_000, output_tokens: 4_000 } }),
    ]);
    const events = await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start({ ...startOpts, budgetCents: 50 }));
    return {
      // The CLI holds the cap itself.
      heldWhileRunning: calls[0]?.options["maxBudgetUsd"] === 0.5,
      budgetStop: events.some((event) => event.type === "error" && event.budget === true),
      spendRecorded: events.some((event) => event.type === "usage" && event.tokensIn > 0),
      failedOtherwise: events.some((event) => event.type === "error" && event.budget !== true),
    };
  },

  "a retry announced": async () => {
    const events = await claudeTurn([
      sdk.init(),
      { type: "system", subtype: "api_retry", attempt: 1, max_retries: 10, retry_delay_ms: 2_000, error_status: 529, error: "overloaded", uuid: "u-1", session_id: "sess-1" } as unknown as SDKMessage,
      sdk.says("done"),
      sdk.result({ result: "done" }),
    ]);
    const retry = events.find((event) => event.type === "retrying");
    return {
      retrying: retry !== undefined,
      saysWhy: retry?.type === "retrying" && retry.reason.length > 0,
      failed: events.some((event) => event.type === "error"),
      outcome: outcomeOf(events),
    };
  },

  "unread turn": async () => {
    // A steer is what builds a Claude turn before it is read, and so what
    // mints its bearer; the cancel then comes before anybody reads it.
    const ledger = bearerLedger();
    const { runQuery } = scripted([sdk.init(), sdk.result()]);
    const controller = new AbortController();
    const stream = createClaudeProvider({ runQuery, enableCommentTool: false, admin: ledger.admin }).start({ ...startOpts, signal: controller.signal });
    await stream.steer?.("Before it began.");
    controller.abort();
    await settle();
    return { bearersHeld: ledger.held() };
  },

  "backend memory off": async () => {
    // Claude's switch is an environment variable (EO-468), and the one
    // read is what the SDK was handed — not the parent's environment an
    // unset `env` would fall back to. "1" and nothing else: a falsy
    // value is what the CLI reads as forcing auto-memory on.
    const off = (call: SdkCall | undefined) => (call?.options["env"] as Record<string, string> | undefined)?.["CLAUDE_CODE_DISABLE_AUTO_MEMORY"] === "1";
    const locked = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: locked.runQuery, enableCommentTool: false }).start(startOpts));
    await collect(createClaudeProvider({ runQuery: locked.runQuery, enableCommentTool: false }).resume("sess-1", "carry on", { cwd: "/tmp/wt" }));
    const theirs = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: theirs.runQuery, enableCommentTool: false, config: { inheritAmbientConfig: true } }).start(startOpts));
    return { started: off(locked.calls[0]), resumed: off(locked.calls[1]), onTheirOwnSetup: off(theirs.calls[0]) };
  },

  "memory delivery and memory_read": async () => {
    // Claude's delivery: the section is part of the context, which is
    // the first user message; the scopes go in the inline `eo` server's
    // environment, on a start and on a resume.
    const eoMcp = { serverPath: "/app/eoServer.mjs" };
    const eoEnvironment = (call: SdkCall | undefined) => (call?.options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    const started = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: started.runQuery, enableCommentTool: false, eoMcp }).start({ ...startOpts, context: MEMORY_CONTEXT, memoryScopes: [...MEMORY_SCOPES] }));
    const resumed = scripted([sdk.result()]);
    await collect(createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false, eoMcp }).resume("thr-persisted", "carry on", { cwd: "/tmp/wt", memoryScopes: [...MEMORY_SCOPES] }));
    const without = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: without.runQuery, enableCommentTool: false, eoMcp }).start(startOpts));

    const onStart = memoryReadOffered(eoEnvironment(started.calls[0]));
    return {
      sectionSent: (await firstSaid(started.calls[0]))?.includes(MEMORY_SECTION) === true,
      listedOnStart: onStart.listed,
      listedOnResume: memoryReadOffered(eoEnvironment(resumed.calls[0])).listed,
      scopesGiven: onStart.scopes,
      listedWithout: memoryReadOffered(eoEnvironment(without.calls[0])).listed,
    };
  },

  "environment variables": async () => {
    // Claude's delivery (EO-487): the SDK's `env`, which is the whole of
    // the CLI's environment. Three spawns of one cached provider, the
    // variables changing between them as an edit would change them, and a
    // resume, which spawns the CLI again.
    vi.stubEnv("TIER", "inherited");
    vi.stubEnv("REGION", undefined);
    try {
      const leases = adminLeases();
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      const provider = createClaudeProvider({ runQuery, enableCommentTool: false, apiKey: () => "key-eo-signs-in-with", attachmentEnv: () => ({ env: { GITHUB_TOKEN: SECRET } }), admin: leases.admin });
      await collect(provider.start({ ...startOpts, environmentVariables: { ...RUN_VARIABLES("eu-west-1"), TIER: "from-a-variable" } }));
      await collect(provider.start({ ...startOpts, environmentVariables: RUN_VARIABLES("us-east-2") }));
      await collect(provider.start(startOpts));
      const resumed = scripted([sdk.says("continued"), sdk.result({ result: "continued" })]);
      await collect(createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false }).resume("thr-persisted", "carry on", { cwd: "/tmp/wt", environmentVariables: RUN_VARIABLES("us-east-2") }));

      const withholding = scripted([sdk.init(), sdk.result()]);
      vi.stubEnv("CHANNEL", "production");
      await collect(
        createClaudeProvider({ runQuery: withholding.runQuery, enableCommentTool: false }).start({
          ...startOpts,
          environmentVariables: { REGION: "eu-west-1", GIVEN: "from-the-step" },
          withheldEnvironmentVariables: ["CHANNEL", "GIVEN"],
        }),
      );
      const withheldEnv = withholding.calls[0]?.options["env"] as Record<string, string | undefined> | undefined;

      const envs = calls.map((call) => call.options["env"] as Record<string, string | undefined> | undefined);
      return {
        regions: envs.map((env) => env?.["REGION"] ?? null),
        resumedSees: (resumed.calls[0]?.options["env"] as Record<string, string> | undefined)?.["REGION"],
        protoNamedArrives: envs[0] !== undefined && Object.getOwnPropertyDescriptor(envs[0], "__proto__")?.value === "a-variable-called-proto",
        overWhatItInherits: envs[0]?.["TIER"] === "from-a-variable",
        eoKeepsItsOwn: keepsItsOwn(envs[0], envs[0]?.["ANTHROPIC_API_KEY"] === "key-eo-signs-in-with"),
        withheld: {
          inheritedGone: withheldEnv !== undefined && !("CHANNEL" in withheldEnv),
          givenGone: withheldEnv !== undefined && !("GIVEN" in withheldEnv),
          restInherited: withheldEnv?.["TIER"] === "inherited" && withheldEnv["REGION"] === "eu-west-1",
        },
      };
    } finally {
      vi.unstubAllEnvs();
    }
  },

  "the PATH an agent is spawned with": async () =>
    // The SDK's `env`, which is the whole of the CLI's environment.
    spawnPathObserved(async () => {
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start(startOpts));
      return (calls[0]?.options["env"] as Record<string, string | undefined> | undefined)?.["PATH"];
    }),

  "environment variables filling server names": async () => {
    // Claude's delivery (EO-107, EO-488): the generated `.mcp.json` binds
    // each declared name to `${NAME}` and the CLI expands it out of its own
    // environment, which `attachmentEnv` fills — handed the turn's
    // variables by the adapter, as `engine.ts` wires it.
    vi.stubEnv("LOCKED", "from-the-shell");
    const layers = declaredNameLayers();
    try {
      const toolDirectory = join(scratchDirectory(), "plugin");
      writeToolDirectory(toolDirectory, { servers: [layers.server], skills: [] });
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      const provider = createClaudeProvider({
        runQuery,
        enableCommentTool: false,
        attachmentEnv: (variables) =>
          attachmentEnvironment(layers.handle.db, layers.agentId, layers.serverSecrets, (name) => readOrganisationSecretEntry(layers.organisation, name), variables),
      });
      await collect(provider.start({ ...startOpts, toolDirectory, environmentVariables: layers.runOn("step-on") }));
      await collect(provider.start({ ...startOpts, toolDirectory, environmentVariables: layers.runOn("step-other") }));

      const server = readToolDirectoryServers(toolDirectory)["cloud"];
      const reads = Object.values(server?.type === "stdio" ? (server.env ?? {}) : {}).flatMap((value) => [...value.matchAll(/\$\{(\w+)\}/g)].map((match) => match[1] as string));
      const envs = calls.map((call) => call.options["env"] as Record<string, string | undefined> | undefined);
      return { serverReads: reads, onTheStep: layers.found(envs[0], reads), onAnotherStep: layers.found(envs[1], reads) };
    } finally {
      layers.handle.close();
      vi.unstubAllEnvs();
    }
  },

  "reading a held template update": async () => {
    // Claude's spelling: the administrative server's tool under its
    // `mcp__eo_admin__` prefix, answered on the user message after it.
    const events = await claudeTurn([
      sdk.init(),
      sdk.calls("call-1", `mcp__${ADMIN_MCP_SERVER_NAME}__pipeline_update_conflict`, UPDATE_CONFLICT_ARGS),
      sdk.answers("call-1", UPDATE_CONFLICT_ANSWER),
      sdk.result(),
    ]);
    return updateConflictCalls(events);
  },

  "answering EO's messages": async () =>
    messageToolsReached(async ({ admin, delivery }) => {
      // Claude's delivery: the administrative server's URL in the
      // generated `.mcp.json` the engine writes, which the adapter points
      // `--mcp-config` at, and the bearer in the CLI's environment. The
      // stubbed CLI reads both off what the SDK was handed and calls the
      // host with them, as the real one would mid-turn.
      const toolDirectory = mkdtempSync(join(tmpdir(), "eo-parity-admin-"));
      try {
        writeToolDirectory(toolDirectory, { servers: [], skills: [] }, delivery);
        const runQuery = ((params: { options?: Record<string, unknown> }) =>
          (async function* () {
            const options = params.options ?? {};
            const configPath = (options["extraArgs"] as Record<string, string> | undefined)?.["mcp-config"];
            const servers = configPath === undefined ? {} : (JSON.parse(readFileSync(configPath, "utf8")) as { mcpServers: Record<string, { url: string; headers?: Record<string, string> }> }).mcpServers;
            const server = servers[ADMIN_MCP_SERVER_NAME];
            const env = (options["env"] as Record<string, string> | undefined) ?? {};
            const call = (name: string, args: Record<string, unknown>) => (server === undefined ? Promise.resolve("no eo_admin server") : callAsTheCli(server, env, name, args));
            yield sdk.init();
            yield sdk.calls("call-1", `mcp__${ADMIN_MCP_SERVER_NAME}__message_answer`, MESSAGE_ANSWER_ARGS);
            yield sdk.answers("call-1", await call("message_answer", MESSAGE_ANSWER_ARGS));
            yield sdk.calls("call-2", `mcp__${ADMIN_MCP_SERVER_NAME}__message_dismiss`, MESSAGE_DISMISS_ARGS);
            yield sdk.answers("call-2", await call("message_dismiss", MESSAGE_DISMISS_ARGS));
            yield sdk.result();
          })()) as never;
        const provider = createClaudeProvider({ runQuery, enableCommentTool: false, admin });
        return await collect(provider.start({ ...startOpts, toolDirectory }));
      } finally {
        rmSync(toolDirectory, { recursive: true, force: true });
      }
    }),

  "memory_note": async () => {
    // Claude's delivery: the grant and the scopes go in the inline `eo`
    // server's environment; the call is advertised under Claude's
    // spelling and answered on the user message after it.
    const granted = { serverPath: "/app/eoServer.mjs", enableMemoryNote: true };
    const eoEnvironment = (call: SdkCall | undefined) => (call?.options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    const refuses = (id: string, content: string) =>
      ({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, is_error: true, content }] }, parent_tool_use_id: null, session_id: "sess-1" }) as unknown as SDKMessage;
    const turn = [
      sdk.init(),
      sdk.calls("call-1", eoToolName(MEMORY_NOTE_TOOL_NAME), NOTE_ARGS),
      sdk.answers("call-1", NOTE_ACCEPTED),
      sdk.calls("call-2", eoToolName(MEMORY_NOTE_TOOL_NAME), { scope: "workspace-v", text: "Elsewhere." }),
      refuses("call-2", NOTE_REFUSED),
      sdk.result(),
    ];
    const config = { allowedTools: [eoToolName(MEMORY_NOTE_TOOL_NAME)] };

    const started = scripted(turn);
    const events = await collect(createClaudeProvider({ runQuery: started.runQuery, enableCommentTool: false, eoMcp: granted, config }).start({ ...startOpts, context: MEMORY_WRITING_CONTEXT, memoryScopes: [...MEMORY_SCOPES] }));
    const resumed = scripted([sdk.result()]);
    await collect(createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false, eoMcp: granted, config }).resume("thr-persisted", "carry on", { cwd: "/tmp/wt", memoryScopes: [...MEMORY_SCOPES] }));
    const ungranted = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: ungranted.runQuery, enableCommentTool: false, eoMcp: { serverPath: "/app/eoServer.mjs" } }).start({ ...startOpts, memoryScopes: [...MEMORY_SCOPES] }));

    const said = await firstSaid(started.calls[0]);
    return {
      blockSent: said?.includes(MEMORY_WRITING) === true,
      blockNamesTheTool: said?.includes(`\`${eoToolName(MEMORY_NOTE_TOOL_NAME)}\``) === true,
      blockExplainsReplaces: explainsReplaces(said),
      listedWhenGranted: memoryNoteOffered(eoEnvironment(started.calls[0])),
      listedOnResume: memoryNoteOffered(eoEnvironment(resumed.calls[0])),
      listedWithoutTheGrant: memoryNoteOffered(eoEnvironment(ungranted.calls[0])),
      takesReplaces: memoryNoteTakesReplaces(eoEnvironment(started.calls[0])),
      ...(memoryNoteCalls(events) as object),
    };
  },

  "memory used in an answer": async () => {
    // The SDK takes the schema as written and follows it, so the list is
    // there when the agent writes it and absent when it does not.
    const sentWith: Record<string, number> = {};
    for (const [action, outputSchema] of Object.entries(MEMORY_USED_SCHEMAS)) {
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start({ ...startOpts, outputSchema }));
      sentWith[action] = memoryUsedDeclared((calls[0]?.options["outputFormat"] as { schema?: unknown } | undefined)?.schema);
    }
    const answered = async (outputSchema: Record<string, unknown>, outcome: Record<string, unknown>) =>
      outcomeOf(await claudeTurn([sdk.init(), sdk.result({ structured_output: { outcome } })], { outputSchema }));
    return {
      sentWith,
      implement: await answered(MEMORY_USED_SCHEMAS.implement, { ...IMPLEMENT_ANSWER, memoryUsed: ["m-1"] }),
      review: await answered(MEMORY_USED_SCHEMAS.review, { ...REVIEW_ANSWER, memoryUsed: ["m-1", "m-2"] }),
      leftOut: await answered(MEMORY_USED_SCHEMAS.implement, IMPLEMENT_ANSWER),
      reviewLeftOut: await answered(MEMORY_USED_SCHEMAS.review, REVIEW_ANSWER),
    };
  },

  "pull request comment plans": async () => {
    const sent: Record<string, boolean> = {};
    for (const [name, outputSchema] of Object.entries(COMMENT_PLAN_SCHEMAS)) {
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start({ ...startOpts, outputSchema }));
      sent[name] = commentPlanDeclared(name, (calls[0]?.options["outputFormat"] as { schema?: unknown } | undefined)?.schema);
    }
    const answered = async (outputSchema: Record<string, unknown>, outcome: Record<string, unknown>) =>
      outcomeOf(await claudeTurn([sdk.init(), sdk.result({ structured_output: { outcome } })], { outputSchema }));
    return {
      sent,
      plan: await answered(COMMENT_PLAN_SCHEMAS.plan, PLAN_ANSWER),
      planRejected: await answered(COMMENT_PLAN_SCHEMAS.planReview, PLAN_REJECTED),
      planApproved: await answered(COMMENT_PLAN_SCHEMAS.planReview, PLAN_APPROVED),
      replies: await answered(COMMENT_PLAN_SCHEMAS.implement, IMPLEMENT_WITH_REPLIES),
    };
  },

  "agent writes through EO": async () => {
    // Claude's delivery: the bridge's address goes in the inline `eo`
    // server's environment with the rest of the turn's (EO-543). Each
    // call is reported under Claude's spelling and answered on the user
    // message after it — as the tool's text, or, as Claude Code does,
    // as its structuredContent.
    const eoMcp = { serverPath: "/app/eoServer.mjs", enableMemoryNote: true };
    const config = { allowedTools: [eoToolName(MEMORY_NOTE_TOOL_NAME)] };
    const over = (runQuery: never) => createClaudeProvider({ runQuery, enableCommentTool: true, eoMcp, config });
    const answered = (id: string, content: string, isError: boolean) =>
      ({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, is_error: isError, content }] }, parent_tool_use_id: null, session_id: "sess-1" }) as unknown as SDKMessage;
    const launch = async (turn: Record<string, unknown>) => {
      const started = scripted([sdk.init(), sdk.result()]);
      await collect(over(started.runQuery).start({ ...startOpts, ...turn } as never));
      return (started.calls[0]?.options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    };
    const report = async (calls: { id: string; tool: string; args: unknown; result: EoToolResult }[], mode: "text" | "structured") => {
      const turn = [
        sdk.init(),
        ...calls.flatMap((call) => [
          sdk.calls(call.id, eoToolName(call.tool), call.args),
          answered(call.id, mode === "text" ? textOfResult(call.result) : structuredOfResult(call.result), call.result.isError === true),
        ]),
        sdk.result(),
      ];
      return collect(over(scripted(turn).runQuery).start(startOpts));
    };
    return { text: await agentWritesIn("text", launch, report), structured: await agentWritesIn("structured", launch, report) };
  },

  "repository_checkout": async () => {
    // Claude's delivery: the bridge's address goes in the inline `eo`
    // server's environment (EO-543), which is what lists the tool; a call
    // is advertised under Claude's spelling and answered on the user
    // message after it, a refusal with the error flag.
    const eoMcp = { serverPath: "/app/eoServer.mjs" };
    const eoEnvironment = (call: SdkCall | undefined) => (call?.options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    const over = (runQuery: never) => createClaudeProvider({ runQuery, enableCommentTool: false, eoMcp });
    const answered = (id: string, content: string, isError: boolean) =>
      ({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, is_error: isError, content }] }, parent_tool_use_id: null, session_id: "sess-1" }) as unknown as SDKMessage;
    return repositoryCheckoutIn(
      async (turn) => {
        const started = scripted([sdk.init(), sdk.result()]);
        await collect(over(started.runQuery).start({ ...startOpts, ...turn } as never));
        return { env: eoEnvironment(started.calls[0]), said: await firstSaid(started.calls[0]) };
      },
      async (turn) => {
        const resumed = scripted([sdk.result()]);
        await collect(over(resumed.runQuery).resume("thr-persisted", "carry on", { cwd: "/tmp/wt", ...turn } as never));
        return eoEnvironment(resumed.calls[0]);
      },
      async (calls) => {
        const turn = [
          sdk.init(),
          ...calls.flatMap((call) => [sdk.calls(call.id, eoToolName(call.tool), call.args), answered(call.id, textOfResult(call.result), call.result.isError === true)]),
          sdk.result(),
        ];
        return collect(over(scripted(turn).runQuery).start(startOpts));
      },
    );
  },

  "reading the item's own files": async () => {
    // Claude's delivery: the database goes in the inline `eo` server's
    // environment, and a call is advertised under Claude's spelling and
    // answered on the user message after it with the service's content
    // blocks as they are — an image stays an image block.
    const eoEnvironment = (call: SdkCall | undefined) => (call?.options["mcpServers"] as Record<string, { env?: Record<string, string> }> | undefined)?.["eo"]?.env;
    const over = (runQuery: never, dbPath?: string) => createClaudeProvider({ runQuery, enableCommentTool: false, eoMcp: { serverPath: "/app/eoServer.mjs", ...(dbPath ? { dbPath } : {}) } });
    const answered = (id: string, content: unknown) =>
      ({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, is_error: false, content }] }, parent_tool_use_id: null, session_id: "sess-1" }) as unknown as SDKMessage;
    return itemFilesIn(
      async (turn, dbPath) => {
        const started = scripted([sdk.init(), sdk.result()]);
        await collect(over(started.runQuery, dbPath).start({ ...startOpts, ...turn } as never));
        return { env: eoEnvironment(started.calls[0]), said: await firstSaid(started.calls[0]) };
      },
      async (calls) => {
        const turn = [sdk.init(), ...calls.flatMap((call) => [sdk.calls(call.id, eoToolName(call.tool), call.args), answered(call.id, call.result.content)]), sdk.result()];
        return collect(over(scripted(turn).runQuery).start(startOpts));
      },
    );
  },

  "scoped skills": async () => {
    // Claude's delivery is the directory EO generates for the run
    // (EO-107), narrowed to the run's scope before it is written — by
    // `attachmentsForRun`, the call `writeAgentToolDirectory` makes — and
    // offered through the SDK's `skills` allowlist read back out of it.
    // The allowlist names a skill under the plugin's prefix, which only
    // this backend has; the slug after it is what is compared.
    const toolDirectory = join(scratchDirectory(), "plugin");
    writeToolDirectory(toolDirectory, attachmentsForRun({ servers: [], skills: SCOPED_SKILLS }, SCOPED_RUN));
    const offeredBy = (call: SdkCall | undefined) => ((call?.options["skills"] as string[] | undefined) ?? []).map((name) => name.split(":").pop() ?? name).sort();
    const started = scripted([sdk.init(), sdk.result()]);
    await collect(createClaudeProvider({ runQuery: started.runQuery, enableCommentTool: false }).start({ ...startOpts, toolDirectory, skillScope: SCOPED_RUN }));
    const resumed = scripted([sdk.says("continued"), sdk.result({ result: "continued" })]);
    await collect(createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false }).resume("sess-1", "carry on", { cwd: "/tmp/wt", toolDirectory, skillScope: SCOPED_RUN }));
    // Named in the first turn's prompt by the Skill tool's name; the slug after the prefix is what is compared.
    const named = [...((await firstSaid(started.calls[0])) ?? "").matchAll(/^- `eo-attachments:([a-z0-9-]+)` — /gm)].map((match) => match[1] ?? "").sort();
    return { offered: offeredBy(started.calls[0]), named, written: skillFolders(join(toolDirectory, "skills")), resumed: offeredBy(resumed.calls[0]) };
  },

  "skill load detection": async () => {
    // Given: the skills in the generated directory's allowlist. Loaded: a
    // `Skill` call under the plugin's prefix. `ponytail` is a skill of
    // the person's own setup, and a `Read` is not a load.
    const toolDirectory = join(scratchDirectory(), "plugin");
    writeToolDirectory(toolDirectory, attachmentsForRun({ servers: [], skills: SCOPED_SKILLS }, SCOPED_RUN));
    const started = scripted([
      sdk.init(),
      sdk.calls("c1", "Skill", { skill: "eo-attachments:house-style" }),
      sdk.calls("c2", "Read", { file_path: "/tmp/wt/README.md" }),
      sdk.calls("c2b", "Bash", { command: "echo eo-attachments:e2e-for-p" }),
      sdk.calls("c3", "Skill", { skill: "eo-attachments:house-style" }),
      sdk.calls("c4", "Skill", { skill: "ponytail" }),
      sdk.calls("c5", "Skill", { skill: "eo-attachments:e2e-for-p", args: "now" }),
      sdk.calls("c6", "Skill", { skill: "eo-attachments:e2e-for-p" }),
      sdk.result(),
    ]);
    const startedEvents = await collect(createClaudeProvider({ runQuery: started.runQuery, enableCommentTool: false }).start({ ...startOpts, toolDirectory, skillScope: SCOPED_RUN }));
    const resumed = scripted([sdk.says("continued"), sdk.result({ result: "continued" })]);
    const resumedEvents = await collect(createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false }).resume("sess-1", "carry on", { cwd: "/tmp/wt", toolDirectory, skillScope: SCOPED_RUN }));
    const bare = scripted([sdk.init(), sdk.calls("c1", "Skill", { skill: "ponytail" }), sdk.result()]);
    const bareEvents = await collect(createClaudeProvider({ runQuery: bare.runQuery, enableCommentTool: false }).start(startOpts));
    return { started: skillUsageOf(startedEvents), resumed: skillUsageOf(resumedEvents), withoutSkills: skillUsageOf(bareEvents) };
  },

  "an edited, an added and a removed skill on a resumed thread": async () => {
    // Claude's delivery is the directory EO generates for the run, which
    // the supervisor writes again before every resumed turn
    // (`prepareToolDirectory`); the resumed CLI is pointed back at it and
    // offers its skills through the SDK's allowlist, read out of it. The
    // `Skill` tool loads a skill's SKILL.md from there.
    const toolDirectory = join(scratchDirectory(), "plugin");
    writeToolDirectory(toolDirectory, attachmentsForRun({ servers: [], skills: SKILLS_BEFORE }, SCOPED_RUN));
    const started = scripted([sdk.init(), sdk.result()]);
    const opened = await collect(createClaudeProvider({ runQuery: started.runQuery, enableCommentTool: false }).start({ ...startOpts, toolDirectory, skillScope: SCOPED_RUN }));
    writeToolDirectory(toolDirectory, attachmentsForRun({ servers: [], skills: SKILLS_AFTER }, SCOPED_RUN));
    const resumed = scripted([sdk.says("continued"), sdk.result({ result: "continued" })]);
    const events = await collect(
      createClaudeProvider({ runQuery: resumed.runQuery, enableCommentTool: false }).resume("sess-1", "carry on", { cwd: "/tmp/wt", toolDirectory, skillScope: SCOPED_RUN, skillsBefore: skillsBeforeOf(opened) }),
    );
    const said = (await firstSaid(resumed.calls[0])) ?? "";
    const allowlist = ((resumed.calls[0]?.options["skills"] as string[] | undefined) ?? []).map((name) => name.split(":").pop() ?? name);
    const skills = join(toolDirectory, "skills");
    return {
      told: said === `carry on\n\n${LISTED_CHANGES}`,
      recorded: changesIn(events),
      offered: offeredIn(events),
      edited: { body: readFileSync(join(skills, "house-style", "SKILL.md"), "utf8").includes("Read the diff twice."), notes: readFileSync(join(skills, "house-style", "notes.md"), "utf8") },
      removed: { offered: offeredIn(events).includes("e2e-for-p") || allowlist.includes("e2e-for-p"), onDisk: existsSync(join(skills, "e2e-for-p")) },
    };
  },

  "command-line tools in the opening prompt": async () => {
    // Read off the first user message and the options the SDK is handed,
    // from a provider with an allowlist of its own, so an entry added for
    // a CLI would show. Everything the options say is compared, the
    // allowlist, the permission mode and any sandbox setting among it.
    const turn = (cliTools?: typeof FOUND_CLI_TOOLS) => {
      const query = scripted([sdk.init(), sdk.result()]);
      const provider = createClaudeProvider({ runQuery: query.runQuery, enableCommentTool: false, config: { allowedTools: ["Read", "Bash"] } });
      return collect(provider.start({ ...startOpts, ...(cliTools ? { cliTools } : {}) })).then(async () => ({ said: (await firstSaid(query.calls[0])) ?? "", options: query.calls[0]?.options ?? {} }));
    };
    const given = await turn(FOUND_CLI_TOOLS);
    const bare = await turn();
    const none = await turn([]);
    return {
      section: cliToolsSectionOf(given.said),
      followsTheContext: given.said.startsWith(`${startOpts.context}\n\n## Command-line tools`),
      headingWithoutTools: bare.said.includes("Command-line tools") || none.said.includes("Command-line tools"),
      nothingElseChanged: JSON.stringify(given.options) === JSON.stringify(bare.options) && JSON.stringify(none.options) === JSON.stringify(bare.options),
    };
  },

  "a side call returns structured output": async () => {
    // Read off the options the SDK is handed, from a provider handed
    // everything an agent could be: EO's server, an allowlist, the
    // person's own setup.
    const answered = scripted([sdk.init(), sdk.result({ structured_output: { picked: ["e1"] } })]);
    const provider = createClaudeProvider({
      runQuery: answered.runQuery,
      enableCommentTool: true,
      eoMcp: { serverPath: "/opt/eo/eoServer.mjs" },
      config: { allowedTools: ["Read"], inheritAmbientConfig: true },
    });
    const events = await collect(provider.sideCall!(sideCallOpts));
    const options = answered.calls[0]?.options ?? {};
    const env = (options["env"] as Record<string, string> | undefined) ?? {};
    return {
      outcome: outcomeOf(events),
      toolsOff: JSON.stringify(options["tools"]) === "[]" && JSON.stringify(options["skills"]) === "[]" && !("allowedTools" in options),
      noServers: !("mcpServers" in options) && !("plugins" in options) && !("extraArgs" in options) && options["strictMcpConfig"] === true,
      keepsNoThread: options["persistSession"] === false && !("resume" in options),
      inTheDirectoryGiven: options["cwd"] === sideCallOpts.cwd,
      lockedDown: JSON.stringify(options["settingSources"]) === "[]" && env["CLAUDE_CODE_DISABLE_AUTO_MEMORY"] === "1",
    };
  },

  "a side call on a chosen model and reasoning effort": async () => {
    // Claude's `effort`, read off the options the SDK is handed, from a
    // provider whose agent configuration names an effort of its own.
    const chosen = scripted([sdk.init(), sdk.result({ structured_output: { picked: ["e1"] } })]);
    const configured = { runQuery: chosen.runQuery, enableCommentTool: false, config: { effort: "low" as const } };
    const events = await collect(createClaudeProvider(configured).sideCall!({ ...sideCallOpts, model: "the-big-one", reasoningEffort: "high" }));
    const without = scripted([sdk.init(), sdk.result({ structured_output: { picked: ["e1"] } })]);
    await collect(createClaudeProvider({ ...configured, runQuery: without.runQuery }).sideCall!(sideCallOpts));
    const options = chosen.calls[0]?.options ?? {};
    return {
      outcome: outcomeOf(events),
      model: options["model"],
      reasoningEffort: options["effort"],
      withoutEffort: without.calls[0]?.options["effort"] ?? null,
    };
  },

  "a side call streams its answer's words": async () => {
    // Asked for with `includePartialMessages`; the answer is the
    // structured-output tool's arguments, streamed as JSON pieces.
    const answered = scripted([
      sdk.init(),
      sdk.stream({ type: "message_start", message: {} }),
      sdk.stream({ type: "content_block_start", index: 0, content_block: { type: "tool_use", id: "so-1", name: "StructuredOutput", input: {} } }),
      sdk.stream({ type: "content_block_delta", index: 0, delta: { type: "input_json_delta", partial_json: '{"picked":' } }),
      sdk.stream({ type: "content_block_delta", index: 0, delta: { type: "input_json_delta", partial_json: '["e1"]}' } }),
      sdk.stream({ type: "content_block_stop", index: 0 }),
      sdk.result({ structured_output: { picked: ["e1"] } }),
    ]);
    const events = await collect(createClaudeProvider({ runQuery: answered.runQuery, enableCommentTool: false }).sideCall!(sideCallOpts));
    return { deltas: streamed(events).deltas, outcome: outcomeOf(events) };
  },

  "a side call wound down reports what it spent": async () => {
    // Interrupted through the query's `interrupt`, which the SDK honours
    // only on a streamed input; the CLI then closes the turn with a result
    // carrying what it spent.
    let interrupted = false;
    let release: () => void = () => {};
    const ended = new Promise<void>((resolve) => (release = resolve));
    const runQuery = (() =>
      Object.assign(
        (async function* () {
          yield sdk.init();
          yield sdk.stream({ type: "message_start", message: {} });
          yield sdk.stream({ type: "content_block_start", index: 0, content_block: { type: "tool_use", id: "so-1", name: "StructuredOutput", input: {} } });
          yield sdk.stream({ type: "content_block_delta", index: 0, delta: { type: "input_json_delta", partial_json: '{"picked":["e1",' } });
          await ended;
          yield sdk.result({ subtype: "error_during_execution", usage: { input_tokens: 3_000, output_tokens: 2_100 }, total_cost_usd: 0.03 });
        })(),
        {
          interrupt: async () => {
            interrupted = true;
            release();
          },
        },
      )) as never;
    return windingDown(createClaudeProvider({ runQuery, enableCommentTool: false }), () => interrupted);
  },

  "a turn EO stops reading is ended": async () => {
    // EO spawns Claude's CLI itself, through the SDK's own hook
    // (`claudeProcess.ts`). The stub stands in for the SDK: it spawns,
    // through that hook, a process that ignores SIGTERM, and then goes on
    // talking past whatever EO reads — a CLI waiting on background tasks
    // after its `result` (EO-488), or one abandoned mid-turn for a
    // correction (EO-487).
    const stubborn = 'process.on("SIGTERM", () => {}); setInterval(() => {}, 1000); process.stdout.write("up\\n");';
    const lingering = (messages: SDKMessage[]) => {
      const pids: (number | undefined)[] = [];
      const runQuery = ((params: { options?: Record<string, unknown> }) =>
        (async function* () {
          const spawn = params.options?.["spawnClaudeCodeProcess"] as (options: unknown) => { pid?: number; stdout: NodeJS.ReadableStream };
          const spawned = spawn({ command: process.execPath, args: ["-e", stubborn], env: { ...process.env }, signal: new AbortController().signal });
          pids.push(spawned.pid);
          await new Promise((resolve) => spawned.stdout.once("data", resolve));
          yield* messages;
          for (;;) {
            await new Promise((resolve) => setTimeout(resolve, 5));
            yield sdk.says("Still going.");
          }
        })()) as never;
      return { runQuery, pids };
    };
    const finished = lingering([sdk.init(), sdk.says("All done."), sdk.result()]);
    const outcome = await readUntil(
      createClaudeProvider({ runQuery: finished.runQuery, enableCommentTool: false, processGraceMs: 100 }).start(startOpts),
      (event) => event.type === "result",
    );
    const abandoned = lingering([sdk.init(), sdk.says("Working on it.")]);
    await readUntil(
      createClaudeProvider({ runQuery: abandoned.runQuery, enableCommentTool: false, processGraceMs: 100 }).resume("sess-1", "carry on", { cwd: "/tmp/wt" }),
      (event) => event.type === "output",
    );
    // No real process survives SIGKILL on demand, so the signals are
    // what is taken away: a CLI nothing EO sends reaches.
    const stuck = lingering([sdk.init(), sdk.says("Working on it.")]);
    const aSurvivorIsReported = await survivorReported(
      createClaudeProvider({
        runQuery: stuck.runQuery,
        enableCommentTool: false,
        processGraceMs: 50,
        turnProcesses: () => claudeProcesses({ onSpawn: (child) => (child.kill = () => true) }),
      }).resume("sess-1", "carry on", { cwd: "/tmp/wt" }),
      () => stuck.pids,
    );
    return { outcome, goneOnceReadPastItsResult: gone(finished.pids[0]), goneOnceAbandonedMidTurn: gone(abandoned.pids[0]), aSurvivorIsReported };
  },

  "a turn's whole process tree is ended": async () => {
    // The stub stands in for the SDK, and the process it spawns through
    // EO's hook for the CLI: it starts the two descendants a pid-kill
    // misses, and then talks past whatever EO reads.
    const agentOver = (messages: SDKMessage[]) => {
      const file = pidFile();
      const pids: (number | undefined)[] = [];
      const source = `const pidFile = ${JSON.stringify(file)}; ${DESCENDANTS_SNIPPET} setInterval(() => {}, 1000); process.stdout.write("up\\n");`;
      const runQuery = ((params: { options?: Record<string, unknown> }) =>
        (async function* () {
          const spawn = params.options?.["spawnClaudeCodeProcess"] as (options: unknown) => { pid?: number; stdout: NodeJS.ReadableStream };
          const spawned = spawn({ command: process.execPath, args: [nodeScript(source)], env: { ...process.env }, signal: new AbortController().signal });
          pids.push(spawned.pid);
          await new Promise((resolve) => spawned.stdout.once("data", resolve));
          yield* messages;
          for (;;) {
            await new Promise((resolve) => setTimeout(resolve, 5));
            yield sdk.says("Still going.");
          }
        })()) as never;
      return { runQuery, pids, file };
    };
    const finished = agentOver([sdk.init(), sdk.says("All done."), sdk.result()]);
    const outcome = await readUntil(
      createClaudeProvider({ runQuery: finished.runQuery, enableCommentTool: false, processGraceMs: 500 }).start(startOpts),
      (event) => event.type === "result",
    );
    const cancelled = agentOver([sdk.init(), sdk.says("Working on it.")]);
    const controller = new AbortController();
    await cancelAfterOutput(createClaudeProvider({ runQuery: cancelled.runQuery, enableCommentTool: false, processGraceMs: 500 }).start({ ...startOpts, signal: controller.signal }), controller);
    return { outcome, goneOnceReadPastItsResult: await treeGone(finished.pids, finished.file), goneOnceCancelled: await treeGone(cancelled.pids, cancelled.file) };
  },
};

/**
 * The Rust Claude adapter's own proofs, where Claude's stand-in for the SDK spawns the CLI through
 * the adapter's hook: in the host the CLI is spawned on the host's side, so these drive the Rust
 * adapter's own path to a stub CLI instead (filled in below).
 */
const RUST_CLAUDE_OWN: Partial<Record<CapabilityName, Proof>> = {
  "a turn EO stops reading is ended": async () => {
    const finished = stubClaudeCli([sdk.init(), sdk.says("All done."), sdk.result()], { linger: true, ignoreSigterm: true });
    const outcome = await readUntil(createRustClaudeProvider({ executablePath: finished.path, enableCommentTool: false, processGraceMs: 100 }).start({ ...startOpts, cwd: scratchDirectory() }), (event) => event.type === "result");
    const abandoned = stubClaudeCli([sdk.init(), sdk.says("Working on it.")], { linger: true, ignoreSigterm: true });
    await readUntil(createRustClaudeProvider({ executablePath: abandoned.path, enableCommentTool: false, processGraceMs: 100 }).resume("sess-1", "carry on", { cwd: scratchDirectory() }), (event) => event.type === "output");
    const stuck = stubClaudeCli([sdk.init(), sdk.says("Working on it.")], { linger: true, ignoreSigterm: true });
    const aSurvivorIsReported = await survivorReported(
      createRustClaudeProvider({ executablePath: stuck.path, enableCommentTool: false, processGraceMs: 50, unkillableForTests: true }).resume("sess-1", "carry on", { cwd: scratchDirectory() }),
      stuck.pids,
    );
    return { outcome, goneOnceReadPastItsResult: gone(finished.pids()[0]), goneOnceAbandonedMidTurn: gone(abandoned.pids()[0]), aSurvivorIsReported };
  },

  "a turn's whole process tree is ended": async () => {
    const finishedFile = pidFile();
    const finished = stubClaudeCli([sdk.init(), sdk.says("All done."), sdk.result()], { linger: true, descendants: finishedFile });
    const outcome = await readUntil(createRustClaudeProvider({ executablePath: finished.path, enableCommentTool: false, processGraceMs: 500 }).start({ ...startOpts, cwd: scratchDirectory() }), (event) => event.type === "result");
    const cancelledFile = pidFile();
    const cancelled = stubClaudeCli([sdk.init(), sdk.says("Working on it.")], { linger: true, descendants: cancelledFile });
    const controller = new AbortController();
    await cancelAfterOutput(createRustClaudeProvider({ executablePath: cancelled.path, enableCommentTool: false, processGraceMs: 500 }).start({ ...startOpts, cwd: scratchDirectory(), signal: controller.signal }), controller);
    return { outcome, goneOnceReadPastItsResult: await treeGone(finished.pids(), finishedFile), goneOnceCancelled: await treeGone(cancelled.pids(), cancelledFile) };
  },

  "a run's processes in a scope of its own": async () => {
    // The host spawns the CLI itself, so it is the host's run scopes that are asked.
    const host = ProviderHost.at(PROVIDER_HOST!);
    await host.test("recordScopes");
    try {
      const cli = stubClaudeCli([sdk.init(), sdk.says("done"), sdk.result()]);
      const provider = createRustClaudeProvider({ executablePath: cli.path, enableCommentTool: false, processGraceMs: 100 });
      const cwd = scratchDirectory();
      await collect(provider.start({ ...startOpts, cwd, processScope: RUN_SCOPE }));
      await collect(provider.resume("sess-1", "carry on", { cwd, processScope: RUN_SCOPE }));
      await collect(provider.start({ ...startOpts, cwd }));
      const report = (await host.test("scopesReport")) as { planned: { scope: RunProcessScope; command: string }[] };
      return { planned: report.planned.map((plan) => plan.scope), plannedTheBackend: report.planned.every((plan) => plan.command === cli.path) };
    } finally {
      await host.test("restoreScopes");
    }
  },

  "a warm process's scope handed to its run": async () => {
    // As Claude's proof, with the host's run scopes recording the hand-over.
    const host = ProviderHost.at(PROVIDER_HOST!);
    await host.test("recordScopes");
    try {
      const { runQuery, calls } = scripted([sdk.init(), sdk.says("Hi."), sdk.result({ result: "Hi." })]);
      const provider = createClaudeProvider({ runQuery, enableCommentTool: false });
      const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => calls.length === 1);
      await collect(provider.start({ ...startOpts, ...turn, processScope: RUN_SCOPE }));
      const adopted = calls.length === 1;
      const handedOver = ((await host.test("scopesReport")) as { handedOver: [string, string][] }).handedOver;

      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => calls.length === 2);
      await collect(provider.start({ ...startOpts, ...turn, processScope: { ...RUN_SCOPE, memoryMaxMb: 4_096 } }));
      const otherLimitStartsAgain = calls.length === 3 && ((await host.test("scopesReport")) as { handedOver: unknown[] }).handedOver.length === 1;
      return { adopted, handedOver, otherLimitStartsAgain };
    } finally {
      await host.test("restoreScopes");
    }
  },
};

/**
 * A stand-in for the `claude` CLI the provider host spawns itself (POSIX: started by its
 * shebang): it answers every control request, plays `messages` on the first user message, and
 * then, if asked, goes on talking, ignores SIGTERM and starts the descendants a pid-kill misses
 * (`escapingDescendants.ts`). Its pid is written down, as each Claude proof's stand-in keeps the
 * pids it spawned.
 */
function stubClaudeCli(messages: SDKMessage[], behaviour: { linger?: boolean; ignoreSigterm?: boolean; descendants?: string } = {}): { path: string; pids: () => number[] } {
  const directory = scratchDirectory();
  const pids = join(directory, "pids");
  const path = join(directory, "claude");
  const source = [
    `#!${process.execPath}`,
    `const fs = require("node:fs");`,
    `fs.appendFileSync(${JSON.stringify(pids)}, process.pid + "\\n");`,
    behaviour.ignoreSigterm ? `process.on("SIGTERM", () => {});` : "",
    behaviour.descendants ? `const pidFile = ${JSON.stringify(behaviour.descendants)}; ${DESCENDANTS_SNIPPET}` : "",
    `const emit = (message) => process.stdout.write(JSON.stringify(message) + "\\n");`,
    `let users = 0;`,
    `require("node:readline").createInterface({ input: process.stdin }).on("line", (line) => {`,
    `  if (line.trim() === "") return;`,
    `  const message = JSON.parse(line);`,
    `  if (message.type === "control_request") emit({ type: "control_response", response: { subtype: "success", request_id: message.request_id, response: {} } });`,
    `  else if (message.type === "user" && ++users === 1) {`,
    `    for (const said of ${JSON.stringify(messages)}) emit(said);`,
    behaviour.linger ? `    setInterval(() => emit(${JSON.stringify(sdk.says("Still going."))}), 5);` : "",
    `  }`,
    `});`,
    behaviour.linger ? `setInterval(() => {}, 1000);` : "",
  ].join("\n");
  writeFileSync(path, source);
  chmodSync(path, 0o755);
  const read = (): number[] => {
    try {
      return readFileSync(pids, "utf8").split("\n").filter(Boolean).map(Number);
    } catch {
      return [];
    }
  };
  return { path, pids: read };
}

/**
 * The two capabilities whose Codex proof records the run scopes in this process: with the
 * app-server client in the provider host, it is the host's run scopes that plan the app-server's
 * scope and take a warm one over, so these record there (`codex-rust`).
 */
const RUST_CODEX_OWN: Partial<Record<CapabilityName, Proof>> = {
  "a run's processes in a scope of its own": async () => {
    const host = ProviderHost.at(PROVIDER_HOST!);
    await host.test("recordScopes");
    try {
      const completed = [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()];
      await collect(codexOver({ after: { "turn/start": completed } }).provider.start({ ...startOpts, processScope: RUN_SCOPE }));
      await collect(
        codexOver({
          after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] },
        }).provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt", processScope: RUN_SCOPE }),
      );
      await collect(codexOver({ after: { "turn/start": completed } }).provider.start(startOpts));
      const report = (await host.test("scopesReport")) as { planned: { scope: RunProcessScope; command: string; args: string[] }[] };
      return { planned: report.planned.map((plan) => plan.scope), plannedTheBackend: report.planned.every((plan) => plan.command === STUB_EXECUTABLE && plan.args[0] === "app-server") };
    } finally {
      await host.test("restoreScopes");
    }
  },

  "a warm process's scope handed to its run": async () => {
    const host = ProviderHost.at(PROVIDER_HOST!);
    await host.test("recordScopes");
    const handedOver = async () => ((await host.test("scopesReport")) as { handedOver: [string, string][] }).handedOver;
    try {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("Hi."), note.turnCompleted()] } });
      const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => fake.sent.some((message) => message.method === "thread/start"));
      await collect(provider.start({ ...startOpts, ...turn, processScope: RUN_SCOPE }));
      const adopted = fake.launches.length === 1;
      const first = await handedOver();
      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => fake.launches.length === 2);
      await collect(provider.start({ ...startOpts, ...turn, processScope: { ...RUN_SCOPE, memoryMaxMb: 4_096 } }));
      const otherLimitStartsAgain = fake.launches.length === 3 && (await handedOver()).length === 1;
      return { adopted, handedOver: first, otherLimitStartsAgain };
    } finally {
      await host.test("restoreScopes");
    }
  },
};

// ───────────────────────────── Codex ──────────────────────────────
//
// The stub is the app-server: a child process speaking the protocol,
// under the real `CodexClient` built the way the provider builds it,
// with only the spawn swapped.

const STUB_EXECUTABLE = "/opt/eo/runtimes/codex/bin/codex";

function codexOver(scenario: FakeAppServerScenario, options: Parameters<typeof createCodexProvider>[0] = {}) {
  const fake = fakeAppServer(scenario);
  if (codexInHost) {
    const provider = rustCodexProvider(ProviderHost.at(PROVIDER_HOST!), {
      executablePath: STUB_EXECUTABLE,
      ...options,
      // Read at each turn, as the spawn seam was: a proof can swap the stand-in after building.
      standIn: () => (fake.spawn as { standIn?: never }).standIn,
      shutdownGraceMs: 200,
      killGraceMs: 100,
    });
    return { fake, provider };
  }
  const provider = createCodexProvider({
    executablePath: STUB_EXECUTABLE,
    ...options,
    // The sandbox too, the last argument (EO-934); the item is left out, as it always was here.
    createCodex: (repository, searchHook, attachFrom, memoryScopes, environmentVariables, writeBridge, withheld, adminDirectory, skillSlugs, _itemId, sandbox) =>
      new CodexClient({
        ...codexClientOptions({ executablePath: STUB_EXECUTABLE, ...options }, repository, searchHook, attachFrom, memoryScopes, environmentVariables, writeBridge, withheld, adminDirectory, skillSlugs, undefined, sandbox),
        spawn: fake.spawn,
        shutdownGraceMs: 200,
        killGraceMs: 100,
      }),
  });
  return { fake, provider };
}

const codexTurn = async (notes: NonNullable<FakeAppServerScenario["after"]>[string], start: Record<string, unknown> = {}, options: Parameters<typeof createCodexProvider>[0] = {}) =>
  collect(codexOver({ after: { "turn/start": notes } }, options).provider.start({ ...startOpts, ...start } as never));

/** Stamped so a file it did not write fails to decrypt, as `safeStorage` fails on another keychain's. */
const SEALED: SecretStore = {
  isEncryptionAvailable: () => true,
  encryptString: (text: string) => Buffer.from(`|eo|${text}`),
  decryptString: (buffer: Buffer) => {
    const text = buffer.toString();
    if (!text.startsWith("|eo|")) throw new Error("cannot decrypt");
    return text.slice("|eo|".length);
  },
};

/**
 * One server and every layer its declared names are filled from
 * (EO-488), each name standing for one rung of the order, in real stores
 * read by EO's own resolvers — `attachmentEnvironment` for Claude,
 * `codexServerSecretReader` for Codex — so what is compared is the
 * precedence, not two fakes agreeing.
 *
 * - `REGION`: a shared variable and nothing else.
 * - `ZONE`: a shared variable, and the step's own over it.
 * - `OWN`: a variable, and the server's own secret over it.
 * - `ORG`: a variable and the server's secret, and the organisation's over both.
 * - `LOCKED`: a variable, the person's shell and the server's secret,
 *   under an organisation value that cannot be read.
 */
function declaredNameLayers() {
  const root = scratchDirectory();
  const variables = { directory: join(root, "module-secrets"), store: SEALED };
  for (const name of ["REGION", "OWN", "ORG", "LOCKED"]) storeVariable(variables, name, name === "REGION" ? "eu-west-1" : "from-a-variable");
  storeVariable(variables, "ZONE", "zone-shared");
  storeVariable(variables, "ZONE", "zone-of-the-step", "step-on");
  const organisation = { directory: join(root, "organisation-secrets"), store: SEALED };
  storeOrganisationSecret(organisation, "ORG", "the-organisations");
  storeOrganisationSecret(organisation, "LOCKED", "the-organisations");
  writeFileSync(join(organisation.directory, "secret-LOCKED.bin"), Buffer.from([0]));

  const handle = openMigratedTestDb();
  const saved = saveMcpServer(handle.db, McpServerDraftSchema.parse({ name: "cloud", transport: "stdio", command: "/usr/bin/cloud-mcp", envNames: ["REGION", "ZONE", "OWN", "ORG", "LOCKED"] }));
  if (!saved.ok) throw new Error(saved.problems.join("\n"));
  const agentId = listAgents(handle.db).find((agent) => agent.role === "implementer")!.id;
  setAgentAttachment(handle.db, { agentId, kind: "mcpServer", id: saved.server.id, attached: true });
  const serverSecrets = { directory: join(root, "mcp-server-secrets"), store: SEALED };
  for (const name of ["OWN", "ORG", "LOCKED"]) storeMcpServerSecret(serverSecrets, saved.server.id, name, "the-servers-own");

  return {
    handle,
    agentId,
    server: saved.server,
    serverSecrets,
    organisation,
    /** What a run on a step is given, as the supervisor reads it at each turn. */
    runOn: (stepId: string) => agentRunVariables(variables, stepId),
    /** What a server reading `names` finds in a launch environment. */
    found: (env: Record<string, string | undefined> | undefined, names: readonly string[]) => Object.fromEntries(names.map((name) => [name, env?.[name] ?? null])),
  };
}

function catalogueServer(name: string, envNames: string[] = []): McpServer {
  return {
    id: `srv-${name}`,
    name,
    description: "",
    config: { transport: "stdio", command: `/usr/bin/${name}-mcp`, args: ["stdio"] },
    envNames,
    enabled: true,
    createdAt: 1_700_000_000_000,
    updatedAt: 1_700_000_000_000,
    archivedAt: null,
    connector: null,
  };
}

const shellCall = (id: string) =>
  note.item({ type: "commandExecution", id, command: SEARCH.command, cwd: "/", processId: null, source: "agent", commandActions: [], aggregatedOutput: "", exitCode: 0, status: "completed", durationMs: 1 });

const CODEX: Record<CapabilityName, Proof> = {
  "a suggested next message": async () => {
    // Codex's backend makes none, so the adapter makes it (EO-808): one
    // `thread/sample` of the thread just finished (EO-893), sent EO's
    // prompt, its answer filtered. Asked for is a sample made at all.
    const cwd = scratchDirectory();
    const chat = [note.turnStarted("turn-1", "$THREAD"), note.agentMessage("done", "m", "turn-1", "$THREAD"), note.turnCompleted("completed", null, "turn-1", "$THREAD")];
    const options = { searchHookCommandPath: "/opt/eo/hook.mjs", searchHookTrust: HOOK_TRUST };
    const turn = async (suggestNextMessage: boolean, answer: string) => {
      // Answered in the JSON EO's prompt asks for (EO-894).
      const { fake, provider } = codexOver({ sample: { text: JSON.stringify({ suggestion: answer }) }, after: { "turn/start": chat } }, options);
      const events = await collect(provider.resume("sess-1", "carry on", { cwd, ...(suggestNextMessage ? { suggestNextMessage } : {}) }));
      return { events, sampled: fake.sent.some((message) => message.method === "thread/sample") };
    };
    const off = await turn(false, "run the tests");
    const on = await turn(true, "run the tests");
    // A sample whose answer the filters drop is a backend that made none.
    const none = await turn(true, "nothing to suggest");
    return {
      asked: { off: off.sampled, on: on.sampled },
      off: { outcome: outcomeOf(off.events), suggested: suggestionsSeen(off.events) },
      on: { outcome: outcomeOf(on.events), suggested: suggestionsSeen(on.events) },
      none: { outcome: outcomeOf(none.events), suggested: suggestionsSeen(none.events), errors: none.events.filter((event) => event.type === "error").length },
    };
  },

  "a sign-in failure reported": async () =>
    signInsObserved(
      await Promise.all(CODEX_AUTH_ERRORS.signIn.map(({ turn }) => codexTurn([note.turnStarted(), ...turn]))),
      await Promise.all(CODEX_AUTH_ERRORS.notSignIn.map(({ turn }) => codexTurn([note.turnStarted(), ...turn]))),
    ),

  "a warm process's scope handed to its run": async () => {
    const recording = recordingRunScopes((command, args) => command === STUB_EXECUTABLE && args[0] === "app-server");
    const restore = setRunScopes(recording.scopes);
    try {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("Hi."), note.turnCompleted()] } });
      const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => fake.sent.some((message) => message.method === "thread/start"));
      await collect(provider.start({ ...startOpts, ...turn, processScope: RUN_SCOPE }));
      const adopted = fake.launches.length === 1;
      const handedOver = recording.handedOver.map((pair) => [...pair]);

      provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn, processScope: WARM_SCOPE });
      await until(() => fake.launches.length === 2);
      await collect(provider.start({ ...startOpts, ...turn, processScope: { ...RUN_SCOPE, memoryMaxMb: 4_096 } }));
      const otherLimitStartsAgain = fake.launches.length === 3 && recording.handedOver.length === 1;
      return { adopted, handedOver, otherLimitStartsAgain };
    } finally {
      restore();
    }
  },

  "a run's processes in a scope of its own": async () => {
    // The app-server's spawn, under the real client, is what has to ask
    // the run scopes; the stub stands in only for the process.
    const recording = recordingRunScopes((command, args) => command === STUB_EXECUTABLE && args[0] === "app-server");
    const restore = setRunScopes(recording.scopes);
    try {
      const completed = [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()];
      await collect(codexOver({ after: { "turn/start": completed } }).provider.start({ ...startOpts, processScope: RUN_SCOPE }));
      await collect(
        codexOver({
          after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] },
        }).provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt", processScope: RUN_SCOPE }),
      );
      // A conversation's turn: no run, so no scope asked for.
      await collect(codexOver({ after: { "turn/start": completed } }).provider.start(startOpts));
      return recording.observation();
    } finally {
      restore();
    }
  },

  "a resumed run's own usage": async () => {
    // The app-server restates the thread's total when it is resumed, and
    // the client reports a turn's share of it; the tally adds those up.
    const first = await codexTurn([note.turnStarted(), note.agentMessage("done"), note.tokenUsage({ input: 1_000_000, output: 100_000 }), note.turnCompleted()]);
    const { provider } = codexOver({
      after: {
        "thread/resume": [note.tokenUsage({ input: 1_000_000, output: 100_000 }, "turn-0")],
        "turn/start": [note.turnStarted(), note.agentMessage("done again"), note.tokenUsage({ input: 1_300_000, output: 120_000 }), note.turnCompleted()],
      },
    });
    const second = await collect(provider.resume("thr-fake", "carry on", { cwd: "/tmp/wt" }));
    return recordedOnThread(first, second);
  },

  "a fork's own usage": async () => {
    // `thread/fork` copies the thread's total into the copy and restates
    // nothing, so the fork's reading carries the first run's spend; what
    // its own response used (`last`) says where the copy began.
    const first = await codexTurn([note.turnStarted(), note.agentMessage("done"), note.tokenUsage({ input: 1_000_000, output: 100_000 }), note.turnCompleted()]);
    const { provider } = codexOver({
      forkId: "thr-fork",
      after: {
        "turn/start": [
          note.turnStarted("turn-1", "thr-fork"),
          note.agentMessage("reviewed", "m", "turn-1", "thr-fork"),
          note.tokenUsage({ input: 1_300_000, output: 120_000 }, "turn-1", "thr-fork", { input: 300_000, output: 20_000 }),
          note.turnCompleted("completed", null, "turn-1", "thr-fork"),
        ],
      },
    });
    const forked = await provider.fork!("thr-fake", "review the run", { cwd: "/tmp/wt" });
    return recordedOnThread(first, forked.ok ? await collect(forked.events) : []);
  },

  "admin bearer per turn": async () => {
    // Codex's delivery: `bearer_token_env_var` names the variable on the
    // command line and the bearer is in the app-server's environment,
    // read off each launch. Let go of by the client once the process is
    // over (`CodexClient.afterTurn`).
    const leases = adminLeases();
    const fresh = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } }, { admin: leases.admin });
    const started = await leases.turn(fresh.provider.start(startOpts));
    const again = codexOver(
      { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
      { admin: leases.admin },
    );
    const resumed = await leases.turn(again.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt" }));
    return leases.observation(
      [...fresh.fake.launches, ...again.fake.launches].map((launch) => (launch.options.env as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"]),
      [started, resumed],
    );
  },

  "uploading files from the turn's directory": async () => {
    const leases = directoryLeases();
    const fresh = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } }, { admin: leases.admin });
    await collect(fresh.provider.start({ ...startOpts, cwd: "/tmp/wt-start" }));
    const again = codexOver(
      { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
      { admin: leases.admin },
    );
    await collect(again.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt-resume" }));
    return leases.observation([...fresh.fake.launches, ...again.fake.launches].map((launch) => (launch.options.env as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"]));
  },

  start: async () => {
    const events = await codexTurn([note.turnStarted(), note.agentMessage('{"verdict":"approve"}'), note.tokenUsage({ input: 100, output: 9 }), note.turnCompleted()], { outputSchema: VERDICT_SCHEMA });
    const [first] = events;
    return { events: types(events), threadNamed: first?.type === "thread_started" && first.threadId === "thr-fake", outcome: outcomeOf(events) };
  },

  resume: async () => {
    const { fake, provider } = codexOver({
      after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] },
    });
    const events = await collect(provider.resume("thr-persisted", "the human replied", { cwd: "/tmp/wt" }));
    const resumed = fake.paramsOf("thread/resume");
    const said = fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined;
    return { asked: { threadId: resumed?.["threadId"], cwd: resumed?.["cwd"], message: said?.[0]?.text }, outcome: outcomeOf(events) };
  },

  "lost thread": async () => {
    const resume = (code: number, message: string) => codexOver({ replies: { "thread/resume": { error: { code, message } } } }).provider.resume("thr-gone", "carry on", { cwd: "/tmp/wt" });
    return lostThread("codex", await thrownBy(resume(-32600, "no rollout found for thread id thr-gone")), await thrownBy(resume(-32603, "database is locked")));
  },

  "thread forking": async () => {
    // The app-server's fork: `thread/fork`, answered with the copy's id,
    // and the turn started on the copy and never on the original. In
    // prediction mode (EO-732) the original is first loaded with
    // `thread/resume`, in the worktree, which starts no turn on it.
    const { fake, provider } = codexOver({
      forkId: "thr-fork",
      after: { "turn/start": [note.turnStarted("turn-1", "thr-fork"), note.agentMessage("reviewed", "m", "turn-1", "thr-fork"), note.turnCompleted("completed", null, "turn-1", "thr-fork")] },
    });
    const forked = await provider.fork!("thr-persisted", "review the run", { cwd: "/tmp/wt" });
    const events = forked.ok ? await collect(forked.events) : [];
    const asked = fake.paramsOf("thread/fork");
    const loaded = fake.paramsOf("thread/resume");
    const said = fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined;
    const refused = (code: number, message: string) => codexOver({ replies: { "thread/fork": { error: { code, message } } } }).provider.fork!("thr-gone", "review the run", { cwd: "/tmp/wt" });
    return forkObserved(
      { threadId: asked?.["threadId"], copied: asked?.["experimentalPredictionMode"] === true && fake.paramsOf("turn/start")?.["threadId"] === "thr-fork", cwd: loaded?.["cwd"], message: said?.[0]?.text },
      forked,
      events,
      await refused(-32600, "no rollout found for thread id thr-gone"),
      await refused(-32603, "database is locked"),
    );
  },

  "the learning review's tools": async () => {
    // Codex's delivery: every server configured on the app-server's
    // command line — `eo` with one `mcp_servers.eo.env.<NAME>` per
    // variable, the repository server, the agent's attached servers and
    // `eo_admin` with its bearer in the environment — and the agent's
    // skills written into the worktree and served by `skill_read`. A
    // resume of the run's thread and the review's fork of it, side by
    // side; the fork's hook is configured beside them.
    const counted = countedAdmin();
    const cwd = scratchDirectory();
    const plain = (thread: string) => [note.turnStarted("turn-1", thread), note.agentMessage("ok", "m", "turn-1", thread), note.turnCompleted("completed", null, "turn-1", thread)];
    const options = {
      eoMcp: REVIEW_EO_MCP,
      admin: counted.admin,
      attachedServers: [catalogueServer("github")],
      attachedSkills: SCOPED_SKILLS,
      searchHookCommandPath: "/opt/eo/hook.mjs",
      searchHookTrust: HOOK_TRUST,
    };
    const resumed = codexOver({ after: { "turn/start": plain("thr-persisted") } }, options);
    const resumedEvents = await collect(resumed.provider.resume("thr-persisted", "carry on", runTurnOptions({ cwd })));
    const forking = codexOver({ forkId: "thr-fork", after: { "turn/start": plain("thr-fork") } }, options);
    const forked = await forking.provider.fork!("thr-persisted", "review the run", reviewForkOptions({ cwd }));
    const forkEvents = forked.ok ? await collect(forked.events) : [];
    const run = resumed.fake.launches[0];
    const fork = forking.fake.launches[0];
    const serverArgs = (launch: typeof run) => (launch?.args ?? []).filter((argument) => argument.startsWith("mcp_servers.") && !argument.startsWith("mcp_servers.eo.env.EO_MCP_WRITE_BRIDGE=")).sort();
    const eoEnv = (launch: typeof run) =>
      Object.fromEntries(
        (launch?.args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    const bearer = (launch: typeof run) => (launch?.options.env as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"];
    return {
      servers: {
        asOnTheRun:
          JSON.stringify(serverArgs(run)) === JSON.stringify(serverArgs(fork)) &&
          serverArgs(run).some((argument) => argument.startsWith("mcp_servers.repo.")) &&
          serverArgs(run).some((argument) => argument.startsWith("mcp_servers.github.")),
        eoListsTheSame: JSON.stringify(eoListed(eoEnv(run))) === JSON.stringify(eoListed(eoEnv(fork))),
      },
      credential: { writes: (JSON.parse(eoEnv(fork)["EO_MCP_WRITE_BRIDGE"] ?? "{}") as { writes?: unknown }).writes ?? null },
      admin: { bearerOnTheFork: bearer(fork) !== undefined, bearerOnTheRun: bearer(run) !== undefined },
      skills: {
        offeredAsOnTheRun: JSON.stringify(offeredIn(resumedEvents)) === JSON.stringify(offeredIn(forkEvents)),
        enabledAsOnTheRun: eoEnv(run)["EO_MCP_SKILLS"] !== undefined && eoEnv(run)["EO_MCP_SKILLS"] === eoEnv(fork)["EO_MCP_SKILLS"],
        offered: offeredIn(forkEvents),
      },
    };
  },

  "the learning review's skill tools": async () => {
    // Codex's delivery: the `eo` server configured on the app-server's
    // command line, one `mcp_servers.eo.env.<NAME>` per variable.
    const plain = (thread: string) => [note.turnStarted("turn-1", thread), note.agentMessage("ok", "m", "turn-1", thread), note.turnCompleted("completed", null, "turn-1", thread)];
    const hooked = { eoMcp: GRANTED_EO_MCP, searchHookCommandPath: "/opt/eo/hook.mjs", searchHookTrust: HOOK_TRUST };
    const forking = codexOver({ forkId: "thr-fork", after: { "turn/start": plain("thr-fork") } }, hooked);
    const forked = await forking.provider.fork!("thr-persisted", "review the run", reviewForkOptions());
    if (forked.ok) await collect(forked.events);
    const resuming = codexOver({ after: { "turn/start": plain("thr-persisted") } }, hooked);
    await collect(resuming.provider.resume("thr-persisted", "carry on", runTurnOptions()));
    const skillsOnlyForking = codexOver({ forkId: "thr-fork", after: { "turn/start": plain("thr-fork") } }, hooked);
    const skillsOnly = await skillsOnlyForking.provider.fork!("thr-persisted", "review the run for skills", SKILLS_ONLY_FORK_OPTIONS());
    if (skillsOnly.ok) await collect(skillsOnly.events);
    const eoEnv = (launch: (typeof forking.fake.launches)[number] | undefined) =>
      Object.fromEntries(
        (launch?.args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    return {
      fork: await skillToolsServed(eoEnv(forking.fake.launches[0]), true),
      resume: await skillToolsServed(eoEnv(resuming.fake.launches[0]), false),
      skillsOnly: await skillToolsServed(eoEnv(skillsOnlyForking.fake.launches[0]), true, true),
    };
  },

  "the learning review's refusals": async () => {
    // Codex's delivery: a `PreToolUse` hook Codex runs as a command,
    // offered every call (matcher `*`), which posts each to the listener
    // EO opened for the turn — the stub posts them as the CLI's command
    // would, and keeps what the listener answered. A `skill_read` the CLI
    // reported completed anyway must not count as a load.
    const answersFile = join(scratchDirectory(), "hook-answers.jsonl");
    const classes = Object.entries(REVIEW_CALL_CLASSES.codex);
    const skillRead = note.item(
      { type: "mcpToolCall", id: "call-skill", server: "eo", tool: SKILL_READ_TOOL_NAME, status: "completed", arguments: { slug: "house-style" }, result: { content: [{ type: "text", text: "Read." }], structuredContent: null }, error: null, durationMs: 1 },
      "turn-1",
      "thr-fork",
    );
    const { provider } = codexOver(
      {
        forkId: "thr-fork",
        hookAnswers: answersFile,
        after: {
          "turn/start": [
            note.turnStarted("turn-1", "thr-fork"),
            ...classes.map(([, tool], index) => ({ fireHook: { hook_event_name: "PreToolUse", tool_name: tool, tool_input: {}, tool_use_id: `call-${String(index)}` } })),
            skillRead,
            note.agentMessage("Nothing to save.", "m", "turn-1", "thr-fork"),
            note.turnCompleted("completed", null, "turn-1", "thr-fork"),
          ],
        },
      },
      { eoMcp: REVIEW_EO_MCP, searchHookCommandPath: "/opt/eo/hook.mjs", searchHookTrust: HOOK_TRUST },
    );
    const forked = await provider.fork!("thr-persisted", "review the run", reviewForkOptions({ cwd: scratchDirectory() }));
    const events = forked.ok ? await collect(forked.events) : [];
    const said = existsSync(answersFile) ? readFileSync(answersFile, "utf8").trim().split("\n").map((line) => JSON.parse(line) as { status: number; body: string }) : [];
    const answers = Object.fromEntries(classes.map(([name], index) => [name, said[index]?.status === 200 ? (JSON.parse(said[index].body) as unknown) : null]));
    return { ...refusalsObserved(answers), skillLoaded: events.filter((event) => event.type === "skill_loaded") };
  },

  "the sandbox": async () => {
    // Codex's delivery: a permission profile in the app-server's
    // configuration, and no `sandbox` on `thread/start` or
    // `thread/resume`, where one would silently win over it.
    const turn = async (sandbox: AgentSandbox | undefined, resuming: boolean): Promise<SandboxObserved> => {
      stubSandboxShell();
      try {
        const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done", "m", "turn-1", "thr-1"), note.turnCompleted("completed", null, "turn-1", "thr-1")] } });
        await collect(resuming ? provider.resume("thr-1", "carry on", { cwd: "/tmp/wt", ...(sandbox ? { sandbox } : {}) }) : provider.start({ ...startOpts, ...(sandbox ? { sandbox } : {}) }));
        const args = fake.launches[0]?.args ?? [];
        const params = fake.paramsOf(resuming ? "thread/resume" : "thread/start") as Record<string, unknown> | undefined;
        const filesystem = args.find((arg) => arg.startsWith("permissions.eo.filesystem=")) ?? "";
        // Each key as the serializer quoted it, unescaped: a Windows path's backslashes are doubled there.
        const entries = [...filesystem.matchAll(/("(?:[^"\\]|\\.)*") = "(write|read|none)"/g)].map((match) => [JSON.parse(match[1] ?? '""') as string, match[2] ?? ""] as const);
        const profiled = args.includes('default_permissions="eo"');
        return {
          sandboxed: profiled && args.includes('permissions.eo.extends=":workspace"'),
          // The two temporary-directory tokens are made read-only, not hidden.
          writes: entries.filter(([, access]) => access === "write").map(([path]) => path).sort(),
          hidden: entries.filter(([, access]) => access === "none").map(([path]) => path).sort(),
          network: !profiled || args.includes("permissions.eo.network.enabled=true"),
          alsoUnsandboxed: profiled && params?.["sandbox"] !== undefined,
          waitsForApproval: params?.["approvalPolicy"] !== "never",
          withheldReached: ["GH_TOKEN"].filter((name) => name in (fake.launches[0]?.options.env ?? process.env)),
        };
      } finally {
        vi.unstubAllEnvs();
      }
    };
    return { started: await turn(SANDBOX, false), resumed: await turn(SANDBOX, true), unsandboxed: await turn(undefined, false) };
  },

  "the work fence": async () => {
    // Codex's delivery: a `PreToolUse` hook Codex runs as a command,
    // offered every call (matcher `*`) and marked trusted by the hash the
    // CLI reports, which posts each call to the listener EO opened for the
    // turn — the stub posts them as the CLI's command would, and keeps
    // what the listener answered. Codex reports no item for a call its
    // hook denied, so the turn's events are the refusals and the answer.
    const turn = async (fence: CallFence, resuming: boolean) => {
      const answersFile = join(scratchDirectory(), "fence-answers.jsonl");
      const classes = Object.entries(FENCE_CALL_CLASSES.codex);
      const { provider } = codexOver(
        {
          hookAnswers: answersFile,
          after: {
            "turn/start": [
              note.turnStarted(),
              ...classes.map(([name, [tool, input]]) => ({ fireHook: { hook_event_name: "PreToolUse", tool_name: tool, tool_input: input, tool_use_id: `call-${name}`, cwd: fence.root } })),
              note.agentMessage("done"),
              note.turnCompleted(),
            ],
          },
        },
        { searchHookCommandPath: "/opt/eo/hook.mjs", searchHookTrust: HOOK_TRUST },
      );
      const events = await collect(resuming ? provider.resume("thr-1", "carry on", { cwd: fence.root, fence }) : provider.start({ ...startOpts, cwd: fence.root, fence }));
      const said = existsSync(answersFile) ? readFileSync(answersFile, "utf8").trim().split("\n").map((line) => JSON.parse(line) as { status: number; body: string }) : [];
      const answers = Object.fromEntries(classes.map(([name], index) => [name, said[index]?.status === 200 ? (JSON.parse(said[index].body) as unknown) : null]));
      return fenceObserved(answers, events, fence.root);
    };
    const root = fenceCheckout();
    const reviewer = decisionsOnly(await turn(reviewerFence(root), false));
    const resumed = decisionsOnly(await turn(implementerFence(root), true));
    return { implementer: await turn(implementerFence(root), false), reviewer, resumed };
  },

  "non-fatal warning": async () => {
    // Both of the app-server's warnings (EO-369): one about the
    // configuration, said before there is a turn, and one during it.
    const { provider } = codexOver({
      after: {
        initialize: [note.configWarning("Your configuration includes requirements managed by your organization.")],
        "turn/start": [note.turnStarted(), note.warning("Model metadata not found."), note.agentMessage("All done."), note.turnCompleted()],
      },
    });
    return { outcome: outcomeOf(await collect(provider.start(startOpts))) };
  },

  "interrupt with usage on escalation": async () => {
    // The turn ends `interrupted` only in answer to `turn/interrupt`, so
    // as on Claude a turn that is never reached never winds down.
    const { fake, provider } = codexOver({
      after: {
        "turn/start": [note.turnStarted(), note.agentMessage("I'll ask first.", "m-1"), note.tokenUsage({ input: 13_656, cached: 11_776, output: 145 })],
        "turn/interrupt": [note.turnCompleted("interrupted")],
      },
    });
    const stream = provider.start(startOpts);
    const seen: AgentEvent[] = [];
    for await (const event of stream) {
      seen.push(event);
      if (event.type === "output") await stream.interrupt?.();
    }
    // Codex goes on to name the turn's last message as a result, after
    // the error, where Claude's interrupted turn has none. Past an
    // escalation the supervisor reads only the accounting, so the
    // wind-down is compared through the error and no further.
    return { interruptReachedTheTurn: fake.paramsOf("turn/interrupt") !== undefined, ...(windDown(seen, "output") as object) };
  },

  steering: async () => {
    const { fake, provider } = codexOver({
      after: {
        "turn/start": [note.turnStarted()],
        // What the real binary does with a steer (0.161.0, and again at
        // 0.163.0, 0.165.0 and 0.166.0 in `codexAppServer.live.test.ts`): the message joins the
        // running turn, which finishes on an answer to it.
        "turn/steer": [note.agentMessage("pineapple"), note.tokenUsage({ input: 27_452, output: 114 }), note.turnCompleted()],
      },
    });
    const stream = provider.start(startOpts);
    const seen: AgentEvent[] = [];
    let steering: Promise<boolean> | undefined;
    for await (const event of stream) {
      seen.push(event);
      if (event.type === "thread_started") steering = stream.steer?.("The word is pineapple.");
    }
    const said = fake.paramsOf("turn/steer")?.["input"] as { text: string }[] | undefined;
    return {
      accepted: await steering,
      delivered: said?.[0]?.text ?? null,
      outcome: outcomeOf(seen),
      acceptedAfterTheTurn: await stream.steer?.("Too late."),
    };
  },

  "steering with files": async () => {
    // One turn per message: the fake answers a steer by finishing the
    // turn, as the real binary does once it has answered.
    const steered = async (message: string) => {
      const { fake, provider } = codexOver({
        after: { "turn/start": [note.turnStarted()], "turn/steer": [note.agentMessage("seen"), note.turnCompleted()] },
      });
      const stream = provider.start(startOpts);
      let steering: Promise<boolean> | undefined;
      for await (const event of stream) {
        if (event.type === "thread_started") steering = stream.steer?.(message, [SCREENSHOT]);
      }
      const said = fake.paramsOf("turn/steer")?.["input"] as { text: string }[] | undefined;
      return { accepted: await steering, delivered: said?.[0]?.text ?? null };
    };
    const withWords = await steered("The word is in the screenshot.");
    const filesOnly = await steered("");
    return {
      accepted: withWords.accepted,
      delivered: withWords.delivered,
      filesOnlyAccepted: filesOnly.accepted,
      filesOnlyDelivered: filesOnly.delivered,
    };
  },

  "quota reading": async () =>
    quotaReadings(
      "codex",
      await codexTurn([
        note.turnStarted(),
        note.rateLimits({ usedPercent: 23, resetsAt: RESETS_AT }),
        note.agentMessage("done"),
        note.rateLimits({ usedPercent: 100, resetsAt: RESETS_AT }),
        note.tokenUsage({ input: 10, output: 2 }),
        note.turnCompleted(),
      ]),
    ),

  "MCP startup status": async () => {
    const { provider } = codexOver(
      {
        after: {
          "thread/start": [note.mcpStartup("eo", "starting"), note.mcpStartup("github", "starting"), note.mcpStartup("github", "failed", "No such file or directory (os error 2)"), note.mcpStartup("eo", "ready")],
          "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()],
        },
      },
      { eoMcp: { serverPath: "/app/eoServer.mjs" }, attachedServers: [catalogueServer("github")] },
    );
    return serverReports(await collect(provider.start(startOpts)));
  },

  "search interception": async () => {
    // The stub runs EO's hook before the command completes, as the CLI
    // does: it posts the `PreToolUse` payload to the listener named in
    // the environment EO launched it with (EO-379).
    const events = await codexTurn(
      [
        note.turnStarted(),
        { fireHook: { hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: SEARCH, tool_use_id: "call-1" } },
        shellCall("call-1"),
        note.agentMessage("done"),
        note.turnCompleted(),
      ],
      { repositoryMcp },
      {
        searchNudge: alwaysNudge,
        searchHookCommandPath: "/opt/eo/hook.mjs",
        searchHookTrust: async () => ({ key: "/<session-flags>/config.toml:pre_tool_use:0:0", hash: "sha256:abc123" }),
      },
    );
    return interception(events);
  },

  "the index's own nudge": async () => {
    // The same stub as above, and the developer pack's own judgement in place of the stub's.
    const events = await codexTurn(
      [
        note.turnStarted(),
        { fireHook: { hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: INDEX_SEARCH, tool_use_id: "call-1" } },
        shellCall("call-1"),
        note.agentMessage("done"),
        note.turnCompleted(),
      ],
      { repositoryMcp: indexedRepositoryMcp("codex") },
      {
        searchNudge: packSearchNudge,
        searchHookCommandPath: "/opt/eo/hook.mjs",
        searchHookTrust: async () => ({ key: "/<session-flags>/config.toml:pre_tool_use:0:0", hash: "sha256:abc123" }),
      },
    );
    return ownNudge(events, "codex", "claude");
  },

  "secrets reaching servers": async () => {
    const { fake, provider } = codexOver(
      { after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } },
      { attachedServers: [catalogueServer("github", ["GITHUB_TOKEN"])], serverSecret: (_serverId, name) => (name === "GITHUB_TOKEN" ? SECRET : null) },
    );
    await collect(provider.start(startOpts));
    // Codex's delivery (EO-377): the server is configured inline on the
    // app-server's command line, where `env_vars` names the variables
    // the CLI forwards from its own environment to the server it starts.
    // The same links as Claude's, read off the launch itself.
    const [launch] = fake.launches;
    const env = launch?.options.env as Record<string, string> | undefined;
    const configured = (key: string): string | undefined => launch?.args.find((argument) => argument.startsWith(`mcp_servers.github.${key}=`))?.slice(`mcp_servers.github.${key}=`.length);
    const reads = JSON.parse(configured("env_vars") ?? "[]") as string[];
    const serverConfiguration = (launch?.args ?? []).filter((argument) => argument.startsWith("mcp_servers.github."));
    return {
      server: serverConfiguration.length > 0 ? "github" : null,
      serverHandedToTheBackend: configured("command") === JSON.stringify("/usr/bin/github-mcp"),
      serverReads: reads,
      whatItFindsThere: reads.map((name) => env?.[name] === SECRET),
      keepsWhatItInherits: env?.["PATH"] === spawnPath(),
      inTheArguments: [launch?.command, ...(launch?.args ?? [])].join("\0").includes(SECRET) || JSON.stringify(fake.sent).includes(SECRET),
      inTheServerConfiguration: serverConfiguration.join("\n").includes(SECRET),
    };
  },

  "optional answer fields": async () => {
    // OpenAI's strict schema requires every key, so the agent writes a
    // null where it has nothing to say and the adapter takes it back out
    // (EO-376).
    const events = await codexTurn([note.turnStarted(), note.agentMessage('{"verdict":"approve","note":null}'), note.turnCompleted()], { outputSchema: OPTIONAL_NOTE_SCHEMA });
    return { outcome: outcomeOf(events) };
  },

  "answer schemas sendable": async () => {
    // OpenAI's strict subset has no map, so the adapter sends one as a
    // list of `{ name, value }` entries and folds the answer's list back
    // into the map (EO-387). Read off `turn/start`, which is where the
    // schema leaves EO.
    const refused = await refusedSchemas(async (outputSchema) => {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("{}"), note.turnCompleted()] } });
      await collect(provider.start({ ...startOpts, outputSchema }));
      return fake.paramsOf("turn/start")?.["outputSchema"];
    }, openAiStrictViolations);
    const events = await codexTurn([note.turnStarted(), note.agentMessage(JSON.stringify(ASSIST_ANSWER_WITH_MAPS.codex)), note.turnCompleted()], { outputSchema: ASSIST_SCHEMA });
    return { refused, answer: mapsRead(events) };
  },

  "a trial plan beside a draft": async () => ({
    read: trialRead(await codexTurn([note.turnStarted(), note.agentMessage(JSON.stringify(ASSIST_ANSWER_WITH_TRIAL.codex)), note.turnCompleted()], { outputSchema: ASSIST_SCHEMA })),
  }),

  "assistant cards": async () => {
    const read = [];
    for (const answer of ASSIST_ANSWERS_WITH_CARDS.codex) {
      read.push(cardRead(await codexTurn([note.turnStarted(), note.agentMessage(JSON.stringify(answer)), note.turnCompleted()], { outputSchema: ASSIST_SCHEMA })));
    }
    return { read };
  },

  // Priced from the table EO ships, at the stub's default model (EO-374).
  "cost reported": async () => cost(await codexTurn([note.turnStarted(), note.agentMessage("done"), note.tokenUsage({ input: 13_654, output: 69 }), note.turnCompleted()])),

  "instructions outside the user turn": async () => {
    // Codex's slot is `baseInstructions` on `thread/start`, which
    // replaces the CLI's built-in prompt (EO-385). The app-server keeps
    // them with the thread, so `thread/resume` is sent none — and none
    // under the other name it would take them by either.
    const started = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } });
    await collect(started.provider.start(startOpts));
    const resumed = codexOver({
      after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] },
    });
    await collect(resumed.provider.resume("thr-persisted", "the human replied", { cwd: "/tmp/wt" }));
    const said = (fake: typeof started.fake) => (fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? null;
    const reopened = resumed.fake.paramsOf("thread/resume");
    return {
      asTheSystemPrompt: started.fake.paramsOf("thread/start")?.["baseInstructions"],
      firstUserTurn: said(started.fake),
      sentAgainOnResume: reopened?.["baseInstructions"] !== undefined || reopened?.["developerInstructions"] !== undefined,
      resumedUserTurn: said(resumed.fake),
    };
  },

  "debug capture of the learning review": async () => {
    // The same agent, Codex's way: the attached server on the
    // app-server's command line, the skill
    // written into the worktree — held against the launch and the
    // `turn/start` the fork's turn sent.
    const { fake, provider } = codexOver(
      {
        forkId: "thr-fork",
        after: { "turn/start": [note.turnStarted("turn-1", "thr-fork"), note.agentMessage("reviewed", "m", "turn-1", "thr-fork"), note.turnCompleted("completed", null, "turn-1", "thr-fork")] },
      },
      {
        eoMcp: REVIEW_EO_MCP,
        attachedServers: [catalogueServer("github", ["GITHUB_TOKEN"])],
        serverSecret: (_serverId: string, name: string) => (name === "GITHUB_TOKEN" ? SECRET : null),
        attachedSkills: [scopedSkill("house-style", { kind: "global" })],
        config: { model: "model-under-test" },
      },
    );
    const captured = capturing(provider, "codex", "learning_review");
    const forked = await captured.provider.fork!("thr-persisted", "review the run", { ...capturedReviewFork(), cwd: scratchDirectory() });
    const events = forked.ok ? await collect(forked.events) : [];
    const [launch] = fake.launches;
    return forkCaptured(captured.sent[0], events, {
      prompt: (fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? null,
      // The fork takes its model from the original, which `thread/resume` loaded (EO-732).
      model: fake.paramsOf("thread/resume")?.["model"],
      servers: [...new Set((launch?.args ?? []).flatMap((argument) => /^mcp_servers\.([^.=]+)\./.exec(argument)?.[1] ?? []))],
    });
  },

  "debug capture": async () => {
    // The same two servers, delivered Codex's way: both inline on the
    // app-server's command line, the attached one reading its secret
    // from the environment. The recorded text is held against the
    // `thread/start` and `turn/start` the app-server then received.
    const options = {
      attachedServers: [catalogueServer("github", ["GITHUB_TOKEN"])],
      serverSecret: (_serverId: string, name: string) => (name === "GITHUB_TOKEN" ? SECRET : null),
      config: { model: "model-under-test" },
      // And one the checkout already holds a folder for, which EO did not
      // write and so does not deliver (EO-207). Codex's skills go into the
      // checkout, so only this backend can collide; what is held is that
      // the record names what was sent, not what was attached (EO-602).
      attachedSkills: [scopedSkill("house-style", { kind: "global" }), scopedSkill("checked-in", { kind: "global" })],
    };
    const started = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } }, options);
    const first = capturing(started.provider, "codex");
    const cwd = scratchDirectory();
    mkdirSync(join(cwd, ".agent", "skills", "checked-in"), { recursive: true });
    writeFileSync(join(cwd, ".agent", "skills", "checked-in", "SKILL.md"), "the repository's own\n");
    await collect(first.provider.start({ ...startOpts, cwd, repositoryMcp: repositoryMcpWithSecret }));

    const resumed = codexOver(
      { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
      options,
    );
    const second = capturing(resumed.provider, "codex");
    await collect(second.provider.resume("thr-persisted", "the human replied", { cwd: scratchDirectory(), repositoryMcp: repositoryMcpWithSecret }));

    const said = (fake: typeof started.fake) => (fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? null;
    const [launch] = started.fake.launches;
    // Every server the launch configured, read off its own arguments.
    const servers = [...new Set((launch?.args ?? []).flatMap((argument) => /^mcp_servers\.([^.=]+)\./.exec(argument)?.[1] ?? []))];
    // And an agent with no model configured: `thread/start` and
    // `thread/resume` both answer with the model the CLI chose.
    const turn = (threadId?: string) => [note.turnStarted("turn-1", threadId), note.agentMessage("done", "m", "turn-1", threadId), note.turnCompleted("completed", null, "turn-1", threadId)];
    const unnamed = capturing(codexOver({ model: "the-backends-default", after: { "turn/start": turn() } }).provider, "codex");
    const unnamedStarted = await collect(unnamed.provider.start(startOpts));
    const unnamedResumed = await collect(
      codexOver({ model: "the-backends-default", after: { "turn/start": turn("thr-persisted") } }).provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt" }),
    );

    return debugCapture(
      first.sent[0],
      second.sent[0],
      {
        instructions: started.fake.paramsOf("thread/start")?.["baseInstructions"],
        prompt: said(started.fake),
        resumedPrompt: said(resumed.fake),
        model: started.fake.paramsOf("thread/start")?.["model"],
        servers,
        instructionsSlot: "baseInstructions",
      },
      { sent: unnamed.sent[0], started: unnamedStarted, resumed: unnamedResumed },
    );
  },

  "attaching files": async () => {
    // Codex's delivery: the `eo` server is configured inline on the
    // app-server's command line, one `mcp_servers.eo.env.<NAME>` per
    // variable. Read back off the launch itself.
    const eoMcp = { serverPath: "/app/eoServer.mjs" };
    const eoEnvironment = (args: readonly string[] | undefined): Record<string, string> =>
      Object.fromEntries(
        (args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    // One completed item carries the call and its answer together. The
    // refusal is scripted as the worst case — a tool that answered with
    // an error and an item the CLI still calls completed — because how
    // a backend words that is its own, and the supervisor must not act
    // on it either way.
    const attachmentCall = (id: string, args: unknown, text: string) =>
      note.item({ type: "mcpToolCall", id, server: "eo", tool: ATTACHMENT_ADD_TOOL_NAME, status: "completed", arguments: args, result: { content: [{ type: "text", text }], structuredContent: null }, error: null, durationMs: 1 });
    const turn = [
      note.turnStarted(),
      attachmentCall("call-1", ATTACH_ARGS, ATTACH_ACCEPTED),
      attachmentCall("call-2", { paths: ["gone.png"] }, ATTACH_REFUSED),
      note.agentMessage("done"),
      note.turnCompleted(),
    ];

    const started = codexOver({ after: { "turn/start": turn } }, { eoMcp });
    const events = await collect(started.provider.start({ ...startOpts, attachFrom: ATTACH_FROM }));
    const resumed = codexOver(
      { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("done", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
      { eoMcp },
    );
    await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt", attachFrom: ATTACH_FROM }));
    const without = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } }, { eoMcp });
    await collect(without.provider.start(startOpts));

    return {
      listedWithADirectory: listsAttachmentAdd(eoEnvironment(started.fake.launches[0]?.args)),
      listedOnResume: listsAttachmentAdd(eoEnvironment(resumed.fake.launches[0]?.args)),
      listedWithout: listsAttachmentAdd(eoEnvironment(without.fake.launches[0]?.args)),
      ...(attachmentCalls(events) as object),
    };
  },

  "role-defined action schema": async () => {
    // OpenAI's strict schema requires every key, so the field a
    // definition leaves optional is sent as nullable, the agent writes a
    // null for it and the adapter takes it back out (EO-376) — which is
    // what lets the answer hold to the definition as it was written.
    const answered = JSON.stringify({ outcome: { ...QA_ALIGNMENT_ANSWER, gaps: null } });
    const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage(answered), note.turnCompleted()] } });
    const events = await collect(provider.start({ ...startOpts, outputSchema: QA_ALIGNMENT_SCHEMA }));
    return definedAnswer(fake.paramsOf("turn/start")?.["outputSchema"], openAiStrictViolations, events);
  },

  "streaming words": async () =>
    streamed(await codexTurn([note.turnStarted(), note.agentMessageDelta("All "), note.agentMessageDelta("done."), note.agentMessage("All done."), note.turnCompleted()], { streamDeltas: true })),

  "reasoning on request": async () => {
    // Asked through `summary` on `turn/start`: `auto` to show it, `none`
    // to hide it — the CLI summarises unless told not to — and absent from
    // a turn that does not say.
    const asked = async (showReasoning: boolean | undefined) => {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } });
      await collect(provider.start({ ...startOpts, ...(showReasoning === undefined ? {} : { showReasoning }) }));
      const summary = fake.paramsOf("turn/start")?.["summary"];
      return summary !== undefined && summary !== "none";
    };
    const events = await codexTurn(
      [note.turnStarted(), note.reasoningDelta("Checking the board first."), note.reasoning(["Checking the board first."]), note.agentMessage("Done."), note.turnCompleted()],
      { showReasoning: true, streamDeltas: true },
    );
    return { shownAsked: await asked(true), hiddenAsked: await asked(false), defaultAsks: await asked(undefined), ...reasoned(events) };
  },
  "warm start": async () => {
    const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("Hi."), note.turnCompleted()] } });
    const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await until(() => fake.sent.some((message) => message.method === "thread/start"));
    const startedAhead = fake.launches.length;
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    const keptOne = fake.launches.length;
    const events = await collect(provider.start({ ...startOpts, ...turn }));
    const adopted = fake.launches.length === 1;
    const said = fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined;
    const toldThePrompt = said?.[0]?.text.includes(startOpts.context) === true;

    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await until(() => fake.launches.length === 2);
    await collect(provider.start({ ...startOpts, ...turn, warmKey: "tools-v2" }));
    await until(() => gone(fake.launches[1]?.pid)).catch(() => undefined);
    return { startedAhead, keptOne, adopted, toldThePrompt, outcome: outcomeOf(events), mismatchStartsAgain: fake.launches.length, warmLetGo: gone(fake.launches[1]?.pid) };
  },

  "warm start under the admin bearer": async () => {
    const ledger = bearerLedger();
    const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("Hi."), note.turnCompleted()] } }, { admin: ledger.admin });
    const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
    const tokenOf = (launch: (typeof fake.launches)[number] | undefined) => (launch?.options.env as Record<string, string> | undefined)?.["EO_ADMIN_TOKEN"];
    const threadsOpened = () => fake.sent.filter((message) => message.method === "thread/start").length;
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await until(() => threadsOpened() === 1);
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await settle();
    const early = await ledger.turn(provider.start({ ...startOpts, ...turn }), () => tokenOf(fake.launches[0]));
    const turnRanOnTheWarmOne = fake.launches.length === 1;
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await until(() => threadsOpened() === 2);
    provider.dropWarm!();
    await until(() => ledger.minted.every((token) => ledger.released.has(token))).catch(() => undefined);
    return ledger.observation(fake.launches.map(tokenOf), turnRanOnTheWarmOne, early);
  },

  "warm start on a process that died": async () => {
    const ledger = bearerLedger();
    const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("Hi."), note.turnCompleted()] } }, { admin: ledger.admin });
    const turn = { cwd: "/tmp/wt", warmKey: "tools-v1" };
    provider.prewarm!({ kind: "start", instructions: startOpts.instructions, ...turn });
    await until(() => fake.sent.some((message) => message.method === "thread/start"));
    process.kill(fake.launches[0]!.pid!, "SIGKILL");
    await until(() => gone(fake.launches[0]?.pid));
    await settle();
    const events = await collect(provider.start({ ...startOpts, ...turn }));
    await until(() => ledger.held() === 0).catch(() => undefined);
    const said = fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined;
    return { launches: fake.launches.length, toldThePrompt: said?.[0]?.text.includes(startOpts.context) === true, outcome: outcomeOf(events), bearersLetGo: ledger.lettingGo() };
  },

  "work in progress": async () => {
    const events = await codexTurn([
      note.turnStarted(),
      { method: "item/commandExecution/outputDelta", params: { threadId: "thr-fake", turnId: "turn-1", itemId: "cmd-1", delta: "ok\n" } },
      note.agentMessage("done"),
      note.turnCompleted(),
    ]);
    return { heartbeat: events.some((event) => event.type === "heartbeat"), outcome: outcomeOf(events) };
  },

  "a tool known to be running": async () => {
    const running = { type: "commandExecution", id: "cmd-1", command: "pnpm test", cwd: "/", processId: null, source: "agent", commandActions: [], aggregatedOutput: null, exitCode: null, status: "inProgress", durationMs: null };
    return runningToolSeen(
      await codexTurn([
        note.turnStarted(),
        { method: "item/started", params: { item: running, threadId: "thr-fake", turnId: "turn-1" } },
        { method: "item/commandExecution/outputDelta", params: { threadId: "thr-fake", turnId: "turn-1", itemId: "cmd-1", delta: "running…\n" } },
        note.item({ ...running, aggregatedOutput: "ok", exitCode: 0, status: "completed", durationMs: 1 }),
        note.agentMessage("done"),
        note.turnCompleted(),
      ]),
    );
  },

  "compaction reported": async () => {
    // Said both ways the app-server says it, as it does: still one compaction.
    const events = await codexTurn([
      note.turnStarted(),
      { method: "thread/compacted", params: { threadId: "thr-fake", turnId: "turn-1" } },
      note.item({ type: "contextCompaction", id: "compaction-1" }),
      note.agentMessage("done"),
      note.turnCompleted(),
    ]);
    return { compactions: events.filter((event) => event.type === "compacted").length, outcome: outcomeOf(events) };
  },

  "a turn held to its budget": async () => {
    // A million tokens in on the stub's priced model is far past half a dollar.
    const { fake, provider } = codexOver({
      after: { "turn/start": [note.turnStarted(), note.tokenUsage({ input: 1_000_000, output: 100_000 }), note.agentMessage("done"), note.turnCompleted()] },
    });
    const events = await collect(provider.start({ ...startOpts, budgetCents: 50 }));
    return {
      // The adapter watches the running spend and interrupts the turn.
      heldWhileRunning: fake.sent.some((message) => message.method === "turn/interrupt"),
      budgetStop: events.some((event) => event.type === "error" && event.budget === true),
      spendRecorded: events.some((event) => event.type === "usage" && event.tokensIn > 0),
      failedOtherwise: events.some((event) => event.type === "error" && event.budget !== true),
    };
  },

  "a retry announced": async () => {
    const events = await codexTurn([note.turnStarted(), note.error("Reconnecting... 1/5", true), note.agentMessage("done"), note.turnCompleted()]);
    const retry = events.find((event) => event.type === "retrying");
    return {
      retrying: retry !== undefined,
      saysWhy: retry?.type === "retrying" && retry.reason.length > 0,
      failed: events.some((event) => event.type === "error"),
      outcome: outcomeOf(events),
    };
  },

  "unread turn": async () => {
    // A Codex turn builds its client — and mints its bearer — only once
    // it is read, so a turn cancelled first never held one; the client's
    // own unread turn is held to the same in codexClient.test.ts.
    const ledger = bearerLedger();
    const { provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.turnCompleted()] } }, { admin: ledger.admin });
    const controller = new AbortController();
    provider.start({ ...startOpts, signal: controller.signal });
    controller.abort();
    await settle();
    return { bearersHeld: ledger.held() };
  },

  "backend memory off": async () => {
    // Codex's switches are configuration overrides on the app-server's
    // command line (EO-468), read off the launch itself: the feature,
    // and the `[memories]` table's writing and reading under it.
    const MEMORY_OFF = ["features.memories=false", "memories.generate_memories=false", "memories.use_memories=false"];
    const off = (args: readonly string[] | undefined) => MEMORY_OFF.every((override) => (args ?? []).some((argument, index) => argument === override && args?.[index - 1] === "-c"));
    const turn = [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()];
    const started = codexOver({ after: { "turn/start": turn } });
    await collect(started.provider.start(startOpts));
    const resumed = codexOver({ after: { "turn/start": turn } });
    await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt" }));
    const theirs = codexOver({ after: { "turn/start": turn } }, { config: { inheritAmbientConfig: true } });
    await collect(theirs.provider.start(startOpts));
    return { started: off(started.fake.launches[0]?.args), resumed: off(resumed.fake.launches[0]?.args), onTheirOwnSetup: off(theirs.fake.launches[0]?.args) };
  },

  "memory delivery and memory_read": async () => {
    // Codex's delivery: the section is part of the `turn/start` input;
    // the scopes are one `mcp_servers.eo.env.<NAME>` override on the
    // app-server's command line, read back off the launch itself.
    const eoMcp = { serverPath: "/app/eoServer.mjs" };
    const eoEnvironment = (args: readonly string[] | undefined): Record<string, string> =>
      Object.fromEntries(
        (args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    const said = (fake: ReturnType<typeof codexOver>["fake"]) => (fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? null;
    const started = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } }, { eoMcp });
    await collect(started.provider.start({ ...startOpts, context: MEMORY_CONTEXT, memoryScopes: [...MEMORY_SCOPES] }));
    const resumed = codexOver(
      { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("done", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
      { eoMcp },
    );
    await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt", memoryScopes: [...MEMORY_SCOPES] }));
    const without = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } }, { eoMcp });
    await collect(without.provider.start(startOpts));

    const onStart = memoryReadOffered(eoEnvironment(started.fake.launches[0]?.args));
    return {
      sectionSent: said(started.fake)?.includes(MEMORY_SECTION) === true,
      listedOnStart: onStart.listed,
      listedOnResume: memoryReadOffered(eoEnvironment(resumed.fake.launches[0]?.args)).listed,
      scopesGiven: onStart.scopes,
      listedWithout: memoryReadOffered(eoEnvironment(without.fake.launches[0]?.args)).listed,
    };
  },

  "environment variables": async () => {
    // Codex's delivery (EO-487): the app-server's spawn environment
    // (`codexSpawnEnvironment`), read off each launch. Three launches by
    // one cached provider, the variables changing between them, and a
    // resume, which launches the app-server again.
    vi.stubEnv("TIER", "inherited");
    vi.stubEnv("REGION", undefined);
    try {
      const leases = adminLeases();
      const options: Parameters<typeof createCodexProvider>[0] = {
        attachedServers: [catalogueServer("github", ["GITHUB_TOKEN"])],
        serverSecret: (_serverId, name) => (name === "GITHUB_TOKEN" ? SECRET : null),
        admin: leases.admin,
        codexHome: () => "/tmp/codex-homes/agent",
      };
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } }, options);
      await collect(provider.start({ ...startOpts, environmentVariables: { ...RUN_VARIABLES("eu-west-1"), TIER: "from-a-variable" } }));
      await collect(provider.start({ ...startOpts, environmentVariables: RUN_VARIABLES("us-east-2") }));
      await collect(provider.start(startOpts));
      const again = codexOver(
        { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("continued", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
        options,
      );
      await collect(again.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt", environmentVariables: RUN_VARIABLES("us-east-2") }));

      vi.stubEnv("CHANNEL", "production");
      const withholding = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } }, options);
      await collect(
        withholding.provider.start({
          ...startOpts,
          environmentVariables: { REGION: "eu-west-1", GIVEN: "from-the-step" },
          withheldEnvironmentVariables: ["CHANNEL", "GIVEN"],
        }),
      );
      const withheldEnv = withholding.fake.launches[0]?.options.env as Record<string, string | undefined> | undefined;

      const envs = fake.launches.map((launch) => launch.options.env as Record<string, string | undefined> | undefined);
      return {
        regions: envs.map((env) => env?.["REGION"] ?? null),
        resumedSees: (again.fake.launches[0]?.options.env as Record<string, string> | undefined)?.["REGION"],
        protoNamedArrives: envs[0] !== undefined && Object.getOwnPropertyDescriptor(envs[0], "__proto__")?.value === "a-variable-called-proto",
        overWhatItInherits: envs[0]?.["TIER"] === "from-a-variable",
        eoKeepsItsOwn: keepsItsOwn(envs[0], envs[0]?.["CODEX_HOME"] === "/tmp/codex-homes/agent"),
        withheld: {
          inheritedGone: withheldEnv !== undefined && !("CHANNEL" in withheldEnv),
          givenGone: withheldEnv !== undefined && !("GIVEN" in withheldEnv),
          restInherited: withheldEnv?.["TIER"] === "inherited" && withheldEnv["REGION"] === "eu-west-1",
        },
      };
    } finally {
      vi.unstubAllEnvs();
    }
  },

  "the PATH an agent is spawned with": async () =>
    // The app-server's spawn environment, on the ordinary turn: no home,
    // no server, no variable — the case that once handed no environment
    // at all, which inherits EO's own when there still is none.
    spawnPathObserved(async () => {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } });
      await collect(provider.start(startOpts));
      const env = fake.launches[0]?.options.env as Record<string, string | undefined> | undefined;
      return env === undefined ? process.env["PATH"] : env["PATH"];
    }),

  "environment variables filling server names": async () => {
    // Codex's delivery (EO-377, EO-488): the server is configured inline,
    // `env_vars` names what the CLI forwards from its own environment, and
    // `serverSecret` — EO's own reader — fills that environment, handed
    // the turn's variables as each client is built.
    vi.stubEnv("LOCKED", "from-the-shell");
    const layers = declaredNameLayers();
    try {
      const { fake, provider } = codexOver(
        { after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } },
        { attachedServers: [layers.server], serverSecret: codexServerSecretReader(layers.serverSecrets, layers.organisation) },
      );
      await collect(provider.start({ ...startOpts, environmentVariables: layers.runOn("step-on") }));
      await collect(provider.start({ ...startOpts, environmentVariables: layers.runOn("step-other") }));

      const [first, second] = fake.launches;
      const reads = JSON.parse(first?.args.find((argument) => argument.startsWith("mcp_servers.cloud.env_vars="))?.slice("mcp_servers.cloud.env_vars=".length) ?? "[]") as string[];
      const env = (launch: typeof first) => launch?.options.env as Record<string, string | undefined> | undefined;
      return { serverReads: reads, onTheStep: layers.found(env(first), reads), onAnotherStep: layers.found(env(second), reads) };
    } finally {
      layers.handle.close();
      vi.unstubAllEnvs();
    }
  },

  "reading a held template update": async () => {
    // Codex's spelling: one completed `mcpToolCall` item under the
    // `eo_admin` server, which the adapter names `eo_admin/<tool>`.
    const call = note.item({
      type: "mcpToolCall",
      id: "call-1",
      server: ADMIN_MCP_SERVER_NAME,
      tool: "pipeline_update_conflict",
      status: "completed",
      arguments: UPDATE_CONFLICT_ARGS,
      result: { content: [{ type: "text", text: UPDATE_CONFLICT_ANSWER }], structuredContent: null },
      error: null,
      durationMs: 1,
    });
    const started = codexOver({ after: { "turn/start": [note.turnStarted(), call, note.agentMessage("done"), note.turnCompleted()] } });
    return updateConflictCalls(await collect(started.provider.start(startOpts)));
  },

  "answering EO's messages": async () =>
    messageToolsReached(async ({ admin }) => {
      // Codex's delivery: `mcp_servers.eo_admin.url` and its
      // `bearer_token_env_var` on the app-server's command line, the
      // bearer in its environment. The fake app-server reads both off its
      // own launch and calls the host with them mid-turn, as the real CLI
      // would, reporting each call as the `mcpToolCall` item it makes.
      const { provider } = codexOver(
        {
          after: {
            "turn/start": [
              note.turnStarted(),
              { callMcp: { server: ADMIN_MCP_SERVER_NAME, tool: "message_answer", arguments: MESSAGE_ANSWER_ARGS, id: "call-1" } },
              { callMcp: { server: ADMIN_MCP_SERVER_NAME, tool: "message_dismiss", arguments: MESSAGE_DISMISS_ARGS, id: "call-2" } },
              note.agentMessage("done"),
              note.turnCompleted(),
            ],
          },
        },
        { admin },
      );
      return collect(provider.start(startOpts));
    }),

  "memory_note": async () => {
    // Codex's delivery: the grant and the scopes are `mcp_servers.eo.env.<NAME>`
    // overrides on the app-server's command line, read back off the
    // launch; a call and its answer arrive together as one completed
    // `mcpToolCall` item under the `eo` server.
    const granted = { serverPath: "/app/eoServer.mjs", enableMemoryNote: true };
    const eoEnvironment = (args: readonly string[] | undefined): Record<string, string> =>
      Object.fromEntries(
        (args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    const noteCall = (id: string, args: unknown, text: string) =>
      note.item({ type: "mcpToolCall", id, server: "eo", tool: MEMORY_NOTE_TOOL_NAME, status: "completed", arguments: args, result: { content: [{ type: "text", text }], structuredContent: null }, error: null, durationMs: 1 });
    const turn = [note.turnStarted(), noteCall("call-1", NOTE_ARGS, NOTE_ACCEPTED), noteCall("call-2", { scope: "workspace-v", text: "Elsewhere." }, NOTE_REFUSED), note.agentMessage("done"), note.turnCompleted()];

    const started = codexOver({ after: { "turn/start": turn } }, { eoMcp: granted });
    const events = await collect(started.provider.start({ ...startOpts, context: MEMORY_WRITING_CONTEXT, memoryScopes: [...MEMORY_SCOPES] }));
    const resumed = codexOver(
      { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("done", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
      { eoMcp: granted },
    );
    await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt", memoryScopes: [...MEMORY_SCOPES] }));
    const ungranted = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } }, { eoMcp: { serverPath: "/app/eoServer.mjs" } });
    await collect(ungranted.provider.start({ ...startOpts, memoryScopes: [...MEMORY_SCOPES] }));

    const said = (started.fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? null;
    return {
      blockSent: said?.includes(MEMORY_WRITING) === true,
      blockNamesTheTool: said?.includes(`\`${eoToolName(MEMORY_NOTE_TOOL_NAME)}\``) === true,
      blockExplainsReplaces: explainsReplaces(said),
      listedWhenGranted: memoryNoteOffered(eoEnvironment(started.fake.launches[0]?.args)),
      listedOnResume: memoryNoteOffered(eoEnvironment(resumed.fake.launches[0]?.args)),
      listedWithoutTheGrant: memoryNoteOffered(eoEnvironment(ungranted.fake.launches[0]?.args)),
      takesReplaces: memoryNoteTakesReplaces(eoEnvironment(started.fake.launches[0]?.args)),
      ...(memoryNoteCalls(events) as object),
    };
  },

  "memory used in an answer": async () => {
    // OpenAI's strict schema requires every key, so an answer with nothing
    // to say about memory writes null, and the adapter takes it back out
    // (EO-376) — inside review's nested union too.
    const sentWith: Record<string, number> = {};
    for (const [action, outputSchema] of Object.entries(MEMORY_USED_SCHEMAS)) {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("{}"), note.turnCompleted()] } });
      await collect(provider.start({ ...startOpts, outputSchema }));
      sentWith[action] = memoryUsedDeclared(fake.paramsOf("turn/start")?.["outputSchema"]);
    }
    const answered = async (outputSchema: Record<string, unknown>, outcome: Record<string, unknown>) =>
      outcomeOf(await codexTurn([note.turnStarted(), note.agentMessage(JSON.stringify({ outcome })), note.turnCompleted()], { outputSchema }));
    return {
      sentWith,
      implement: await answered(MEMORY_USED_SCHEMAS.implement, { ...IMPLEMENT_ANSWER, memoryUsed: ["m-1"] }),
      review: await answered(MEMORY_USED_SCHEMAS.review, { ...REVIEW_ANSWER, memoryUsed: ["m-1", "m-2"] }),
      leftOut: await answered(MEMORY_USED_SCHEMAS.implement, { ...IMPLEMENT_ANSWER, memoryUsed: null }),
      // Review's verdicts are a union inside the outcome's, and its nulls
      // are taken out all the same.
      reviewLeftOut: await answered(MEMORY_USED_SCHEMAS.review, { ...REVIEW_ANSWER, pull_request_body: null, memoryUsed: null }),
    };
  },

  "pull request comment plans": async () => {
    // Strict: every optional key is written, as null where the agent has
    // nothing to say, and taken back out — but a plan's `change` is
    // nullable and required, so its null is the agent's answer and stays.
    const sent: Record<string, boolean> = {};
    for (const [name, outputSchema] of Object.entries(COMMENT_PLAN_SCHEMAS)) {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("{}"), note.turnCompleted()] } });
      await collect(provider.start({ ...startOpts, outputSchema }));
      sent[name] = commentPlanDeclared(name, fake.paramsOf("turn/start")?.["outputSchema"]);
    }
    const answered = async (outputSchema: Record<string, unknown>, outcome: Record<string, unknown>) =>
      outcomeOf(await codexTurn([note.turnStarted(), note.agentMessage(JSON.stringify({ outcome })), note.turnCompleted()], { outputSchema }));
    return {
      sent,
      plan: await answered(COMMENT_PLAN_SCHEMAS.plan, { ...PLAN_ANSWER, memoryUsed: null }),
      planRejected: await answered(COMMENT_PLAN_SCHEMAS.planReview, { ...PLAN_REJECTED, memoryUsed: null }),
      planApproved: await answered(COMMENT_PLAN_SCHEMAS.planReview, { ...PLAN_APPROVED, memoryUsed: null }),
      replies: await answered(COMMENT_PLAN_SCHEMAS.implement, { ...IMPLEMENT_WITH_REPLIES, memoryUsed: null }),
    };
  },

  "agent writes through EO": async () => {
    // Codex's delivery: the bridge's address is one more
    // `mcp_servers.eo.env.<NAME>` override on the app-server's command
    // line (EO-543), read back off the launch. A call and its answer
    // arrive together as one completed `mcpToolCall` item — its result
    // as the tool's text, or as its structuredContent alone.
    const eoMcp = { serverPath: "/app/eoServer.mjs", enableCommentTool: true, enableMemoryNote: true };
    const eoEnvironment = (args: readonly string[] | undefined): Record<string, string> =>
      Object.fromEntries(
        (args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    const launch = async (turn: Record<string, unknown>) => {
      const started = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } }, { eoMcp });
      await collect(started.provider.start({ ...startOpts, ...turn } as never));
      return eoEnvironment(started.fake.launches[0]?.args);
    };
    const report = async (calls: { id: string; tool: string; args: unknown; result: EoToolResult }[], mode: "text" | "structured") => {
      const turn = [
        note.turnStarted(),
        ...calls.map((call) =>
          note.item({
            type: "mcpToolCall",
            id: call.id,
            server: "eo",
            tool: call.tool,
            status: "completed",
            arguments: call.args,
            result: mode === "text" ? { content: call.result.content, structuredContent: null } : { content: [], structuredContent: call.result.structuredContent ?? null },
            error: null,
            durationMs: 1,
          }),
        ),
        note.agentMessage("done"),
        note.turnCompleted(),
      ];
      return collect(codexOver({ after: { "turn/start": turn } }, { eoMcp }).provider.start(startOpts));
    };
    return { text: await agentWritesIn("text", launch, report), structured: await agentWritesIn("structured", launch, report) };
  },

  "repository_checkout": async () => {
    // Codex's delivery: the bridge's address is one more
    // `mcp_servers.eo.env.<NAME>` override on the app-server's command
    // line (EO-543), read back off the launch. A call and its answer
    // arrive together as one completed `mcpToolCall` item under `eo`.
    const eoMcp = { serverPath: "/app/eoServer.mjs" };
    const eoEnvironment = (args: readonly string[] | undefined): Record<string, string> =>
      Object.fromEntries(
        (args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    const said = (fake: ReturnType<typeof codexOver>["fake"]) => (fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? null;
    return repositoryCheckoutIn(
      async (turn) => {
        const started = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } }, { eoMcp });
        await collect(started.provider.start({ ...startOpts, ...turn } as never));
        return { env: eoEnvironment(started.fake.launches[0]?.args), said: said(started.fake) };
      },
      async (turn) => {
        const resumed = codexOver(
          { after: { "turn/start": [note.turnStarted("turn-1", "thr-persisted"), note.agentMessage("done", "m", "turn-1", "thr-persisted"), note.turnCompleted("completed", null, "turn-1", "thr-persisted")] } },
          { eoMcp },
        );
        await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt", ...turn } as never));
        return eoEnvironment(resumed.fake.launches[0]?.args);
      },
      async (calls) => {
        const turn = [
          note.turnStarted(),
          ...calls.map((call) =>
            note.item({ type: "mcpToolCall", id: call.id, server: "eo", tool: call.tool, status: "completed", arguments: call.args, result: { content: call.result.content, structuredContent: null }, error: null, durationMs: 1 }),
          ),
          note.agentMessage("done"),
          note.turnCompleted(),
        ];
        return collect(codexOver({ after: { "turn/start": turn } }, { eoMcp }).provider.start(startOpts));
      },
    );
  },

  "reading the item's own files": async () => {
    // Codex's delivery: the database is one more `mcp_servers.eo.env.<NAME>`
    // override on the app-server's command line, read back off the
    // launch. A call and its answer arrive together as one completed
    // `mcpToolCall` item under `eo`, carrying the service's content.
    const eoEnvironment = (args: readonly string[] | undefined): Record<string, string> =>
      Object.fromEntries(
        (args ?? [])
          .filter((argument) => argument.startsWith("mcp_servers.eo.env."))
          .map((argument) => argument.slice("mcp_servers.eo.env.".length))
          .map((pair) => [pair.slice(0, pair.indexOf("=")), JSON.parse(pair.slice(pair.indexOf("=") + 1)) as string]),
      );
    const said = (fake: ReturnType<typeof codexOver>["fake"]) => (fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? null;
    return itemFilesIn(
      async (turn, dbPath) => {
        const started = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } }, { eoMcp: { serverPath: "/app/eoServer.mjs", dbPath } });
        await collect(started.provider.start({ ...startOpts, ...turn } as never));
        return { env: eoEnvironment(started.fake.launches[0]?.args), said: said(started.fake) };
      },
      async (calls) => {
        const turn = [
          note.turnStarted(),
          ...calls.map((call) =>
            note.item({ type: "mcpToolCall", id: call.id, server: "eo", tool: call.tool, status: "completed", arguments: call.args, result: { content: call.result.content, structuredContent: null }, error: null, durationMs: 1 }),
          ),
          note.agentMessage("done"),
          note.turnCompleted(),
        ];
        return collect(codexOver({ after: { "turn/start": turn } }, { eoMcp: { serverPath: "/app/eoServer.mjs" } }).provider.start(startOpts));
      },
    );
  },

  "scoped skills": async () => {
    // Codex's delivery (EO-207): the adapter holds every attached skill
    // and narrows them by the turn's `skillScope`, writing the folders
    // into `<cwd>/.agent/skills` and naming each in the turn's prompt.
    // A resumed turn writes the files again — another agent's delivery
    // may have swept them — and that restoration is what is compared.
    const cwd = scratchDirectory();
    const turn = [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()];
    const started = codexOver({ after: { "turn/start": turn } }, { attachedSkills: SCOPED_SKILLS });
    await collect(started.provider.start({ ...startOpts, cwd, skillScope: SCOPED_RUN }));
    const said = (started.fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.[0]?.text ?? "";
    // The list in the prompt is both what Codex offers and what it names.
    const offered = [...said.matchAll(/^- `([a-z0-9-]+)` — /gm)].map((match) => match[1] ?? "").sort();
    const written = skillFolders(join(cwd, ".agent", "skills"));

    rmSync(join(cwd, ".agent"), { recursive: true, force: true });
    const resumed = codexOver({ after: { "turn/start": turn } }, { attachedSkills: SCOPED_SKILLS });
    await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd, skillScope: SCOPED_RUN }));
    return { offered, named: offered, written, resumed: skillFolders(join(cwd, ".agent", "skills")) };
  },

  "skill load detection": async () => {
    // Given: the skills the turn delivered. Loaded: a `skill_read` call to
    // EO's `eo` server, as one completed `mcpToolCall` item EO answered
    // (EO-721). A refusal — EO's error, which Codex reports as a failed
    // call — another server's tool of the same name, and a shell command
    // reading a SKILL.md or naming a skill's path are no load.
    const cwd = scratchDirectory();
    const read = (id: string, slug: string, status: "completed" | "failed" = "completed", server = "eo") =>
      note.item({ type: "mcpToolCall", id, server, tool: SKILL_READ_TOOL_NAME, status, arguments: { slug }, result: { content: [{ type: "text", text: "Read the diff." }], structuredContent: null }, error: null, durationMs: 1 });
    const command = (id: string, text: string, output: string) =>
      note.item({ type: "commandExecution", id, command: `/bin/bash -lc ${JSON.stringify(text)}`, cwd, processId: null, source: "agent", commandActions: [{ type: "unknown", command: text }], aggregatedOutput: output, exitCode: 0, status: "completed", durationMs: 1 });
    const turn = [
      note.turnStarted(),
      read("call-1", "house-style"),
      command("cmd-1", "cat README.md", "# A repository\n"),
      command("cmd-2", "cat .agent/skills/e2e-for-p/SKILL.md", '---\nname: "e2e-for-p"\n---\n\nHow to e2e-for-p.'),
      read("call-2", "house-style"),
      read("call-3", "ponytail", "failed"),
      read("call-4", "build-in-w", "failed"),
      read("call-5", "e2e-for-p", "completed", "github"),
      read("call-6", "e2e-for-p"),
      read("call-7", "e2e-for-p"),
      note.agentMessage("ok"),
      note.turnCompleted(),
    ];
    const started = codexOver({ after: { "turn/start": turn } }, { attachedSkills: SCOPED_SKILLS });
    const startedEvents = await collect(started.provider.start({ ...startOpts, cwd, skillScope: SCOPED_RUN }));
    const plain = [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()];
    const resumed = codexOver({ after: { "turn/start": plain } }, { attachedSkills: SCOPED_SKILLS });
    const resumedEvents = await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd, skillScope: SCOPED_RUN }));
    // A turn given none has no `skill_read` to call; a read of a skill of
    // the person's own setup is a shell command, and no load of EO's.
    const bare = codexOver({ after: { "turn/start": [note.turnStarted(), command("cmd-1", "cat .agent/skills/ponytail/SKILL.md", "# ponytail\n"), note.agentMessage("ok"), note.turnCompleted()] } });
    const bareEvents = await collect(bare.provider.start({ ...startOpts, cwd: scratchDirectory() }));
    return { started: skillUsageOf(startedEvents), resumed: skillUsageOf(resumedEvents), withoutSkills: skillUsageOf(bareEvents) };
  },

  "an edited, an added and a removed skill on a resumed thread": async () => {
    // Codex's delivery: the provider holds the agent's skills, and is
    // built again when they change (`agentSurfaceKey`); a resumed turn
    // writes the supporting files into `<cwd>/.agent/skills` again and
    // says which skills it delivered. `skill_read` is answered by EO, from
    // the skill as it stands and only for a skill the turn delivered
    // (`readSkillForAgent`), so the body is `skillReadAnswer`'s of the
    // skill the turn says it was given.
    const cwd = scratchDirectory();
    const turn = [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()];
    const started = codexOver({ after: { "turn/start": turn } }, { attachedSkills: SKILLS_BEFORE });
    const opened = await collect(started.provider.start({ ...startOpts, cwd, skillScope: SCOPED_RUN }));
    const resumed = codexOver({ after: { "turn/start": turn } }, { attachedSkills: SKILLS_AFTER });
    const events = await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd, skillScope: SCOPED_RUN, skillsBefore: skillsBeforeOf(opened) }));
    const said = (resumed.fake.paramsOf("turn/start")?.["input"] as { text: string }[] | undefined)?.map((part) => part.text).join("") ?? "";
    const skills = join(cwd, ".agent", "skills");
    const served = (slug: string) => (offeredIn(events).includes(slug) ? SKILLS_AFTER.find((skill) => skill.slug === slug) : undefined);
    const edited = served("house-style");
    // Codex follows every resumed message with its Skills section
    // (EO-721); the change is said after it, at the very end.
    return {
      told: said.startsWith("carry on\n\n## Skills") && said.endsWith(`\n\n${LISTED_CHANGES}`),
      recorded: changesIn(events),
      offered: offeredIn(events),
      edited: { body: edited !== undefined && skillReadAnswer(edited).text.includes("Read the diff twice."), notes: readFileSync(join(skills, "house-style", "notes.md"), "utf8") },
      removed: { offered: offeredIn(events).includes("e2e-for-p"), onDisk: existsSync(join(skills, "e2e-for-p")) },
    };
  },

  "command-line tools in the opening prompt": async () => {
    // Read off the turn's input, and compared whole: the launch's
    // arguments (where a sandbox or an approval setting would be passed
    // as `-c`), the thread's options and the turn's own besides its input.
    const turn = async (cliTools?: typeof FOUND_CLI_TOOLS) => {
      const { fake, provider } = codexOver({ after: { "turn/start": [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()] } });
      await collect(provider.start({ ...startOpts, ...(cliTools ? { cliTools } : {}) }));
      const { input, ...turnParams } = fake.paramsOf("turn/start") ?? {};
      return {
        said: (input as { text: string }[] | undefined)?.[0]?.text ?? "",
        handed: JSON.stringify({ args: fake.launches[0]?.args, thread: fake.paramsOf("thread/start"), turn: turnParams }),
      };
    };
    const given = await turn(FOUND_CLI_TOOLS);
    const bare = await turn();
    const none = await turn([]);
    return {
      section: cliToolsSectionOf(given.said),
      followsTheContext: given.said.startsWith(`${startOpts.context}\n\n## Command-line tools`),
      headingWithoutTools: bare.said.includes("Command-line tools") || none.said.includes("Command-line tools"),
      nothingElseChanged: given.handed === bare.handed && none.handed === bare.handed,
    };
  },

  "a side call returns structured output": async () => {
    // Read off the launch, the thread it opens and the model catalogue it
    // is handed, from a provider handed everything an agent could be:
    // EO's server, an attached one, the person's own setup. What those
    // switches leave the model is measured in `codexSideCall.live.test.ts`.
    const caches = scratchDirectory();
    writeFileSync(join(caches, "models_cache.json"), JSON.stringify({ models: [{ slug: "the-small-one", tool_mode: "code_mode_only", multi_agent_version: "v2", apply_patch_tool_type: "freeform" }] }));
    const options: Parameters<typeof createCodexProvider>[0] = {
      executablePath: STUB_EXECUTABLE,
      codexHome: () => "/tmp/codex-homes/side-calls",
      eoMcp: { serverPath: "/opt/eo/eoServer.mjs" },
      attachedServers: [catalogueServer("github")],
      config: { inheritAmbientConfig: true },
      sideCallModelCaches: () => [join(caches, "models_cache.json")],
    };
    const fake = fakeAppServer({ after: { "turn/start": [note.turnStarted(), note.agentMessage('{"picked":["e1"]}'), note.turnCompleted()] } });
    let catalog: { models?: Record<string, unknown>[] } = {};
    const provider = codexSideCallOver(options, fake, (catalogPath) => {
      catalog = JSON.parse(readFileSync(catalogPath, "utf8")) as typeof catalog;
    });
    const events = await collect(provider.sideCall!(sideCallOpts));
    const args = fake.launches[0]?.args ?? [];
    const opened = fake.paramsOf("thread/start") ?? {};
    const entry = catalog.models?.[0] ?? {};
    return {
      outcome: outcomeOf(events),
      // Codex has no `tools: []`: its shell is a feature, its code mode,
      // sub-agents and patch tool come from the model's catalogue entry,
      // and its skills from a table of their own. All of them off.
      toolsOff:
        ["features.shell_tool=false", "features.unified_exec=false", "features.multi_agent=false", "skills.include_instructions=false", "skills.bundled.enabled=false", 'web_search="disabled"'].every((override) => args.includes(override)) &&
        !("tool_mode" in entry) && !("multi_agent_version" in entry) && !("apply_patch_tool_type" in entry) &&
        opened["sandbox"] === "read-only",
      noServers: !args.some((argument) => argument.startsWith("mcp_servers")),
      keepsNoThread: opened["ephemeral"] === true && fake.paramsOf("thread/resume") === undefined,
      inTheDirectoryGiven: opened["cwd"] === sideCallOpts.cwd,
      lockedDown: fake.launches[0]?.options.env?.["CODEX_HOME"] === "/tmp/codex-homes/side-calls" && args.includes("features.memories=false"),
    };
  },

  "a side call on a chosen model and reasoning effort": async () => {
    // Codex's reasoning effort, `effort` on `turn/start`, and the model on
    // `thread/start` and in the one-model catalogue, from a provider whose
    // agent configuration names an effort of its own.
    const caches = scratchDirectory();
    writeFileSync(join(caches, "models_cache.json"), JSON.stringify({ models: [{ slug: "the-small-one" }, { slug: "the-big-one" }] }));
    const options: Parameters<typeof createCodexProvider>[0] = {
      executablePath: STUB_EXECUTABLE,
      codexHome: () => "/tmp/codex-homes/side-calls",
      config: { reasoningEffort: "low" },
      sideCallModelCaches: () => [join(caches, "models_cache.json")],
    };
    const ask = async (opts: typeof sideCallOpts & { reasoningEffort?: string }) => {
      const fake = fakeAppServer({ after: { "turn/start": [note.turnStarted(), note.agentMessage('{"picked":["e1"]}'), note.turnCompleted()] } });
      let catalog: { models?: { slug?: unknown }[] } = {};
      const provider = codexSideCallOver(options, fake, (catalogPath) => {
        catalog = JSON.parse(readFileSync(catalogPath, "utf8")) as typeof catalog;
      });
      const events = await collect(provider.sideCall!(opts));
      return { events, fake, catalog };
    };
    const chosen = await ask({ ...sideCallOpts, model: "the-big-one", reasoningEffort: "high" });
    const without = await ask(sideCallOpts);
    const opened = chosen.fake.paramsOf("thread/start") ?? {};
    return {
      outcome: outcomeOf(chosen.events),
      model: opened["model"] === chosen.catalog.models?.[0]?.slug ? opened["model"] : `${String(opened["model"])} / catalogue ${String(chosen.catalog.models?.[0]?.slug)}`,
      reasoningEffort: (chosen.fake.paramsOf("turn/start") ?? {})["effort"],
      withoutEffort: (without.fake.paramsOf("turn/start") ?? {})["effort"] ?? null,
    };
  },

  "a side call streams its answer's words": async () => {
    // The app-server sends a message's deltas whether or not anyone
    // reads them; a side call passes them on, as a watched turn does.
    const caches = scratchDirectory();
    writeFileSync(join(caches, "models_cache.json"), JSON.stringify({ models: [{ slug: "the-small-one" }] }));
    const options: Parameters<typeof createCodexProvider>[0] = {
      executablePath: STUB_EXECUTABLE,
      codexHome: () => "/tmp/codex-homes/side-calls",
      sideCallModelCaches: () => [join(caches, "models_cache.json")],
    };
    const fake = fakeAppServer({
      after: { "turn/start": [note.turnStarted(), note.agentMessageDelta('{"picked":'), note.agentMessageDelta('["e1"]}'), note.agentMessage('{"picked":["e1"]}'), note.turnCompleted()] },
    });
    const provider = codexSideCallOver(options, fake);
    const events = await collect(provider.sideCall!(sideCallOpts));
    return { deltas: streamed(events).deltas, outcome: outcomeOf(events) };
  },

  "a side call wound down reports what it spent": async () => {
    // Interrupted with `turn/interrupt`, as a budget stop is; the turn then
    // ends, and its last usage reading is what it spent.
    const caches = scratchDirectory();
    writeFileSync(join(caches, "models_cache.json"), JSON.stringify({ models: [{ slug: "the-small-one" }] }));
    const options: Parameters<typeof createCodexProvider>[0] = {
      executablePath: STUB_EXECUTABLE,
      codexHome: () => "/tmp/codex-homes/side-calls",
      sideCallModelCaches: () => [join(caches, "models_cache.json")],
    };
    const fake = fakeAppServer({
      after: {
        "turn/start": [note.turnStarted(), note.agentMessageDelta('{"picked":["e1",')],
        "turn/interrupt": [note.tokenUsage({ input: 3_000, output: 2_100 }), note.turnCompleted("interrupted")],
      },
    });
    const provider = codexSideCallOver(options, fake);
    return windingDown(provider, () => fake.sent.some((message) => message.method === "turn/interrupt"));
  },

  "a turn EO stops reading is ended": async () => {
    // The app-server is a real child here, told to ignore EOF and SIGTERM
    // both, so only SIGKILL ends it. A finished Codex turn's result comes
    // after its process has been shut down (`CodexClient.runTurn`), so
    // reading past it holds that promise earlier than Claude does; the
    // turn abandoned mid-way — `turn/completed` never sent — is the
    // correction case, and the one whose ending was not waited for.
    const finished = codexOver({ ignoreEof: true, ignoreSigterm: true, after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } });
    const outcome = await readUntil(finished.provider.start(startOpts), (event) => event.type === "result");
    const abandoned = codexOver({ ignoreEof: true, ignoreSigterm: true, after: { "turn/start": [note.turnStarted(), note.agentMessage("Working on it.")] } });
    await readUntil(abandoned.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt" }), (event) => event.type === "output");
    // As on Claude: the signals taken away, so the app-server cannot be
    // ended — and EOF ignored, or closing stdin would end it.
    const stuck = codexOver({ ignoreEof: true, after: { "turn/start": [note.turnStarted(), note.agentMessage("Working on it.")] } });
    const spawn = stuck.fake.spawn;
    stuck.fake.spawn = (command, args, spawnOptions) => {
      const child = spawn(command, args, spawnOptions);
      child.kill = () => true;
      return child;
    };
    // The same stand-in for the provider host, told no signal reaches it (`codex-rust`).
    Object.assign(stuck.fake.spawn, { standIn: { ...(spawn as { standIn?: object }).standIn, unkillable: true } });
    const aSurvivorIsReported = await survivorReported(stuck.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt" }), () => stuck.fake.launches.map((launch) => launch.pid));
    return { outcome, goneOnceReadPastItsResult: gone(finished.fake.launches[0]?.pid), goneOnceAbandonedMidTurn: gone(abandoned.fake.launches[0]?.pid), aSurvivorIsReported };
  },

  "a turn's whole process tree is ended": async () => {
    // The app-server is a real child that starts the two descendants a
    // pid-kill misses, as a real one starts shells and MCP servers. The
    // finished turn's app-server exits on EOF of its own accord — the
    // orderly shutdown — and leaves them to pid 1: whether Codex would
    // take them down with it is the CLI's business, and EO does not rely
    // on it.
    const finishedFile = pidFile();
    const finished = codexOver({ descendants: finishedFile, after: { "turn/start": [note.turnStarted(), note.agentMessage("done"), note.turnCompleted()] } });
    const outcome = await readUntil(finished.provider.start(startOpts), (event) => event.type === "result");
    const cancelledFile = pidFile();
    const cancelled = codexOver({ descendants: cancelledFile, after: { "turn/start": [note.turnStarted(), note.agentMessage("Working on it.")] } });
    const controller = new AbortController();
    await cancelAfterOutput(cancelled.provider.start({ ...startOpts, signal: controller.signal }), controller);
    return {
      outcome,
      goneOnceReadPastItsResult: await treeGone(finished.fake.launches.map((launch) => launch.pid), finishedFile),
      goneOnceCancelled: await treeGone(cancelled.fake.launches.map((launch) => launch.pid), cancelledFile),
    };
  },
};

// ───────────────────────────── the suite ──────────────────────────

/** Claude's proofs, driving the Rust adapter; and its own where a stand-in spawns the CLI. */
const CLAUDE_RUST: Record<CapabilityName, Proof> = Object.fromEntries(
  Object.entries(CLAUDE).map(([name, proof]) => [
    name,
    async () => {
      createClaudeProvider = createRustClaudeProvider;
      try {
        return await (RUST_CLAUDE_OWN[name as CapabilityName] ?? proof)();
      } finally {
        createClaudeProvider = createTypeScriptClaudeProvider;
      }
    },
  ]),
) as Record<CapabilityName, Proof>;

/**
 * Codex's proofs, with the adapter in the provider host (`rustCodexProvider`): the stand-in for
 * the app-server is run by the host, which reports what it launched and was sent.
 */
const CODEX_RUST: Record<CapabilityName, Proof> = Object.fromEntries(
  Object.entries(CODEX).map(([name, proof]) => [
    name,
    async () => {
      codexInHost = true;
      try {
        return await (RUST_CODEX_OWN[name as CapabilityName] ?? proof)();
      } finally {
        codexInHost = false;
      }
    },
  ]),
) as Record<CapabilityName, Proof>;

const PROOFS: Record<ProvingBackend, Partial<Record<CapabilityName, Proof>>> = { claude: CLAUDE, codex: CODEX, "claude-rust": CLAUDE_RUST, "codex-rust": CODEX_RUST };
const BACKENDS = Object.keys(PROOFS) as ProvingBackend[];

/**
 * Holds one backend to one capability.
 *
 * Looked up by name at run time, in a table read as though any entry
 * might be missing — because the day somebody adds a capability, one is.
 */
async function hold(capability: { name: string; same: unknown }, backend: string, proofs: Partial<Record<string, Partial<Record<string, Proof>>>>): Promise<void> {
  const proof = proofs[backend]?.[capability.name];
  if (!proof) {
    throw new Error(
      `The ${backend} adapter has no proof of "${capability.name}". Every capability on the shared list must be shown on both backends ` +
        `(invariant 12): add one to providerParity.test.ts, or take the capability away from both.`,
    );
  }
  expect(await proof(), `${backend}: ${capability.name}`).toEqual(capability.same);
}

/**
 * Capabilities whose proof starts a backend once for each of many turns,
 * and the time they get on Windows instead of the suite's 60s.
 *
 * Every Codex proof starts a real child process and ends its tree, and on
 * Windows the ending reads the process table through a PowerShell start
 * (`processTree.ts`) — a single proof takes 4–15s on a hosted runner while
 * the other slices are busy. "answer schemas sendable" starts one for each
 * of the registry's eleven answer actions and one more for the maps, so it
 * sat at the 60s limit and failed whenever the runner was slow. A timeout
 * there says nothing about the code, only about the hardware; twelve of
 * the slowest single proof seen is the budget.
 *
 * "assistant cards" is the same shape: one turn for each kind of card in
 * `ASSIST_ANSWERS_WITH_CARDS`, ten since EO-523, and it timed out at 60s
 * on a busy Windows slice the same way. Its budget is the same rule —
 * the slowest single proof seen, once per card.
 */
const SLOWEST_WINDOWS_PROOF_MS = 15_000;
const WINDOWS_TIMEOUT_MS: Partial<Record<string, number>> = {
  "answer schemas sendable": 12 * SLOWEST_WINDOWS_PROOF_MS,
  "assistant cards": ASSIST_ANSWERS_WITH_CARDS.codex.length * SLOWEST_WINDOWS_PROOF_MS,
};

/** The story a backend is waiting on for a capability (`PENDING`), if it is. */
const pendingOn = (backend: ProvingBackend, name: string): string | undefined => (PENDING as Partial<Record<ProvingBackend, Partial<Record<string, string>>>>)[backend]?.[name];

describe.each(CAPABILITIES)("$name: $what", (capability) => {
  for (const backend of BACKENDS) {
    if ((backend === "claude-rust" || backend === "codex-rust") && RUST_CLAUDE_SKIPPED !== null) {
      it.skip(`holds on ${backend} (skipped: ${RUST_CLAUDE_SKIPPED})`, () => undefined);
      continue;
    }
    const story = pendingOn(backend, capability.name);
    if (story !== undefined) {
      it.fails(`is still to come on ${backend}, in ${story}`, async () => {
        await hold(capability, backend, PROOFS);
      });
      continue;
    }
    it(
      `holds on ${backend}`,
      async () => {
        await hold(capability, backend, PROOFS);
      },
      process.platform === "win32" ? WINDOWS_TIMEOUT_MS[capability.name] : undefined,
    );
  }
});

describe("the shared list", () => {
  it("is the twelve capabilities EO-380 names and the ones EO-385, EO-387, EO-392, EO-395, EO-412, EO-421, EO-444, EO-468, EO-470, EO-477, EO-478, EO-479, EO-487, EO-488, EO-490, EO-493, EO-494, EO-534, EO-543, EO-578, EO-587, EO-597, EO-633, EO-700, EO-703, EO-716, EO-717, EO-718, EO-732, EO-738 (two), EO-797, EO-807, EO-820, EO-906, EO-918, EO-926, EO-934, the streaming chat and rust/W8.md's P3b added, each once", () => {
    // Pinned so that taking one off the list is a decision somebody
    // made in this file rather than a line that went missing.
    expect(CAPABILITIES.map((capability) => capability.name)).toEqual([
      "start",
      "resume",
      "lost thread",
      "thread forking",
      "the learning review's tools",
      "the learning review's skill tools",
      "the learning review's refusals",
      "the sandbox",
      "the work fence",
      "non-fatal warning",
      "interrupt with usage on escalation",
      "steering",
      "steering with files",
      "quota reading",
      "MCP startup status",
      "search interception",
      "secrets reaching servers",
      "optional answer fields",
      "answer schemas sendable",
      "assistant cards",
      "a trial plan beside a draft",
      "reading a held template update",
      "answering EO's messages",
      "cost reported",
      "instructions outside the user turn",
      "debug capture",
      "debug capture of the learning review",
      "attaching files",
      "role-defined action schema",
      "streaming words",
      "reasoning on request",
      "warm start",
      "admin bearer per turn",
      "uploading files from the turn's directory",
      "warm start under the admin bearer",
      "warm start on a process that died",
      "work in progress",
      "a tool known to be running",
      "compaction reported",
      "a turn held to its budget",
      "a retry announced",
      "unread turn",
      "backend memory off",
      "scoped skills",
      "skill load detection",
      "an edited, an added and a removed skill on a resumed thread",
      "command-line tools in the opening prompt",
      "a side call returns structured output",
      "a side call streams its answer's words",
      "a side call wound down reports what it spent",
      "a side call on a chosen model and reasoning effort",
      "memory delivery and memory_read",
      "memory_note",
      "memory used in an answer",
      "pull request comment plans",
      "agent writes through EO",
      "repository_checkout",
      "reading the item's own files",
      "environment variables",
      "the PATH an agent is spawned with",
      "a resumed run's own usage",
      "a fork's own usage",
      "environment variables filling server names",
      "a turn EO stops reading is ended",
      "a turn's whole process tree is ended",
      "a run's processes in a scope of its own",
      "a warm process's scope handed to its run",
      "a sign-in failure reported",
      "a suggested next message",
      "the index's own nudge",
    ]);
  });

  it("is proved by every backend, the two TypeScript adapters and the two in the provider host, and by nothing that is not on it", () => {
    // Claude's Rust adapter is proved beside its TypeScript one (W6), and Codex's adapter on its
    // app-server client in the provider host (`codex-rust`).
    expect(BACKENDS).toEqual(["claude", "codex", "claude-rust", "codex-rust"]);
    const listed = CAPABILITIES.map((capability) => capability.name as string).sort();
    // A proof for a capability no longer on the list is a test that
    // stopped running without anybody deleting it.
    // A capability still to come on a backend (`PENDING`) is on the list
    // all the same, and named there instead of among its proofs.
    for (const backend of BACKENDS) expect([...Object.keys(PROOFS[backend]), ...Object.keys((PENDING as Partial<Record<ProvingBackend, object>>)[backend] ?? {})].sort(), backend).toEqual(listed);
  });
});

/** How each backend is driven to what `ABSENT` asks of it. */
const ABSENCE_PROOFS: Record<(typeof ABSENT)[number]["name"], Record<Backend, Proof>> = {
  "hooks committed to the repository": {
    claude: async () => {
      // The project setting source is where `.claude/settings.json`, and its hooks, come from.
      const loads = (call: SdkCall | undefined) => ({ loadsTheRepositorysSettings: (call?.options["settingSources"] as string[] | undefined)?.includes("project") === true });
      const { runQuery, calls } = scripted([sdk.init(), sdk.result()]);
      await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).start(startOpts));
      await collect(createClaudeProvider({ runQuery, enableCommentTool: false }).resume("sess-1", "carry on", { cwd: "/tmp/wt" }));
      return { started: loads(calls[0]), resumed: loads(calls[1]) };
    },
    codex: async () => {
      // A locked-down turn runs in the agent's own home, and nothing on
      // its command line trusts a folder (`projects.<path>.trust_level`)
      // or records a hook as reviewed (`hooks.state.<key>.trusted_hash`) —
      // the two things the live test found a committed hook needs.
      const home = "/tmp/codex-homes/agent-929";
      const seen = (launch: ReturnType<typeof codexOver>["fake"]["launches"][number] | undefined) => {
        const overrides = (launch?.args ?? []).filter((_, index, args) => args[index - 1] === "-c");
        return {
          inItsOwnHome: launch?.options.env?.["CODEX_HOME"] === home,
          foldersTrusted: overrides.filter((override) => override.startsWith("projects") || override.includes("trust_level")).length,
          hooksReviewed: overrides.filter((override) => override.includes("trusted_hash")).length,
        };
      };
      const turn = [note.turnStarted(), note.agentMessage("ok"), note.turnCompleted()];
      const started = codexOver({ after: { "turn/start": turn } }, { codexHome: () => home });
      await collect(started.provider.start(startOpts));
      const resumed = codexOver({ after: { "turn/start": turn } }, { codexHome: () => home });
      await collect(resumed.provider.resume("thr-persisted", "carry on", { cwd: "/tmp/wt" }));
      return { started: seen(started.fake.launches[0]), resumed: seen(resumed.fake.launches[0]) };
    },
  },
};

describe.each(ABSENT)("$name, on $has only: $what", (absence) => {
  it(`holds on ${absence.has}`, async () => {
    expect(await ABSENCE_PROOFS[absence.name][absence.has]()).toEqual(absence.same);
  });

  it(`is still absent from ${absence.absentOn}'s adapter`, async () => {
    expect(await ABSENCE_PROOFS[absence.name][absence.absentOn](), `${absence.absentOn} now carries "${absence.name}": take it off ABSENT and its notices away, and add it to CAPABILITIES`).toEqual(absence.lacking);
  });

  it("is named where the backend is chosen and in ARCHITECTURE.md, with the live test that measured it", () => {
    for (const { file, words } of absence.namedIn) expect(readFileSync(join(REPO_ROOT, file), "utf8"), file).toContain(words);
    expect(existsSync(join(REPO_ROOT, absence.measuredBy)), absence.measuredBy).toBe(true);
    expect(CAPABILITIES.map((capability) => capability.name as string)).not.toContain(absence.name);
  });
});

describe("the named absences", () => {
  it("are the ones EO-929 names, each once", () => {
    expect(ABSENT.map((absence) => absence.name)).toEqual(["hooks committed to the repository"]);
  });
});

describe("the suite refuses a capability only one backend can prove (proves it is not a tautology)", () => {
  const added = { name: "a capability added today", same: { works: true } };
  const works: Proof = async () => ({ works: true });

  it("fails for both backends when a capability is added to the list and nothing proves it", async () => {
    await expect(hold(added, "claude", PROOFS)).rejects.toThrow('The claude adapter has no proof of "a capability added today"');
    await expect(hold(added, "codex", PROOFS)).rejects.toThrow('The codex adapter has no proof of "a capability added today"');
  });

  it("goes on failing for the backend that was left behind", async () => {
    const onlyClaude = { claude: { [added.name]: works }, codex: {} };
    await expect(hold(added, "claude", onlyClaude)).resolves.toBeUndefined();
    await expect(hold(added, "codex", onlyClaude)).rejects.toThrow("no proof");
  });

  it("fails a backend whose proof runs and shows something else", async () => {
    const differs = { claude: { [added.name]: works }, codex: { [added.name]: async () => ({ works: false }) } };
    await expect(hold(added, "codex", differs)).rejects.toThrow();
  });

  it("passes once both show the same thing", async () => {
    const both = { claude: { [added.name]: works }, codex: { [added.name]: works } };
    await expect(Promise.all([hold(added, "claude", both), hold(added, "codex", both)])).resolves.toBeDefined();
  });
});
