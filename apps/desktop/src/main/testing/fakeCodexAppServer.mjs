#!/usr/bin/env node
/**
 * A stand-in for `codex app-server --stdio`, run as `node fakeCodexAppServer.mjs …`. The
 * description of the scenario it plays is `FakeAppServerScenario` in fakeCodexAppServer.ts,
 * which spawns this file for the provider and supervisor tests; it was that file's inline
 * source until the scenario harness needed to start it as a program of its own (rust/CORE.md
 * §3.3).
 *
 * Two ways to start it:
 *
 *   node fakeCodexAppServer.mjs <scenario JSON> <EO's arguments…>
 *       what fakeCodexAppServer.ts does: the scenario is the first argument, and every
 *       notification is sent as soon as the request it follows is answered.
 *
 *   <this file> app-server --stdio <EO's arguments…>, with FAKE_CODEX_SCRIPT and FAKE_CODEX_STEP
 *       the scenario harness (testing/scenarioRunner.ts): this file is the agent's Codex
 *       executable, the scenario is read from FAKE_CODEX_SCRIPT, and each notification waits
 *       for the harness to release it (testing/fakeStep.mjs). A scenario's `turns`, when given,
 *       are what each `turn/start` sends in order, shared by every process; "$TURN" in them is
 *       that turn's id. `login status` answers signed in, as `codex login status` does.
 *
 * Requests are always answered at once; only what follows them is stepped.
 */
/* global fetch */
import { Buffer } from "node:buffer";
import { spawn } from "node:child_process";
import { appendFileSync, readFileSync, readSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import process from "node:process";
import readline from "node:readline";
import { setInterval, setTimeout } from "node:timers";

const require = createRequire(import.meta.url);
const cli = process.env.FAKE_CODEX_SCRIPT !== undefined && process.env.FAKE_CODEX_STEP !== undefined;

/** A probe EO ran (`login status`, `--version`), written down for the harness. */
const probed = () => appendFileSync(`${process.env.FAKE_CODEX_STEP}/probes.jsonl`, JSON.stringify({ cli: "codex", argv: process.argv.slice(2) }) + "\n");
/** Whether the harness said this CLI is signed out (`cli.codex.auth`), and no sign-in has happened since. */
const signedOut = () => {
  try {
    return readFileSync(`${process.env.FAKE_CODEX_STEP}/auth-codex`, "utf8") === "signed_out";
  } catch {
    return false;
  }
};
if (cli && process.argv[2] === "login" && process.argv[3] === "status") {
  probed();
  if (signedOut()) {
    process.stderr.write("Not logged in\n");
    process.exit(1);
  }
  process.stdout.write("Logged in using ChatGPT\n");
  process.exit(0);
}
if (cli && process.argv[2] === "login" && process.argv[3] !== "status") {
  // `codex login`, stepped: its own listener announced, then the URL, and then — once the harness
  // releases it, as the browser coming back would — signed in.
  const { createStepper } = await import("./fakeStep.mjs");
  const step = createStepper(process.env.FAKE_CODEX_STEP, "codex");
  const env = { ...process.env };
  for (const name of ["FAKE_CODEX_SCRIPT", "FAKE_CODEX_STEP"]) delete env[name];
  step.log({ argv: process.argv.slice(2), env, cwd: process.cwd() });
  const say = (text) => {
    step.log({ stdout: text });
    process.stdout.write(text);
  };
  say("Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:\n\nhttps://auth.openai.com/oauth/authorize?response_type=code&client_id=scenario\n");
  await step.next();
  writeFileSync(`${process.env.FAKE_CODEX_STEP}/auth-codex`, "signed_in");
  say("Successfully logged in\n");
  process.exit(0);
}
if (cli && (process.argv.includes("--version") || process.argv.includes("-V"))) {
  probed();
  process.stdout.write("codex-cli 0.166.0\n");
  process.exit(0);
}

const scenario = cli ? JSON.parse(readFileSync(process.env.FAKE_CODEX_SCRIPT, "utf8")) : JSON.parse(process.argv[2]);
/** EO's own arguments: after the scenario, or after the program when it is the executable. */
const launchArgs = process.argv.slice(cli ? 2 : 3);
const step = cli ? await stepper() : null;
const send = (message) => {
  step?.log({ stdout: message });
  process.stdout.write(JSON.stringify(message) + "\n");
};

async function stepper() {
  const { createStepper } = await import("./fakeStep.mjs");
  const made = createStepper(process.env.FAKE_CODEX_STEP, "codex");
  const env = { ...process.env };
  for (const name of ["FAKE_CODEX_SCRIPT", "FAKE_CODEX_STEP"]) delete env[name];
  made.log({ argv: launchArgs, env, cwd: process.cwd() });
  return made;
}

if (scenario.stderr) process.stderr.write(scenario.stderr);
if (scenario.ignoreEof) setInterval(() => {}, 1000);
if (scenario.ignoreSigterm) process.on("SIGTERM", () => {});
if (scenario.descendants) {
  // The snippet lives in escapingDescendants.ts, the one place its rules are kept, and arrives
  // with the scenario: what it starts is what `owed` is reckoned against.
  new Function("require", "process", "pidFile", scenario.descendantsSnippet)(require, process, scenario.descendants);
}

const defaults = (message) => {
  switch (message.method) {
    case "initialize": return { userAgent: "fake/0.0.0", codexHome: "/tmp/fake-codex-home", platformFamily: "unix", platformOs: "linux" };
    case "thread/start": return { thread: { id: scenario.threadId || "thr-fake" }, model: message.params.model || scenario.model || "gpt-6.1-sol", modelProvider: "openai" };
    case "thread/resume": return { thread: { id: message.params.threadId }, model: message.params.model || scenario.model || "gpt-6.1-sol", modelProvider: "openai" };
    case "thread/fork": return { thread: { id: scenario.forkId || "thr-fork" }, model: message.params.model || scenario.model || "gpt-6.1-sol", modelProvider: "openai" };
    case "turn/start": return { turn: { id: turnId, items: [], status: "inProgress", error: null } };
    case "thread/sample": {
      const sample = scenario.sample || {};
      return {
        responseId: "resp-1",
        sourceTurnId: message.params.expectedTurnId,
        text: sample.text === undefined ? "yes" : sample.text,
        inputTokens: sample.inputTokens === undefined ? 12400 : sample.inputTokens,
        cachedInputTokens: sample.cachedInputTokens === undefined ? 11300 : sample.cachedInputTokens,
        outputTokens: sample.outputTokens === undefined ? 10 : sample.outputTokens,
      };
    }
    // Two completed turns, newest first: a thread a suggestion may follow (EO-808).
    case "config/read": return { config: scenario.effectiveConfig || {}, origins: {}, layers: null };
    case "thread/turns/list": return { data: [{ id: "turn-2", items: [], itemsView: "notLoaded", status: "completed", error: null }, { id: "turn-1", items: [], itemsView: "notLoaded", status: "completed", error: null }], nextCursor: null, backwardsCursor: null };
    default: return {};
  }
};
// What EO put on the command line as -c <key>=<value>, read as the CLI
// would (EO-918).
const launchConfig = (key) => {
  for (let index = 0; index < launchArgs.length - 1; index++) {
    if (launchArgs[index] !== "-c") continue;
    const at = launchArgs[index + 1].indexOf("=");
    if (at > 0 && launchArgs[index + 1].slice(0, at) === key) return JSON.parse(launchArgs[index + 1].slice(at + 1));
  }
  return undefined;
};
// One tool call over MCP's streamable HTTP, to the server EO configured.
async function callMcp(call) {
  const url = launchConfig("mcp_servers." + call.server + ".url");
  const tokenVariable = launchConfig("mcp_servers." + call.server + ".bearer_token_env_var");
  const headers = { "content-type": "application/json", accept: "application/json, text/event-stream" };
  if (tokenVariable && process.env[tokenVariable]) headers.authorization = "Bearer " + process.env[tokenVariable];
  let session;
  const post = async (message) => {
    const response = await fetch(url, { method: "POST", headers: session ? Object.assign({}, headers, { "mcp-session-id": session }) : headers, body: JSON.stringify(message) });
    session = response.headers.get("mcp-session-id") || session;
    const text = await response.text();
    if (!response.ok) throw new Error("HTTP " + response.status + ": " + text);
    if (message.id === undefined) return undefined;
    const bodies = (response.headers.get("content-type") || "").includes("text/event-stream")
      ? text.split(String.fromCharCode(10)).filter((line) => line.startsWith("data:")).map((line) => line.slice(5).trim())
      : [text];
    return bodies.map((body) => JSON.parse(body)).find((answer) => answer.id === message.id);
  };
  try {
    if (!url) throw new Error("EO configured no MCP server called " + call.server);
    await post({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "fake-codex", version: "0" } } });
    await post({ jsonrpc: "2.0", method: "notifications/initialized" });
    const answer = await post({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: call.tool, arguments: call.arguments } });
    if (!answer || answer.error) return { status: "failed", result: null, error: { message: answer ? answer.error.message : "no answer" } };
    return { status: "completed", result: { content: answer.result.content, structuredContent: answer.result.structuredContent || null }, error: null };
  } catch (error) {
    return { status: "failed", result: null, error: { message: String((error && error.message) || error) } };
  }
}
// The `eo` server's stdio launch, as EO configured it with -c (`mcp_servers.eo.*`, EO-203).
function eoServer() {
  const command = launchConfig("mcp_servers.eo.command");
  if (typeof command !== "string") return null;
  const env = {};
  const prefix = "mcp_servers.eo.env.";
  for (let index = 0; index < launchArgs.length - 1; index++) {
    if (launchArgs[index] !== "-c") continue;
    const at = launchArgs[index + 1].indexOf("=");
    const key = launchArgs[index + 1].slice(0, at);
    if (at > 0 && key.startsWith(prefix)) env[key.slice(prefix.length)] = JSON.parse(launchArgs[index + 1].slice(at + 1));
  }
  return { command, args: launchConfig("mcp_servers.eo.args") || [], env };
}
// One tool call on EO's `eo` server over stdio: initialize, initialized, tools/call; then it is
// ended (as the fake Claude CLI's `callStdioTool`).
function callEo(call) {
  const server = eoServer();
  if (server === null) return Promise.resolve({ status: "failed", result: null, error: { message: "EO configured no stdio server called eo" } });
  return new Promise((resolve) => {
    const child = spawn(server.command, server.args, { env: Object.assign({}, process.env, server.env), stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
    const send = (message) => child.stdin.write(JSON.stringify(message) + String.fromCharCode(10));
    const done = (outcome) => {
      child.stdin.end();
      child.kill();
      resolve(outcome);
    };
    child.on("error", (error) => resolve({ status: "failed", result: null, error: { message: String((error && error.message) || error) } }));
    readline.createInterface({ input: child.stdout }).on("line", (line) => {
      let message;
      try {
        message = JSON.parse(line);
      } catch {
        return;
      }
      if (message.id === 1) {
        send({ jsonrpc: "2.0", method: "notifications/initialized" });
        send({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: call.tool, arguments: call.arguments } });
      } else if (message.id === 2) {
        done(
          message.error
            ? { status: "failed", result: null, error: { message: message.error.message } }
            : { status: "completed", result: { content: message.result.content, structuredContent: message.result.structuredContent || null }, error: null },
        );
      }
    });
    send({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "fake-codex", version: "0" } } });
  });
}
let thread = scenario.threadId || "thr-fake";
let turnId = scenario.turnId || "turn-1";
let forked = false;
/** The next of `scenario.turns` any process of this scenario starts (stepped only). */
async function nextTurn() {
  const { claimTurn } = await import("./fakeStep.mjs");
  const index = claimTurn(process.env.FAKE_CODEX_STEP, "codex", scenario.turns.length);
  step?.log(index < 0 ? { noTurnLeft: true } : { turn: index });
  if (index >= 0) turnId = `turn-${index + 1}`;
  return index < 0 ? [] : scenario.turns[index];
}
// Requests are answered in the order they arrive, each one's plan finishing
// before the next request is read: one turn at a time, as the real server.
let queue = Promise.resolve();
const lines = readline.createInterface({ input: process.stdin });
lines.on("line", (line) => {
  const message = JSON.parse(line);
  step?.log({ stdin: message });
  if (message.method === undefined || message.id === undefined) return;
  if (step) {
    queue = queue.then(() => handle(message));
    return;
  }
  void handle(message);
});

async function handle(message) {
  step?.busy();
  if (message.method === "thread/resume") thread = message.params.threadId;
  if (message.method === "thread/fork" && message.params.experimentalPredictionMode && scenario.refusePredictionFork) {
    send({ id: message.id, error: { code: -32600, message: scenario.refusePredictionFork } });
    step?.idle();
    return;
  }
  let plan = null;
  if (message.method === "turn/start" && step && Array.isArray(scenario.turns)) {
    plan = await nextTurn();
  }
  const reply = (scenario.replies || {})[message.method];
  if (message.method === "thread/sample" && scenario.sample && scenario.sample.delayMs) await new Promise((resolve) => setTimeout(resolve, scenario.sample.delayMs));
  if (message.method === "thread/fork" && !(reply && reply.error)) {
    thread = scenario.forkId || "thr-fork";
    forked = true;
  }
  if (reply && reply.error) send({ id: message.id, error: reply.error });
  else send({ id: message.id, result: reply ? reply.result : defaults(message) });
  plan = plan ?? ((forked && scenario.afterFork && scenario.afterFork[message.method]) || (scenario.after || {})[message.method] || []);
  for (const next of plan) {
    if (step) await step.next();
    if (next.wait !== undefined) {
      await new Promise((resolve) => setTimeout(resolve, next.wait));
      continue;
    }
    if (next.fireHook !== undefined) {
      const answer = await fetch(process.env.EO_SEARCH_HOOK_URL, {
        method: "POST",
        headers: { authorization: "Bearer " + process.env.EO_SEARCH_HOOK_TOKEN },
        body: JSON.stringify(next.fireHook),
      })
        .then(async (response) => ({ status: response.status, body: await response.text() }))
        .catch(() => ({ status: 0, body: "" }));
      if (scenario.hookAnswers) appendFileSync(scenario.hookAnswers, JSON.stringify(answer) + "\n");
      continue;
    }
    if (next.callMcp !== undefined) {
      const call = next.callMcp;
      const outcome = await callMcp(call);
      const item = { type: "mcpToolCall", id: call.id || "call-1", server: call.server, tool: call.tool, status: outcome.status, arguments: call.arguments, result: outcome.result, error: outcome.error, durationMs: 1 };
      send({ method: "item/completed", params: { item, threadId: thread, turnId, completedAtMs: 0 } });
      continue;
    }
    if (next.callEo !== undefined) {
      const call = next.callEo;
      const outcome = await callEo(call);
      step?.log({ eoAnswer: outcome });
      const item = { type: "mcpToolCall", id: call.id || "call-1", server: "eo", tool: call.tool, status: outcome.status, arguments: call.arguments, result: outcome.result, error: outcome.error, durationMs: 1 };
      send({ method: "item/completed", params: { item, threadId: thread, turnId, completedAtMs: 0 } });
      continue;
    }
    if (next.exit !== undefined) {
      if (next.stderr) process.stderr.write(next.stderr);
      step?.log({ exit: next.exit });
      process.exit(next.exit);
    }
    if (next.request) send({ id: "server-request-1", method: next.request, params: {} });
    else send(JSON.parse(JSON.stringify(next).split('"$THREAD"').join(JSON.stringify(thread)).split('"$TURN"').join(JSON.stringify(turnId))));
  }
  step?.idle();
}

const closed = () => {
  step?.log({ stdinClosed: true });
  if (scenario.ignoreEof) return;
  // On its way out, not idle: the harness waits for it to be gone, as EO does (fakeStep.mjs).
  step?.busy();
  process.exit(0);
};
lines.on("close", closed);
/**
 * Ended (SIGTERM) after its input was closed but before it read that, as fakeClaudeCli.mjs's
 * `endedAfterItsInput`: whoever ended it closed stdin first and ended its tree a moment after,
 * and which of the two this process notices first is the OS's to decide. Where its stdin is
 * already at its end it ends as that close ends it, the order an app server that is quick to
 * read sees; otherwise the signal ends it as it would have (raised again, with nothing
 * listening). Only under the harness, whose log is what the order is read from; a scenario that
 * ignores SIGTERM goes on ignoring it.
 */
function endedAfterItsInput() {
  let atEnd = false;
  // The close and the signal can reach this process a moment apart in either order: the close
  // is waited for a moment, so which came first is EO's order and not the scheduler's.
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
if (step && !scenario.ignoreSigterm) process.on("SIGTERM", endedAfterItsInput);
step?.idle();
