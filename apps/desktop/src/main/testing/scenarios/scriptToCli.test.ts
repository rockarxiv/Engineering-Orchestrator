import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { AgentEvent } from "@eo/core";
import { createClaudeProvider } from "../../providers/claude.js";
import type { ClaudeSdkModule } from "../../providers/claudeSdk.js";
import { createCodexProvider } from "../../providers/codex.js";
import { CodexClient } from "../../providers/codexClient.js";
import { fakeAppServer, type FakeAppServerScenario } from "../fakeCodexAppServer.js";
import { removeScratch } from "../scratch.js";
import { scriptToCli } from "./scriptToCli.js";

/**
 * `scriptToCli` (rust/CORE.md §3.3) held by its round trip: the TypeScript adapter reading what
 * it translated must say exactly the events it was made from — Claude's through the Claude Agent
 * SDK and the stepped fake CLI (testing/fakeClaudeCli.mjs), Codex's through the app-server client
 * and the fake app-server (testing/fakeCodexAppServer.mjs). And what it cannot say, it refuses.
 *
 * The fake Claude CLI is started through a `#!/bin/sh` wrapper, as claudeRustSdk.test.ts starts
 * it: POSIX only.
 */
const here = dirname(fileURLToPath(import.meta.url));
const FAKE_CLAUDE = join(here, "../fakeClaudeCli.mjs");
const posix = process.platform !== "win32";
const SCHEMA = { type: "object", properties: { summary: { type: "string" } }, required: ["summary"], additionalProperties: false };

let scratch = "";
let wrapper = "";
let sdk: ClaudeSdkModule;
let runs = 0;
beforeAll(async () => {
  scratch = mkdtempSync(join(tmpdir(), "eo-script-to-cli-"));
  wrapper = join(scratch, "fake-claude");
  writeFileSync(wrapper, `#!/bin/sh\nexec "${process.execPath}" "${FAKE_CLAUDE}" "$@"\n`);
  chmodSync(wrapper, 0o755);
  sdk = (await import("@anthropic-ai/claude-agent-sdk")) as unknown as ClaudeSdkModule;
});
afterAll(() => removeScratch(scratch));

async function collect(stream: AsyncIterable<AgentEvent>): Promise<AgentEvent[]> {
  const events: AgentEvent[] = [];
  for await (const event of stream) events.push(event);
  return events;
}

/** One turn through EO's Claude adapter against the stepped fake, every line released as soon as its process asks. */
async function throughClaude(turn: readonly AgentEvent[]): Promise<AgentEvent[]> {
  runs += 1;
  const step = join(scratch, `claude-step-${String(runs)}`);
  mkdirSync(step);
  const script = join(scratch, `claude-script-${String(runs)}.json`);
  writeFileSync(script, JSON.stringify(scriptToCli([turn], "claude").claude));
  let releasing = true;
  const releaser = (async () => {
    while (releasing) {
      for (const name of readdirSync(step)) if (/^claude-\d+$/.test(name) && existsSync(join(step, name, "state"))) appendFileSync(join(step, name, "release"), ".");
      await new Promise((done) => setTimeout(done, 5));
    }
  })();
  try {
    const provider = createClaudeProvider({ sdk, executablePath: wrapper, enableCommentTool: false });
    return await collect(provider.start({ instructions: "You are the implementer.", context: "EO-1: do the thing", cwd: scratch, signal: new AbortController().signal, outputSchema: SCHEMA, environmentVariables: { FAKE_CLAUDE_SCRIPT: script, FAKE_CLAUDE_STEP: step } }));
  } finally {
    releasing = false;
    await releaser;
  }
}

/** One turn through EO's Codex adapter and app-server client against the fake app-server. */
async function throughCodex(turn: readonly AgentEvent[]): Promise<AgentEvent[]> {
  const { codex } = scriptToCli([turn], "codex");
  const fake = fakeAppServer({ ...(codex.threadId === undefined ? {} : { threadId: codex.threadId }), ...(codex.model === undefined ? {} : { model: codex.model }), after: { "turn/start": (codex.turns[0] ?? []) as NonNullable<FakeAppServerScenario["after"]>[string] } });
  const executablePath = "/opt/eo/runtimes/codex/bin/codex";
  const provider = createCodexProvider({ executablePath, createCodex: () => new CodexClient({ executablePath, spawn: fake.spawn, shutdownGraceMs: 200 }) });
  return collect(provider.start({ instructions: "You are the implementer.", context: "EO-1: do the thing", cwd: scratch, signal: new AbortController().signal, outputSchema: SCHEMA }));
}

describe.skipIf(!posix)("scriptToCli, held by a round trip through the TypeScript adapters", () => {
  it("says a Claude turn — its init and servers, its messages, its usage and result — as the adapter reads it back", async () => {
    const turn: AgentEvent[] = [
      { type: "thread_started", threadId: "session-scripted", model: "default" },
      { type: "server_status", servers: [{ name: "eo", status: "connected" }] },
      { type: "output", text: "Looking at the item." },
      { type: "output", text: "Done looking." },
      { type: "usage", scope: "session", tokensIn: 100, tokensOut: 20, turns: 1, costCents: 1, costMicrocents: 1_000_000 },
      { type: "result", data: { summary: "Did the work." } },
    ];
    expect(await throughClaude(turn)).toEqual(turn);
  }, 60_000);

  it("says a Codex turn — its thread and model, its messages, its usage and result — as the adapter reads it back", async () => {
    const turn: AgentEvent[] = [
      { type: "thread_started", threadId: "thr-scripted", model: "gpt-6.1-sol" },
      { type: "output", text: '{"summary":"Did the work."}', schemaConstrained: true },
      { type: "usage", scope: "turn", tokensIn: 100, tokensOut: 20, cacheReadTokens: 0, cacheWriteTokens: 0, turns: 1, model: "gpt-6.1-sol", costCents: 0, costMicrocents: 40_000 },
      { type: "result", data: { summary: "Did the work." } },
    ];
    expect(await throughCodex(turn)).toEqual(turn);
  }, 60_000);

  it("refuses what a fake CLI cannot say, by name, rather than saying something near it", () => {
    expect(() => scriptToCli([[{ type: "result", data: {} }]], "claude")).toThrow("claude turn 1, event 1: a Claude result always reports its usage");
    expect(() => scriptToCli([[{ type: "file_edit", path: "x" }]], "claude")).toThrow("file_edit has no fake Claude CLI line yet");
    expect(() => scriptToCli([[{ type: "thread_started", threadId: "s" }]], "claude")).toThrow("thread_started needs one");
    expect(() => scriptToCli([[{ type: "output", text: "not json", schemaConstrained: true }, { type: "result", data: { a: 1 } }]], "codex")).toThrow("codex turn 1, event 2: a Codex result is its last message read as JSON");
    expect(() => scriptToCli([[{ type: "output", text: "plain" }]], "codex")).toThrow("Codex constrains every message");
  });
});
