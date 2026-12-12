import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { HookCallbackMatcher, Options, Query, SDKMessage, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { AgentEvent } from "@eo/core";
import { createClaudeProvider } from "./claude.js";
import { claudeProcesses } from "./claudeProcess.js";
import type { ClaudeSdkModule } from "./claudeSdk.js";
import { rustClaudeBridgePath } from "./claudeRustBridge.js";
import { rustClaudeSdk } from "./claudeRustSdk.js";

/**
 * The Rust Claude SDK against the TypeScript one (ARCHITECTURE.md §21.11).
 *
 * Every options object EO's own suite hands `query()` — 188 of them, captured from the
 * providers, supervisor, developer-pack, side-call and memory tests into
 * `claudeSdkOptions.corpus.jsonl` — is run through both SDKs against the same recording fake
 * CLI (`testing/fakeClaudeCli.mjs`), as a streamed turn with a steer sent mid-turn. What the
 * CLI was given (argv, environment, every stdin line) and what the query yielded must be the
 * same, apart from the differences listed in `KNOWN_DIFFERENCES`, each with its reason.
 *
 * The fake is started through a `#!/bin/sh` wrapper, so this runs where there is a POSIX
 * shell; on Windows, which has none to start a script as an executable, it is skipped and
 * says so.
 */

const here = dirname(fileURLToPath(import.meta.url));
const fakeCli = resolve(here, "../testing/fakeClaudeCli.mjs");
const corpus = readFileSync(join(here, "claudeSdkOptions.corpus.jsonl"), "utf8")
  .trim()
  .split("\n")
  .map((line) => JSON.parse(line) as Record<string, unknown>);

const bridge = rustClaudeBridgePath();
const posix = process.platform !== "win32";
if (!bridge && process.env.EO_REQUIRE_RUST_BRIDGE === "1") {
  throw new Error("EO_REQUIRE_RUST_BRIDGE is set, but rust/eo-claude-bridge has not been built: run `pnpm rust:bridge`.");
}
const why = !posix ? "the fake CLI is started through a POSIX shell wrapper" : !bridge ? "rust/eo-claude-bridge is not built (pnpm rust:bridge)" : "";

/**
 * Where the Rust SDK deliberately differs from the TypeScript one, in what the CLI can see.
 * Each is a variable the SDK sets about itself: who is driving the CLI, and which version.
 */
const KNOWN_DIFFERENCES = {
  env: new Set<string>(["CLAUDE_AGENT_SDK_VERSION"]),
};

let scratch = "";
let wrapper = "";
let typescriptSdk: ClaudeSdkModule;
let rustSdk: ClaudeSdkModule;

beforeAll(async () => {
  scratch = mkdtempSync(join(tmpdir(), "eo-rust-sdk-"));
  wrapper = join(scratch, "fake-claude");
  writeFileSync(wrapper, `#!/bin/sh\nexec "${process.execPath}" "${fakeCli}" "$@"\n`);
  chmodSync(wrapper, 0o755);
  typescriptSdk = (await import("@anthropic-ai/claude-agent-sdk")) as unknown as ClaudeSdkModule;
  if (bridge) rustSdk = rustClaudeSdk(bridge);
});
afterAll(() => {
  if (scratch) rmSync(scratch, { recursive: true, force: true });
});

let runs = 0;

function user(text: string, steer = false): SDKUserMessage {
  return {
    type: "user",
    session_id: "",
    message: { role: "user", content: [{ type: "text", text }] },
    parent_tool_use_id: null,
    ...(steer ? { priority: "next" as const, shouldQuery: false } : {}),
  } as SDKUserMessage;
}

/** A corpus row's `$fn` markers as hooks that write down what they were asked and answer. */
function revive(row: Record<string, unknown>, calls: unknown[]): Options {
  const options = { ...row } as Record<string, unknown>;
  const hooks = row.hooks as Record<string, { matcher?: string; hooks: unknown[] }[]> | undefined;
  if (hooks) {
    options.hooks = Object.fromEntries(
      Object.entries(hooks).map(([event, matchers]) => [
        event,
        matchers.map(
          (matcher, m): HookCallbackMatcher => ({
            ...matcher,
            hooks: matcher.hooks.map((_, h) => async (input: unknown, toolUseId: string | undefined) => {
              calls.push({ event, m, h, input, toolUseId });
              return { hookSpecificOutput: { hookEventName: "PreToolUse" as const, additionalContext: `hook ${m}.${h}` } };
            }),
          }),
        ),
      ]),
    );
  }
  return options as Options;
}

interface Drive {
  cli: unknown[];
  out: unknown[];
  hooks: unknown[];
  threw: string | null;
}

/** Request ids are each SDK's own choice and random in the TypeScript one; what they pair up is compared instead. */
function normalise(entries: unknown[]): unknown[] {
  const ids = new Map<string, string>();
  const id = (value: string): string => {
    if (!ids.has(value)) ids.set(value, `id${ids.size}`);
    return ids.get(value) as string;
  };
  return entries.map((entry) => {
    const copy = structuredClone(entry) as Record<string, unknown>;
    const stdin = copy.stdin as Record<string, unknown> | undefined;
    if (stdin?.request_id) stdin.request_id = id(String(stdin.request_id));
    const response = stdin?.response as Record<string, unknown> | undefined;
    if (response?.request_id) response.request_id = id(String(response.request_id));
    const env = copy.env as Record<string, string> | undefined;
    if (env) {
      for (const name of KNOWN_DIFFERENCES.env) delete env[name];
      delete env.FAKE_CLAUDE_LOG;
    }
    return copy;
  });
}

async function drive(
  sdk: ClaudeSdkModule,
  options: Options,
  steps: { steer?: boolean; env?: Record<string, string>; prompt?: string; after?: (query: Query) => Promise<unknown> } = {},
): Promise<Drive> {
  const log = join(scratch, `log-${runs++}.jsonl`);
  const out: unknown[] = [];
  const hooks: unknown[] = [];
  let threw: string | null = null;
  let wake: () => void = () => undefined;
  const steered = new Promise<void>((resolve) => (wake = resolve));
  const input = (async function* () {
    yield user("go");
    if (steps.steer) {
      await steered;
      yield user("steer", true);
    }
  })();
  const query = sdk.query({
    prompt: steps.prompt ?? input,
    options: {
      ...options,
      cwd: scratch,
      pathToClaudeCodeExecutable: wrapper,
      env: { PATH: process.env.PATH ?? "", FAKE_CLAUDE_LOG: log, ...(steps.steer ? { FAKE_CLAUDE_STEER: "1" } : {}), ...steps.env },
    },
  });
  try {
    if (steps.after) out.push({ after: await steps.after(query) });
    else
      for await (const message of query as AsyncIterable<SDKMessage>) {
        out.push(message);
        if (message.type === "assistant") wake();
        if (message.type === "result") break;
      }
  } catch (error) {
    threw = error instanceof Error ? error.message : String(error);
  }
  // The CLI writes its last lines as its stdin closes; give it the moment.
  for (let wait = 0; wait < 100 && !readFileSync(log, { flag: "a+", encoding: "utf8" }).includes('"stdinClosed"') && threw === null; wait++) {
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  const cli = existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line) => JSON.parse(line) as unknown) : [];
  return { cli: normalise(cli), out, hooks, threw };
}

describe.skipIf(why !== "")(`the Rust Claude SDK answers as the TypeScript one${why ? ` (skipped: ${why})` : ""}`, () => {
  describe("with every options object EO's suite builds", () => {
    it.each(corpus.map((row, index) => [index, row] as const))("corpus row %i", async (_index, row) => {
      const tsCalls: unknown[] = [];
      const rsCalls: unknown[] = [];
      const expected = await drive(typescriptSdk, revive(row, tsCalls), { steer: true });
      const actual = await drive(rustSdk, revive(row, rsCalls), { steer: true });
      expect(actual.cli).toEqual(expected.cli);
      expect(actual.out).toEqual(expected.out);
      expect(rsCalls).toEqual(tsCalls);
      expect(actual.threw).toEqual(expected.threw);
    });
  });

  it("sends a string prompt as the TypeScript SDK does", async () => {
    const expected = await drive(typescriptSdk, {}, { prompt: "hello" });
    const actual = await drive(rustSdk, {}, { prompt: "hello" });
    expect(actual.cli).toEqual(expected.cli);
    expect(actual.out).toEqual(expected.out);
  });

  it("answers supportedModels from the CLI's initialize answer", async () => {
    const after = (query: Query) => query.supportedModels();
    const expected = await drive(typescriptSdk, { maxTurns: 1 }, { prompt: "", after });
    const actual = await drive(rustSdk, { maxTurns: 1 }, { prompt: "", after });
    expect(actual.out).toEqual(expected.out);
    expect(actual.out[0]).toEqual({ after: [expect.objectContaining({ value: "default" })] });
  });

  it("reads usage with the same control request", async () => {
    const after = async (query: Query) => {
      const usage = await (query as unknown as { usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET(o: unknown): Promise<unknown> }).usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({ skipBehaviors: true });
      await query.return(undefined);
      return usage;
    };
    const expected = await drive(typescriptSdk, {}, { prompt: "", after });
    const actual = await drive(rustSdk, {}, { prompt: "", after });
    expect(actual.out).toEqual(expected.out);
    expect(actual.cli).toEqual(expected.cli);
  });

  it("interrupts with the same control request", async () => {
    const run = async (sdk: ClaudeSdkModule) => {
      const log = join(scratch, `interrupt-${runs++}.jsonl`);
      const query = sdk.query({
        prompt: (async function* () {
          yield user("go");
          await new Promise(() => undefined);
        })(),
        options: { cwd: scratch, pathToClaudeCodeExecutable: wrapper, env: { PATH: process.env.PATH ?? "", FAKE_CLAUDE_LOG: log } },
      });
      const seen: unknown[] = [];
      for await (const message of query) {
        seen.push(message.type);
        if (message.type === "assistant") seen.push({ interrupted: await query.interrupt() });
        if (message.type === "result") break;
      }
      await query.return(undefined);
      const stdin = readFileSync(log, "utf8").trim().split("\n").map((line) => JSON.parse(line) as { stdin?: { request?: unknown } });
      return { seen, requests: stdin.flatMap((entry) => (entry.stdin?.request ? [entry.stdin.request] : [])) };
    };
    expect(await run(rustSdk)).toEqual(await run(typescriptSdk));
  });

  it("says a hook failed in the same words", async () => {
    const failing: Options = {
      hooks: {
        PreToolUse: [
          {
            hooks: [
              async () => {
                throw new Error("hook failed");
              },
            ],
          },
        ],
      },
    };
    const expected = await drive(typescriptSdk, failing);
    const actual = await drive(rustSdk, failing);
    expect(actual.cli).toEqual(expected.cli);
    expect(actual.cli).toContainEqual({ hookAnswer: expect.objectContaining({ subtype: "error", error: "hook failed" }) });
  });

  it("reports a CLI that exits early in the TypeScript SDK's words, stderr included", async () => {
    const env = { FAKE_CLAUDE_EXIT: "3", FAKE_CLAUDE_STDERR: "boom" };
    const expected = await drive(typescriptSdk, {}, { prompt: "hi", env });
    const actual = await drive(rustSdk, {}, { prompt: "hi", env });
    expect(expected.threw).toBe("Claude Code process exited with code 3. stderr: boom");
    expect(actual.threw).toBe(expected.threw);
    expect(actual.out).toEqual(expected.out);
  });

  it("ends an aborted query after the messages it read, as the TypeScript SDK does", async () => {
    const run = async (sdk: ClaudeSdkModule) => {
      const controller = new AbortController();
      const seen: unknown[] = [];
      try {
        const query = sdk.query({
          prompt: (async function* () {
            yield user("go");
            await new Promise(() => undefined);
          })(),
          options: { abortController: controller, cwd: scratch, pathToClaudeCodeExecutable: wrapper, env: { PATH: process.env.PATH ?? "", FAKE_CLAUDE_LOG: join(scratch, `abort-${runs++}.jsonl`) } },
        });
        for await (const message of query) {
          seen.push(message.type);
          if (message.type === "assistant") controller.abort();
        }
      } catch (error) {
        seen.push({ threw: (error as Error).message });
      }
      return seen.at(-1);
    };
    expect(await run(rustSdk)).toEqual(await run(typescriptSdk));
  });

  it("starts the CLI inside EO's process tree when the adapter brings its spawner", async () => {
    const processes = claudeProcesses();
    const spawned: string[] = [];
    const options: Options = {
      spawnClaudeCodeProcess: (spawnOptions) => {
        spawned.push(spawnOptions.command);
        return processes.spawn(spawnOptions);
      },
    };
    const actual = await drive(rustSdk, options);
    await processes.end();
    expect(spawned).toEqual([bridge]);
    expect(actual.threw).toBeNull();
    expect(actual.out.map((message) => (message as SDKMessage).type)).toContain("result");
    // The tree marker EO's spawner adds reached the CLI, so the tree can find and end it.
    const started = actual.cli[0] as { env: Record<string, string> };
    expect(Object.keys(started.env).some((name) => name.startsWith("EO_PROCESS_TREE"))).toBe(true);
  });

  it("runs a whole turn of EO's Claude adapter the same way on either SDK", async () => {
    // Not query() alone: the adapter with its own spawner, options, hooks and message mapping.
    const run = async (sdk: ClaudeSdkModule) => {
      const log = join(scratch, `adapter-${runs++}.jsonl`);
      const events: AgentEvent[] = [];
      const provider = createClaudeProvider({ sdk, executablePath: wrapper, enableCommentTool: false });
      for await (const event of provider.start({
        instructions: "You are the implementer.",
        context: "EO-1: do the thing",
        cwd: scratch,
        signal: new AbortController().signal,
        environmentVariables: { FAKE_CLAUDE_LOG: log },
      })) {
        events.push(event);
      }
      // Each turn's own: the process-tree marker EO's spawner chose, and the id the adapter gave its message.
      const cli = readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line.replace(/"EO_PROCESS_TREE":"[^"]*"/, '"EO_PROCESS_TREE":"tree"').replace(/"uuid":"[^"]*"/g, '"uuid":"id"')) as Record<string, unknown>);
      return { events, cli: normalise(cli) };
    };
    const expected = await run(typescriptSdk);
    const actual = await run(rustSdk);
    expect(expected.events.map((event) => event.type)).toContain("thread_started");
    expect(actual.events).toEqual(expected.events);
    expect(actual.cli).toEqual(expected.cli);
  });

  it("refuses an option it cannot carry rather than dropping it", () => {
    expect(() => rustSdk.query({ prompt: "x", options: { canUseTool: async () => ({ behavior: "allow", updatedInput: {} }) } })).toThrow(/canUseTool/);
    expect(() => rustSdk.query({ prompt: "x", options: { mcpServers: { inproc: { type: "sdk", name: "inproc", instance: {} } as never } } })).toThrow(/inproc/);
  });
});
