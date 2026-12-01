import { spawn, spawnSync, type ChildProcessByStdio } from "node:child_process";
import type { Readable, Writable } from "node:stream";
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import type { SDKMessage, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import {
  ThreadNotFoundError,
  TurnNotEndedError,
  uuidv7,
  withoutReservedEnvironmentVariables,
  type AgentEvent,
  type AgentForkResult,
  type AgentInputAttachment,
  type AgentPrewarmTurn,
  type AgentProvider,
  type AgentProviderResumeOptions,
  type AgentProviderStartOptions,
  type AgentSessionDescription,
  type AgentSessionQuery,
  type AgentSideCallOptions,
  type InterruptibleStream,
  type RepositoryMcpServer,
} from "@eo/core";
import type { AdminMcpDispatch } from "../agentAttachments/adminDelivery.js";
import { eoMcpLaunchChoice } from "../mcp/serviceConfig.js";
import { ProcessTree, TREE_MARKER_VARIABLE } from "../process/processTree.js";
import { agentSpawnPath } from "../process/searchPath.js";
import { fencedCall, type FenceRefusal } from "./callFence.js";
import type { ClaudeProviderOptions } from "./claude.js";
import { openedFork } from "./threadFork.js";
import { alsoDropWarmCodexThread, type CodexClientOptions, type CodexSample, type CodexSampleRequest, type CodexThread, type CodexThreadOptions, type CodexTurn, type ThreadEvent } from "./codexClient.js";
import { holdCodexHome } from "./codexHome.js";
import { codexClientOptions, codexSideCallClientOptions, type CodexProviderOptions } from "./codex.js";

/**
 * EO's agent backends in Rust (rust/CORE.md, W6): `rust/eo-provider-host`, one long-lived child
 * of this process, holds every Rust adapter instance and runs their turns; this file presents it
 * as `AgentProvider`s, as `claudeRustSdk.ts` presents the Rust SDK as the SDK's `query()`. The
 * protocol is `rust/eo-provider-host/PROTOCOL.md`.
 *
 * What stays here is what is Node's to know or to do: what the turn's reads are (the admin
 * bearer, the attached servers' values, the key — read at the moment the TypeScript adapter
 * read them), the ids (`uuidv7`, the one seam the scenario harness counts on), Node's own
 * environment and search PATH, and the two judgements an adapter only delivers — the broad-search
 * nudge (KAN-126) and the work fence (EO-926) — answered when the host asks. Everything the CLI
 * sees is decided in Rust.
 */

/** The backends the host runs. Codex is not there yet (CORE.md, "Where W6 stands"). */
export type RustBackend = "claude" | "codex";

/**
 * Where `rust/eo-provider-host` is, or null.
 *
 * `EO_PROVIDER_HOST` names it; a packaged build ships it in `app-resources/provider-host/`; in the
 * source tree it is the release build, found by walking up from here, as `claudeRustBridge.ts`
 * finds the bridge.
 */
export function rustProviderHostPath(env: NodeJS.ProcessEnv = process.env, resourcesPath: string | undefined = process.resourcesPath): string | null {
  // The scenario harness names the binary here rather than in an environment the agents' CLIs
  // would inherit and the harness observes (testing/scenarioRunner.ts).
  const named = (globalThis as { __EO_PROVIDER_HOST__?: string }).__EO_PROVIDER_HOST__;
  if (named) return named;
  const binary = process.platform === "win32" ? "eo-provider-host.exe" : "eo-provider-host";
  if (env.EO_PROVIDER_HOST) return existsSync(env.EO_PROVIDER_HOST) ? env.EO_PROVIDER_HOST : null;
  if (resourcesPath) {
    const packaged = join(resourcesPath, "app-resources", "provider-host", binary);
    if (existsSync(packaged)) return packaged;
  }
  let directory = dirname(fileURLToPath(import.meta.url));
  for (let depth = 0; depth < 8; depth++) {
    const built = join(directory, "rust", "eo-provider-host", "target", "release", binary);
    if (existsSync(built)) return built;
    const parent = dirname(directory);
    if (parent === directory) break;
    directory = parent;
  }
  return null;
}

/**
 * Which backends run in the host this launch (rust/CORE.md, rule 1). Under the Tauri shell the
 * shell decides, kill switches and all (`EO_RUST=off`, `EO_RUST_PROVIDERS=off`,
 * `EO_RUST_OFF=provider-claude`, `<userData>/rust-off`), and says so in `rustOwns`
 * (`provider-claude`); this side only reads it. The Electron app keeps the TypeScript adapters
 * unless `EO_RUST_PROVIDERS=on` asks for the host, which the same switches then turn off again.
 */
export function rustProviderBackends(rustOwns: ReadonlySet<string> | undefined, env: NodeJS.ProcessEnv = process.env): Set<RustBackend> {
  const on = new Set<RustBackend>();
  if (rustOwns?.has("provider-claude") === true) on.add("claude");
  if (rustOwns?.has("provider-codex") === true) on.add("codex");
  const off = new Set((env.EO_RUST_OFF ?? "").split(",").map((name) => name.trim()));
  if (env.EO_RUST_PROVIDERS === "on" && env.EO_RUST !== "off" && !off.has("provider-claude")) on.add("claude");
  if (env.EO_RUST_PROVIDERS === "on" && env.EO_RUST !== "off" && !off.has("provider-codex")) on.add("codex");
  return on;
}

let chosen: { host: string; backends: ReadonlySet<RustBackend> } | null = null;

/** Set once by `startMain`: the host binary and the backends it runs, or null for none. */
export function useRustProviders(choice: { host: string; backends: ReadonlySet<RustBackend> } | null): void {
  chosen = choice !== null && choice.backends.size > 0 ? choice : null;
}

/** The host a backend runs in this launch, or null where its TypeScript adapter does. */
export function rustProviderHostFor(backend: string): ProviderHost | null {
  if (chosen === null || !chosen.backends.has(backend as RustBackend)) return null;
  return ProviderHost.at(chosen.host);
}

/** What `runSupervisor` asks of the run scopes the host made for its CLIs (EO-738). */
export async function rustOutOfMemory(runId: string): Promise<unknown> {
  if (chosen === null) return null;
  return ProviderHost.at(chosen.host).outOfMemory(runId);
}

type Line = Record<string, unknown> & { t: string };

interface TurnSink {
  event: (event: AgentEvent) => void;
  /** The host has sent every event; it ends the turn once the reader asks past them (`finish`). */
  over: () => void;
  end: (error: unknown) => void;
  repository?: RepositoryMcpServer | undefined;
  provider: ProviderEntry;
}

interface ProviderEntry {
  options: ClaudeProviderOptions;
}

interface RemoteQuery {
  input: { push: (message: SDKUserMessage) => void; end: () => void };
  stop: () => void;
  interrupt: () => Promise<void>;
  abort: AbortController;
}

const hosts = new Map<string, ProviderHost>();

/** Node's half of what each turn reads from this process (PROTOCOL.md, `node`). */
function nodeContext(): Record<string, unknown> {
  const { binary, supervisor } = eoMcpLaunchChoice();
  return {
    env: { ...process.env },
    execPath: process.execPath,
    cwd: process.cwd(),
    home: homedir(),
    spawnPath: agentSpawnPath(),
    eoBinary: binary,
    supervisor,
  };
}

function errorOf(error: unknown): Error {
  const said = (error ?? {}) as { kind?: string; name?: string; message?: string; threadId?: string; pids?: number[]; detail?: string; provider?: string };
  const provider = said.provider ?? "claude";
  if (said.kind === "thread_not_found") return new ThreadNotFoundError({ threadId: said.threadId ?? "", provider });
  if (said.kind === "turn_not_ended") return new TurnNotEndedError({ provider, pids: said.pids ?? [], ...(said.detail ? { detail: said.detail } : {}) });
  const thrown = new Error(said.message ?? "The provider host ended the turn.");
  // The class the TypeScript threw is said by its name (`AbortError`, `AppServerExitedError`, …).
  if (said.name && said.name !== "Error") thrown.name = said.name;
  return thrown;
}

/** The host process, one per binary, started on first use and again if it ever exits. */
export class ProviderHost {
  private child: ChildProcessByStdio<Writable, Readable, null> | null = null;
  private tree: ProcessTree | null = null;
  private nextId = 0;
  private readonly replies = new Map<number, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  private readonly turns = new Map<string, TurnSink>();
  private readonly providers = new Map<string, ProviderEntry>();
  private readonly leases = new Map<string, AdminMcpDispatch>();
  private readonly queries = new Map<string, RemoteQuery>();
  /** Codex's clients by id (`rustCodexClient`): the functions of their options, which stay here. */
  readonly codexClients = new Map<string, CodexClientOptions>();
  /** The parity test's stand-ins for the app-server, where what the host launched and sent goes. */
  readonly codexStandIns = new Map<string, CodexStandIn>();
  /** Each Codex home an app-server runs in, held for as long as it runs (`holdCodexHome`). */
  private readonly homesHeld = new Map<string, (() => void)[]>();
  private droppingWarm = false;

  /** The host's warm Codex app-server goes when this process's would (`dropWarmCodexThread`). */
  dropsWarmCodexThread(): void {
    if (this.droppingWarm) return;
    this.droppingWarm = true;
    alsoDropWarmCodexThread(() => {
      if (this.child !== null) this.send({ t: "codexDropWarm" });
    });
  }

  private constructor(readonly binary: string) {}

  static at(binary: string): ProviderHost {
    let host = hosts.get(binary);
    if (!host) {
      host = new ProviderHost(binary);
      hosts.set(binary, host);
      // The scenario harness asks every host whether it is quiet, as it asks the core host.
      const harness = globalThis as { __EO_PROVIDER_HOST__?: string; __EO_PROVIDER_HOSTS__?: Set<ProviderHost> };
      if (harness.__EO_PROVIDER_HOST__) (harness.__EO_PROVIDER_HOSTS__ ??= new Set()).add(host);
    }
    return host;
  }

  /**
   * Whether the host holds work nothing outside it can see (PROTOCOL.md, `quiet`): for the
   * scenario harness, which asks before it calls the system quiet. Null when it is not running.
   */
  async quiet(): Promise<{ busy: number; lines: number } | null> {
    if (this.child === null) return null;
    return (await this.request({ t: "quiet" }).catch(() => null)) as { busy: number; lines: number } | null;
  }

  /** A fresh id for a turn, a provider or a lease. */
  id(prefix: string): string {
    return `${prefix}${++this.nextId}`;
  }

  private started(): ChildProcessByStdio<Writable, Readable, null> {
    if (this.child) return this.child;
    // A tree of its own, ended with EO (`processTree.ts`'s exit backstop), and found by parentage
    // rather than contained, so the CLIs it starts in trees of their own are found with it.
    const marker = ProcessTree.newMarker();
    const child = spawn(this.binary, [], { env: { ...process.env, [TREE_MARKER_VARIABLE]: marker }, stdio: ["pipe", "pipe", "inherit"], windowsHide: true });
    this.child = child;
    this.tree = new ProcessTree(child, marker, { contain: false });
    child.stdin.on("error", () => undefined);
    child.on("error", (error) => this.lost(`The provider host could not start: ${error.message}`));
    child.once("exit", (code, signal) => this.lost(`The provider host exited (${signal ?? `code ${String(code)}`}).`));
    for (const provider of this.providers.keys()) this.send({ t: "provider", ...this.registration(provider) });
    createInterface({ input: child.stdout }).on("line", (text) => {
      if (text.trim() === "") return;
      let line: Line;
      try {
        line = JSON.parse(text) as Line;
      } catch {
        console.warn(`[eo] the provider host wrote a line that is not JSON: ${text.slice(0, 200)}`);
        return;
      }
      this.receive(line);
    });
    return child;
  }

  /** Every turn still open fails: the host has gone. The next use starts it again. */
  private lost(reason: string): void {
    if (this.child === null) return;
    this.child = null;
    this.tree?.dispose();
    this.tree = null;
    // A turn whose processes nobody can now vouch for is failed closed, as a survivor is
    // (`TurnNotEndedError`): the next turn on its thread must not be started beside them.
    for (const [id, sink] of [...this.turns]) {
      this.turns.delete(id);
      sink.end({ kind: "turn_not_ended", pids: [], detail: reason });
    }
    for (const [id, reply] of [...this.replies]) {
      this.replies.delete(id);
      reply.reject(new Error(reason));
    }
    for (const [id, lease] of [...this.leases]) {
      this.leases.delete(id);
      lease.release();
    }
  }

  send(line: Line): void {
    const child = this.started();
    if (!child.stdin.destroyed) child.stdin.write(JSON.stringify(line) + "\n");
  }

  request(line: Line): Promise<unknown> {
    const id = ++this.nextId;
    return new Promise((resolve, reject) => {
      this.replies.set(id, { resolve, reject });
      this.send({ ...line, id });
    });
  }

  private registrations = new Map<string, Record<string, unknown>>();

  private registration(provider: string): Record<string, unknown> {
    return this.registrations.get(provider) ?? {};
  }

  /** Registers one adapter instance: the data of its options, and which of its functions there are. */
  register(backend: RustBackend, options: ClaudeProviderOptions & { unkillableForTests?: boolean }): string {
    const provider = this.id("p");
    const registration = {
      provider,
      backend,
      options: {
        ...(options.config ? { config: options.config } : {}),
        ...(options.enableCommentTool === undefined ? {} : { enableCommentTool: options.enableCommentTool }),
        ...(options.eoMcp ? { eoMcp: options.eoMcp } : {}),
        ...(options.executablePath ? { executablePath: options.executablePath } : {}),
        ...(options.processGraceMs === undefined ? {} : { processGraceMs: options.processGraceMs }),
        searchNudge: options.searchNudge !== undefined,
        remoteQuery: options.runQuery !== undefined,
        unkillable: options.unkillableForTests === true,
      },
    };
    this.registrations.set(provider, registration);
    this.providers.set(provider, { options });
    this.send({ t: "provider", ...registration });
    return provider;
  }

  openTurn(id: string, sink: TurnSink): void {
    this.turns.set(id, sink);
  }

  lease(dispatch: AdminMcpDispatch | null): { id: string; environment: Record<string, string> } | null {
    if (dispatch === null) return null;
    const id = this.id("l");
    this.leases.set(id, dispatch);
    return { id, environment: dispatch.environment };
  }

  outOfMemory(runId: string): Promise<unknown> {
    if (this.child === null) return Promise.resolve(null);
    return this.request({ t: "outOfMemory", runId }).catch(() => null);
  }

  /** A one-shot answer (PROTOCOL.md, "One-shot modes"): what the interface asks synchronously. */
  once(mode: "describe" | "skills-section", input: unknown): unknown {
    const ran = spawnSync(this.binary, [mode], { input: JSON.stringify(input), encoding: "utf8", windowsHide: true });
    if (ran.status !== 0) throw new Error(`The provider host could not answer ${mode}: ${ran.stderr || String(ran.error ?? ran.status)}`);
    return JSON.parse(ran.stdout) as unknown;
  }

  /** The parity test's seams on the host's side. */
  test(op: "recordScopes" | "scopesReport" | "restoreScopes"): Promise<unknown> {
    return this.request({ t: "test", op });
  }

  private answer(id: unknown, work: () => unknown): void {
    void Promise.resolve()
      .then(work)
      .then(
        (value) => this.send({ t: "answer", id, value: value ?? null }),
        (error: unknown) => this.send({ t: "answer", id, error: error instanceof Error ? error.message : String(error) }),
      );
  }

  private receive(line: Line): void {
    switch (line.t) {
      case "ready":
        return;
      case "event":
        this.turns.get(line["turn"] as string)?.event(line["event"] as AgentEvent);
        return;
      case "over":
        this.turns.get(line["turn"] as string)?.over();
        return;
      case "end": {
        const id = line["turn"] as string;
        const sink = this.turns.get(id);
        this.turns.delete(id);
        this.send({ t: "done", turn: id });
        sink?.end(line["error"]);
        return;
      }
      case "reply": {
        const id = line["id"] as number;
        const reply = this.replies.get(id);
        this.replies.delete(id);
        if (line["error"] !== undefined) reply?.reject(new Error(String(line["error"])));
        else reply?.resolve(line["value"]);
        return;
      }
      case "release": {
        const id = line["lease"] as string;
        this.leases.get(id)?.release();
        this.leases.delete(id);
        return;
      }
      case "codexAfterTurn": {
        const id = line["client"] as string;
        const client = this.codexClients.get(id);
        client?.afterTurn?.();
        return;
      }
      case "codexUnmapped":
        this.codexClients.get(line["client"] as string)?.onUnmappedNotification?.(line["notification"] as never);
        return;
      case "codexHomeHeld": {
        const home = line["home"] as string;
        if (line["held"] === true) {
          this.homesHeld.set(home, [...(this.homesHeld.get(home) ?? []), holdCodexHome(home)]);
        } else {
          const held = this.homesHeld.get(home) ?? [];
          held.shift()?.();
          if (held.length === 0) this.homesHeld.delete(home);
        }
        return;
      }
      case "appServerLaunch": {
        const standIn = this.codexStandIns.get(line["client"] as string);
        standIn?.launches.push({ command: line["command"] as string, args: line["args"] as string[], options: { stdio: ["pipe", "pipe", "pipe"], env: line["env"] as Record<string, string>, windowsHide: true }, pid: (line["pid"] as number | null) ?? undefined });
        return;
      }
      case "appServerSent": {
        const standIn = this.codexStandIns.get(line["client"] as string);
        standIn?.sent.push(JSON.parse(line["line"] as string) as Record<string, unknown>);
        return;
      }
      case "unmapped": {
        const entry = this.providers.get(line["provider"] as string);
        entry?.options.onUnmappedMessage?.(line["message"] as SDKMessage);
        return;
      }
      case "ask":
        this.asked(line);
        return;
      case "query":
        this.openQuery(line);
        return;
      case "queryInput":
        this.queries.get(line["query"] as string)?.input.push(line["message"] as SDKUserMessage);
        return;
      case "queryInputEnd": {
        const query = this.queries.get(line["query"] as string);
        if (line["afterResult"] === false) query?.stop();
        else query?.input.end();
        return;
      }
      case "queryAbort":
        this.queries.get(line["query"] as string)?.abort.abort();
        return;
      default:
        console.warn(`[eo] the provider host said something this side does not know: ${line.t}`);
    }
  }

  private asked(line: Line): void {
    const args = (line["args"] ?? {}) as Record<string, unknown>;
    switch (line["q"]) {
      case "uuid":
        this.answer(line["id"], () => uuidv7());
        return;
      case "searchNudge":
        this.answer(line["id"], async () => {
          const sink = this.turns.get(args["turn"] as string);
          const server = sink?.repository;
          const nudge = sink?.provider.options.searchNudge;
          if (!server || !nudge || !server.answers || !server.knows) return null;
          return nudge({ tool: args["tool"] as string, input: args["input"], answers: server.answers, knows: server.knows, qualify: (tool) => `mcp__${server.name}__${tool}`, root: args["root"] as string });
        });
        return;
      case "fencedCall":
        this.answer(line["id"], () =>
          fencedCall(args["tool"] as string, args["input"], args["fence"] as never, typeof args["cwd"] === "string" ? args["cwd"] : undefined).catch(
            (error: unknown): FenceRefusal => ({
              rule: "push_unverified",
              call: args["tool"] as string,
              reason: `EO refused this call: its fence could not check it (${error instanceof Error ? error.message : String(error)}).`,
            }),
          ),
        );
        return;
      case "codexConfigGuard":
        this.answer(line["id"], () => this.codexClients.get(args["client"] as string)?.configGuard?.(args["config"] as Record<string, unknown>) ?? null);
        return;
      case "queryInterrupt":
        this.answer(line["id"], () => this.queries.get(args["query"] as string)?.interrupt());
        return;
      default:
        this.send({ t: "answer", id: line["id"], error: `No question ${String(line["q"])}.` });
    }
  }

  /**
   * The parity test's seam (`runQuery`): the options the Rust adapter built, handed to the
   * proof's stand-in for the SDK as the TypeScript adapter hands them to `sdk.query`, with the
   * hooks as functions that call back into the host.
   */
  private openQuery(line: Line): void {
    const id = line["query"] as string;
    const entry = this.providers.get(line["provider"] as string);
    const runQuery = entry?.options.runQuery;
    if (!runQuery) {
      this.send({ t: "queryEnd", query: id, error: "No runQuery to open this query on." });
      return;
    }
    const abort = new AbortController();
    const options: Record<string, unknown> = { ...(line["options"] as Record<string, unknown>) };
    const plan = (line["hooks"] as { PreToolUse?: { matcher?: string; callbacks: number }[] } | undefined)?.PreToolUse;
    if (plan) {
      let next = 0;
      options["hooks"] = {
        PreToolUse: plan.map((matcher) => ({
          ...(matcher.matcher === undefined ? {} : { matcher: matcher.matcher }),
          hooks: Array.from({ length: matcher.callbacks }, () => {
            const callback = next++;
            return (input: unknown, toolUseId?: string) => this.request({ t: "hook", query: id, callback, input, toolUseId: toolUseId ?? null });
          }),
        })),
      };
    }
    options["abortController"] = abort;
    options["spawnClaudeCodeProcess"] = () => {
      throw new Error("The provider host spawns its CLIs itself: a stand-in that spawns one is driven against a stub CLI instead.");
    };
    const pending: SDKUserMessage[] = [];
    let ended = false;
    let wake: (() => void) | null = null;
    const nudge = () => {
      const waiting = wake;
      wake = null;
      waiting?.();
    };
    async function* prompt(): AsyncGenerator<SDKUserMessage> {
      for (;;) {
        const next = pending.shift();
        if (next !== undefined) {
          yield next;
          continue;
        }
        if (ended) return;
        await new Promise<void>((resolve) => (wake = resolve));
      }
    }
    const query = (runQuery as unknown as (params: { prompt: AsyncIterable<SDKUserMessage>; options: Record<string, unknown> }) => AsyncIterable<SDKMessage> & { interrupt?: () => Promise<unknown> })({
      prompt: prompt(),
      options,
    });
    const iterator = query[Symbol.asyncIterator]();
    let stopped = false;
    this.queries.set(id, {
      input: {
        push: (message) => {
          pending.push(message);
          nudge();
        },
        end: () => {
          ended = true;
          nudge();
        },
      },
      stop: () => {
        stopped = true;
        ended = true;
        nudge();
        void Promise.resolve(iterator.return?.()).catch(() => undefined);
      },
      interrupt: async () => {
        await query.interrupt?.();
      },
      abort,
    });
    void (async () => {
      try {
        for (;;) {
          const next = await iterator.next();
          if (next.done || stopped) break;
          this.send({ t: "queryMessage", query: id, message: next.value });
        }
        this.send({ t: "queryEnd", query: id });
      } catch (error) {
        this.send({ t: "queryEnd", query: id, error: stopped ? null : error instanceof Error ? error.message : String(error) });
      }
      // Kept: what the adapter says into the query after its stand-in stopped reading still
      // reaches the prompt a proof reads afterwards, as the TypeScript adapter's open input does.
    })();
  }
}

/**
 * One turn the host runs, as the stream the supervisor reads: built on the first read, a steer or
 * an interrupt, as the TypeScript adapter's `deferred` builds its turn.
 */
class HostTurn implements InterruptibleStream<AgentEvent> {
  private readonly queue: AgentEvent[] = [];
  private ended: { error: unknown } | null = null;
  /** Whether the host has sent every event, and whether the reader has been seen past them. */
  private over = false;
  private finished = false;
  /** Whether the reader has asked for an event: what opens the turn's own query (`read`). */
  private reading = false;
  /** How many events the reader has had, which a steer or an interrupt is said beside. */
  private received = 0;
  private wake: (() => void) | null = null;
  private opened = false;
  private returned: Promise<void> | null = null;
  readonly id: string;

  constructor(
    private readonly host: ProviderHost,
    private readonly entry: ProviderEntry,
    private readonly build: (id: string) => Line,
    private readonly signal: AbortSignal | undefined,
    private readonly repository: RepositoryMcpServer | undefined,
  ) {
    this.id = host.id("t");
  }

  /** Sends the turn to the host, once: on the first read, steer or interrupt, or when asked. */
  open(): void {
    if (this.opened) return;
    this.opened = true;
    this.host.openTurn(this.id, {
      event: (event) => {
        this.queue.push(event);
        this.nudge();
      },
      over: () => {
        this.over = true;
        this.nudge();
      },
      end: (error) => {
        this.ended = { error };
        this.nudge();
      },
      repository: this.repository,
      provider: this.entry,
    });
    const line = this.build(this.id);
    const aborted = this.signal?.aborted === true;
    this.host.send({ ...line, ...(aborted ? { aborted: true } : {}) });
    this.signal?.addEventListener("abort", () => this.host.send({ t: "abort", turn: this.id }), { once: true });
  }

  private nudge(): void {
    const waiting = this.wake;
    this.wake = null;
    waiting?.();
  }

  [Symbol.asyncIterator](): AsyncIterator<AgentEvent> {
    return {
      next: async () => {
        this.open();
        if (!this.reading) {
          this.reading = true;
          this.host.send({ t: "read", turn: this.id });
        }
        for (;;) {
          const event = this.queue.shift();
          if (event !== undefined) {
            this.received += 1;
            return { done: false, value: event };
          }
          if (this.ended) {
            if (this.ended.error) throw errorOf(this.ended.error);
            return { done: true, value: undefined };
          }
          // Read past the last event: the turn's `finally`, which ends its processes and lets
          // its bearers go, runs now, as the TypeScript adapter's did.
          if (this.over && !this.finished) {
            this.finished = true;
            this.host.send({ t: "finish", turn: this.id });
          }
          await new Promise<void>((resolve) => (this.wake = resolve));
        }
      },
      return: async (value?: unknown) => {
        if (!this.opened) return { done: true, value: value as AgentEvent };
        this.returned ??= (async () => {
          if (!this.ended) this.host.send({ t: "return", turn: this.id });
          while (!this.ended) await new Promise<void>((resolve) => (this.wake = resolve));
          const error = this.ended.error as { kind?: string } | undefined;
          if (error?.kind === "turn_not_ended") throw errorOf(error);
        })();
        await this.returned;
        return { done: true, value: value as AgentEvent };
      },
    };
  }

  async interrupt(): Promise<void> {
    this.open();
    if (this.ended) return;
    await this.host.request({ t: "interrupt", turn: this.id, received: this.received }).catch(() => undefined);
  }

  async steer(message: string, attachments?: AgentInputAttachment[]): Promise<boolean> {
    this.open();
    if (this.ended) return false;
    const took = await this.host.request({ t: "steer", turn: this.id, message, ...(attachments ? { attachments } : {}), uuid: uuidv7(), received: this.received }).catch(() => false);
    return took === true;
  }
}

/** The fields of a turn's options that are data, as the host reads them. */
function turnData(opts: object): Record<string, unknown> {
  const data: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(opts)) {
    if (typeof value === "function" || key === "signal" || key === "windDown") continue;
    if (key === "repositoryMcp" && value) {
      const { knows, ...rest } = value as RepositoryMcpServer;
      data[key] = { ...rest, knows: knows !== undefined };
      continue;
    }
    data[key] = value;
  }
  return data;
}

/**
 * The Claude adapter, run in the provider host: the same `ClaudeProviderOptions` the TypeScript
 * adapter takes. Only the parity test passes `runQuery`; a seam that replaces how the CLI's
 * process is spawned (`turnProcesses`) or where the settings files are read from
 * (`settingsReader`) has no counterpart across the link and is refused, never dropped.
 */
export function rustClaudeProvider(host: ProviderHost, options: ClaudeProviderOptions & { unkillableForTests?: boolean } = {}): AgentProvider {
  if (options.turnProcesses || options.settingsReader || options.sdk) {
    throw new Error("The Rust Claude adapter cannot take the turnProcesses, settingsReader or sdk seams: they replace what runs in the provider host.");
  }
  const provider = host.register("claude", options);
  const entry: ProviderEntry = { options };
  const enableCommentTool = options.enableCommentTool ?? options.eoMcp?.enableCommentTool ?? false;

  /** What the TypeScript adapter read when it built a turn, in its order: the bearer, the attached values, the key. */
  const reads = (cwd: string | undefined, variables: Readonly<Record<string, string>> | undefined) => {
    const admin = options.admin?.(cwd) ?? null;
    const attached = options.attachmentEnv?.(withoutReservedEnvironmentVariables(variables ?? {}));
    const apiKey = options.apiKey?.() ?? null;
    return { lease: host.lease(admin), attached: attached ?? null, apiKey };
  };

  const skillsSection = (input: Record<string, unknown>, report: ((section: string) => void) | undefined): void => {
    if (!report) return;
    report(host.once("skills-section", input) as string);
  };

  const resumed = (threadId: string, message: string, opts: AgentProviderResumeOptions | undefined, fork: boolean): InterruptibleStream<AgentEvent> => {
    skillsSection({ kind: "resume", toolDirectory: opts?.toolDirectory ?? null, ...(opts?.skillsBefore ? { skillsBefore: opts.skillsBefore } : {}) }, opts?.onSkillsSection);
    return new HostTurn(
      host,
      entry,
      (turn) => ({ t: "resume", provider, turn, threadId, message, fork, opts: turnData(opts ?? {}), node: nodeContext(), ...reads(opts?.cwd, opts?.environmentVariables), uuid: uuidv7() }),
      opts?.signal,
      opts?.repositoryMcp,
    );
  };

  return {
    start(opts: AgentProviderStartOptions): InterruptibleStream<AgentEvent> {
      skillsSection({ kind: "start", toolDirectory: opts.toolDirectory ?? null }, opts.onSkillsSection);
      return new HostTurn(
        host,
        entry,
        (turn) => ({ t: "start", provider, turn, opts: turnData(opts), node: nodeContext(), ...reads(opts.cwd, opts.environmentVariables), uuid: uuidv7() }),
        opts.signal,
        opts.repositoryMcp,
      );
    },

    resume(threadId: string, message: string, opts?: AgentProviderResumeOptions): InterruptibleStream<AgentEvent> {
      return resumed(threadId, message, opts, false);
    },

    fork(threadId: string, message: string, opts?: AgentProviderResumeOptions): Promise<AgentForkResult> {
      return openedFork(threadId, resumed(threadId, message, opts, true));
    },

    prewarm(turn: AgentPrewarmTurn): void {
      const cwd = turn.kind === "start" ? turn.cwd : turn.cwd;
      host.send({ t: "prewarm", provider, opts: turnData(turn), node: nodeContext(), ...reads(cwd, turn.environmentVariables) });
    },

    dropWarm(): void {
      host.send({ t: "dropWarm", provider });
    },

    async *sideCall(opts: AgentSideCallOptions): AsyncIterable<AgentEvent> {
      const turn = new HostTurn(host, entry, (id) => ({ t: "sideCall", provider, turn: id, opts: turnData(opts), node: nodeContext(), apiKey: options.apiKey?.() ?? null }), opts.signal, undefined);
      // Opened before the wind-down is listened for, as the TypeScript opens its query first.
      turn.open();
      const windDown = () => void host.send({ t: "windDown", turn: turn.id });
      if (opts.windDown?.aborted) windDown();
      else opts.windDown?.addEventListener("abort", windDown, { once: true });
      try {
        yield* turn;
      } finally {
        opts.windDown?.removeEventListener("abort", windDown);
      }
    },

    describeSession(turn: AgentSessionQuery): AgentSessionDescription {
      return host.once("describe", {
        options: { ...(options.config ? { config: options.config } : {}), enableCommentTool, ...(options.eoMcp ? { eoMcp: options.eoMcp } : {}), ...(options.executablePath ? { executablePath: options.executablePath } : {}) },
        turn: turnData(turn),
        node: nodeContext(),
      }) as AgentSessionDescription;
    },
  };
}

/** The parity test's stand-in for the app-server (`testing/fakeCodexAppServer.ts`), as its spawn carries it. */
interface CodexStandIn {
  program: string;
  scenario: string;
  launches: { command: string; args: readonly string[]; options: Record<string, unknown>; pid: number | undefined }[];
  sent: Record<string, unknown>[];
  unkillable?: boolean;
}

/** The thread options as data: the scope and the rest, as the host reads them. */
function threadData(options: CodexThreadOptions): Record<string, unknown> {
  return JSON.parse(JSON.stringify(options)) as Record<string, unknown>;
}

/**
 * Codex's app-server client, run in the provider host (rust/CORE.md, W6): the same surface as
 * `CodexClient` — threads started, resumed and forked, turns streamed, steered and interrupted,
 * threads sampled, the one warm app-server — for the TypeScript Codex adapter to drive, as the
 * Claude adapter drove `eo-claude-bridge`. The app-server is spawned, spoken to and ended in
 * Rust; what stays here are the functions of the options (`afterTurn`, `configGuard`,
 * `onUnmappedNotification`) and the Codex homes it holds (`holdCodexHome`), which the sweep reads.
 */
export function rustCodexClient(host: ProviderHost, options: CodexClientOptions): Pick<CodexThread, never> & {
  startThread: (threadOptions?: CodexThreadOptions) => CodexThread;
  resumeThread: (threadId: string, threadOptions?: CodexThreadOptions) => CodexThread;
  forkThread: (threadId: string, threadOptions?: CodexThreadOptions) => CodexThread;
  prewarm: (resumeId: string | null, threadOptions: CodexThreadOptions, warmKey?: string) => void;
  sampleThread: (threadId: string, threadOptions: CodexThreadOptions, request: CodexSampleRequest) => Promise<CodexSample>;
} {
  host.dropsWarmCodexThread();
  const client = host.id("c");
  host.codexClients.set(client, options);
  const standIn = (options.spawn as { standIn?: CodexStandIn } | undefined)?.standIn;
  if (standIn) host.codexStandIns.set(client, standIn);
  if (options.spawn && !standIn) throw new Error("The Rust Codex client cannot take a spawn seam: the app-server is spawned in the provider host.");
  host.send({
    t: "codexClient",
    client,
    options: {
      ...(options.executablePath ? { executablePath: options.executablePath } : {}),
      ...(options.config ? { config: options.config } : {}),
      ...(options.env ? { env: options.env } : {}),
      ...(options.perTurnEnv ? { perTurnEnv: options.perTurnEnv } : {}),
      ...(options.shutdownGraceMs === undefined ? {} : { shutdownGraceMs: options.shutdownGraceMs }),
      ...(options.killGraceMs === undefined ? {} : { killGraceMs: options.killGraceMs }),
      configGuard: options.configGuard !== undefined,
      afterTurn: options.afterTurn !== undefined,
    },
    node: nodeContext(),
    ...(standIn ? { fake: { node: process.execPath, program: standIn.program, scenario: standIn.scenario, ...(standIn.unkillable ? { unkillable: true } : {}) } } : {}),
  });
  const entry: ProviderEntry = { options: {} };
  const thread = (resumeId: string | null, threadOptions: CodexThreadOptions): CodexThread => ({
    runStreamed: async (input, turnOptions = {}) => {
      const turn = new HostTurn(
        host,
        entry,
        (id) => ({
          t: "codexTurn",
          client,
          turn: id,
          resumeId,
          thread: threadData(threadOptions),
          input,
          ...(turnOptions.outputSchema === undefined ? {} : { outputSchema: turnOptions.outputSchema }),
          ...(turnOptions.warmKey === undefined ? {} : { warmKey: turnOptions.warmKey }),
        }),
        turnOptions.signal,
        undefined,
      );
      // Built now, as `runStreamed` builds its turn; run at the first read.
      turn.open();
      const reader = turn[Symbol.asyncIterator]() as unknown as AsyncIterator<ThreadEvent>;
      const events: AsyncGenerator<ThreadEvent> = {
        next: () => reader.next(),
        return: async (value?: unknown) => (await reader.return?.(value)) ?? { done: true, value: undefined },
        throw: async (error?: unknown) => {
          await reader.return?.();
          throw error;
        },
        [Symbol.asyncIterator]() {
          return this;
        },
        [Symbol.asyncDispose]: async () => undefined,
      } as AsyncGenerator<ThreadEvent>;
      return { events, interrupt: () => turn.interrupt(), steer: (message: string) => turn.steer(message) } satisfies CodexTurn;
    },
  });
  return {
    startThread: (threadOptions = {}) => thread(null, threadOptions),
    resumeThread: (threadId, threadOptions = {}) => thread(threadId, threadOptions),
    forkThread: (threadId, threadOptions = {}) => thread(threadId, { ...threadOptions, fork: true }),
    prewarm: (resumeId, threadOptions, warmKey) => {
      host.send({ t: "codexPrewarm", client, resumeId, thread: threadData(threadOptions), ...(warmKey === undefined ? {} : { warmKey }) });
    },
    sampleThread: async (threadId, threadOptions, request) => {
      const id = host.id("s");
      const { signal, ...asked } = request;
      const abort = () => host.send({ t: "abort", turn: id });
      signal?.addEventListener("abort", abort, { once: true });
      try {
        const answer = (await host.request({ t: "codexSample", client, turn: id, threadId, thread: threadData(threadOptions), request: asked, ...(signal?.aborted ? { aborted: true } : {}) })) as { sample?: CodexSample; error?: unknown };
        if (answer.error !== undefined) throw errorOf(answer.error);
        return answer.sample as CodexSample;
      } finally {
        signal?.removeEventListener("abort", abort);
        host.send({ t: "done", turn: id });
      }
    },
  };
}

/** The Codex adapter's options with its clients in the provider host. */
export function withRustCodexClient(host: ProviderHost, options: CodexProviderOptions): CodexProviderOptions {
  return {
    ...options,
    createCodex: (...args: Parameters<NonNullable<CodexProviderOptions["createCodex"]>>) => rustCodexClient(host, codexClientOptions(options, ...args)),
    createSideCallCodex: (catalogPath: string) => rustCodexClient(host, codexSideCallClientOptions(options, catalogPath)),
  };
}
