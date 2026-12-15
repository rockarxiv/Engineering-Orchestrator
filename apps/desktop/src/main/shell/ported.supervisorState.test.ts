import { LOCAL_PERSON_ID, type Item } from "@eo/core";
import { sql } from "drizzle-orm";
import { lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { createChangeAnnouncers } from "../changeAnnouncers.js";
import { coalesceLatestPerKey, coalescePerKey } from "../coalesce.js";
import type { Db, DbHandle } from "../db/client.js";
import { onCommentPosted } from "../db/commentEvents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { onPush } from "../ipc/push.js";
import { createPlanUsageStore } from "../planUsage/store.js";
import { createSideCallSlots } from "../sideCalls/slots.js";
import { createWaitUntil } from "../supervisor/coreBuiltins.js";
import { folderWorkspaceKind } from "../supervisor/folderKind.js";
import { blockedByActiveRunRefusal, createItemLock, type ItemHold } from "../supervisor/itemLock.js";
import { createLiveDrafts } from "../supervisor/liveDrafts.js";
import { noneWorkspaceKind } from "../supervisor/noneKind.js";
import {
  heldByBlockedRuntimes,
  isSignInStop,
  runtimeHoldNote,
  runtimeLabel,
  runtimeLimitHoldNote,
  runtimeLimitHoldPrefix,
  runtimeLimitMessage,
  runtimeLimitStopNote,
  runtimeOf,
  runtimeSignInMessage,
  runtimeSignInStopNote,
  signInStopError,
  toldOfRuntimeHold,
  withoutBlockedRuntimes,
  type HeldItem,
} from "../supervisor/runtimeBlocks.js";
import { scratchWorkspaceKind } from "../supervisor/scratchKind.js";
import { createSuggestedReplies } from "../supervisor/suggestedReplies.js";
import { fakeWorkspaceKind, installedKinds, kindsPreparing, preparedIn, preparingAt, type FakeWorkspaceKindOptions } from "../supervisor/testWorkspaceKinds.js";
import { createUsageTally, sessionTotalBefore } from "../supervisor/usageTally.js";
import {
  currentWatch,
  currentWatchViews,
  hasQuietCheck,
  itemWatchView,
  markCheckInFlight,
  ownerMention,
  recordQuietCheck,
  waitingLine,
  watchArrival,
  watchesHeld,
  watchHold,
  watchingUntil,
  watchRoundTrips,
} from "../supervisor/watches.js";
import type { ReleaseRequest, WorkspaceKind } from "../supervisor/workspaceKind.js";
import { holdTo } from "../testing/portedRecorder.js";
import { askedOf, beginRecording, endRecording, inUnported, json, steadied, type Answer, type Asked } from "../testing/unportedRecorder.js";

/**
 * W7d, S2 (rust/W7D.md): the supervisor's state and timer helpers, recorded function by function
 * for rust/eo-core/src/core/supervisor, as `ported.trials.test.ts` records the trials.
 *
 * Two kinds of recording. A **script** makes one of the in-memory objects (`createUsageTally`,
 * `createPlanUsageStore`, `createItemLock`, the coalescers, `createChangeAnnouncers`,
 * `createLiveDrafts`, `createSideCallSlots`, `createSuggestedReplies`) under Vitest's fake timers,
 * and records each step — a method called, or `advance` moving the timers — with what it
 * returned and what the object said while it ran (`events`: runs, pushes, deltas, grants,
 * suggestions), microtasks flushed after each. apps/shell replays a script on the core's virtual
 * time, moving it timer by timer as `advanceTimersByTime` does.
 *
 * A **case** arranges rows, and for the workspace kinds a directory tree under a fresh root, then
 * calls one function after another with the clock stopped, recording each call's arguments, what
 * it returned or threw, the questions it asked of functions not ported yet
 * (`testing/unportedRecorder.ts`) with their answers, the comments it announced, the pushes it
 * made, and the tree after it. The root is written `<root>`; the six random characters of a
 * scratch directory made by `mkdtemp` are written `XXXXXX` in what a call returned and in the tree.
 */

vi.mock("../db/repos/itemWatchesRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/transitionsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/commentsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/runsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/itemsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../db/repos/pipelineStepsRepo.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../policy/personBudget.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
vi.mock("../supervisor/workspaceResolution.js", async (importOriginal) => (await import("../testing/unportedRecorder.js")).wrapModule(await importOriginal<object>()));
// Only `filesUnder` is asked: it walks a directory asynchronously, so its answer is written down
// once it has one. The rest of `workspaceFiles.ts` is ported.
vi.mock("../supervisor/workspaceFiles.js", async (importOriginal) => {
  const original = await importOriginal<typeof import("../supervisor/workspaceFiles.js")>();
  const { askedOf: asked } = await import("../testing/unportedRecorder.js");
  return {
    ...original,
    filesUnder: async (...args: Parameters<typeof original.filesUnder>) => {
      const found = await original.filesUnder(...args);
      return asked("filesUnder", (..._asked: Parameters<typeof original.filesUnder>) => found)(...args);
    },
  };
});
// Only `dispatchBlockers` is asked of the engine: the supervisor's tick hands it eo-engine's.
vi.mock("@eo/engine", async (importOriginal) => {
  const original = await importOriginal<typeof import("@eo/engine")>();
  const { wrapModule } = await import("../testing/unportedRecorder.js");
  return { ...original, dispatchBlockers: wrapModule({ dispatchBlockers: original.dispatchBlockers }).dispatchBlockers };
});

const NOW = 1_750_000_000_000;
const id = (n: number): string => `01900000-0000-7000-8000-${n.toString(16).padStart(12, "0")}`;

const PROJECT = id(0x91);
const OWNER = id(0xa1);
const ASSIGNEE = id(0xa2);
const TYPE = id(0x71);
const PIPE = id(0x51);
const S_WATCH = id(0x61);
const S_BUILD = id(0x62);
const S_WAIT = id(0x63);
const AGENT = id(0xe1);
const ITEM = (n: number): string => id(0x1000 + n);
const COMMENT = (n: number): string => id(0x2000 + n);
const RUN = (n: number): string => id(0x4000 + n);
const MOVE = (n: number): string => id(0x5000 + n);
const WATCH = (n: number): string => id(0x6000 + n);
const FOLDER_WS = id(0x81);
const MISSING = id(0xfff);

/** Every table the functions, and what they post or read through, touch. */
const TABLES = [
  "app_settings",
  "people",
  "projects",
  "item_types",
  "agents",
  "pipelines",
  "pipeline_steps",
  "items",
  "transitions",
  "item_watches",
  "comments",
  "comment_mentions",
  "attachments",
  "jira_comment_links",
  "outbox",
  "runs",
  "run_events",
];

/** What the functions write through the store, held to the TypeScript's rows. */
const WRITTEN = ["runs", "run_events", "comments", "comment_mentions", "outbox"];

type Rows = ReturnType<typeof rows>;

function rows(db: Db) {
  return {
    base(): void {
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${LOCAL_PERSON_ID}, 'You', 1, 0)`);
      db.run(sql`INSERT INTO people (id, name, created_at, is_admin) VALUES (${OWNER}, 'Olive', 1, 0)`);
      db.run(sql`INSERT INTO projects (id, name, key_prefix, created_at, updated_at, owner_id) VALUES (${PROJECT}, 'Shop', 'SHOP', 1, 1, ${OWNER})`);
      db.run(
        sql`INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
            VALUES (${TYPE}, ${PROJECT}, 'developer', 'story', 'Story', 'Stories', 0, '[]', '{}', 1)`,
      );
      db.run(sql`INSERT INTO pipelines (id, project_id, name, created_at, updated_at) VALUES (${PIPE}, ${PROJECT}, 'Delivery', 1, 1)`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type) VALUES (${S_WATCH}, ${PIPE}, 0, 'Watch CI', 'builtin')`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, inputs) VALUES (${S_BUILD}, ${PIPE}, 1, 'Report', 'agent', ${JSON.stringify({ outputs: "report.md, data/q3.csv\n../escape.txt\n\n missing.pdf ,/abs/elsewhere.txt" })})`);
      db.run(sql`INSERT INTO pipeline_steps (id, pipeline_id, position, name, type) VALUES (${S_WAIT}, ${PIPE}, 2, 'Wait', 'builtin')`);
      db.run(
        sql`INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled, updated_at) VALUES (${AGENT}, 'Builder', 'implementer', 'claude', 'm', 'x', '{}', 1, 0)`,
      );
    },
    item(n: number, fields: { stepId?: string; projectId?: string | null; assigneeId?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO items (id, key, type_id, title, body, project_id, spec, pipeline_id, step_id, assignee_id, created_at, updated_at)
            VALUES (${ITEM(n)}, ${`SHOP-${n}`}, ${TYPE}, ${`Item ${n}`}, 'Body', ${fields.projectId === undefined ? PROJECT : fields.projectId}, '{}', ${PIPE},
                    ${fields.stepId ?? S_WATCH}, ${fields.assigneeId ?? null}, 20, 20)`,
      );
    },
    move(n: number, itemN: number, to: string, ts: number, reason: string | null = null): void {
      db.run(
        sql`INSERT INTO transitions (id, item_id, from_step_id, to_step_id, actor, reason, ts) VALUES (${MOVE(n)}, ${ITEM(itemN)}, ${S_BUILD}, ${to}, 'human', ${reason}, ${ts})`,
      );
    },
    watch(n: number, itemN: number, fields: { stepId?: string; initiationId?: string | null; startedAt?: number; nextCheckAt?: number; checks?: number; failures?: number; lastError?: string | null } = {}): void {
      db.run(
        sql`INSERT INTO item_watches (id, item_id, step_id, initiation_id, started_at, last_checked_at, next_check_at, checks, consecutive_failures, last_error, posted_news_ids, updated_at)
            VALUES (${WATCH(n)}, ${ITEM(itemN)}, ${fields.stepId ?? S_WATCH}, ${fields.initiationId === undefined ? `initial:${ITEM(itemN)}:${S_WATCH}` : fields.initiationId},
                    ${fields.startedAt ?? NOW - 3_600_000}, ${NOW - 60_000}, ${fields.nextCheckAt ?? NOW + 600_000}, ${fields.checks ?? 3}, ${fields.failures ?? 0}, ${fields.lastError ?? null}, '[]', 0)`,
      );
    },
    comment(n: number, itemN: number, authorType: string, createdAt: number): void {
      db.run(
        sql`INSERT INTO comments (id, item_id, author_type, author_id, run_id, body, kind, attachments, pinned, created_at)
            VALUES (${COMMENT(n)}, ${ITEM(itemN)}, ${authorType}, ${authorType === "engine" ? null : LOCAL_PERSON_ID}, NULL, ${`Comment ${n}`}, 'note', '[]', 0, ${createdAt})`,
      );
    },
    run(n: number, itemN: number, fields: { status?: string; startedAt?: number | null; cwd?: string | null; stepId?: string } = {}): void {
      db.run(
        sql`INSERT INTO runs (id, item_id, agent_id, action, step_id, status, cwd, started_at, updated_at)
            VALUES (${RUN(n)}, ${ITEM(itemN)}, ${AGENT}, 'implement', ${fields.stepId ?? S_BUILD}, ${fields.status ?? "running"}, ${fields.cwd ?? null},
                    ${fields.startedAt === undefined ? NOW - 600_000 : fields.startedAt}, 0)`,
      );
    },
  };
}

/** An item as the supervisor holds one: the fields these functions read. */
const item = (n: number, fields: Partial<Record<keyof Item, unknown>> = {}) => ({
  id: ITEM(n),
  key: `SHOP-${n}`,
  projectId: PROJECT,
  pipelineId: PIPE,
  stepId: S_WATCH,
  workspaceId: null,
  assigneeId: null,
  createdBy: null,
  previewAt: null,
  spec: {},
  ...fields,
});

const WATCH_SETTINGS = { intervalMinutes: 10, giveUpAfterHours: 2 };
const stepRow = (stepId: string, type: string, watch: unknown, extra: Record<string, unknown> = {}) => ({ id: stepId, pipelineId: PIPE, name: "Step", type, agentId: null, watch, ...extra });

// ── Scripts: the in-memory objects, under fake timers ───────────────

interface Step {
  op: string;
  args?: unknown[];
}

interface Script {
  what: string;
  object: string;
  options?: Record<string, unknown>;
  steps: Step[];
}

interface RecordedStep {
  op: string;
  args: unknown[];
  returned?: unknown;
  undefined?: true;
  threw?: string;
  events: unknown[];
}

type Driver = (op: string, args: unknown[]) => unknown;

const quota = (window: string, status: string, fields: Record<string, unknown> = {}) => ({ type: "quota", provider: "claude", window, status, ...fields });

/** A turn's stream a test controls: what it yields, when it ends, and whether it was let go. */
class FakeStream {
  private readonly queue: ({ value: unknown } | { done: true } | { error: string })[] = [];
  private waiting: ((entry: { value: unknown } | { done: true } | { error: string }) => void) | null = null;
  finished = false;
  constructor(readonly signal: AbortSignal | undefined) {}
  push(entry: { value: unknown } | { done: true } | { error: string }): void {
    if (this.waiting) {
      const waiting = this.waiting;
      this.waiting = null;
      waiting(entry);
    } else this.queue.push(entry);
  }
  private static settle(entry: { value: unknown } | { done: true } | { error: string }): Promise<IteratorResult<unknown>> {
    if ("error" in entry) return Promise.reject(new Error(entry.error));
    if ("done" in entry) return Promise.resolve({ done: true, value: undefined });
    return Promise.resolve({ done: false, value: entry.value });
  }
  next(): Promise<IteratorResult<unknown>> {
    if (this.finished) return Promise.resolve({ done: true, value: undefined });
    const entry = this.queue.shift();
    if (entry) return FakeStream.settle(entry);
    return new Promise<{ value: unknown } | { done: true } | { error: string }>((resolve) => (this.waiting = resolve)).then(FakeStream.settle);
  }
  return(): Promise<IteratorResult<unknown>> {
    this.finished = true;
    if (this.waiting) {
      const waiting = this.waiting;
      this.waiting = null;
      waiting({ done: true });
    }
    return Promise.resolve({ done: true, value: undefined });
  }
  [Symbol.asyncIterator](): this {
    return this;
  }
}

function driver(script: Script, events: unknown[]): Driver {
  const options = script.options ?? {};
  switch (script.object) {
    case "usageTally": {
      const tally = createUsageTally(options.earlierOnThread === undefined ? {} : { earlierOnThread: options.earlierOnThread as never });
      return (op, args) => {
        if (op === "record") return tally.record(args[0] as never);
        if (op === "totals") return tally.totals();
        if (op === "costMicrocents") return tally.costMicrocents();
        if (op === "commit") return tally.commit();
        if (op === "sessionTotal") return tally.sessionTotal();
        if (op === "sessionTotalBefore") return sessionTotalBefore(args[0] as never);
        throw new Error(`no op ${op}`);
      };
    }
    case "planUsage": {
      const store = createPlanUsageStore();
      let unsubscribe = store.onChange((provider, takenAt) => events.push({ changed: [provider, takenAt] }));
      return (op, args) => {
        if (op === "setNow") {
          vi.setSystemTime(args[0] as number);
          return undefined;
        }
        if (op === "record") return store.record(args[0] as never);
        if (op === "recordRead") return args.length > 2 ? store.recordRead(args[0] as string, args[1] as never, args[2] as number) : store.recordRead(args[0] as string, args[1] as never);
        if (op === "mark") return store.mark();
        if (op === "limitLifted") return store.limitLifted(args[0] as string);
        if (op === "allowed") return store.allowed(args[0] as string, args[1] as number);
        if (op === "view") return store.view();
        if (op === "unsubscribe") {
          const done = unsubscribe();
          unsubscribe = () => false;
          return done;
        }
        throw new Error(`no op ${op}`);
      };
    }
    case "itemLock": {
      const lock = createItemLock();
      const holds: ItemHold[] = [];
      const plain = (op: string, args: unknown[]): unknown => {
        if (op === "acquire") {
          const hold = lock.acquire(args[0] as string);
          if (hold === null) return null;
          holds.push(hold);
          return holds.length - 1;
        }
        if (op === "release") return holds[args[0] as number]!();
        if (op === "isHeld") return lock.isHeld(args[0] as string);
        if (op === "refusal") return args.length > 1 ? blockedByActiveRunRefusal(args[0] as string, args[1] as never) : blockedByActiveRunRefusal(args[0] as string);
        throw new Error(`no op ${op}`);
      };
      return (op, args) => {
        if (op !== "run") return plain(op, args);
        const body = args[1] as { steps: Step[]; throws?: string; returns?: unknown };
        return lock.run(args[0] as string, async () => {
          for (const step of body.steps) events.push({ inside: step.op, returned: plain(step.op, step.args ?? []) ?? null });
          if (body.throws !== undefined) throw new Error(body.throws);
          return body.returns;
        });
      };
    }
    case "coalesce": {
      const windowMs = options.windowMs as number;
      if (options.latest === true) {
        const call = coalesceLatestPerKey<string, unknown>(windowMs, (key, value) => events.push({ ran: [key, value] }));
        return (op, args) => (op === "call" ? call(args[0] as string, args[1]) : fail(op));
      }
      const call = coalescePerKey<string>(windowMs, (key) => events.push({ ran: [key] }));
      return (op, args) => (op === "call" ? call(args[0] as string) : fail(op));
    }
    case "changeAnnouncers": {
      const announcers = createChangeAnnouncers(options.domainChange === true ? () => events.push({ domainChange: true }) : undefined, options.windowMs as number | undefined);
      return (op, args) => {
        if (op === "announceItem") return announcers.announceItem(args[0] as string);
        if (op === "announceRun") return announcers.announceRun(args[0] as string, args[1] as string, args[2] as never);
        return fail(op);
      };
    }
    case "liveDrafts": {
      const drafts = createLiveDrafts(options.coalesceMs === undefined ? {} : { coalesceMs: options.coalesceMs as number });
      const listener = (push: unknown) => events.push({ delta: push });
      drafts.onDelta(listener);
      return (op, args) => {
        if (op === "append") return drafts.append(args[0] as string, args[1] as string, args[2] as never, args[3] as string);
        if (op === "settle") return drafts.settle(args[0] as string, args[1] as number, args[2] as never);
        if (op === "endTurn") return drafts.endTurn(args[0] as string);
        if (op === "snapshot") return drafts.snapshot(args[0] as string, args[1] as number);
        if (op === "lastId") return drafts.lastId(args[0] as string);
        if (op === "clear") return drafts.clear(args[0] as string);
        if (op === "listen") return drafts.onDelta(args[0] === true ? listener : null);
        return fail(op);
      };
    }
    case "sideCallSlots": {
      const state = { limit: options.limit as number, busy: options.busy as number };
      const slots = createSideCallSlots({
        limit: () => state.limit,
        busy: () => state.busy,
        ...(options.pollMs === undefined ? {} : { pollMs: options.pollMs as number }),
        onRelease: () => events.push({ onRelease: true }),
      });
      const controllers = new Map<string, AbortController>();
      const granted = new Map<number, () => void>();
      let acquisitions = 0;
      return (op, args) => {
        if (op === "setLimit") return void (state.limit = args[0] as number);
        if (op === "setBusy") return void (state.busy = args[0] as number);
        if (op === "abort") return controllers.get(args[0] as string)?.abort();
        if (op === "acquire") {
          const name = args[0] as string;
          const controller = controllers.get(name) ?? new AbortController();
          controllers.set(name, controller);
          const index = acquisitions++;
          void slots.acquire(controller.signal).then((release) => {
            if (release === null) events.push({ refused: index });
            else {
              granted.set(index, release);
              events.push({ granted: index });
            }
          });
          return index;
        }
        if (op === "release") return granted.get(args[0] as number)!();
        if (op === "reserved") return slots.reserved();
        if (op === "held") return slots.held();
        if (op === "waiting") return slots.waiting();
        if (op === "poke") return slots.poke();
        return fail(op);
      };
    }
    case "suggestedReplies": {
      const replies = createSuggestedReplies({ onSuggestion: (reply) => events.push({ suggestion: reply }), ...(options.waitMs === undefined ? {} : { waitMs: options.waitMs as number }) });
      const signals = new Map<string, AbortController>();
      const streams: FakeStream[] = [];
      const readings: { stream: AsyncIterable<unknown>; afterResult: () => void; iterator?: AsyncIterator<unknown> }[] = [];
      const provider = {
        start: (opts: { signal?: AbortSignal }) => {
          const stream = new FakeStream(opts.signal);
          streams.push(stream);
          return stream;
        },
        resume: (_thread: string, _message: string, opts?: { signal?: AbortSignal }) => {
          const stream = new FakeStream(opts?.signal);
          streams.push(stream);
          return stream;
        },
      };
      return async (op, args) => {
        if (op === "signal") return void signals.set(args[0] as string, new AbortController());
        if (op === "abortSignal") return signals.get(args[0] as string)!.abort();
        if (op === "open") {
          const [conversationId, runId, suggest, signalName, via] = args as [string, string, boolean, string | null, string];
          const own = signalName === null ? undefined : signals.get(signalName)!.signal;
          const wrapped = replies.wrap(provider as never, conversationId, runId);
          const opts = { suggestNextMessage: suggest, ...(own === undefined ? {} : { signal: own }) };
          const stream = (via === "resume" ? wrapped.resume("thread", "Go on", opts as never) : wrapped.start(opts as never)) as unknown as FakeStream;
          return { stream: streams.indexOf(stream), signal: stream.signal === undefined ? "none" : stream.signal === own ? "own" : "new" };
        }
        if (op === "reading") {
          readings[args[0] as number] = replies.reading(streams[args[0] as number] as never);
          return undefined;
        }
        if (op === "emit") return streams[args[0] as number]!.push({ value: args[1] });
        if (op === "end") return streams[args[0] as number]!.push({ done: true });
        if (op === "fail") return streams[args[0] as number]!.push({ error: args[1] as string });
        if (op === "next") {
          const reading = readings[args[0] as number]!;
          reading.iterator ??= reading.stream[Symbol.asyncIterator]();
          return reading.iterator.next();
        }
        if (op === "afterResult") return readings[args[0] as number]!.afterResult();
        if (op === "letGo") {
          const reading = readings[args[0] as number]!;
          reading.iterator ??= reading.stream[Symbol.asyncIterator]();
          return reading.iterator.return?.(undefined);
        }
        if (op === "drop") return replies.drop(args[0] as string);
        if (op === "made") return replies.made(args[0] as string, args[1] as string);
        if (op === "aborted") return streams[args[0] as number]!.signal?.aborted === true;
        if (op === "finished") return streams[args[0] as number]!.finished;
        return fail(op);
      };
    }
    default:
      throw new Error(`no object ${script.object}`);
  }
}

function fail(op: string): never {
  throw new Error(`no op ${op}`);
}

const SCRIPTS: Script[] = [
  {
    what: "a tally of turn readings adds them, and session readings supersede one another",
    object: "usageTally",
    steps: [
      { op: "totals" },
      { op: "sessionTotal" },
      { op: "record", args: [{ type: "usage", scope: "turn", tokensIn: 100, tokensOut: 20, cacheReadTokens: 40 }] },
      { op: "record", args: [{ type: "usage", scope: "turn", tokensIn: 50, tokensOut: 5, turns: 2, costCents: 3 }] },
      { op: "totals" },
      { op: "costMicrocents" },
      { op: "sessionTotal" },
      { op: "commit" },
      { op: "record", args: [{ type: "usage", scope: "turn", tokensIn: 1, tokensOut: 1, costMicrocents: 250_000 }] },
      { op: "totals" },
      { op: "costMicrocents" },
    ],
  },
  {
    what: "session readings: an empty one is nothing, money alone is something, a smaller one is a /clear",
    object: "usageTally",
    steps: [
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 0, tokensOut: 0 }] },
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 0, tokensOut: 0, costMicrocents: 400_000 }] },
      { op: "totals" },
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 1000, tokensOut: 200, cacheReadTokens: 300, cacheWriteTokens: 50, costCents: 12, turns: 3 }] },
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 400, tokensOut: 80, costCents: 5, turns: 1 }] },
      { op: "totals" },
      { op: "sessionTotal" },
      { op: "commit" },
      { op: "sessionTotal" },
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 900, tokensOut: 150, costCents: 9, turns: 4 }] },
      { op: "totals" },
      { op: "costMicrocents" },
      { op: "commit" },
      { op: "totals" },
      { op: "sessionTotal" },
    ],
  },
  {
    what: "a resumed session has what it carried in taken off, and one that restarted is counted whole",
    object: "usageTally",
    options: { earlierOnThread: { tokensIn: 500, tokensOut: 100, cacheReadTokens: 200, cacheWriteTokens: null, costCents: 7 } },
    steps: [
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 0, tokensOut: 0, turns: 2 }] },
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 800, tokensOut: 160, cacheReadTokens: 260, costCents: 10, turns: 2 }] },
      { op: "totals" },
      { op: "costMicrocents" },
      { op: "sessionTotal" },
      { op: "commit" },
      { op: "record", args: [{ type: "usage", scope: "session", tokensIn: 300, tokensOut: 40, costCents: 2, turns: 1 }] },
      { op: "totals" },
      { op: "sessionTotal" },
      { op: "commit" },
      { op: "totals" },
      { op: "sessionTotal" },
    ],
  },
  {
    what: "where a thread's session stood: recorded totals and shares, oldest first",
    object: "usageTally",
    steps: [
      { op: "sessionTotalBefore", args: [[]] },
      { op: "sessionTotalBefore", args: [[{ recorded: null, sessionEndedOn: null }]] },
      {
        op: "sessionTotalBefore",
        args: [
          [
            { recorded: { tokensIn: 100, tokensOut: 10, cacheReadTokens: null, cacheWriteTokens: null, costCents: 2 }, sessionEndedOn: null },
            { recorded: { tokensIn: 300, tokensOut: 30, cacheReadTokens: 5, cacheWriteTokens: null, costCents: 4 }, sessionEndedOn: null },
            { recorded: { tokensIn: 50, tokensOut: 5, cacheReadTokens: 1, cacheWriteTokens: 2, costCents: 1 }, sessionEndedOn: null },
          ],
        ],
      },
      {
        op: "sessionTotalBefore",
        args: [
          [
            { recorded: { tokensIn: 100, tokensOut: 10, cacheReadTokens: null, cacheWriteTokens: null, costCents: 2 }, sessionEndedOn: null },
            { recorded: null, sessionEndedOn: { tokensIn: 999, tokensOut: 99, cacheReadTokens: 9, cacheWriteTokens: null, costCents: 9 } },
            { recorded: { tokensIn: 10, tokensOut: 1, cacheReadTokens: null, cacheWriteTokens: null, costCents: 0 }, sessionEndedOn: null },
          ],
        ],
      },
    ],
  },
  {
    what: "plan usage: a read sets the share, a run's reading the status, a refusal is drawn full",
    object: "planUsage",
    steps: [
      { op: "view" },
      { op: "allowed", args: ["claude", NOW] },
      { op: "recordRead", args: ["claude", { limitsApply: true, readings: [quota("five_hour", "allowed", { utilization: 40, resetsAt: (NOW + 3_600_000) / 1000 }), quota("seven_day", "allowed_warning", { utilization: 85 })] }] },
      { op: "view" },
      { op: "allowed", args: ["claude", NOW] },
      { op: "setNow", args: [NOW + 1000] },
      { op: "record", args: [quota("seven_day", "allowed_warning", { utilization: 0.9 })] },
      { op: "record", args: [quota("five_hour", "rejected", { utilization: 0.99 })] },
      { op: "view" },
      { op: "allowed", args: ["claude", NOW + 1000] },
      { op: "record", args: [quota("five_hour", "allowed")] },
      { op: "view" },
      { op: "recordRead", args: ["codex", { limitsApply: false, readings: [] }] },
      { op: "view" },
      { op: "allowed", args: ["codex", NOW] },
      { op: "setNow", args: [NOW + 4_000_000] },
      { op: "allowed", args: ["claude", NOW + 4_000_000] },
    ],
  },
  {
    what: "plan usage: a read asked before a newer reading says less, and an unnamed refusal ends on evidence",
    object: "planUsage",
    steps: [
      { op: "mark" },
      { op: "record", args: [quota("five_hour", "rejected", { resetsAt: (NOW + 600_000) / 1000 })] },
      { op: "recordRead", args: ["claude", { limitsApply: true, readings: [quota("five_hour", "allowed", { utilization: 10 })] }, 1] },
      { op: "view" },
      { op: "record", args: [quota("unknown", "rejected")] },
      { op: "record", args: [quota("", "rejected")] },
      { op: "view" },
      { op: "allowed", args: ["claude", NOW] },
      { op: "limitLifted", args: ["claude"] },
      { op: "view" },
      { op: "record", args: [quota("unknown", "rejected")] },
      { op: "recordRead", args: ["claude", { limitsApply: true, readings: [quota("five_hour", "allowed", { utilization: 20 })] }] },
      { op: "view" },
      { op: "limitLifted", args: ["nobody"] },
      { op: "limitLifted", args: ["claude"] },
      { op: "unsubscribe" },
      { op: "record", args: [quota("seven_day", "allowed", { utilization: 100 })] },
      { op: "allowed", args: ["claude", NOW] },
      { op: "unsubscribe" },
    ],
  },
  {
    what: "the item lock: one claim per item, a stale hold harmless, a body that throws gives it back",
    object: "itemLock",
    steps: [
      { op: "acquire", args: [ITEM(1)] },
      { op: "acquire", args: [ITEM(1)] },
      { op: "isHeld", args: [ITEM(1)] },
      { op: "acquire", args: [ITEM(2)] },
      { op: "release", args: [0] },
      { op: "isHeld", args: [ITEM(1)] },
      { op: "acquire", args: [ITEM(1)] },
      { op: "release", args: [0] },
      { op: "isHeld", args: [ITEM(1)] },
      { op: "run", args: [ITEM(1), { steps: [], returns: "never" }] },
      { op: "run", args: [ITEM(3), { steps: [{ op: "isHeld", args: [ITEM(3)] }, { op: "acquire", args: [ITEM(3)] }, { op: "acquire", args: [ITEM(4)] }], returns: { done: true } }] },
      { op: "isHeld", args: [ITEM(3)] },
      { op: "isHeld", args: [ITEM(4)] },
      { op: "run", args: [ITEM(5), { steps: [{ op: "isHeld", args: [ITEM(5)] }], throws: "the body failed" }] },
      { op: "isHeld", args: [ITEM(5)] },
      { op: "refusal", args: ["move the item"] },
      { op: "refusal", args: ["run this module against this item", { tool: "item_move" }] },
    ],
  },
  {
    what: "coalesced per key: the leading edge, one sweep, and a window that closes",
    object: "coalesce",
    options: { windowMs: 150 },
    steps: [
      { op: "call", args: ["a"] },
      { op: "call", args: ["a"] },
      { op: "call", args: ["b"] },
      { op: "advance", args: [100] },
      { op: "call", args: ["a"] },
      { op: "advance", args: [50] },
      { op: "advance", args: [149] },
      { op: "call", args: ["a"] },
      { op: "advance", args: [1] },
      { op: "advance", args: [150] },
      { op: "advance", args: [150] },
      { op: "call", args: ["a"] },
      { op: "call", args: ["b"] },
      { op: "advance", args: [1000] },
    ],
  },
  {
    what: "coalesced with the latest value: the sweep carries the last to arrive",
    object: "coalesce",
    options: { windowMs: 150, latest: true },
    steps: [
      { op: "call", args: ["r1", "running"] },
      { op: "call", args: ["r1", "failed"] },
      { op: "call", args: ["r1", "succeeded"] },
      { op: "call", args: ["r2", "queued"] },
      { op: "advance", args: [150] },
      { op: "call", args: ["r1", "cancelled"] },
      { op: "advance", args: [300] },
      { op: "call", args: ["r1", "running"] },
      { op: "advance", args: [10] },
    ],
  },
  {
    what: "the change announcers: one window per item whatever the cause, the run's newest status swept",
    object: "changeAnnouncers",
    options: { domainChange: true },
    steps: [
      { op: "announceItem", args: [ITEM(1)] },
      { op: "announceItem", args: [ITEM(1)] },
      { op: "announceRun", args: [RUN(1), ITEM(1), "running"] },
      { op: "announceRun", args: [RUN(1), ITEM(1), "failed"] },
      { op: "advance", args: [149] },
      { op: "announceItem", args: [ITEM(2)] },
      { op: "advance", args: [1] },
      { op: "advance", args: [150] },
      { op: "advance", args: [150] },
    ],
  },
  {
    what: "the change announcers with their own window and nobody listening for domain changes",
    object: "changeAnnouncers",
    options: { windowMs: 40 },
    steps: [
      { op: "announceRun", args: [RUN(2), ITEM(2), "queued"] },
      { op: "announceRun", args: [RUN(2), ITEM(2), "succeeded"] },
      { op: "advance", args: [40] },
      { op: "advance", args: [40] },
      { op: "announceItem", args: [ITEM(3)] },
      { op: "advance", args: [100] },
    ],
  },
  {
    what: "live drafts: pieces coalesced to a frame, a new block flushing the old, a settled one kept until stored",
    object: "liveDrafts",
    steps: [
      { op: "append", args: [RUN(1), ITEM(1), "text", "Hello"] },
      { op: "append", args: [RUN(1), ITEM(1), "text", ", wörld 🌍"] },
      { op: "append", args: [RUN(1), ITEM(1), "text", ""] },
      { op: "snapshot", args: [RUN(1), 0] },
      { op: "advance", args: [16] },
      { op: "append", args: [RUN(1), ITEM(1), "text", "!"] },
      { op: "append", args: [RUN(1), ITEM(1), "thinking", "Hmm"] },
      { op: "lastId", args: [RUN(1)] },
      { op: "settle", args: [RUN(1), 7, "text"] },
      { op: "snapshot", args: [RUN(1), 6] },
      { op: "append", args: [RUN(1), ITEM(1), "text", "Next"] },
      { op: "settle", args: [RUN(1), 8, null] },
      { op: "snapshot", args: [RUN(1), 7] },
      { op: "snapshot", args: [RUN(1), 8] },
      { op: "advance", args: [16] },
      { op: "append", args: [RUN(1), ITEM(1), "text", "unfinished"] },
      { op: "endTurn", args: [RUN(1)] },
      { op: "snapshot", args: [RUN(1), 8] },
      { op: "settle", args: [RUN(1), 9, "text"] },
      { op: "endTurn", args: [RUN(2)] },
      { op: "lastId", args: [RUN(2)] },
      { op: "append", args: [RUN(2), ITEM(2), "text", "a"] },
      { op: "listen", args: [false] },
      { op: "advance", args: [16] },
      { op: "listen", args: [true] },
      { op: "append", args: [RUN(2), ITEM(2), "text", "b"] },
      { op: "clear", args: [RUN(2)] },
      { op: "lastId", args: [RUN(2)] },
      { op: "snapshot", args: [RUN(2), 0] },
      { op: "advance", args: [100] },
    ],
  },
  {
    what: "live drafts: a run keeps eight, and its own coalescing window",
    object: "liveDrafts",
    options: { coalesceMs: 5 },
    steps: [
      ...Array.from({ length: 10 }, (_, n) => [
        { op: "append", args: [RUN(3), ITEM(3), n % 2 === 0 ? "text" : "thinking", `block ${n}`] },
        { op: "settle", args: [RUN(3), n + 1, n % 2 === 0 ? "text" : "thinking"] },
      ]).flat(),
      { op: "snapshot", args: [RUN(3), 0] },
      { op: "lastId", args: [RUN(3)] },
      { op: "append", args: [RUN(3), ITEM(3), "text", "late"] },
      { op: "advance", args: [4] },
      { op: "advance", args: [1] },
    ],
  },
  {
    what: "side call slots: a free slot at once, waiters in order, a poll, a poke, an abort",
    object: "sideCallSlots",
    options: { limit: 1, busy: 0 },
    steps: [
      { op: "acquire", args: ["a"] },
      { op: "reserved" },
      { op: "acquire", args: ["b"] },
      { op: "acquire", args: ["c"] },
      { op: "reserved" },
      { op: "waiting" },
      { op: "held" },
      { op: "release", args: [0] },
      { op: "release", args: [0] },
      { op: "held" },
      { op: "waiting" },
      { op: "abort", args: ["c"] },
      { op: "waiting" },
      { op: "setBusy", args: [1] },
      { op: "release", args: [1] },
      { op: "acquire", args: ["d"] },
      { op: "held" },
      { op: "advance", args: [500] },
      { op: "setLimit", args: [2] },
      { op: "advance", args: [499] },
      { op: "advance", args: [1] },
      { op: "held" },
      { op: "setBusy", args: [0] },
      { op: "acquire", args: ["e"] },
      { op: "acquire", args: ["f"] },
      { op: "waiting" },
      { op: "release", args: [3] },
      { op: "poke" },
      { op: "reserved" },
      { op: "abort", args: ["e"] },
      { op: "acquire", args: ["e"] },
      { op: "advance", args: [2000] },
    ],
  },
  {
    what: "side call slots: a waiter behind a busy board is granted by the poll alone",
    object: "sideCallSlots",
    options: { limit: 1, busy: 1, pollMs: 100 },
    steps: [
      { op: "acquire", args: ["a"] },
      { op: "advance", args: [250] },
      { op: "setBusy", args: [0] },
      { op: "advance", args: [49] },
      { op: "advance", args: [1] },
      { op: "held" },
      { op: "advance", args: [500] },
    ],
  },
  {
    what: "suggested replies: read past the result, passed on once, remembered as made",
    object: "suggestedReplies",
    steps: [
      { op: "signal", args: ["run"] },
      { op: "open", args: ["chat-1", RUN(1), true, "run", "start"] },
      { op: "reading", args: [0] },
      { op: "emit", args: [0, { type: "text", text: "Hi" }] },
      { op: "emit", args: [0, { type: "result" }] },
      { op: "next", args: [0] },
      { op: "next", args: [0] },
      { op: "afterResult", args: [0] },
      { op: "letGo", args: [0] },
      { op: "finished", args: [0] },
      { op: "emit", args: [0, { type: "text", text: "noise" }] },
      { op: "emit", args: [0, { type: "prompt_suggestion", text: "  Ship it  " }] },
      { op: "finished", args: [0] },
      { op: "made", args: ["chat-1", RUN(1)] },
      { op: "made", args: ["chat-2", RUN(1)] },
      { op: "aborted", args: [0] },
      { op: "open", args: ["chat-1", RUN(2), false, "run", "resume"] },
      { op: "reading", args: [1] },
      { op: "afterResult", args: [1] },
      { op: "emit", args: [1, { type: "result" }] },
      { op: "next", args: [1] },
      { op: "letGo", args: [1] },
      { op: "finished", args: [1] },
      { op: "open", args: ["chat-3", RUN(3), false, null, "start"] },
    ],
  },
  {
    what: "suggested replies: a newer turn, a person speaking, and the wait running out each stop the reading",
    object: "suggestedReplies",
    options: { waitMs: 1000 },
    steps: [
      { op: "open", args: ["chat-1", RUN(1), true, null, "start"] },
      { op: "reading", args: [0] },
      { op: "afterResult", args: [0] },
      { op: "afterResult", args: [0] },
      { op: "open", args: ["chat-1", RUN(2), true, null, "resume"] },
      { op: "aborted", args: [0] },
      { op: "finished", args: [0] },
      { op: "emit", args: [0, { type: "prompt_suggestion", text: "too late" }] },
      { op: "reading", args: [1] },
      { op: "afterResult", args: [1] },
      { op: "drop", args: ["chat-1"] },
      { op: "aborted", args: [1] },
      { op: "finished", args: [1] },
      { op: "drop", args: ["chat-1"] },
      { op: "signal", args: ["run"] },
      { op: "open", args: ["chat-2", RUN(3), true, "run", "start"] },
      { op: "reading", args: [2] },
      { op: "afterResult", args: [2] },
      { op: "advance", args: [999] },
      { op: "aborted", args: [2] },
      { op: "advance", args: [1] },
      { op: "aborted", args: [2] },
      { op: "finished", args: [2] },
      { op: "made", args: ["chat-2", RUN(3)] },
      { op: "open", args: ["chat-3", RUN(4), true, null, "start"] },
      { op: "reading", args: [3] },
      { op: "afterResult", args: [3] },
      { op: "emit", args: [3, { type: "prompt_suggestion", text: "   " }] },
      { op: "finished", args: [3] },
      { op: "made", args: ["chat-3", RUN(4)] },
      { op: "open", args: ["chat-4", RUN(5), true, null, "start"] },
      { op: "reading", args: [4] },
      { op: "afterResult", args: [4] },
      { op: "fail", args: [4, "the backend went away"] },
      { op: "finished", args: [4] },
      { op: "open", args: ["chat-5", RUN(6), true, null, "start"] },
      { op: "reading", args: [5] },
      { op: "afterResult", args: [5] },
      { op: "end", args: [5] },
      { op: "finished", args: [5] },
      { op: "signal", args: ["gone"] },
      { op: "open", args: ["chat-6", RUN(7), true, "gone", "start"] },
      { op: "abortSignal", args: ["gone"] },
      { op: "aborted", args: [6] },
      { op: "reading", args: [6] },
      { op: "afterResult", args: [6] },
      { op: "emit", args: [6, { type: "prompt_suggestion", text: "after the run's stop" }] },
      { op: "finished", args: [6] },
      { op: "made", args: ["chat-6", RUN(7)] },
    ],
  },
];

async function flush(): Promise<void> {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
}

async function recordScript(script: Script): Promise<unknown> {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"], now: NOW });
  const events: unknown[] = [];
  const pushes = [
    onPush("items:changed", (payload) => events.push({ push: { channel: "items:changed", payload } })),
    onPush("runs:changed", (payload) => events.push({ push: { channel: "runs:changed", payload } })),
  ];
  const steps: RecordedStep[] = [];
  try {
    const drive = driver(script, events);
    for (const step of script.steps) {
      const args = step.args ?? [];
      const recorded: RecordedStep = { op: step.op, args: json(args) as unknown[], events: [] };
      try {
        const returned = step.op === "advance" ? await vi.advanceTimersByTimeAsync(args[0] as number).then(() => undefined) : await drive(step.op, structuredClone(args));
        if (returned === undefined) recorded.undefined = true;
        else recorded.returned = json(returned);
      } catch (error) {
        recorded.threw = error instanceof Error ? error.message : String(error);
      }
      await flush();
      recorded.events = json(events.splice(0)) as unknown[];
      steps.push(recorded);
    }
  } finally {
    for (const stop of pushes) stop();
    vi.clearAllTimers();
    vi.useRealTimers();
  }
  return { what: script.what, object: script.object, options: script.options ?? {}, steps };
}

// ── Cases: the functions over rows and a directory tree ─────────────

interface Ctx {
  root: string;
  none: WorkspaceKind;
  scratch: WorkspaceKind;
  folder: WorkspaceKind;
}

interface Call {
  fn: string;
  args?: unknown[];
  now?: number;
  answers?: (root: string) => Record<string, Answer>;
}

interface Case {
  what: string;
  arrange: (rows: Rows, root: string) => void;
  /** Files and directories under the root, before the first call: a path ending `/` is a directory. */
  files?: { path: string; content?: string; mtime?: number }[];
  answers?: (root: string) => Record<string, Answer>;
  calls: Call[];
}

const stepsBy = (steps: Record<string, unknown>) => askedOf("stepFor", (it: { id: string }) => steps[it.id]);

/** The kind a call names, made the way the supervisor makes it, or a stand-in from its options. */
function kindOf(ctx: Ctx, name: string, spec?: FakeSpec): WorkspaceKind {
  if (name === "none") return ctx.none;
  if (name === "scratch") return ctx.scratch;
  if (name === "folder") return ctx.folder;
  return fakeWorkspaceKind(fakeOptions(spec ?? {}));
}

interface FakeSpec {
  slug?: string;
  cwd?: string;
  verifying?: unknown[];
  verifiers?: Record<string, unknown[]>;
}

function fakeOptions(spec: FakeSpec): FakeWorkspaceKindOptions {
  return {
    ...(spec.slug === undefined ? {} : { slug: spec.slug }),
    ...(spec.cwd === undefined ? {} : { cwd: spec.cwd }),
    ...(spec.verifying === undefined ? {} : { verifying: async () => spec.verifying as never }),
    ...(spec.verifiers === undefined ? {} : { verifiers: Object.fromEntries(Object.entries(spec.verifiers).map(([action, checks]) => [action, async () => checks as never])) }),
  };
}

function releaseOf(request: Record<string, unknown>): ReleaseRequest {
  if (request.what === "stale") {
    const active = request.active as string[];
    return { what: "stale", hasActiveRun: askedOf("hasActiveRun", (key: string) => active.includes(key)) };
  }
  return request as never;
}

const KIND_METHODS: Record<string, (kind: WorkspaceKind, args: unknown[]) => unknown> = {
  prepare: (kind, [it]) => kind.prepare(it as Item, "implement"),
  attach: (kind) => kind.attach(item(1) as never, {} as never, {} as never),
  verifierActions: (kind) => Object.keys(kind.verifiers),
  describes: (kind, [action, step]) => kind.verifiers[action as string]?.describes(step as never),
  verify: (kind, [action, it, run]) => kind.verifiers[action as string]?.(it as Item, run as never),
  release: (kind, [request]) => kind.release(releaseOf(request as Record<string, unknown>)),
  artifacts: (kind, [it, run]) => kind.artifacts(it as Item, run as never),
  capacityKeyOf: (kind, [it]) => kind.capacityKeyOf(it as Item),
};

const FUNCTIONS: Record<string, (db: Db, args: unknown[], ctx: Ctx) => unknown> = {
  watchArrival: (db, [it]) => watchArrival(db, it as never),
  currentWatch: (db, [it, stepId]) => currentWatch(db, it as never, stepId as string),
  waitingLine: (_db, [detail]) => waitingLine(detail as string),
  recordQuietCheck: (db, [check]) => recordQuietCheck(db, check as never),
  hasQuietCheck: (db, [itemId, stay]) => hasQuietCheck(db, itemId as never, stay as string),
  watchingUntil: (db, [items, steps, now]) => watchingUntil(db, items as never, stepsBy(steps as Record<string, unknown>) as never, now as number),
  watchHold: (_db, [online, lastWakeAt, now]) => watchHold(online as boolean, lastWakeAt as number | null, now as number),
  watchesHeld: (_db, [items, steps, hold]) => watchesHeld(items as never, stepsBy(steps as Record<string, unknown>) as never, hold as never),
  watchRoundTrips: (db, [itemId]) => watchRoundTrips(db, itemId as never),
  ownerMention: (db, [it]) => ownerMention(db, it as never),
  markCheckInFlight: (db, [itemId, running]) => markCheckInFlight(db, itemId as string, running as boolean),
  itemWatchView: (db, [it, step]) => itemWatchView(db, it as never, (step ?? undefined) as never),
  currentWatchViews: (db, [items, steps]) => currentWatchViews(db, items as never, stepsBy(steps as Record<string, unknown>) as never),
  heldByBlockedRuntimes: (_db, [input, blocked]) => heldByBlockedRuntimes(input as never, blocked as never),
  withoutBlockedRuntimes: (_db, [input, blocked, held]) => withoutBlockedRuntimes(input as never, blocked as never, held as HeldItem[]),
  runtimeOf: (_db, [agent]) => runtimeOf(agent as never),
  runtimeLabel: (_db, [runtime]) => runtimeLabel(runtime as never),
  runtimeHoldNote: (_db, [runtime]) => runtimeHoldNote(runtime as never),
  signInStopError: (_db, [message]) => signInStopError(message as string),
  isSignInStop: (_db, [error]) => isSignInStop(error as never),
  runtimeSignInStopNote: (_db, [runtime, said]) => runtimeSignInStopNote(runtime as never, said as string),
  toldOfRuntimeHold: (_db, [body, runtime]) => toldOfRuntimeHold(body as string, runtime as never),
  runtimeSignInMessage: (_db, [facts]) => runtimeSignInMessage(facts as never),
  runtimeLimitHoldPrefix: (_db, [runtime]) => runtimeLimitHoldPrefix(runtime as never),
  runtimeLimitHoldNote: (_db, [runtime, q, now]) => runtimeLimitHoldNote(runtime as never, q as never, now as number),
  runtimeLimitStopNote: (_db, [runtime, reason]) => runtimeLimitStopNote(runtime as never, reason as string),
  runtimeLimitMessage: (_db, [facts]) => runtimeLimitMessage(facts as never),
  waitUntil: (db, [context]) => {
    const { item: it, runId, inputs, ensureRun } = context as { item: Item; runId: string; inputs?: unknown; ensureRun?: boolean };
    return createWaitUntil()({
      db,
      item: it,
      runId: runId as never,
      ...(inputs === undefined ? {} : { inputs: inputs as never }),
      ...(ensureRun === true ? { ensureRun: askedOf("ensureRun", () => undefined) } : {}),
      prepareWorkspace: () => Promise.reject(new Error("a core function prepares nothing")),
      report: () => undefined,
    });
  },
  installedKinds: (_db, [specs]) => [...installedKinds(...(specs as FakeSpec[]).map((spec) => fakeWorkspaceKind(fakeOptions(spec)))).entries()].map(([slug, kind]) => [slug, kind.slug]),
  kindsPreparing: async (_db, [cwd, it]) => {
    const kinds = kindsPreparing(cwd as string);
    return Promise.all([...kinds.entries()].map(async ([slug, kind]) => [slug, await kind.prepare(it as Item, "implement")]));
  },
  preparedIn: (_db, [it, cwd]) => preparedIn(it as Item, cwd as string),
  preparingAt: (_db, [cwd, it]) => preparingAt(cwd as string)(it as Item, "implement"),
};

for (const kind of ["none", "scratch", "folder", "fake"]) {
  for (const [method, call] of Object.entries(KIND_METHODS)) {
    FUNCTIONS[`${kind}.${method}`] = (_db, args, ctx) => (kind === "fake" ? call(kindOf(ctx, kind, args[0] as FakeSpec), args.slice(1)) : call(kindOf(ctx, kind), args));
  }
}

const tick = (fields: Record<string, unknown>) => ({ steps: [], agents: [], paused: false, ...fields });
const CLAUDE_AGENT = { id: AGENT, name: "Builder", role: "implementer", provider: "claude" };
const CODEX_AGENT = { id: id(0xe2), name: "Coder", role: "system", provider: "codex" };
const FAKE_AGENT = { id: id(0xe3), name: "Faker", role: "implementer", provider: "fake" };
const agentStep = (stepId: string, agentId: string, pipelineId = PIPE) => ({ id: stepId, pipelineId, name: "Do", type: "agent", agentId });

const CASES: Case[] = [
  {
    what: "a watch's stay, the watch for it, and a quiet check's one run per stay",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2);
      r.item(3, { stepId: S_BUILD });
      r.move(1, 2, S_WATCH, 100);
      r.move(2, 2, S_BUILD, 200);
      r.move(3, 2, S_WATCH, 300);
      r.watch(1, 1);
      r.watch(2, 2, { initiationId: MOVE(1) });
      r.watch(3, 3, { stepId: S_BUILD, initiationId: null });
    },
    calls: [
      { fn: "watchArrival", args: [item(1)] },
      { fn: "watchArrival", args: [item(2)] },
      { fn: "currentWatch", args: [item(1), S_WATCH] },
      { fn: "currentWatch", args: [item(2), S_WATCH] },
      { fn: "currentWatch", args: [item(1), S_BUILD] },
      { fn: "currentWatch", args: [item(3, { stepId: S_BUILD }), S_BUILD] },
      { fn: "currentWatch", args: [item(9), S_WATCH] },
      { fn: "waitingLine", args: ["  \n "] },
      { fn: "waitingLine", args: ["CI is still running."] },
      { fn: "hasQuietCheck", args: [ITEM(1), `initial:${ITEM(1)}:${S_WATCH}`] },
      { fn: "recordQuietCheck", args: [{ itemId: ITEM(1), stepId: S_WATCH, action: "watch_ci", provider: "builtin", stay: `initial:${ITEM(1)}:${S_WATCH}`, detail: "", at: NOW, leasedAt: NOW - 5 }] },
      { fn: "recordQuietCheck", args: [{ itemId: ITEM(1), stepId: S_WATCH, action: "watch_ci", provider: "builtin", stay: `initial:${ITEM(1)}:${S_WATCH}`, detail: "Two jobs left.", at: NOW + 600_000, leasedAt: NOW - 10 }] },
      { fn: "hasQuietCheck", args: [ITEM(1), `initial:${ITEM(1)}:${S_WATCH}`] },
      { fn: "recordQuietCheck", args: [{ itemId: ITEM(2), stepId: S_WATCH, action: "a-module", dispatchedIn: ["here", "there"], provider: "module", stay: MOVE(3), detail: "Nothing yet", at: NOW, leasedAt: NOW }] },
      { fn: "hasQuietCheck", args: [ITEM(2), MOVE(1)] },
    ],
  },
  {
    what: "who is held between checks, and who a hold keeps from being checked",
    arrange: (r) => {
      r.base();
      for (const n of [1, 2, 3, 4, 5, 6]) r.item(n);
      r.move(1, 2, S_WATCH, 100);
      r.watch(1, 1);
      r.watch(2, 2);
      r.watch(3, 3, { nextCheckAt: NOW - 1 });
      r.watch(4, 4, { startedAt: NOW - 3 * 3_600_000 });
      r.watch(5, 5);
      r.watch(6, 6, { startedAt: NOW - 3 * 3_600_000 });
    },
    calls: [
      {
        fn: "watchingUntil",
        args: [
          [item(1), item(2), item(3), item(4), item(5), item(6, { stepId: S_BUILD }), item(7)],
          {
            [ITEM(1)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS),
            [ITEM(2)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS),
            [ITEM(3)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS),
            [ITEM(4)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS),
            [ITEM(5)]: stepRow(S_WATCH, "builtin", null),
          },
          NOW,
        ],
      },
      { fn: "watchingUntil", args: [[item(1)], { [ITEM(1)]: stepRow(S_WATCH, "builtin", { intervalMinutes: 10, giveUpAfterHours: null }) }, NOW] },
      { fn: "watchingUntil", args: [[item(1)], {}, NOW + 10_000_000] },
      { fn: "watchHold", args: [false, null, NOW] },
      { fn: "watchHold", args: [true, NOW - 1000, NOW] },
      { fn: "watchHold", args: [true, NOW - 60_000, NOW] },
      { fn: "watchHold", args: [true, null, NOW] },
      {
        fn: "watchesHeld",
        args: [
          [item(1), item(2, { previewAt: 5 }), item(3), item(4), item(5)],
          {
            [ITEM(1)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS),
            [ITEM(2)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS),
            [ITEM(3)]: stepRow(S_WATCH, "module", WATCH_SETTINGS),
            [ITEM(4)]: stepRow(S_WATCH, "agent", WATCH_SETTINGS),
            [ITEM(5)]: stepRow(S_WATCH, "builtin", null),
          },
          { reason: "waking", until: NOW + 5 },
        ],
      },
      { fn: "watchesHeld", args: [[item(1)], { [ITEM(1)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS) }, null] },
    ],
  },
  {
    what: "round trips since a person last spoke, who a watch that gave up tells, and the views",
    arrange: (r) => {
      r.base();
      r.item(1);
      r.item(2, { assigneeId: ASSIGNEE });
      r.item(3, { projectId: null });
      r.item(4);
      r.move(1, 1, S_WATCH, 100, "a step that keeps checking reported a result");
      r.move(2, 1, S_BUILD, 200, "a step that keeps checking reported a result its workspace could not confirm");
      r.move(3, 1, S_WATCH, 300, "a person moved it");
      r.move(4, 1, S_WATCH, 500, "a step that keeps checking reported a result");
      r.comment(1, 1, "human", 250);
      r.comment(2, 1, "engine", 400);
      r.watch(1, 1, { initiationId: MOVE(4), lastError: "CI unreachable", failures: 2 });
      r.watch(2, 4);
      r.watch(3, 2, { initiationId: "stale" });
    },
    calls: [
      { fn: "watchRoundTrips", args: [ITEM(1)] },
      { fn: "watchRoundTrips", args: [ITEM(4)] },
      { fn: "ownerMention", args: [item(1)] },
      { fn: "ownerMention", args: [item(2, { assigneeId: ASSIGNEE })] },
      { fn: "ownerMention", args: [item(3, { projectId: null, createdBy: LOCAL_PERSON_ID })] },
      { fn: "ownerMention", args: [item(3, { projectId: null })] },
      { fn: "itemWatchView", args: [item(1), stepRow(S_WATCH, "builtin", WATCH_SETTINGS)] },
      { fn: "markCheckInFlight", args: [ITEM(1), true] },
      { fn: "itemWatchView", args: [item(1), stepRow(S_WATCH, "builtin", WATCH_SETTINGS)] },
      { fn: "itemWatchView", args: [item(1), stepRow(S_WATCH, "builtin", null)] },
      { fn: "itemWatchView", args: [item(1), null] },
      { fn: "itemWatchView", args: [item(1, { stepId: S_BUILD }), stepRow(S_WATCH, "builtin", WATCH_SETTINGS)] },
      { fn: "itemWatchView", args: [item(2), stepRow(S_WATCH, "builtin", WATCH_SETTINGS)] },
      {
        fn: "currentWatchViews",
        args: [
          [item(1), item(2), item(3), item(4)],
          { [ITEM(1)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS), [ITEM(2)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS), [ITEM(4)]: stepRow(S_WATCH, "module", { intervalMinutes: 5 }) },
        ],
      },
      { fn: "markCheckInFlight", args: [ITEM(1), false] },
      { fn: "currentWatchViews", args: [[item(1)], { [ITEM(1)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS) }] },
      { fn: "currentWatchViews", args: [[item(3)], { [ITEM(3)]: stepRow(S_WATCH, "builtin", WATCH_SETTINGS) }] },
      { fn: "currentWatchViews", args: [[item(1)], {}] },
    ],
  },
  {
    what: "the items only a blocked runtime could take, and the pick without them",
    arrange: (r) => r.base(),
    calls: [
      {
        fn: "heldByBlockedRuntimes",
        args: [
          tick({
            items: [item(1, { stepId: "s-claude" }), item(2, { stepId: "s-codex" }), item(3, { stepId: "s-fake" }), item(4, { stepId: "s-claude" }), item(5, { stepId: "s-bound" }), item(6, { stepId: null }), item(7, { stepId: "s-gone" })],
            steps: [agentStep("s-claude", AGENT), agentStep("s-codex", CODEX_AGENT.id), agentStep("s-fake", FAKE_AGENT.id), agentStep("s-bound", "nobody"), agentStep("s-gone", "nobody")],
            stepsByItem: new Map([[ITEM(5), agentStep("s-bound", AGENT)]]),
            agents: [CLAUDE_AGENT, CODEX_AGENT, FAKE_AGENT],
          }),
          new Set(["claude", "codex"]),
        ],
        answers: () => ({ dispatchBlockers: (input: { items: { id: string }[] }) => [{ item: input.items[3], blocker: { kind: "run_active" } }] }),
      },
      {
        fn: "heldByBlockedRuntimes",
        args: [
          tick({
            items: [item(1, { stepId: "s-claude" }), item(2, { stepId: "s-codex" })],
            steps: [agentStep("s-claude", AGENT), agentStep("s-codex", CODEX_AGENT.id)],
            agents: [CLAUDE_AGENT, CODEX_AGENT],
            paused: true,
            pauseExemptRoles: new Set(["system"]),
          }),
          new Set(["claude", "codex"]),
        ],
        answers: () => ({ dispatchBlockers: () => [] }),
      },
      { fn: "heldByBlockedRuntimes", args: [tick({ items: [item(1)] }), new Set()] },
      {
        fn: "withoutBlockedRuntimes",
        args: [tick({ items: [item(1), item(2), item(3)] }), new Set(["claude"]), [{ item: item(2), runtime: "claude", agents: [CLAUDE_AGENT] }]],
      },
      {
        fn: "withoutBlockedRuntimes",
        args: [tick({ items: [item(1), item(2)], dependencyItems: [item(9)] }), new Set(["claude"]), [{ item: item(1), runtime: "claude", agents: [CLAUDE_AGENT] }]],
      },
      { fn: "withoutBlockedRuntimes", args: [tick({ items: [item(1)] }), new Set(), []] },
      { fn: "runtimeOf", args: [CLAUDE_AGENT] },
      { fn: "runtimeOf", args: [FAKE_AGENT] },
      { fn: "runtimeLabel", args: ["codex"] },
      { fn: "runtimeHoldNote", args: ["claude"] },
      { fn: "signInStopError", args: ["Invalid API key"] },
      { fn: "isSignInStop", args: ["Stopped for a sign-in: Invalid API key"] },
      { fn: "isSignInStop", args: [null] },
      { fn: "runtimeSignInStopNote", args: ["codex", "Not logged in"] },
      { fn: "toldOfRuntimeHold", args: ["This run stopped because Claude Code needs signing in again. And more.", "claude"] },
      { fn: "toldOfRuntimeHold", args: ["Something else", "claude"] },
      { fn: "runtimeSignInMessage", args: [{ runtime: "claude", executablePath: "/usr/bin/claude", itemCount: 3, agentNames: ["Builder", "Reviewer", "Coder"] }] },
      { fn: "runtimeSignInMessage", args: [{ runtime: "codex", executablePath: null, itemCount: 1, agentNames: [] }] },
      { fn: "runtimeLimitHoldPrefix", args: ["claude"] },
      { fn: "runtimeLimitHoldNote", args: ["claude", quota("five_hour", "rejected", { resetsAt: (NOW + 5_400_000) / 1000 }), NOW] },
      { fn: "runtimeLimitHoldNote", args: ["codex", quota("unknown", "rejected"), NOW] },
      { fn: "runtimeLimitStopNote", args: ["claude", "The five-hour window is full."] },
      { fn: "runtimeLimitMessage", args: [{ runtime: "claude", quota: quota("seven_day", "rejected", { resetsAt: (NOW + 86_400_000) / 1000 }), now: NOW, itemCount: 2, agentNames: ["Builder"] }] },
      { fn: "runtimeLimitMessage", args: [{ runtime: "codex", quota: quota("monthly_credits", "rejected"), now: NOW, itemCount: 1, agentNames: [] }] },
    ],
  },
  {
    what: "waiting until a moment: before it, at it, and a moment that cannot be read",
    arrange: (r) => {
      r.base();
      r.item(1, { stepId: S_WAIT });
      r.run(1, 1, { stepId: S_WAIT, status: "running" });
    },
    calls: [
      { fn: "waitUntil", args: [{ item: item(1, { stepId: S_WAIT }), runId: RUN(1), inputs: { at: "2025-06-20T09:00[Europe/London]" } }] },
      { fn: "waitUntil", args: [{ item: item(1, { stepId: S_WAIT }), runId: RUN(1), inputs: { at: "2025-06-15T15:06+00:00" } }] },
      { fn: "waitUntil", args: [{ item: item(1, { stepId: S_WAIT, spec: { launch: "2024-01-01T00:00+00:00" } }), runId: RUN(1), inputs: { field: "launch" } }] },
      { fn: "waitUntil", args: [{ item: item(1, { stepId: S_WAIT }), runId: RUN(1), inputs: { field: "launch" }, ensureRun: true }] },
      { fn: "waitUntil", args: [{ item: item(1, { stepId: S_WAIT }), runId: RUN(1), inputs: { at: "next tuesday @Builder" } }] },
      { fn: "waitUntil", args: [{ item: item(1, { stepId: S_WAIT }), runId: RUN(1) }] },
    ],
  },
  {
    what: "no disk: an empty directory per item, made again harmlessly, removed when the item settles",
    arrange: (r) => r.base(),
    files: [{ path: "no-disk/SHOP-2/" }, { path: "no-disk/SHOP-2/left.txt", content: "x" }],
    calls: [
      { fn: "none.prepare", args: [item(1)] },
      { fn: "none.prepare", args: [item(1)] },
      { fn: "none.attach", args: [] },
      { fn: "none.verifierActions", args: [] },
      { fn: "none.describes", args: ["*", stepRow(S_BUILD, "agent", null)] },
      { fn: "none.verify", args: ["implement", item(1), { id: RUN(1), action: "implement" }] },
      { fn: "none.artifacts", args: [item(1), { id: RUN(1), action: "implement", workspace: { cwd: "<root>/no-disk/SHOP-1", kind: "none", workspaceId: null }, result: null, ended: "succeeded" }] },
      { fn: "none.capacityKeyOf", args: [item(1)] },
      { fn: "none.release", args: [{ what: "stale", active: [] }] },
      { fn: "none.release", args: [{ what: "collected", item: item(2), workspace: { cwd: "<root>/no-disk/SHOP-2", kind: "none", workspaceId: null } }] },
      { fn: "none.release", args: [{ what: "settled", item: item(2), step: stepRow(S_BUILD, "agent", null) }] },
      { fn: "none.release", args: [{ what: "settled", item: item(3), step: stepRow(S_BUILD, "agent", null) }] },
    ],
  },
  {
    what: "scratch: a fresh directory per run, removed once collected, settled or swept",
    arrange: (r, root) => {
      r.base();
      for (const n of [1, 2, 3, 4]) r.item(n);
      r.run(1, 3, { status: "awaiting_input", cwd: join(root, "scratch", "SHOP-3-bbbbbb") });
      r.run(2, 4, { status: "succeeded", cwd: join(root, "scratch", "SHOP-4-cccccc") });
    },
    files: [
      { path: "scratch/SHOP-1-aaaaaa/" },
      { path: "scratch/SHOP-1-aaaaaa/report.md", content: "# Q3" },
      { path: "scratch/SHOP-1-zzzzzz/" },
      { path: "scratch/SHOP-2-dddddd/" },
      { path: "scratch/SHOP-3-bbbbbb/" },
      { path: "scratch/SHOP-4-cccccc/" },
      { path: "scratch/SHOP-99-eeeeee/" },
      { path: "scratch/short/" },
      { path: "scratch/a-file.txt", content: "not a directory" },
    ],
    answers: () => ({ workspaceFor: (it: { id: string }) => (it.id === ITEM(1) ? { id: FOLDER_WS, kind: "scratch", config: {} } : undefined) }),
    calls: [
      { fn: "scratch.prepare", args: [item(1)] },
      { fn: "scratch.prepare", args: [item(5)] },
      { fn: "scratch.verifierActions", args: [] },
      { fn: "scratch.describes", args: ["*", stepRow(S_BUILD, "agent", null)] },
      { fn: "scratch.verify", args: ["implement", item(1), { id: RUN(1), action: "implement" }] },
      { fn: "scratch.attach", args: [] },
      { fn: "scratch.capacityKeyOf", args: [item(1)] },
      { fn: "scratch.artifacts", args: [item(1), { id: RUN(9), action: "implement", workspace: { cwd: "<root>/scratch/SHOP-1-aaaaaa", kind: "scratch", workspaceId: null }, result: null, ended: "succeeded" }] },
      { fn: "scratch.release", args: [{ what: "collected", item: item(1), workspace: { cwd: "<root>/scratch/SHOP-1-aaaaaa", kind: "scratch", workspaceId: null } }] },
      { fn: "scratch.release", args: [{ what: "collected", item: item(1), workspace: { cwd: "<root>/elsewhere", kind: "scratch", workspaceId: null } }] },
      { fn: "scratch.release", args: [{ what: "stale", active: ["SHOP-2"] }] },
      { fn: "scratch.release", args: [{ what: "settled", item: item(2), step: stepRow(S_BUILD, "agent", null) }] },
      { fn: "scratch.release", args: [{ what: "stale", active: [] }] },
    ],
  },
  {
    what: "scratch: a root that cannot hold directories is a refusal",
    arrange: (r) => r.base(),
    files: [{ path: "scratch", content: "a file where the root should be" }],
    calls: [
      { fn: "scratch.prepare", args: [item(1)] },
      { fn: "scratch.release", args: [{ what: "stale", active: [] }] },
    ],
  },
  {
    what: "folder: the folder or the item's drawer in it, checked again, and what the run left behind",
    arrange: (r) => {
      r.base();
      r.item(1, { stepId: S_BUILD });
      r.run(1, 1, { startedAt: NOW - 600_000 });
      r.run(2, 1, { startedAt: null });
      r.run(3, 1, { stepId: S_WATCH });
    },
    files: [
      { path: "drive/" },
      { path: "drive/report.md", content: "# new", mtime: NOW - 60_000 },
      { path: "drive/data/" },
      { path: "drive/data/q3.csv", content: "a,b", mtime: NOW - 86_400_000 },
      { path: "drive/old.txt", content: "old", mtime: NOW - 86_400_000 },
      { path: "drive/SHOP-1/" },
      { path: "drive/SHOP-7", content: "a file where a drawer would go" },
      { path: "plain-file", content: "x" },
    ],
    answers: (root) => ({
      workspaceFor: (it: { id: string; key: string }) =>
        ({
          [ITEM(1)]: { id: FOLDER_WS, kind: "folder", config: { path: join(root, "drive"), perItemSubfolder: false } },
          [ITEM(2)]: { id: FOLDER_WS, kind: "folder", config: { path: join(root, "drive"), perItemSubfolder: true } },
          [ITEM(3)]: { id: FOLDER_WS, kind: "git-worktree", config: { repoPath: "/repos/shop" } },
          [ITEM(4)]: { id: FOLDER_WS, kind: "folder", config: { path: join(root, "missing"), perItemSubfolder: false } },
          [ITEM(5)]: { id: FOLDER_WS, kind: "folder", config: { path: "   ", perItemSubfolder: false } },
          [ITEM(6)]: { id: FOLDER_WS, kind: "folder", config: { path: join(root, "plain-file"), perItemSubfolder: false } },
          [ITEM(7)]: { id: FOLDER_WS, kind: "folder", config: { path: join(root, "drive"), perItemSubfolder: true } },
        })[it.id],
    }),
    calls: [
      { fn: "folder.prepare", args: [item(1)] },
      { fn: "folder.prepare", args: [item(2)] },
      { fn: "folder.prepare", args: [item(3)] },
      { fn: "folder.prepare", args: [item(4)] },
      { fn: "folder.prepare", args: [item(5)] },
      { fn: "folder.prepare", args: [item(6)] },
      { fn: "folder.prepare", args: [item(7)] },
      { fn: "folder.prepare", args: [item(8)] },
      { fn: "folder.verifierActions", args: [] },
      { fn: "folder.describes", args: ["*", stepRow(S_BUILD, "agent", null, { inputs: { outputs: "report.md\ndeck.pptx" } })] },
      { fn: "folder.describes", args: ["*", stepRow(S_BUILD, "agent", null)] },
      { fn: "folder.verify", args: ["*", item(1, { stepId: S_BUILD }), { id: RUN(1), action: "implement", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.verify", args: ["*", item(1, { stepId: S_BUILD }), { id: RUN(2), action: "review", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.verify", args: ["*", item(1, { stepId: S_BUILD }), { id: RUN(3), action: "implement", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.verify", args: ["*", item(1, { stepId: S_BUILD }), { id: MISSING, action: "implement", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.verify", args: ["*", item(1, { stepId: null }), { id: MISSING, action: "implement", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.verify", args: ["implement", item(1), { id: RUN(1), action: "implement", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.artifacts", args: [item(1), { id: RUN(1), action: "implement", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.artifacts", args: [item(1), { id: RUN(2), action: "implement", workspace: { cwd: "<root>/drive", kind: "folder", workspaceId: FOLDER_WS }, result: null, ended: "succeeded" }] },
      { fn: "folder.release", args: [{ what: "settled", item: item(1), step: stepRow(S_BUILD, "agent", null) }] },
      { fn: "folder.capacityKeyOf", args: [item(1)] },
      { fn: "folder.capacityKeyOf", args: [item(8)] },
      { fn: "folder.attach", args: [] },
    ],
  },
  {
    what: "the tests' stand-in kind: a directory it names, and only the member a test is about",
    arrange: (r) => r.base(),
    calls: [
      { fn: "fake.prepare", args: [{}, item(1, { workspaceId: FOLDER_WS })] },
      { fn: "fake.prepare", args: [{ slug: "folder", cwd: "/tmp/eo/elsewhere" }, item(1)] },
      { fn: "fake.prepare", args: [{}, { id: ITEM(2), key: "SHOP-2" }] },
      { fn: "fake.verifierActions", args: [{}] },
      { fn: "fake.verifierActions", args: [{ verifying: [{ key: "k", passed: true, describes: "d" }] }] },
      { fn: "fake.verify", args: [{ verifying: [{ key: "k", passed: true, describes: "d" }] }, "implement", item(1), { id: RUN(1), action: "implement" }] },
      { fn: "fake.describes", args: [{ verifying: [] }, "implement", stepRow(S_BUILD, "agent", null)] },
      { fn: "fake.verifierActions", args: [{ verifying: [], verifiers: { review: [], "*": [] } }] },
      { fn: "fake.verify", args: [{ verifiers: { review: [{ key: "r", passed: false, describes: "no" }] } }, "review", item(1), { id: RUN(1), action: "review" }] },
      { fn: "fake.attach", args: [{}] },
      { fn: "fake.release", args: [{}, { what: "stale", active: [] }] },
      { fn: "fake.artifacts", args: [{}, item(1), { id: RUN(1) }] },
      { fn: "fake.capacityKeyOf", args: [{}, item(1, { workspaceId: FOLDER_WS })] },
      { fn: "fake.capacityKeyOf", args: [{}, { id: ITEM(2), key: "SHOP-2" }] },
      { fn: "installedKinds", args: [[{}, { slug: "folder" }]] },
      { fn: "installedKinds", args: [[{ slug: "none" }, { slug: "scratch" }]] },
      { fn: "installedKinds", args: [[{ slug: "folder" }, { slug: "folder", cwd: "/b" }]] },
      { fn: "installedKinds", args: [[]] },
      { fn: "kindsPreparing", args: ["/tmp/eo/here", item(1)] },
      { fn: "preparedIn", args: [item(1, { workspaceId: FOLDER_WS }), "/tmp/eo/there"] },
      { fn: "preparingAt", args: ["/tmp/eo/somewhere", item(1)] },
    ],
  },
];

interface Recorded {
  fn: string;
  args: unknown[];
  now: number;
  returned?: unknown;
  undefined?: true;
  threw?: string;
  asked: Asked[];
  fired: unknown[];
  pushes: unknown[];
  tree: unknown[];
}

let handle: DbHandle;

beforeAll(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

function snapshot(db: Db, tables: readonly string[]): Record<string, unknown[]> {
  return Object.fromEntries(tables.map((table) => [table, db.all(sql.raw(`SELECT * FROM "${table}" ORDER BY rowid`))]));
}

/** Every string with `from` in it, with `to` in its place. */
function replaced<T>(value: T, from: string, to: string): T {
  if (typeof value === "string") return value.split(from).join(to) as T;
  if (Array.isArray(value)) return value.map((each) => replaced(each, from, to)) as T;
  if (value instanceof Map) return new Map([...value.entries()].map(([key, each]) => [replaced(key, from, to), replaced(each, from, to)])) as T;
  if (value instanceof Set) return new Set([...value].map((each) => replaced(each, from, to))) as T;
  if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, each]) => [key, replaced(each, from, to)])) as T;
  return value;
}

/** A scratch directory `mkdtemp` named, its six random characters written `XXXXXX`. */
function unrandomised<T>(value: T): T {
  const json = JSON.stringify(value);
  if (json === undefined) return value;
  return JSON.parse(json.replace(/(<root>\/scratch\/[^/"]+-)[A-Za-z0-9]{6}(?=["/])/g, "$1XXXXXX")) as T;
}

/** What is under the root: each directory with a trailing `/`, each file with what it holds, in byte order. */
function tree(root: string): unknown[] {
  const found: unknown[] = [];
  const walk = (directory: string): void => {
    for (const name of readdirSync(directory).sort()) {
      const path = join(directory, name);
      const shown = relative(root, path).split(sep).join("/");
      if (lstatSync(path).isDirectory()) {
        found.push(`${shown}/`);
        walk(path);
      } else found.push({ path: shown, content: readFileSync(path, "utf8") });
    }
  };
  walk(root);
  // A directory `mkdtemp` named sorts by its random characters: written `XXXXXX`, then sorted.
  return found
    .map((entry) => JSON.parse(JSON.stringify(entry).replace(/^("?(?:\{"path":")?scratch\/[^/"]+-)[A-Za-z0-9]{6}(?=["/])/, "$1XXXXXX")) as unknown)
    .sort((a, b) => (JSON.stringify(a) < JSON.stringify(b) ? -1 : JSON.stringify(a) > JSON.stringify(b) ? 1 : 0));
}

async function record(db: Db, recordedCase: Case): Promise<unknown> {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "eo-ported-s2-")));
  const ctx: Ctx = {
    root,
    none: noneWorkspaceKind(join(root, "no-disk")),
    scratch: scratchWorkspaceKind({ db, root: join(root, "scratch") }),
    folder: folderWorkspaceKind({ db }),
  };
  try {
    db.run(sql`PRAGMA foreign_keys = OFF`);
    for (const table of [...TABLES].reverse()) db.run(sql.raw(`DELETE FROM "${table}"`));
    recordedCase.arrange(rows(db), root);
    db.run(sql`PRAGMA foreign_keys = ON`);
    for (const file of recordedCase.files ?? []) {
      const path = join(root, file.path);
      if (file.path.endsWith("/")) mkdirSync(path, { recursive: true });
      else {
        writeFileSync(path, file.content ?? "");
        // Every file a fixed time, so what `filesUnder` answers is the same on every run.
        const mtime = file.mtime ?? NOW - 1000;
        utimesSync(path, mtime / 1000, mtime / 1000);
      }
    }
    const tables = replaced(snapshot(db, TABLES), root, "<root>");
    const fired: unknown[] = [];
    const heard = onCommentPosted(db, (posted, context) => (inUnported() ? undefined : fired.push({ bus: "commentPosted", comment: posted, context: { staysHere: context.staysHere, endsRun: context.endsRun === true } })));
    const pushes: unknown[] = [];
    const stops = (["items:changed", "runs:changed", "messages:changed"] as const).map((channel) => onPush(channel, (payload) => pushes.push({ channel, payload })));
    const marked = new Set<string>();
    const calls: Recorded[] = [];
    vi.useFakeTimers({ toFake: ["Date"], now: NOW });
    try {
      for (const call of recordedCase.calls) {
        const now = call.now ?? NOW;
        vi.setSystemTime(now);
        const args = call.args ?? [];
        const fn = FUNCTIONS[call.fn];
        if (fn === undefined) throw new Error(`no function ${call.fn}`);
        if (call.fn === "markCheckInFlight") marked.add(args[0] as string);
        fired.length = 0;
        pushes.length = 0;
        const recorded: Recorded = { fn: call.fn, args: json(args) as unknown[], now, asked: [], fired: [], pushes: [], tree: [] };
        beginRecording(db, { ...recordedCase.answers?.(root), ...call.answers?.(root) });
        try {
          const returned = await fn(db, replaced(structuredClone(args), "<root>", root), ctx);
          if (returned === undefined) recorded.undefined = true;
          else recorded.returned = unrandomised(replaced(json(returned), root, "<root>"));
        } catch (error) {
          recorded.threw = unrandomised(replaced(error instanceof Error ? error.message : String(error), root, "<root>"));
        } finally {
          recorded.asked = replaced(endRecording(), root, "<root>");
        }
        recorded.fired = JSON.parse(JSON.stringify(fired)) as unknown[];
        recorded.pushes = JSON.parse(JSON.stringify(pushes)) as unknown[];
        recorded.tree = tree(root);
        calls.push(recorded);
      }
    } finally {
      vi.useRealTimers();
      for (const stop of stops) stop();
      heard();
      for (const itemId of marked) markCheckInFlight(db, itemId, false);
    }
    const steady = steadied(calls, tables, replaced(snapshot(db, WRITTEN), root, "<root>"));
    return { what: recordedCase.what, files: recordedCase.files ?? [], tables, calls: steady.calls, after: steady.after };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

it("records what the supervisor's state and timer helpers do, as apps/shell's core/supervisor must", async () => {
  const scripts: unknown[] = [];
  for (const script of SCRIPTS) scripts.push(await recordScript(script));
  const cases: unknown[] = [];
  for (const recordedCase of CASES) cases.push(await record(handle.db, recordedCase));
  // Every function and every object's operation the port holds is exercised, and nothing else.
  const called = new Set(CASES.flatMap((recordedCase) => recordedCase.calls.map((call) => call.fn)));
  expect([...called].sort()).toEqual(Object.keys(FUNCTIONS).sort());
  const operations = [...new Set(SCRIPTS.flatMap((script) => script.steps.map((step) => `${script.object}.${step.op}`)))].sort();
  holdTo("ported-supervisor-state.json", { functions: Object.keys(FUNCTIONS).sort(), operations, tables: TABLES, written: WRITTEN, scripts, cases });
});
