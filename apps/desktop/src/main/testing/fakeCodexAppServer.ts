import { spawn, type ChildProcessWithoutNullStreams, type SpawnOptionsWithoutStdio } from "node:child_process";
import type { AppServerSpawn } from "../providers/codexAppServer.js";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { DESCENDANTS_SNIPPET } from "./escapingDescendants.js";

/**
 * A stand-in for `codex app-server --stdio`, as a real child process.
 *
 * Real rather than in-memory because the things this story has to show
 * are about a process: that it is spawned with `windowsHide`, that a
 * cancelled run ends it, and that nothing is left behind. A fake stream
 * pair could only assert that EO *called* `kill`.
 *
 * It speaks just enough of the protocol to be driven by a scenario: it
 * answers each request — with the scenario's reply for that method, or a
 * plausible default — and then sends the notifications the scenario lists
 * after it. It exits on EOF unless told to linger.
 */
export interface FakeAppServerScenario {
  /** The id `thread/start` answers with. */
  threadId?: string;
  /** The id `thread/fork` answers with: the copy's (EO-716). */
  forkId?: string;
  /**
   * Refuse a `thread/fork` in prediction mode with this message, as an
   * app-server would that cannot load the original or offers no
   * experimental API (EO-732). A plain fork is still answered.
   */
  refusePredictionFork?: string;
  /** The id `turn/start` answers with. */
  turnId?: string;
  /**
   * What `thread/sample` answers (EO-893), unless `replies` says
   * otherwise: the response's text — null for a response that tried a
   * tool call — and its token counts, after `delayMs` where given. The
   * answer names the turn the request expected as its source.
   */
  sample?: { text?: string | null; inputTokens?: number; cachedInputTokens?: number; outputTokens?: number; delayMs?: number };
  /**
   * The model `thread/start` and `thread/resume` answer with when EO
   * asked for none — the CLI's own default. The real server always names
   * one (EO-374), and names the one asked for when EO asked.
   */
  model?: string;
  /** What `config/read` answers as the effective configuration (EO-934); `{}` unless set. */
  effectiveConfig?: Record<string, unknown>;
  /** A method's reply in place of the default. */
  replies?: Record<string, { result: unknown } | { error: { code: number; message: string } }>;
  /**
   * What to send after answering a method, in order. `{ exit }` ends the
   * process there, writing `stderr` first; `{ request }` sends a
   * server→client request. The string `"$THREAD"` anywhere in a
   * notification becomes the id of the thread this process opened,
   * resumed or forked into, so one scenario serves all three. `{ wait }` pauses that many
   * milliseconds before the next entry — a notification the real server
   * sends a moment later, with a request free to arrive in between.
   * `{ fireHook }` posts that `PreToolUse` payload to the listener EO
   * named in this process's environment, as the hook command the real
   * CLI runs would (EO-379), and waits for the answer before going on.
   * The answer is appended to `hookAnswers`, where the scenario names a
   * file, one JSON line per payload: `{ status, body }` (EO-732).
   * `{ callMcp }` calls a tool on the MCP server EO configured under that
   * name, as the real CLI would (EO-918): at the `mcp_servers.<server>.url`
   * EO put on this process's command line, with the bearer from the
   * variable its `bearer_token_env_var` names in this process's
   * environment, then reports the call as a completed (or failed)
   * `mcpToolCall` item carrying what the server answered.
   */
  after?: Record<
    string,
    (
      | { method: string; params: unknown }
      | { exit: number; stderr?: string }
      | { request: string }
      | { wait: number }
      | { fireHook: Record<string, unknown> }
      | { callMcp: { server: string; tool: string; arguments: Record<string, unknown>; id?: string } }
    )[]
  >;
  /**
   * What to send after answering a method in a process that has forked a
   * thread, in place of `after`'s — so the turn on a fork can say
   * something other than the turn it was forked from (EO-808).
   */
  afterFork?: FakeAppServerScenario["after"];
  /**
   * What each `turn/start` sends, in order across every process of a scenario, in place of
   * `after["turn/start"]` — read only when the fake is stepped by the scenario harness
   * (fakeCodexAppServer.mjs). `"$TURN"` in an entry is that turn's id.
   */
  turns?: NonNullable<FakeAppServerScenario["after"]>[string][];
  /** Where each `{ fireHook }`'s answer is appended, one JSON line per payload (EO-732). */
  hookAnswers?: string;
  /** Stay alive when stdin closes, as a wedged server would. */
  ignoreEof?: boolean;
  /** Stay alive on SIGTERM too, so only SIGKILL ends it (EO-493). */
  ignoreSigterm?: boolean;
  /** Write a line to stderr at startup. */
  stderr?: string;
  /**
   * At startup, start the two descendants a pid-kill misses
   * (`escapingDescendants.ts`) and write their pids to this file — what
   * the shell and the MCP servers a real app-server starts look like to
   * whoever has to end them (EO-494).
   */
  descendants?: string;
}

/**
 * The program: a file of its own (fakeCodexAppServer.mjs), so the scenario harness can start it
 * as the agent's Codex executable as well (rust/CORE.md §3.3). Always run as `node <file>`.
 */
const PROGRAM = join(dirname(fileURLToPath(import.meta.url)), "fakeCodexAppServer.mjs");

export interface FakeAppServer {
  spawn: AppServerSpawn;
  /** Every launch: what EO asked to run, with which options. */
  launches: { command: string; args: readonly string[]; options: SpawnOptionsWithoutStdio; pid: number | undefined }[];
  /** Every JSON-RPC message EO wrote, across launches, parsed. */
  sent: { id?: unknown; method?: string; params?: unknown; result?: unknown; error?: unknown }[];
  /** The params of the first request EO made for `method`. */
  paramsOf(method: string): Record<string, unknown> | undefined;
}

export function fakeAppServer(scenario: FakeAppServerScenario = {}): FakeAppServer {
  const launches: FakeAppServer["launches"] = [];
  const sent: FakeAppServer["sent"] = [];
  // What the provider host needs to run the same stand-in on its side (rust/CORE.md W6): the
  // program and its scenario, and where to record what it launched and was sent.
  const program = scenario.descendants ? { ...scenario, descendantsSnippet: DESCENDANTS_SNIPPET } : scenario;
  const fake: FakeAppServer = {
    launches,
    sent,
    paramsOf: (method) => sent.find((message) => message.method === method)?.params as Record<string, unknown> | undefined,
    spawn: (command, args, options) => {
      // The options EO chose are kept and honoured — `env` and the rest —
      // but the program is Node running the scenario.
      const program = scenario.descendants ? { ...scenario, descendantsSnippet: DESCENDANTS_SNIPPET } : scenario;
      const child = spawn(process.execPath, [PROGRAM, JSON.stringify(program), ...args], { ...options, stdio: ["pipe", "pipe", "pipe"], windowsHide: true }) as ChildProcessWithoutNullStreams;
      launches.push({ command, args, options, pid: child.pid });
      const write = child.stdin.write.bind(child.stdin) as (chunk: unknown, ...rest: unknown[]) => boolean;
      child.stdin.write = ((chunk: unknown, ...rest: unknown[]) => {
        for (const line of String(chunk).split("\n")) if (line.trim()) sent.push(JSON.parse(line) as FakeAppServer["sent"][number]);
        return write(chunk, ...rest);
      }) as typeof child.stdin.write;
      return child;
    },
  };
  Object.assign(fake.spawn, { standIn: { program: PROGRAM, scenario: JSON.stringify(program), launches, sent } });
  return fake;
}

/**
 * Notification builders, in the app-server's own shapes (0.161.0, and
 * re-read against 0.163.0's `generate-ts` at EO-453, 0.165.0's at
 * EO-599 and 0.166.0's at EO-644, which changed none of them — 0.166.0
 * lets every item carry two optional timestamps, which a builder may
 * leave out). The one shape a
 * builder mirrors that moved is `Turn`, which gained `rootTurnId`: a
 * real 0.163.0 turn a person started names itself as its root, which is
 * what both turn builders below now say.
 */
export const note = {
  turnStarted: (turnId = "turn-1", threadId = "thr-fake") => ({ method: "turn/started", params: { threadId, turn: { id: turnId, rootTurnId: turnId, items: [], status: "inProgress", error: null } } }),
  item: (item: Record<string, unknown>, turnId = "turn-1", threadId = "thr-fake") => ({ method: "item/completed", params: { item, threadId, turnId, completedAtMs: 0 } }),
  agentMessage: (text: string, id = "msg-1", turnId = "turn-1", threadId = "thr-fake") =>
    note.item({ type: "agentMessage", id, text, phase: "final_answer", memoryCitation: null, delivery: null, questions: null }, turnId, threadId),
  /** More of an agent message, as it is generated. */
  agentMessageDelta: (delta: string, itemId = "msg-1", turnId = "turn-1", threadId = "thr-fake") => ({ method: "item/agentMessage/delta", params: { threadId, turnId, itemId, delta } }),
  /** More of a reasoning summary, as it is generated. */
  reasoningDelta: (delta: string, itemId = "rs-1", turnId = "turn-1", threadId = "thr-fake") => ({
    method: "item/reasoning/summaryTextDelta",
    params: { threadId, turnId, itemId, delta, summaryIndex: 0 },
  }),
  /** A finished reasoning item, its summary in parts. */
  reasoning: (summary: string[], id = "rs-1", turnId = "turn-1", threadId = "thr-fake") => note.item({ type: "reasoning", id, summary, content: [] }, turnId, threadId),
  /** `model/rerouted`: the turn moved to another model (EO-374). */
  rerouted: (fromModel: string, toModel: string, turnId = "turn-1", threadId = "thr-fake") => ({ method: "model/rerouted", params: { threadId, turnId, fromModel, toModel, reason: "highRiskCyberActivity" } }),
  /**
   * The thread's running total, and what the model response it follows
   * used (`last`) — the whole total unless said, as on a new thread's
   * first response. A fork's first reading carries the original's total
   * with only its own response in `last` (EO-733).
   */
  tokenUsage: (
    total: { input: number; cached?: number; output: number },
    turnId = "turn-1",
    threadId = "thr-fake",
    last: { input: number; cached?: number; output: number } = total,
  ) => {
    const breakdown = (usage: typeof total) => ({ totalTokens: usage.input + usage.output, inputTokens: usage.input, cachedInputTokens: usage.cached ?? 0, cacheWriteInputTokens: 0, outputTokens: usage.output, reasoningOutputTokens: 0 });
    return { method: "thread/tokenUsage/updated", params: { threadId, turnId, tokenUsage: { total: breakdown(total), last: breakdown(last), modelContextWindow: 258_400 } } };
  },
  turnCompleted: (status: "completed" | "failed" | "interrupted" = "completed", error: string | null = null, turnId = "turn-1", threadId = "thr-fake", codexErrorInfo: unknown = null) => ({
    method: "turn/completed",
    params: { threadId, turn: { id: turnId, rootTurnId: turnId, items: [], status, error: error === null ? null : { message: error, codexErrorInfo, additionalDetails: null }, startedAt: 0, completedAt: 0, durationMs: 0 } },
  }),
  /** `account/rateLimits/updated`, the plan's own reading: a five-hour and a seven-day window, by default. */
  rateLimits: (
    primary: { usedPercent: number; windowDurationMins?: number | null; resetsAt?: number | null } | null,
    secondary: { usedPercent: number; windowDurationMins?: number | null; resetsAt?: number | null } | null = null,
    limitId: string | null = "codex",
  ) => {
    const window = (value: typeof primary, minutes: number) =>
      value === null ? null : { usedPercent: value.usedPercent, windowDurationMins: value.windowDurationMins === undefined ? minutes : value.windowDurationMins, resetsAt: value.resetsAt ?? null };
    return {
      method: "account/rateLimits/updated",
      params: {
        rateLimits: {
          limitId,
          limitName: null,
          normalModelSlug: null,
          primary: window(primary, 300),
          secondary: window(secondary, 10_080),
          credits: null,
          individualLimit: null,
          spendControlReached: null,
          planType: "plus",
          rateLimitReachedType: null,
        },
      },
    };
  },
  /** `mcpServer/startupStatus/updated`, one server at a time, as 0.161.0 sends it and 0.163.0, 0.165.0 and 0.166.0 still do. */
  mcpStartup: (name: string, status: "starting" | "ready" | "failed" | "cancelled", error: string | null = null, threadId: string | null = "thr-fake") => ({
    method: "mcpServer/startupStatus/updated",
    params: { threadId, name, status, error, failureReason: null },
  }),
  error: (message: string, willRetry = false, turnId = "turn-1", threadId = "thr-fake") => ({
    method: "error",
    params: { error: { message, codexErrorInfo: "other", additionalDetails: null }, willRetry, threadId, turnId },
  }),
  warning: (message: string, threadId: string | null = "thr-fake") => ({ method: "warning", params: { threadId, message } }),
  configWarning: (summary: string, details: string | null = null) => ({ method: "configWarning", params: { summary, details } }),
};
