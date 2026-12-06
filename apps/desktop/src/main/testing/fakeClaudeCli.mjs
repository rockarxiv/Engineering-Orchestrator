#!/usr/bin/env node
/**
 * A stand-in for the `claude` CLI that speaks its stream-json protocol and writes down everything
 * it is given, so the TypeScript Claude Agent SDK and EO's Rust bridge (rust/eo-claude-bridge)
 * can be driven with the same options and compared on what reached the CLI and what came back
 * (claudeRustSdk.test.ts). It never calls a model.
 *
 * It answers `--version`; the `initialize`, `interrupt`, `get_usage` and any other control
 * request; and on the first user message replays one turn: init, a text delta, an assistant
 * message, a rate-limit reading and a message kind no SDK knows. When the SDK registered hooks
 * it asks the first one about a tool call and waits for the answer before it finishes the turn.
 * Later user messages (a steer) are written down and asked about nothing. It exits when its
 * stdin closes.
 *
 *   FAKE_CLAUDE_LOG      where every line goes, as JSON lines (required)
 *   FAKE_CLAUDE_EXIT     exit with this code after the first user message, before any result
 *   FAKE_CLAUDE_STDERR   written to stderr at start
 *   FAKE_CLAUDE_MODELS   JSON for the `models` of the initialize answer
 *   FAKE_CLAUDE_STEER    wait for a second user message (the steer) before the hook and the
 *                        result, so the steer and the hook's answer reach stdin in one order
 *
 * Stepped, for the scenario harness (testing/scenarioRunner.ts, rust/CORE.md §3.3), when both of
 * these are set; FAKE_CLAUDE_LOG is then not needed, since each process logs into its own
 * directory (testing/fakeStep.mjs):
 *
 *   FAKE_CLAUDE_SCRIPT   a JSON file `{ turns: [{ lines: [...] }] }`. Each user message that
 *                        arrives while no turn is running starts the next turn of the script,
 *                        shared by every process; one that arrives during a turn is a steer and
 *                        is only written down. Each line is a stream-json message emitted as is,
 *                        once the harness releases it, with "$SESSION" replaced by the session
 *                        (`--resume`'s, or this process's own, as is a fork's). Three lines are directives:
 *                        `{ "$exit": code, "stderr"? }` ends the process;
 *                        `{ "$eo": { tool, arguments, id?, server? } }` calls that tool on the `eo` MCP
 *                        server EO put in `--mcp-config` (or on the one `server` names, the
 *                        repository index's `repo`), as the real CLI would, and emits the
 *                        assistant's tool use and the tool's result (a blocking comment's once
 *                        EO has interrupted the turn, as it does on one); `{ "$ignoreSigterm": true }`
 *                        makes only SIGKILL end it from then on. An `interrupt` control
 *                        request ends the turn at once, with an `error_during_execution`
 *                        result, as the CLI does; nothing more of it is released. A turn with
 *                        `lingers: true` goes on past its stdin closing, to its last line,
 *                        and the process ends there: the CLI's suggested next message comes
 *                        after the result that closed its input (EO-807).
 *   FAKE_CLAUDE_STEP     the step directory the harness releases lines through
 *
 * `auth status` answers that it is signed in, as `claude auth status --json` does.
 */
import { spawn } from "node:child_process";
import { Buffer } from "node:buffer";
import { appendFileSync, readFileSync, readSync, writeFileSync } from "node:fs";
import process from "node:process";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";

/** A probe EO ran (`--version`, `auth status`), written down for the scenario harness when it is stepping. */
const probed = () => {
  if (process.env.FAKE_CLAUDE_STEP) appendFileSync(`${process.env.FAKE_CLAUDE_STEP}/probes.jsonl`, JSON.stringify({ cli: "claude", argv: process.argv.slice(2) }) + "\n");
};

if (process.argv.includes("--version") || process.argv.includes("-v")) {
  probed();
  process.stdout.write("2.1.332 (Claude Code)\n");
  process.exit(0);
}

if (process.argv[2] === "auth" && process.argv[3] === "status") {
  probed();
  if (signedOut()) {
    process.stdout.write(JSON.stringify({ loggedIn: false, authMethod: "none", apiProvider: "firstParty" }) + "\n");
    process.exit(1);
  }
  process.stdout.write(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty", email: "someone@example.com", subscriptionType: "max" }) + "\n");
  process.exit(0);
}

if (process.argv[2] === "auth" && process.argv[3] === "login" && process.env.FAKE_CLAUDE_STEP) {
  await login(process.env.FAKE_CLAUDE_STEP);
}

/** Whether the harness said this CLI is signed out (`cli.claude.auth`), and no sign-in has happened since. */
function signedOut() {
  try {
    return readFileSync(`${process.env.FAKE_CLAUDE_STEP}/auth-claude`, "utf8") === "signed_out";
  } catch {
    return false;
  }
}

/**
 * `claude auth login`, stepped: what 0.3.318 prints — the fallback URL, then the prompt with no
 * line after it — and then the code read from stdin, which signs it in and ends it. Logged, as
 * every stepped fake is, so the harness observes what EO ran and handed it.
 */
async function login(stepDirectory) {
  const { createStepper } = await import("./fakeStep.mjs");
  const step = createStepper(stepDirectory, "claude");
  const env = { ...process.env };
  for (const name of ["FAKE_CLAUDE_SCRIPT", "FAKE_CLAUDE_STEP"]) delete env[name];
  step.log({ argv: process.argv.slice(2), env, cwd: process.cwd() });
  const say = (text) => {
    step.log({ stdout: text });
    process.stdout.write(text);
  };
  // One write, so EO reads the URL and the prompt together and what it shows is the same each time.
  say("If the browser didn't open, visit: https://claude.ai/oauth/authorize?code=true&client_id=scenario\nPaste code here if prompted > ");
  step.idle();
  createInterface({ input: process.stdin }).on("line", (line) => {
    if (line.trim() === "") return;
    step.busy();
    step.log({ stdin: line });
    writeFileSync(`${stepDirectory}/auth-claude`, "signed_in");
    say("Login successful.\n");
    process.exit(0);
  });
  await new Promise(() => undefined);
}

if (process.env.FAKE_CLAUDE_SCRIPT && process.env.FAKE_CLAUDE_STEP) {
  await stepped(process.env.FAKE_CLAUDE_SCRIPT, process.env.FAKE_CLAUDE_STEP);
} else {
  replayOneTurn();
}

function replayOneTurn() {
const logFile = process.env.FAKE_CLAUDE_LOG;
if (!logFile) {
  process.stderr.write("FAKE_CLAUDE_LOG is not set\n");
  process.exit(2);
}
const log = (entry) => appendFileSync(logFile, JSON.stringify(entry) + "\n");

const env = { ...process.env };
for (const name of ["FAKE_CLAUDE_LOG", "FAKE_CLAUDE_EXIT", "FAKE_CLAUDE_STDERR", "FAKE_CLAUDE_MODELS", "FAKE_CLAUDE_STEER"]) delete env[name];
log({ argv: process.argv.slice(2), env, cwd: process.cwd() });
if (process.env.FAKE_CLAUDE_STDERR) process.stderr.write(process.env.FAKE_CLAUDE_STDERR);

const emit = (message) => process.stdout.write(JSON.stringify(message) + "\n");
const session = "00000000-0000-7000-8000-000000000001";
const models = process.env.FAKE_CLAUDE_MODELS
  ? JSON.parse(process.env.FAKE_CLAUDE_MODELS)
  : [{ value: "default", displayName: "Default", description: "The default model", supportsEffort: true, supportedEffortLevels: ["low", "high"] }];

let hookIds = [];
let users = 0;
let steered = () => undefined;
const steer = new Promise((resolve) => (steered = resolve));
let nextRequest = 0;
const waiting = new Map();

function ask(request) {
  const request_id = `cli_${nextRequest++}`;
  emit({ type: "control_request", request_id, request });
  return new Promise((resolve) => waiting.set(request_id, resolve));
}

async function turn() {
  emit({ type: "system", subtype: "init", session_id: session, cwd: process.cwd(), tools: ["Read"], mcp_servers: [], model: "default", permissionMode: "bypassPermissions", slash_commands: [], apiKeySource: "none", output_style: "default", uuid: "00000000-0000-7000-8000-0000000000a1" });
  emit({ type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: "Hel" } }, parent_tool_use_id: null, session_id: session, uuid: "00000000-0000-7000-8000-0000000000a2" });
  emit({ type: "assistant", message: { id: "msg_1", type: "message", role: "assistant", model: "default", content: [{ type: "text", text: "Hello" }], stop_reason: null, usage: { input_tokens: 3, output_tokens: 1 } }, parent_tool_use_id: null, session_id: session, uuid: "00000000-0000-7000-8000-0000000000a3" });
  emit({ type: "rate_limit_event", rate_limit_info: { status: "allowed", resetsAt: 1900000000, rateLimitType: "five_hour", utilization: 0.25 }, session_id: session, uuid: "00000000-0000-7000-8000-0000000000a4" });
  emit({ type: "a_kind_no_sdk_knows", detail: { kept: [1, "two", null] }, session_id: session, uuid: "00000000-0000-7000-8000-0000000000a5" });
  if (process.env.FAKE_CLAUDE_EXIT) process.exit(Number(process.env.FAKE_CLAUDE_EXIT));
  if (process.env.FAKE_CLAUDE_STEER) await steer;
  if (hookIds.length > 0) {
    const answer = await ask({
      subtype: "hook_callback",
      callback_id: hookIds[0],
      input: { session_id: session, transcript_path: "/tmp/t.jsonl", cwd: process.cwd(), hook_event_name: "PreToolUse", tool_name: "Grep", tool_input: { pattern: "needle" }, tool_use_id: "toolu_1" },
      tool_use_id: "toolu_1",
    });
    log({ hookAnswer: answer });
  }
  emit({ type: "result", subtype: "success", is_error: false, duration_ms: 12, duration_api_ms: 10, num_turns: 1, result: "Hello", stop_reason: "end_turn", session_id: session, total_cost_usd: 0.001, usage: { input_tokens: 3, output_tokens: 1 }, modelUsage: {}, permission_denials: [], uuid: "00000000-0000-7000-8000-0000000000a6" });
}

const lines = createInterface({ input: process.stdin });
lines.on("line", (line) => {
  if (line.trim() === "") return;
  const message = JSON.parse(line);
  log({ stdin: message });
  if (message.type === "control_request") {
    const { subtype } = message.request;
    let response = {};
    if (subtype === "initialize") {
      hookIds = Object.values(message.request.hooks ?? {}).flatMap((matchers) => matchers.flatMap((m) => m.hookCallbackIds ?? []));
      response = { commands: [], agents: [], output_style: "default", available_output_styles: ["default"], models, account: { email: "someone@example.com" } };
    } else if (subtype === "get_usage") {
      // EO_FAKE_CLAUDE_USAGE, where a test names the answer (rustCodexHost.test.ts).
      response = process.env.EO_FAKE_CLAUDE_USAGE ? JSON.parse(process.env.EO_FAKE_CLAUDE_USAGE) : { session: { cost_usd: 0.001 }, plan: [{ label: "Current session", percent: 25 }] };
    }
    emit({ type: "control_response", response: { subtype: "success", request_id: message.request_id, response } });
  } else if (message.type === "control_response") {
    const resolve = waiting.get(message.response.request_id);
    waiting.delete(message.response.request_id);
    resolve?.(message.response);
  } else if (message.type === "user") {
    users += 1;
    if (users === 1) void turn();
    if (users === 2) steered();
  }
});
lines.on("close", () => {
  log({ stdinClosed: true });
  process.exit(0);
});
}

/** The stepped fake: a scripted turn per user message, each line emitted when the harness releases it. */
async function stepped(scriptFile, stepDirectory) {
  const { claimTurn, createStepper, substitute } = await import("./fakeStep.mjs");
  const step = createStepper(stepDirectory, "claude");
  const script = JSON.parse(readFileSync(scriptFile, "utf8"));
  const turns = Array.isArray(script.turns) ? script.turns : [];
  const env = { ...process.env };
  for (const name of ["FAKE_CLAUDE_SCRIPT", "FAKE_CLAUDE_STEP"]) delete env[name];
  step.log({ argv: process.argv.slice(2), env, cwd: process.cwd() });

  // `--resume <id>` or `--resume=<id>`; a fork (`--fork-session`) is a session of its own.
  const resumeAt = process.argv.indexOf("--resume");
  const resumed = process.argv.find((arg) => arg.startsWith("--resume="))?.slice("--resume=".length) ?? (resumeAt > 0 ? process.argv[resumeAt + 1] : undefined);
  const own = `00000000-0000-7000-8000-${String(step.number).padStart(12, "0")}`;
  const session = resumed && !process.argv.includes("--fork-session") ? resumed : own;
  const emit = (message) => {
    step.log({ stdout: message });
    process.stdout.write(JSON.stringify(message) + "\n");
  };
  let turning = false;
  let interrupted = false;
  /** The running turn says what comes after its result even once EO has closed stdin (`lingers`). */
  let lingering = false;
  /** stdin closed while a lingering turn still had lines to say: the process ends once it has said them. */
  let closeAfterTurn = false;

  async function runTurn() {
    turning = true;
    interrupted = false;
    step.busy();
    const index = claimTurn(stepDirectory, "claude", turns.length);
    if (index < 0) {
      step.log({ noTurnLeft: true });
    } else {
      step.log({ turn: index });
      lingering = turns[index].lingers === true;
      for (const line of turns[index].lines ?? []) {
        if (interrupted || !(await step.next(() => interrupted))) break;
        const resolved = substitute(line, { $SESSION: session });
        if (resolved.$exit !== undefined) {
          if (resolved.stderr) process.stderr.write(resolved.stderr);
          step.log({ exit: resolved.$exit });
          process.exit(resolved.$exit);
        }
        if (resolved.$ignoreSigterm) {
          process.removeListener("SIGTERM", endedAfterItsInput);
          process.on("SIGTERM", () => step.log({ sigtermIgnored: true }));
          continue;
        }
        if (resolved.$eo !== undefined) {
          await callEo(resolved.$eo);
          continue;
        }
        emit(resolved);
      }
      // However far the turn got, an interrupt ends it with this.
      if (interrupted) emit({ type: "result", subtype: "error_during_execution", is_error: true, duration_ms: 0, duration_api_ms: 0, num_turns: 1, stop_reason: null, session_id: session, total_cost_usd: 0, usage: { input_tokens: 0, output_tokens: 0 }, modelUsage: {}, permission_denials: [], errors: [], uuid: "00000000-0000-7000-8000-0000000000c4" });
    }
    turning = false;
    lingering = false;
    if (closeAfterTurn) {
      step.busy();
      process.exit(0);
    }
    step.idle();
  }

  /** One tool call on EO's `eo` server (or the one `call.server` names), over the stdio launch EO put in `--mcp-config`. */
  async function callEo(call) {
    const id = call.id ?? "toolu_eo_1";
    const server = call.server ?? "eo";
    const name = `mcp__${server}__${call.tool}`;
    emit({ type: "assistant", message: { id: `msg_${id}`, type: "message", role: "assistant", model: "default", content: [{ type: "tool_use", id, name, input: call.arguments }], stop_reason: "tool_use", usage: { input_tokens: 1, output_tokens: 1 } }, parent_tool_use_id: null, session_id: session });
    const outcome = await callStdioTool(mcpServer(server), server, call.tool, call.arguments);
    // A blocking comment EO took ends the turn as it is posted (invariant 9): EO interrupts the
    // turn as soon as its bridge has written the comment, while the answer is still on its way
    // back here through the `eo` server. Which reaches this process first is a race between two
    // processes, and the timeline records the order; so the answer is held until the interrupt
    // has come, the order a real CLI sees while its model is still answering. A turn EO never
    // interrupts after one keeps this fake busy, and the harness says it never went quiet.
    if (call.arguments?.blocking === true && outcome.error === undefined && outcome.isError !== true) {
      while (!interrupted) await sleep(4);
    }
    step.log({ eoAnswer: outcome });
    emit({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: outcome.content ?? [{ type: "text", text: outcome.error ?? "" }], is_error: outcome.error !== undefined || outcome.isError === true }] }, parent_tool_use_id: null, session_id: session });
  }

  const lines = createInterface({ input: process.stdin });
  lines.on("line", (line) => {
    if (line.trim() === "") return;
    const message = JSON.parse(line);
    step.log({ stdin: message });
    if (message.type === "control_request") {
      const { subtype } = message.request;
      let response = {};
      if (subtype === "initialize") {
        response = { commands: [], agents: [], output_style: "default", available_output_styles: ["default"], models: [{ value: "default", displayName: "Default", description: "The default model" }], account: { email: "someone@example.com" } };
      }
      if (subtype === "interrupt" && turning) interrupted = true;
      emit({ type: "control_response", response: { subtype: "success", request_id: message.request_id, response } });
    } else if (message.type === "user" && !turning) {
      void runTurn();
    }
    // An interrupt stops a turn waiting on its next release now, not at the release (fakeStep.mjs).
    step.wake();
  });
  const closed = () => {
    step.log({ stdinClosed: true });
    // A lingering turn goes on to its end, as the CLI goes on to the suggested next message it
    // makes after a result once its input has closed (EO-807); it ends there.
    if (turning && lingering) {
      closeAfterTurn = true;
      return;
    }
    // On its way out, not idle: the harness waits for it to be gone, as EO does (fakeStep.mjs).
    step.busy();
    process.exit(0);
  };
  lines.on("close", closed);
  /**
   * Ended (SIGTERM) after its input was closed but before it read that: whoever ended it closed
   * stdin first and ended its tree a moment after, and which of the two this process notices
   * first is the OS's to decide. Where its stdin is already at its end it ends as that close
   * ends it, the order a CLI that is quick to read sees; otherwise the signal ends it as it
   * would have (raised again, with nothing listening).
   */
  function endedAfterItsInput() {
    let atEnd = false;
    // Whoever ended it closes stdin and ends its tree in the same breath, and the two can reach
    // this process a moment apart in either order: the close is waited for a moment, so which
    // came first is EO's order and not the scheduler's.
    const until = Date.now() + 50;
    // Read to the end: a line EO wrote before it closed the input, which this process had not
    // read yet, comes before the end and does not make the input open (rust/W8.md, H1).
    const unread = Buffer.alloc(65536);
    for (;;) {
      try {
        if (readSync(0, unread) === 0) {
          atEnd = true;
          break;
        }
        continue;
      } catch {
        // Nothing to read yet (EAGAIN): its input is still open, for now.
      }
      if (Date.now() >= until) break;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2);
    }
    if (atEnd) closed();
    process.removeListener("SIGTERM", endedAfterItsInput);
    process.kill(process.pid, "SIGTERM");
  }
  process.on("SIGTERM", endedAfterItsInput);
  step.idle();
}

/** The `mcpServers` entry called `name` across every `--mcp-config` EO passed (inline JSON or a file). */
function mcpServer(name) {
  const args = process.argv.slice(2);
  for (let index = 0; index < args.length - 1; index++) {
    if (args[index] !== "--mcp-config") continue;
    const value = args[index + 1];
    let config;
    try {
      config = JSON.parse(value.trimStart().startsWith("{") ? value : readFileSync(value, "utf8"));
    } catch {
      continue;
    }
    const server = config?.mcpServers?.[name];
    if (server) return server;
  }
  return null;
}

/** initialize, initialized, tools/call, over newline-delimited JSON-RPC on the server's stdio; then it is ended. */
function callStdioTool(server, called, tool, args) {
  if (!server || typeof server.command !== "string") return Promise.resolve({ error: `EO configured no stdio server called ${called}` });
  return new Promise((resolve) => {
    const child = spawn(server.command, server.args ?? [], { env: { ...process.env, ...(server.env ?? {}) }, stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
    const send = (message) => child.stdin.write(JSON.stringify(message) + "\n");
    const done = (outcome) => {
      child.stdin.end();
      child.kill();
      resolve(outcome);
    };
    child.on("error", (error) => resolve({ error: String(error.message ?? error) }));
    createInterface({ input: child.stdout }).on("line", (line) => {
      let message;
      try {
        message = JSON.parse(line);
      } catch {
        return;
      }
      if (message.id === 1) {
        send({ jsonrpc: "2.0", method: "notifications/initialized" });
        send({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: tool, arguments: args } });
      } else if (message.id === 2) {
        done(message.error ? { error: message.error.message } : message.result);
      }
    });
    send({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "fake-claude", version: "0" } } });
  });
}
