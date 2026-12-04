import { parseQualifiedItemType, type Item, type Job, type JobOccurrence, type Uuid } from "@eo/core";
import type { Db } from "../db/client.js";
import { createItem, creationRefusal, getPipeline, getProject, recordOccurrence, resolveItemType } from "../db/repos/index.js";
import { runWithEntryVerdicts } from "../db/repos/entryRulesRepo.js";
import type { CreateItemInput } from "../db/repos/itemsRepo.js";
import { withModuleEntryChecks } from "../modules/entryChecks.js";
import { isProjectReplica } from "../db/recordRole.js";
import { existingBranchRefusal, storyGitState } from "../roles/refine.js";
import { jobRepository, type JobRepositoryAnswer } from "./repository.js";
import { fillTemplate } from "./template.js";
import { JOB_MESSAGE_SOURCE, messageJobOwner } from "./ownerMessage.js";

/**
 * Firing a job (EO-304, `ARCHITECTURE.md`, "What a job records").
 *
 * One occurrence, one item, in one transaction. The occurrence is the
 * durable record `pullSchedule.ts` never had — it kept its last-run time
 * in memory, so a desktop that closed forgot what it had done — and it
 * is what the item's provenance is read back through.
 *
 * Every way of not firing ends in a message to the job's owner
 * (invariant #8, EO-729): at the moment a firing fails there is no item
 * to comment on, so the person who must act is told directly.
 */

export interface FireOptions {
  /** The moment the occurrence is *for*. Defaults to now, which is what a manual run means. */
  dueAt?: number;
  /**
   * What this particular firing puts in place of the template's own
   * text (EO-332, ARCHITECTURE.md, "What a job records").
   *
   * One caller: a webhook, whose mapping reads the title, the body and
   * the item type's spec fields out of the payload it arrived with
   * (`jobs/webhook.ts`). Absent for every other trigger, which is what
   * a template being a *template* means — a schedule stamps the same
   * item out every morning, and a field that varied would be a second
   * definition of the job hidden in the occurrence.
   *
   * Each member is a replacement rather than a merge, and an absent
   * one leaves the template's own text standing: a mapping that names
   * only the title is a job whose body is still the sentence its owner
   * wrote. The blanks are filled first and then overridden, so
   * `{{date}}` in a template a webhook replaces costs nothing and a
   * template it does not replace behaves exactly as it always has.
   */
  overrides?: FireOverrides;
  /**
   * The moment the firing *happens*, against `dueAt`'s moment it was
   * *for* (EO-332).
   *
   * They are the same for a schedule caught up on time and for a press,
   * and they are not for a webhook event that arrived at 09:00 and was
   * held until 11:00 — `dueAt` keeps the arrival, because that is what
   * the event's own row keeps, and this is when EO got to it.
   *
   * Injected for `CatchUpDeps.now`'s reason as well: it is what a test
   * of the release order drives, and a cap counted off `Date.now()`
   * could only be tested by waiting an hour.
   */
  firedAt?: number;
  /**
   * What the pipeline's module entry rules said of this firing's item
   * (EO-736), worked out beforehand by `jobEntryVerdicts` — the firing
   * itself is one synchronous transaction that cannot wait on a module.
   * Absent where nobody asked, and then a module rule refuses the item,
   * saying it cannot run here.
   */
  entryVerdicts?: ReadonlyMap<string, string | null>;
  /**
   * Tell nobody about a refusal: the caller words it itself, or decides
   * it was already said (EO-753, a watch finding refused again for the
   * same reason). The `failed` occurrence is written all the same.
   */
  quiet?: boolean;
}

/** What a trigger may put in place of the template — see `FireOptions.overrides`. */
export interface FireOverrides {
  title?: string;
  body?: string;
  spec?: Record<string, unknown>;
  /**
   * A branch that already exists, to work on instead of cutting one
   * (EO-753, a watch finding's). Judged as `ctx.createItem` judges it
   * (EO-648): a name git would not take, or a pipeline whose entry works
   * on no branch, refuses the firing.
   */
  existingBranch?: string;
  /**
   * The repository to file on, in place of the job's own (EO-856) or the
   * project's only one (EO-857, a watch finding's `repository`, already
   * matched to one of the job's project's repositories by `watch.ts`).
   */
  workspaceId?: Uuid;
}

export interface FireResult {
  /**
   * The row written for this attempt, or null where nothing was
   * written at all (EO-325).
   *
   * Null in one situation and it is new: the job's project is not this
   * installation's to file work on — a transfer in flight, or one that
   * has finished and left this machine a replica. Every *other* way of
   * not firing writes a `failed` row, because a failure is a thing that
   * happened here and the history is the point. This is the opposite: a
   * row saying "this machine declined" is a row the record never hears
   * about, on a project whose whole account of itself is meant to be
   * the record's.
   */
  occurrence: JobOccurrence | null;
  /** Null when the occurrence is `failed`. */
  item: Item | null;
  /** The sentence the owner was told, or null when it fired. */
  problem: string | null;
  /**
   * The pipeline's entry rules refused what this firing would have filed
   * (EO-610). Set apart because it is about this one item and not about
   * the job, so a webhook does not hold the event to try it again.
   */
  refusedAtEntry?: true;
  /**
   * The job's repository could not be answered (EO-856): the one it names
   * has left its project, or it names none where the project has several
   * and the entry step needs one. About the job rather than the event, but
   * a webhook keeps the `failed` occurrence and the owner's message rather
   * than holding the event, as every other door does: holding it would
   * wait on something only a person changing the job can put right.
   */
  refusedForRepository?: true;
}

/** Carries a refusal out through the transaction that has to roll back for it. */
class Refused extends Error {
  constructor(
    readonly reason: string,
    readonly refusedAtEntry = false,
    readonly refusedForRepository = false,
  ) {
    super(reason);
    this.name = "Refused";
  }
}

/**
 * The repository one firing files on: the one the firing names, which
 * wins over the job's (EO-857), else `jobRepository`'s answer (EO-856).
 */
function firingRepository(db: Db, job: Job, overrides: FireOverrides): JobRepositoryAnswer {
  return overrides.workspaceId === undefined ? jobRepository(db, job) : { ok: true, workspaceId: overrides.workspaceId };
}

/**
 * What one firing asks `createItem` for: the template with its blanks
 * filled, on the pipeline's entry step, in `workspaceId`.
 *
 * `workspaceId` is `firingRepository`'s answer: the repository the firing
 * names (a watch finding's `repository`, EO-857), else the one the job
 * names (EO-856), else the project's only one (EO-855), as an item from
 * the board, an assistant's proposal and `ctx.createItem` gets — without
 * one, an entry step that cuts a branch has nothing to cut it from.
 */
function firingInput(job: Job, dueAt: number, overrides: FireOverrides, pipelineId: Uuid, entryStepId: string, workspaceId: Uuid | null): CreateItemInput {
  const template = job.template!;
  const blanks = { dueAt, job: job.name };
  const git = overrides.existingBranch === undefined ? undefined : storyGitState({ existingBranch: overrides.existingBranch });
  return {
    type: parseQualifiedItemType(template.type) ?? template.type,
    title: overrides.title ?? fillTemplate(template.title, blanks),
    body: overrides.body ?? (template.body === null ? null : fillTemplate(template.body, blanks)),
    ...(overrides.spec === undefined ? {} : { spec: overrides.spec }),
    ...(git === undefined ? {} : { git }),
    projectId: job.projectId as Uuid | null,
    workspaceId,
    pipelineId,
    stepId: entryStepId,
    createdBy: job.ownerId as Uuid,
  };
}

/**
 * Why the existing branch this firing names cannot be worked on, or null
 * (EO-753): `existingBranchRefusal`, the check `ctx.createItem`'s door
 * makes (EO-648), asked of the item as it would be created. A type that
 * does not resolve is left to `createItem`, which refuses it in its own
 * words.
 */
function existingBranchProblem(db: Db, input: CreateItemInput, branch: string): string | null {
  const type = resolveItemType(db, input.projectId ?? null, input.type);
  if (!type.ok) return null;
  return existingBranchRefusal(db, input.title, branch, {
    container: type.type.container,
    workspaceId: input.workspaceId ?? null,
    projectId: input.projectId ?? null,
    pipelineId: input.pipelineId ?? null,
    stepId: input.stepId ?? null,
    pipelineVersionId: null,
  });
}

/**
 * What the pipeline's module entry rules say of the item this firing would
 * file (EO-736, ARCHITECTURE.md, "Entry rules"), for `FireOptions.entryVerdicts`.
 *
 * Run before the firing, because the firing is one transaction and a
 * module is a subprocess. Reads only: the item is judged as `createItem`
 * would judge it, and nothing is written. Empty where there is nothing to
 * run — no template, no pipeline, a data rule that refuses already.
 * `options.dueAt` must be the one the firing is given, since the title's
 * blanks are filled from it.
 */
export async function jobEntryVerdicts(db: Db, job: Job, options: FireOptions & { dueAt: number }): Promise<Map<string, string | null>> {
  const verdicts = new Map<string, string | null>();
  if (job.template === null || job.pipelineId === null) return verdicts;
  const pipeline = getPipeline(db, job.pipelineId);
  if (pipeline === undefined || pipeline.entryStepId === null) return verdicts;
  const repository = firingRepository(db, job, options.overrides ?? {});
  if (!repository.ok) return verdicts;
  const input = firingInput(job, options.dueAt, options.overrides ?? {}, pipeline.id as Uuid, pipeline.entryStepId, repository.workspaceId);
  const type = resolveItemType(db, input.projectId ?? null, input.type);
  if (!type.ok) return verdicts;
  // Judged until it settles, so a rule published or a module changed
  // while a check ran is asked again here rather than failing the firing.
  await withModuleEntryChecks(db, "job", () => creationRefusal(db, input, type.type), verdicts);
  return verdicts;
}

/**
 * `fireJob`, with the module entry rules run first (EO-736): what every
 * door that can wait fires through.
 */
export async function fireJobChecked(db: Db, job: Job, options: FireOptions = {}): Promise<FireResult> {
  const pinned = { ...options, dueAt: options.dueAt ?? Date.now() };
  return fireJob(db, job, { ...pinned, entryVerdicts: await jobEntryVerdicts(db, job, pinned) });
}

/**
 * Stamps one item out of the job's template and records what happened.
 *
 * `createdBy` is the owner, not the person who pressed the button:
 * whoever asks EO to run a job now, the work is the owner's — it fills
 * their inbox and draws on their budget (ARCHITECTURE.md, "Controls"). In solo mode they are
 * the same person, which is exactly why writing it down now is what
 * stops them silently diverging in 7b.
 *
 * The item lands on the pipeline's *entry* step and not on its lowest
 * position: entry is explicit for the design's reason, so reordering the
 * columns never silently re-routes what a job files.
 */
export function fireJob(db: Db, job: Job, options: FireOptions = {}): FireResult {
  const dueAt = options.dueAt ?? Date.now();

  /**
   * A job whose project this installation is not the writer for
   * (EO-325).
   *
   * Before the transaction rather than inside it, and writing no
   * occurrence, which is the difference between this and every other
   * refusal here. A `failed` row is a thing that happened on this
   * machine and the history is the point; a row saying "this machine
   * declined to file work on somebody else's project" is a row the
   * record never hears about, on a project whose whole account of
   * itself is meant to be the record's.
   *
   * Here for the reason the pause guard is here, and the review found
   * what the alternative costs: the tick was gated and the presses were
   * not, so Run now — and a reply of "run it now" to an offer made
   * before the move — filed an item and an occurrence on a machine that
   * is a replica of the project they belong to.
   *
   * Two sentences, because they are two situations a person can act on.
   * **Adopting** is a transfer in flight, on either side of it: the rows
   * are half here and half there, and a new item filed into the middle
   * belongs to neither. **The record's** is the finished state on the
   * machine that handed it over: the record files this now, and the work
   * still runs here when the record leases it (ARCHITECTURE.md, "Where a job runs").
   *
   * The person is told either way (invariant #8), and told here:
   * it is an account of what *this machine* did, like the drain's note
   * about its own queue, and the record has its own view of the same
   * job — so the message is the person in front of this machine's,
   * about no project, and never goes to the record.
   */
  const project = job.projectId === null ? undefined : getProject(db, job.projectId as Uuid);
  const notOurs =
    project?.adoptingAt != null
      ? `"${project.name}" is being moved to your organisation's record, so nothing new is filed on it until that is done.`
      : isProjectReplica(db, job.projectId as Uuid | null)
        ? "This project is on your organisation's record now, so the record files its work rather than this machine."
        : null;
  if (notOurs !== null) {
    messageJobOwner(db, job, `EO did not run "${job.name}". ${notOurs}`, { source: JOB_MESSAGE_SOURCE.declined, staysHere: true });
    return { occurrence: null, item: null, problem: notOurs };
  }

  try {
    // `immediate`: the write lock is taken at BEGIN rather than at the
    // first write (rust/CORE.md, "A rule for every mixed step"). While
    // the core's scheduler sweeps in another process, a deferred
    // transaction that read the pipeline here and then met the sweep's
    // commit could not upgrade to a writer — SQLite answers that with
    // SQLITE_BUSY at once, whatever the busy timeout — and Run now would
    // fail where it should only have waited its turn. Nested inside a
    // caller's transaction (a webhook's, a watch finding's) this is a
    // savepoint, and the caller's own BEGIN decides.
    return db.transaction(() => {
      // A paused job files nothing, whichever door this was reached
      // through (EO-307). Here rather than at each caller because that
      // is what makes the sentence true: Run now, a reply saying "Run
      // it now" to an offer made before the pause, and anything a later
      // trigger adds all arrive at this one function, and a guard
      // written at three of them is a guard the fourth forgets. The
      // tick never gets this far — it writes a `skipped` row with
      // `paused`, which is what a due occurrence deserves; this is for
      // the presses, and a press is not an occurrence that came round.
      if (job.pausedAt !== null) {
        throw new Refused("It is paused, so it files nothing until it is resumed.");
      }
      // And a job somebody deleted files nothing at all, for the same
      // reason and at the same door (EO-308). Its row survives as a
      // tombstone so that the items it filed can still name it, which
      // means `getJob` answers for one — so the guard has to be here,
      // where every way of firing arrives, rather than at each caller.
      if (job.deletedAt !== null) {
        throw new Refused("It has been deleted, so it files nothing.");
      }
      const template = job.template;
      if (template === null || job.pipelineId === null) {
        throw new Refused("This job has no pipeline and template to file work with, so there was nothing to create.");
      }
      const pipeline = getPipeline(db, job.pipelineId);
      if (!pipeline) throw new Refused("The pipeline this job files work on no longer exists.");
      if (pipeline.archivedAt !== null) throw new Refused(`"${pipeline.name}" has been deleted, so nothing new can start on it.`);
      if (pipeline.entryStepId === null) {
        throw new Refused(`"${pipeline.name}" has no step for new work to start on, so there was nowhere to file this.`);
      }

      // The repository it files on (EO-856), asked again here because
      // one can leave the project, or a second join it, after the save.
      const repository = firingRepository(db, job, options.overrides ?? {});
      if (!repository.ok) throw new Refused(repository.problem, false, true);
      const input = firingInput(job, dueAt, options.overrides ?? {}, pipeline.id as Uuid, pipeline.entryStepId, repository.workspaceId);
      const branch = options.overrides?.existingBranch;
      const unusable = branch === undefined ? null : existingBranchProblem(db, input, branch);
      if (unusable !== null) throw new Refused(unusable);
      // With the module rules' verdicts, where the caller worked them
      // out (EO-736); a rule with none refuses, saying it cannot run here.
      const { entryVerdicts } = options;
      const created = entryVerdicts === undefined ? createItem(db, input) : runWithEntryVerdicts("job", entryVerdicts, () => createItem(db, input), { final: true }).result;
      if (!created.ok) throw new Refused(created.problem, created.refusedAtEntry === true);

      const occurrence = recordOccurrence(db, {
        jobId: job.id as Uuid,
        dueAt,
        status: "fired",
        firedAt: options.firedAt ?? Date.now(),
        itemId: created.item.id,
      });
      return { occurrence, item: created.item, problem: null };
    }, { behavior: "immediate" });
  } catch (error) {
    if (!(error instanceof Refused)) throw error; // a genuine fault, not a guard
    // Outside the rolled-back transaction, so the record of the failure
    // survives the failure. `reason` and the message carry the same
    // sentence on purpose: the row is what the history lists and the
    // message is what reaches the person, and two wordings would be two
    // accounts of one event.
    const occurrence = recordOccurrence(db, {
      jobId: job.id as Uuid,
      dueAt,
      status: "failed",
      firedAt: options.firedAt ?? Date.now(),
      reason: error.reason,
    });
    if (options.quiet !== true) messageJobOwner(db, job, `"${job.name}" could not run. ${error.reason}`, { source: JOB_MESSAGE_SOURCE.failed });
    return {
      occurrence,
      item: null,
      problem: error.reason,
      ...(error.refusedAtEntry ? { refusedAtEntry: true as const } : {}),
      ...(error.refusedForRepository ? { refusedForRepository: true as const } : {}),
    };
  }
}
