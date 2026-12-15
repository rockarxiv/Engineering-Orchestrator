import { eq } from "drizzle-orm";
import type { Uuid } from "@eo/core";
import type { Db } from "../client.js";
import { jobWatchStates } from "../schema.js";

/**
 * Where each watch job's checks stand (EO-753, migration 0169): one row
 * per job, updated in place, and none before its first check.
 */

export interface JobWatchStateRow {
  jobId: string;
  lastCheckedAt: number | null;
  lastAnswer: string | null;
  nextCheckAt: number | null;
  consecutiveFailures: number;
  lastError: string | null;
  waitingForItemId: string | null;
}

export function getJobWatchState(db: Db, jobId: Uuid): JobWatchStateRow | undefined {
  return db.select().from(jobWatchStates).where(eq(jobWatchStates.jobId, jobId)).get();
}

/**
 * Writes what the patch names, making the row where there is none.
 *
 * The read and the upsert are one `immediate` transaction (rust/CORE.md,
 * "A rule for every mixed step"): the upsert writes every column, the
 * ones the patch does not name copied from the read, so a write the
 * core's watch loop committed between the two would be put back the way
 * it was — `jobs:resume` resetting a watch's failures while a check that
 * ended records its answer. Immediate rather than deferred so that the
 * read already holds the write lock, and the core's commit waits on the
 * busy timeout instead of turning this upgrade into SQLITE_BUSY.
 */
export function saveJobWatchState(db: Db, jobId: Uuid, patch: Partial<Omit<JobWatchStateRow, "jobId">>): JobWatchStateRow {
  return db.transaction(() => saveJobWatchStateNow(db, jobId, patch), { behavior: "immediate" });
}

function saveJobWatchStateNow(db: Db, jobId: Uuid, patch: Partial<Omit<JobWatchStateRow, "jobId">>): JobWatchStateRow {
  const before = getJobWatchState(db, jobId);
  const next: JobWatchStateRow = {
    jobId,
    lastCheckedAt: null,
    lastAnswer: null,
    nextCheckAt: null,
    consecutiveFailures: 0,
    lastError: null,
    waitingForItemId: null,
    ...before,
    ...patch,
  };
  const columns = {
    lastCheckedAt: next.lastCheckedAt,
    lastAnswer: next.lastAnswer,
    nextCheckAt: next.nextCheckAt,
    consecutiveFailures: next.consecutiveFailures,
    lastError: next.lastError,
    waitingForItemId: next.waitingForItemId,
  };
  db.insert(jobWatchStates).values(next).onConflictDoUpdate({ target: jobWatchStates.jobId, set: columns }).run();
  return next;
}
