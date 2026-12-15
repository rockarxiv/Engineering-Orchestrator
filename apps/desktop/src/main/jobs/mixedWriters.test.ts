import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Job, Uuid } from "@eo/core";
import { sql } from "drizzle-orm";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { openDb, type Db, type DbHandle } from "../db/client.js";
import { getJobWatchState, listItems, listJobEvents, recordJobEvent, saveJobWatchState, setJobPaused } from "../db/repos/index.js";
import { messagesAboutJob, openMigratedTestDbAt } from "../db/testHelpers.js";
import { fireJob } from "./fire.js";
import { createJob } from "./jobs.js";
import { receiveWebhook } from "./webhook.js";
import { mintWebhookSecret, signWebhook } from "./webhookSignature.js";

/**
 * The writes the backend shares with the core's jobs loop (rust/CORE.md,
 * "A rule for every mixed step", W1's pairs): Run now's firing against
 * the sweep, a webhook's held rows against their release, and a watch's
 * state against the watch loop.
 *
 * Two connections to one database file stand in for the two processes.
 * The second has no busy timeout, so a write it tries while the first
 * holds the write lock is refused at once — which is how these tests see
 * *when* the backend's transactions take that lock. Each must take it at
 * BEGIN, before its first read: a deferred transaction takes it at its
 * first write, and a commit from the core between the two leaves it
 * unable to write at all (SQLITE_BUSY, whatever the busy timeout).
 */

let directory: string;
let here: DbHandle;
let core: DbHandle;

beforeEach(() => {
  directory = mkdtempSync(join(tmpdir(), "eo-mixed-writers-"));
  const path = join(directory, "eo.db");
  here = openMigratedTestDbAt(path);
  here.db.run(sql`CREATE TABLE probe_writes (at INTEGER NOT NULL)`);
  core = openDb(path);
  core.db.all(sql`PRAGMA busy_timeout = 0`);
});

afterEach(() => {
  core.close();
  here.close();
  rmSync(directory, { recursive: true, force: true });
});

interface Probes {
  /** Run before the outermost transaction numbered `n` (from 1) begins. */
  beforeBegin?: (n: number) => void;
}

/**
 * `here.db`, with the core trying a write at the start of every
 * outermost transaction — after BEGIN, before anything inside it runs.
 * `refused` records, per transaction, whether that write was turned away.
 */
function probed(probes: Probes = {}): { db: Db; refused: boolean[] } {
  const refused: boolean[] = [];
  let depth = 0;
  const target = here.db;
  const transaction: Db["transaction"] = (fn, config) => {
    if (depth === 0) probes.beforeBegin?.(refused.length + 1);
    return target.transaction((tx) => {
      depth += 1;
      try {
        if (depth === 1) refused.push(coreWriteRefused());
        return fn(tx);
      } finally {
        depth -= 1;
      }
    }, config);
  };
  const db = new Proxy(target, {
    get(object, property, receiver): unknown {
      return property === "transaction" ? transaction : Reflect.get(object, property, receiver);
    },
  });
  return { db, refused };
}

function coreWriteRefused(): boolean {
  try {
    core.db.run(sql`INSERT INTO probe_writes (at) VALUES (1)`);
    return false;
  } catch (error) {
    // Drizzle wraps the driver's error and keeps it as the cause.
    const cause: unknown = error instanceof Error ? error.cause : undefined;
    if (typeof cause === "object" && cause !== null && "code" in cause && cause.code === "SQLITE_BUSY") return true;
    throw error;
  }
}

const TEMPLATE = { type: "developer:story", title: "Deploy for {{date}}", body: "Filed by {{job}}." };
const SECRET = mintWebhookSecret();
const T = new Date(2026, 8, 22, 9, 0, 0).getTime();

function newJob(trigger: Parameters<typeof createJob>[1]["trigger"]): Job {
  const result = createJob(here.db, { projectId: null, name: "Deploys", trigger, pipelineId: "default", template: TEMPLATE });
  if (!result.ok) throw new Error(result.problem);
  return result.job;
}

function webhookJob(): Job {
  return newJob({ kind: "webhook", path: "deploys", secret: SECRET, mapping: { title: null, body: null, eventKey: "/id", spec: {} } });
}

function deliver(db: Db, id: string) {
  const body = JSON.stringify({ id });
  return receiveWebhook(db, { path: "deploys", rawBody: body, signature: signWebhook(SECRET, T, body), timestamp: String(T), now: T });
}

function deployItems(): number {
  return listItems(here.db).filter((item) => item.title.startsWith("Deploy")).length;
}

describe("Run now's firing", () => {
  it("holds the write lock from its first read", () => {
    const job = newJob({ kind: "manual" });
    const { db, refused } = probed();

    const result = fireJob(db, job, { dueAt: T });

    expect(result.problem).toBeNull();
    expect(result.item).not.toBeNull();
    expect(refused).toEqual([true]);
  });
});

describe("a webhook delivery", () => {
  it("decides at the door, and files, each holding the write lock from its first read", async () => {
    webhookJob();
    const { db, refused } = probed();

    const answer = await deliver(db, "evt-1");

    expect(answer.outcome).toBe("created");
    expect(refused.length).toBeGreaterThanOrEqual(2);
    expect(refused.every(Boolean)).toBe(true);
  });

  it("holds an event in the transaction that read why it must wait", async () => {
    const job = webhookJob();
    setJobPaused(here.db, job.id as Uuid, T - 1000, "by hand");
    const { db, refused } = probed();

    const answer = await deliver(db, "evt-1");

    expect(answer).toMatchObject({ status: 202, outcome: "held" });
    expect(refused).toEqual([true]);
  });

  it("holds the event when the job was paused while its entry checks ran, rather than filing it", async () => {
    const job = webhookJob();
    // The core pauses the job (a budget trip) after the door let the
    // event through and before the transaction that files it began.
    const { db } = probed({ beforeBegin: (n) => (n === 2 ? void setJobPaused(core.db, job.id as Uuid, T, "budget") : undefined) });

    const answer = await deliver(db, "evt-1");

    expect(answer).toMatchObject({ status: 202, outcome: "held" });
    expect(answer.event?.reason).toBe("This job is paused, so its events wait until it is resumed.");
    expect(deployItems()).toBe(0);
    expect(messagesAboutJob(here.db, job.id).map((message) => message.body)).toEqual([
      'An event for "Deploys" is waiting. This job is paused, so its events wait until it is resumed.',
    ]);
  });

  it("answers a duplicate when the same event was filed while its entry checks ran", async () => {
    const job = webhookJob();
    const { db } = probed({
      beforeBegin: (n) =>
        n === 2 ? void recordJobEvent(core.db, { jobId: job.id as Uuid, receivedAt: T, eventKey: "evt-1", payload: "{}", outcome: "created" }) : undefined,
    });

    const answer = await deliver(db, "evt-1");

    expect(answer).toMatchObject({ status: 200, outcome: "deduplicated" });
    expect(deployItems()).toBe(0);
    expect(listJobEvents(here.db, job.id as Uuid).map((event) => event.outcome)).toEqual(["deduplicated", "created"]);
  });
});

describe("a watch's state", () => {
  it("is read and written in one transaction holding the write lock", () => {
    const job = newJob({ kind: "manual" });
    saveJobWatchState(here.db, job.id as Uuid, { lastAnswer: "waiting", consecutiveFailures: 3 });
    const { db, refused } = probed();

    saveJobWatchState(db, job.id as Uuid, { consecutiveFailures: 0, lastError: null, nextCheckAt: T });

    expect(refused).toEqual([true]);
    expect(getJobWatchState(here.db, job.id as Uuid)).toMatchObject({ lastAnswer: "waiting", consecutiveFailures: 0, nextCheckAt: T });
  });
});
