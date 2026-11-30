import { spawn as spawnChild } from "node:child_process";
import { createInterface } from "node:readline";
import type { HookCallbackMatcher, HookEvent, Options, Query, SDKMessage, SDKUserMessage, SpawnedProcess } from "@anthropic-ai/claude-agent-sdk";
import type { ClaudeSdkModule } from "./claudeSdk.js";
import { CLAUDE_USAGE_METHOD } from "./claudeUsage.js";

/**
 * The Claude Agent SDK, answered by the Rust SDK (ARCHITECTURE.md §21.11).
 *
 * `rust/eo-claude-bridge` runs one query on the vendored Rust SDK in `rust/claude-agent-sdk`
 * and speaks `rust/eo-claude-bridge/PROTOCOL.md` on its stdin and stdout. This file is the
 * other half: it presents that process to `claude.ts` as the TypeScript SDK's `query()`, so
 * the adapter cannot tell which SDK answered, and the `claude` CLI cannot tell which SDK is
 * driving it. `claudeRustSdk.test.ts` holds both, against the TypeScript SDK itself.
 *
 * Only what EO uses is here: a query's messages, `interrupt`, `supportedModels`, the usage
 * read, `return`, PreToolUse-style hooks and `spawnClaudeCodeProcess`. Anything else a caller
 * hands it — an option that is a function, an in-process MCP server — is refused when the
 * query is opened, never dropped.
 */
export function rustClaudeSdk(bridgePath: string): ClaudeSdkModule {
  return {
    query: ((params: { prompt: string | AsyncIterable<SDKUserMessage>; options?: Options }) =>
      openRustQuery(bridgePath, params.prompt, params.options ?? {})) as unknown as ClaudeSdkModule["query"],
    tool: (() => {
      throw new Error("In-process MCP tools are not provided by the Rust Claude SDK bridge; EO serves its tools over stdio and http.");
    }) as unknown as ClaudeSdkModule["tool"],
    createSdkMcpServer: (() => {
      throw new Error("In-process MCP servers are not provided by the Rust Claude SDK bridge; EO serves its tools over stdio and http.");
    }) as unknown as ClaudeSdkModule["createSdkMcpServer"],
  };
}

/** What the TypeScript SDK throws when its abort controller fires; the class name is not part of it. */
class AbortError extends Error {}

type HookFn = HookCallbackMatcher["hooks"][number];

/** The bridge's lines, as PROTOCOL.md writes them. */
type BridgeLine =
  | { type: "initialized"; response: Record<string, unknown> }
  | { type: "message"; message: SDKMessage }
  | { type: "hook"; id: string; callback: number; input: unknown; toolUseId: string | null }
  | { type: "control_result"; id: string; response?: unknown; error?: string }
  | { type: "exit"; code: number | null; signal: string | null }
  | { type: "error"; message: string };

const STDERR_LIMIT = 4_000;

/** Keys the bridge is never sent: each is handled on this side of the pipe. */
const LOCAL_OPTIONS = new Set(["env", "abortController", "spawnClaudeCodeProcess", "hooks", "stderr"]);

function refuseUnsupported(options: Options): void {
  for (const [key, value] of Object.entries(options)) {
    if (LOCAL_OPTIONS.has(key) || value === undefined) continue;
    if (typeof value === "function") {
      throw new Error(`The Rust Claude SDK bridge cannot run the option ${key}: it is a function, and only hooks cross the bridge.`);
    }
  }
  for (const [name, server] of Object.entries(options.mcpServers ?? {})) {
    if ((server as { type?: string }).type === "sdk") {
      throw new Error(`The Rust Claude SDK bridge cannot serve the in-process MCP server ${name}.`);
    }
  }
  if (options.stderr) throw new Error("The Rust Claude SDK bridge does not take a stderr callback; the CLI's stderr is the bridge's.");
}

/** `options.hooks` with each function list replaced by its length, and the functions in order. */
function describeHooks(hooks: Options["hooks"]): { shape: Record<string, unknown[]> | undefined; callbacks: HookFn[] } {
  if (!hooks) return { shape: undefined, callbacks: [] };
  const callbacks: HookFn[] = [];
  const shape: Record<string, unknown[]> = {};
  for (const [event, matchers] of Object.entries(hooks) as [HookEvent, HookCallbackMatcher[] | undefined][]) {
    if (!matchers) continue;
    shape[event] = matchers.map((matcher) => {
      const { hooks: fns, ...rest } = matcher;
      callbacks.push(...fns);
      return { ...rest, callbacks: fns.length };
    });
  }
  return { shape, callbacks };
}

function userMessage(text: string): SDKUserMessage {
  return { type: "user", session_id: "", message: { role: "user", content: [{ type: "text", text }] }, parent_tool_use_id: null };
}

function openRustQuery(bridgePath: string, prompt: string | AsyncIterable<SDKUserMessage>, options: Options): Query {
  refuseUnsupported(options);
  const { env, abortController, spawnClaudeCodeProcess, hooks, ...rest } = options;
  const sent = Object.fromEntries(Object.entries(rest).filter(([key]) => !LOCAL_OPTIONS.has(key)));
  const { shape, callbacks } = describeHooks(hooks);
  const signal = (abortController ?? new AbortController()).signal;
  const environment = env ?? { ...process.env };

  // Spawned where the TypeScript SDK spawns the CLI, so EO's spawner puts the bridge — and the
  // CLI it starts — in the run's process tree (EO-493).
  let stderrTail = "";
  let child: SpawnedProcess;
  if (spawnClaudeCodeProcess) {
    child = spawnClaudeCodeProcess({ command: bridgePath, args: [], ...(options.cwd === undefined ? {} : { cwd: options.cwd }), env: environment, signal });
  } else {
    const own = spawnChild(bridgePath, [], { ...(options.cwd === undefined ? {} : { cwd: options.cwd }), env: environment, signal, stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    own.stderr.setEncoding("utf8");
    own.stderr.on("data", (chunk: string) => {
      stderrTail = (stderrTail + chunk).slice(-STDERR_LIMIT);
    });
    own.stderr.on("error", () => undefined);
    child = own as unknown as SpawnedProcess;
  }

  // Everything the bridge says, in order, and whoever is waiting for the next of it.
  const queue: SDKMessage[] = [];
  let failure: Error | null = null;
  let finished = false;
  let wake: (() => void) | null = null;
  const nudge = (): void => {
    const waiting = wake;
    wake = null;
    waiting?.();
  };
  /** The first thing that went wrong; it is thrown once every message before it is read. */
  const fail = (error: Error): void => {
    failure ??= error;
    nudge();
  };

  let initialized: ((response: Record<string, unknown>) => void) | null = null;
  let initializeFailed: ((error: Error) => void) | null = null;
  const initialization = new Promise<Record<string, unknown>>((resolve, reject) => {
    initialized = resolve;
    initializeFailed = reject;
  });
  initialization.catch(() => undefined);

  const controls = new Map<string, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  let nextControl = 0;

  let stdinOpen = true;
  const write = (line: unknown): void => {
    if (!stdinOpen || child.stdin.destroyed) return;
    child.stdin.write(JSON.stringify(line) + "\n");
  };
  // When the CLI's stdin closes, as the TypeScript SDK decides it (PROTOCOL.md, "end_input"):
  // a prompt stream's end; a string prompt's, once its result is in; or return(), at once,
  // replacing a close still waiting.
  let inputEnded = false;
  const endInput = (afterResult?: boolean): void => {
    if (inputEnded && afterResult !== false) return;
    inputEnded = true;
    write({ type: "end_input", ...(afterResult === undefined ? {} : { afterResult }) });
  };

  let exited: { code: number | null; signal: string | null } | null = null;
  let drained = false;
  child.stdin.on("error", () => undefined);
  // A bridge that could not start (or broke its pipes) may never report an exit of its own.
  child.on("error", (error) => {
    // spawn's own AbortError, when the abort signal killed the bridge, is said in the SDK's words.
    fail(signal.aborted ? new AbortError("Operation aborted") : error);
    exited ??= { code: null, signal: null };
    settle();
  });

  const exitError = (code: number | null, signalName: string | null): Error | null => {
    if (signal.aborted) return new AbortError("Operation aborted");
    if (code !== null && code !== 0) {
      const tail = stderrTail.trim();
      return new Error(`Claude Code process exited with code ${code}${tail ? `. stderr: ${tail}` : ""}`);
    }
    if (signalName) return new Error(`Claude Code process terminated by signal ${signalName}`);
    return null;
  };

  let reportedExit = false;
  const lines = createInterface({ input: child.stdout });
  lines.on("line", (text) => {
    if (text.trim() === "") return;
    let line: BridgeLine;
    try {
      line = JSON.parse(text) as BridgeLine;
    } catch {
      fail(new Error(`The Rust Claude SDK bridge wrote a line that is not JSON: ${text.slice(0, 200)}`));
      child.kill("SIGTERM");
      return;
    }
    switch (line.type) {
      case "initialized":
        initialized?.(line.response);
        break;
      case "message":
        queue.push(line.message);
        nudge();
        break;
      case "hook": {
        const hook = callbacks[line.callback];
        const id = line.id;
        if (!hook) {
          write({ type: "hook_result", id, error: `No hook numbered ${line.callback}.` });
          break;
        }
        Promise.resolve()
          .then(() => hook(line.input as Parameters<HookFn>[0], line.toolUseId ?? undefined, { signal }))
          .then(
            (output) => write({ type: "hook_result", id, output }),
            (error: unknown) => write({ type: "hook_result", id, error: error instanceof Error ? error.message : String(error) }),
          );
        break;
      }
      case "control_result": {
        const pending = controls.get(line.id);
        controls.delete(line.id);
        if (line.error !== undefined) pending?.reject(new Error(line.error));
        else pending?.resolve(line.response);
        break;
      }
      case "exit": {
        reportedExit = true;
        const error = exitError(line.code, line.signal);
        if (error) fail(error);
        break;
      }
      case "error":
        initializeFailed?.(new Error(line.message));
        fail(new Error(line.message));
        break;
    }
  });

  // The end is decided once the bridge has exited and every line it wrote has been read.
  const settle = (): void => {
    if (!exited || !drained || finished) return;
    if (!reportedExit) {
      const error = exitError(exited.code, exited.signal);
      if (error) failure ??= error;
    }
    if (signal.aborted && !failure) failure = new AbortError("Operation aborted");
    finished = true;
    initializeFailed?.(failure ?? new Error("The Claude Code process ended before it was initialized."));
    for (const pending of controls.values()) pending.reject(failure ?? new Error("The Claude Code process has exited."));
    controls.clear();
    nudge();
  };
  lines.once("close", () => {
    drained = true;
    settle();
  });
  child.once("exit", (code, signalName) => {
    stdinOpen = false;
    exited = { code, signal: signalName ?? null };
    settle();
  });
  signal.addEventListener("abort", () => nudge(), { once: true });

  write({ type: "start", options: sent, ...(shape ? { hooks: shape } : {}) });

  // The prompt, as the TypeScript SDK sends it: a string is one message; a stream is read
  // while the turn runs, so a steer can arrive mid-turn.
  if (typeof prompt === "string") {
    write({ type: "user", message: userMessage(prompt) });
    endInput(true);
  } else {
    void (async () => {
      try {
        for await (const message of prompt) {
          if (inputEnded) break;
          write({ type: "user", message });
        }
      } catch (error) {
        fail(error instanceof Error ? error : new Error(String(error)));
      } finally {
        endInput();
      }
    })();
  }

  const control = (request: Record<string, unknown>): Promise<unknown> => {
    if (finished) return Promise.reject(failure ?? new Error("The Claude Code process has exited."));
    const id = `c${nextControl++}`;
    return new Promise((resolve, reject) => {
      controls.set(id, { resolve, reject });
      write({ type: "control", id, request });
    });
  };

  async function* messages(): AsyncGenerator<SDKMessage, void> {
    for (;;) {
      const next = queue.shift();
      if (next !== undefined) {
        yield next;
        continue;
      }
      if (finished) {
        if (failure) throw failure;
        return;
      }
      await new Promise<void>((resolve) => (wake = resolve));
    }
  }
  const iterator = messages();

  const query = {
    next: (...args: [] | [unknown]) => iterator.next(...(args as [])),
    return: async (value?: unknown) => {
      endInput(false);
      return iterator.return(value as undefined);
    },
    throw: async (error: unknown) => {
      endInput(false);
      return iterator.throw(error);
    },
    [Symbol.asyncIterator]() {
      return this;
    },
    async interrupt() {
      await control({ subtype: "interrupt" });
      return undefined;
    },
    async supportedModels() {
      const response = await initialization;
      return (response.models as unknown[] | undefined) ?? [];
    },
    async [CLAUDE_USAGE_METHOD](opts?: { skipBehaviors?: boolean }) {
      return control({ subtype: "get_usage", ...(opts?.skipBehaviors === undefined ? {} : { skip_behaviors: opts.skipBehaviors }) });
    },
  };
  return query as unknown as Query;
}
