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
 */
import { appendFileSync } from "node:fs";
import process from "node:process";
import { createInterface } from "node:readline";

if (process.argv.includes("--version") || process.argv.includes("-v")) {
  process.stdout.write("2.1.332 (Claude Code)\n");
  process.exit(0);
}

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
      response = { session: { cost_usd: 0.001 }, plan: [{ label: "Current session", percent: 25 }] };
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
