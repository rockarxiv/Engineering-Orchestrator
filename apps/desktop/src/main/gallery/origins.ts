import type { PipelineExport, PipelineStep } from "@eo/core";
import { sameValue } from "@eo/engine";
import type { Db } from "../db/client.js";
import {
  getPipelineOrigin,
  getSetting,
  listAgents,
  listPipelines,
  listRoutesForPipeline,
  listStepsForPipeline,
  pipelinesWithoutOrigin,
  recordPipelineOrigin,
  setSetting,
} from "../db/repos/index.js";
import { hasMessageAbout, openSubjectsOf } from "../db/repos/messagesRepo.js";
import { resolveMessagesAbout, sendMessageHere } from "../messages/messages.js";
import { withKind } from "../stepAgents.js";
import { compareTemplateVersions, isShippedBase, type TemplateHistory, type TemplateVersion } from "./history.js";
import { heldByTheRecord } from "./templateUpdates.js";

/**
 * Origins for the pipelines that predate them (EO-531).
 *
 * A pipeline made from a template since EO-531 records its origin when
 * it is made. Every pipeline before that has none, and the one EO most
 * needs to give one is the seeded Delivery: it is the template, by step
 * id, because the template was generated from it.
 *
 * So once per installation, each pipeline without an origin is matched
 * against the versions the app ships, **by step id**. Nothing else is a
 * fair key. A name is what a person edits, and a pipeline's graph is
 * exactly what a later comparison is going to find the person changed.
 * Step ids survive both, and they are global primary keys that a person
 * drawing a step or importing a pack never chooses — so `worktree`,
 * `merge_request` and the rest are on a pipeline only because it was
 * seeded with them.
 */

/** Where the backfill writes that it has run. */
export const ORIGINS_BACKFILLED_KEY = "templates.originsBackfilledAt";

export interface TemplateMatch {
  version: TemplateVersion;
  /** The template's step ids this pipeline holds, each mapped to itself. */
  stepIds: Record<string, string>;
}

/**
 * The template version a pipeline with these step ids came from, or
 * null.
 *
 * A version **matches** when the pipeline holds more than half of that
 * version's steps. Holding every one is not required: a person may have
 * removed a step, and that is a change of theirs for the comparison to
 * keep, not a reason the pipeline has no template behind it. Holding
 * steps the version does not is allowed for the same reason.
 *
 * Among the versions that match, the one the pipeline holds the **most**
 * steps of wins; then the one it is **missing the fewest** steps of;
 * then the newest. The second rule is the one that decides EO's own
 * Delivery: it holds every step of *Software feature to merge* 1.0 and
 * every step of 1.1 but `pull_request_watch`, so both hold the same
 * number, 1.1 is missing one, and 1.0 — the version before EO-461 — is
 * what it came from.
 *
 * Then, where the caller passes the pipeline's steps, the one whose
 * settings on those steps the pipeline **differs from least** (EO-571).
 * Two versions can have exactly the same step ids — 1.1 and 1.2 differ
 * only in the pull request watch's deadline — and "the newest" would
 * give a pipeline still shaped as 1.1 a 1.2 base. The comparison would
 * then read the week as the person's own setting and never offer the
 * update. This is the one place a graph's content is read here, and only
 * between versions the ids could not tell apart, so a person's edits
 * still never decide whether a pipeline has a template behind it.
 *
 * Where the caller passes the pipeline's routes too, a route's traversal
 * limit counts as one of those settings (EO-921): 1.4 and 1.5 have the
 * same steps set the same way, and differ only in the limit 1.5 puts on
 * Review → Changes requested. So does a route the version has out of a
 * step the pipeline holds, where the pipeline has no route on that
 * result (EO-930): 1.5 and 1.6 differ only in 1.6's To Do → Approved
 * commit unchanged.
 */
export function matchTemplateVersion(
  stepIds: readonly string[],
  history: TemplateHistory,
  steps: readonly MatchedStep[] = [],
  routes: readonly MatchedRoute[] | null = null,
): TemplateMatch | null {
  const held = new Set(stepIds);
  const byId = new Map(steps.map((step) => [step.id as string, step]));
  let best: Candidate | null = null;

  for (const versions of history.values()) {
    for (const version of versions) {
      const ids = version.document.steps.map((step) => step.id);
      const matched = ids.filter((id) => held.has(id)).length;
      const missing = ids.length - matched;
      if (ids.length === 0 || matched * 2 <= ids.length) continue;
      const candidate = { version, matched, missing, differing: differingSettings(version, byId) + differingRoutes(version, held, routes) };
      if (best === null || better(candidate, best)) best = candidate;
    }
  }
  if (best === null) return null;

  const map: Record<string, string> = {};
  for (const step of best.version.document.steps) if (held.has(step.id)) map[step.id] = step.id;
  return { version: best.version, stepIds: map };
}

interface Candidate {
  version: TemplateVersion;
  matched: number;
  missing: number;
  differing: number;
}

/**
 * The settings a version would tell apart from another with the same
 * steps: what kind each is, what it runs, who owns it, how it keeps
 * checking and what it offers. Not inputs or a time limit, which a
 * document leaves to the importing machine and so says nothing about.
 */
const MATCHED_SETTINGS = ["type", "entryAction", "ownerRole", "watch", "results"] as const;

/**
 * A pipeline's step as it is matched: with the kind its agent brings as
 * `ownerRole` (`withKind`, EO-875), since a template names kinds.
 */
export type MatchedStep = Pick<PipelineStep, "id"> & { readonly [F in (typeof MATCHED_SETTINGS)[number]]: unknown };

/** How many of a version's step settings the pipeline holds differently. Nought where the caller gave no steps. */
function differingSettings(version: TemplateVersion, steps: ReadonlyMap<string, MatchedStep>): number {
  let differing = 0;
  for (const step of version.document.steps) {
    const held = steps.get(step.id);
    if (held === undefined) continue;
    for (const field of MATCHED_SETTINGS) if (!sameValue(step[field], held[field])) differing += 1;
  }
  return differing;
}

/** A pipeline's route as it is matched: where it leaves from, on which result, and how often it may be taken. */
export type MatchedRoute = { readonly fromStepId: string; readonly resultKey: string; readonly traversalLimit?: number | null | undefined };

/**
 * How many of a version's routes out of steps the pipeline holds it has
 * differently: not at all (EO-930), or with a different traversal limit
 * (EO-921). Nought where the caller gave no routes.
 */
function differingRoutes(version: TemplateVersion, held: ReadonlySet<string>, routes: readonly MatchedRoute[] | null): number {
  if (routes === null) return 0;
  const limits = new Map(routes.map((route) => [`${route.fromStepId}\u0000${route.resultKey}`, route.traversalLimit ?? null]));
  let differing = 0;
  for (const route of version.document.routes) {
    if (!held.has(route.fromStepId)) continue;
    const key = `${route.fromStepId}\u0000${route.resultKey}`;
    if (!limits.has(key)) differing += 1;
    else if ((route.traversalLimit ?? null) !== limits.get(key)) differing += 1;
  }
  return differing;
}

function better(candidate: Candidate, current: Candidate): boolean {
  if (candidate.matched !== current.matched) return candidate.matched > current.matched;
  if (candidate.missing !== current.missing) return candidate.missing < current.missing;
  if (candidate.differing !== current.differing) return candidate.differing < current.differing;
  // Two slugs cannot tie here in practice — step ids are global — so
  // this orders versions of one template.
  return compareTemplateVersions(candidate.version.version, current.version.version) > 0;
}

export interface BackfillResult {
  /** False when it had already run, or had no history to match against. */
  ran: boolean;
  recorded: { pipelineId: string; slug: string; version: string }[];
}

/**
 * Gives every pipeline without an origin one, where its step ids match
 * a shipped template version — once per installation.
 *
 * On an installation being born this is also how the seeded Delivery
 * gets its origin: migrations write it as a version of the template,
 * step for step, and the first launch matches it to that version. The
 * newest, unless a version shipped since the seed was last written —
 * Software feature to merge 1.2 (EO-571) is not a migration — and then
 * the version the seed is, which `applyTemplateUpdates` brings up to
 * date like any other pipeline.
 *
 * A pipeline that matches nothing keeps no origin, and is never
 * compared. An empty history — a build that did not ship the directory —
 * is not counted as having run, so the next launch of a build that does
 * ship it still gets to match.
 */
export function backfillPipelineOrigins(db: Db, history: TemplateHistory): BackfillResult {
  if (getSetting<number | null>(db, ORIGINS_BACKFILLED_KEY, null) !== null) return { ran: false, recorded: [] };
  if (history.size === 0) return { ran: false, recorded: [] };

  const recorded: BackfillResult["recorded"] = [];
  const agents = listAgents(db);
  db.transaction(() => {
    for (const pipelineId of pipelinesWithoutOrigin(db)) {
      const steps = listStepsForPipeline(db, pipelineId).map((step) => withKind(agents, step));
      const match = matchTemplateVersion(
        steps.map((step) => step.id),
        history,
        steps,
        listRoutesForPipeline(db, pipelineId),
      );
      if (match === null) continue;
      // Made from this base long before anybody recorded it, so no moment
      // to count its edits from: every version it has is the person's.
      recordPipelineOrigin(db, { pipelineId, document: match.version.document, stepIds: match.stepIds, baseMovedAt: null });
      recorded.push({ pipelineId, slug: match.version.slug, version: match.version.version });
    }
    setSetting(db, ORIGINS_BACKFILLED_KEY, Date.now());
  });
  return { ran: true, recorded };
}

/** The message source a base EO cannot place is reported under (EO-939); its subject is the pipeline and the stored base. */
export const UNKNOWN_TEMPLATE_BASE_SOURCE = "template_base_unknown";

export type RebaseResult =
  | { pipelineId: string; outcome: "rebased"; slug: string; from: string; to: string }
  /** Its base matches no version that ships: the origin is kept, and the person told. */
  | { pipelineId: string; outcome: "unmatched"; slug: string; from: string };

/**
 * Moves a pipeline's base onto the shipped version it really is, where
 * its recorded version is not one that ships (EO-939).
 *
 * A template update is applied only when the shipped version is newer
 * than the base's (`newerTemplateVersion`), and that compares numbers
 * alone. A base can carry a number this build's history never gave it:
 * a build from a branch that was never merged moved a Delivery to its
 * own "1.8", and main then shipped different changes as 1.5, 1.6 and
 * 1.7, all skipped as older than 1.8 with nothing said. So at each
 * launch, before the updates, every pipeline whose template has bundled
 * history has its base checked: it is known when a shipped version has
 * its number **and** the same graph — steps, routes and boards. Role
 * prompts are not the graph: history files are refreshed with the
 * current ones, so a stored snapshot of a version EO did ship can differ
 * from today's file of it there and nowhere else.
 *
 * An unknown base is matched to a shipped version by its own steps and
 * routes (`matchTemplateVersion`) — the base, not the pipeline as it is
 * now, since that holds the person's changes, which the comparison is
 * there to keep. The match becomes the base, with the pipeline's step
 * map and the moment its base last moved kept, and `applyTemplateUpdates`
 * takes it from there. A base that matches none keeps its origin, is
 * compared with nothing (`newerTemplateVersion`, and no board is made
 * for its installation), and the person is told once that its updates
 * cannot be applied (invariant 8). That message is resolved on the launch
 * that finds the base shipped or re-bases it. A template with no history here — one from the fetched
 * gallery — is never touched: there is nothing to know its versions by.
 *
 * Not one pipeline's failure for another's: one that throws is logged
 * and left for the next launch.
 */
export function rebaseUnknownOrigins(db: Db, history: TemplateHistory, options: { isTheRecord: boolean; now?: number }): RebaseResult[] {
  const results: RebaseResult[] = [];
  // The messages that still hold this launch, by subject; every other is settled below.
  const unmatched = new Set<string>();
  for (const pipeline of listPipelines(db)) {
    // The record checks the pipelines it holds; a desktop's origin for one would never be compared.
    if (!options.isTheRecord && heldByTheRecord(db, pipeline.id)) continue;
    try {
      const origin = getPipelineOrigin(db, pipeline.id);
      if (origin === null) continue;
      const versions = history.get(origin.slug);
      if (versions === undefined || isShippedBase(origin, history)) continue;

      const match = matchTemplateVersion(
        origin.base.steps.map((step) => step.id),
        new Map([[origin.slug, versions]]),
        origin.base.steps,
        origin.base.routes,
      );
      if (match === null) {
        unmatched.add(tellUnmatched(db, pipeline, origin.version, origin.baseId, origin.base, options));
        results.push({ pipelineId: pipeline.id, outcome: "unmatched", slug: origin.slug, from: origin.version });
        continue;
      }
      recordPipelineOrigin(db, { pipelineId: pipeline.id, document: match.version.document, stepIds: origin.stepIds, baseMovedAt: origin.baseMovedAt });
      results.push({ pipelineId: pipeline.id, outcome: "rebased", slug: origin.slug, from: origin.version, to: match.version.version });
    } catch (error) {
      console.warn(`[eo] the template base of pipeline ${pipeline.id} could not be checked and was left for the next launch: ${error instanceof Error ? error.message : String(error)}`);
      // Not known to be settled, so its message, if any, stays.
      for (const subject of openSubjectsOf(db, UNKNOWN_TEMPLATE_BASE_SOURCE)) if (subject.startsWith(`${pipeline.id}:`)) unmatched.add(subject);
    }
  }
  // A message whose base this launch re-based, found shipped, or no longer
  // holds — a later build shipped it, or the pipeline is gone or archived —
  // no longer says anything true, and updates may resume: it is resolved.
  for (const subject of openSubjectsOf(db, UNKNOWN_TEMPLATE_BASE_SOURCE)) {
    if (!unmatched.has(subject)) resolveMessagesAbout(db, UNKNOWN_TEMPLATE_BASE_SOURCE, subject, options.now);
  }
  return results;
}

/**
 * The message for a base no shipped version matches: once per pipeline
 * and base, however many launches it stays so. Answers its subject.
 */
function tellUnmatched(
  db: Db,
  pipeline: { id: string; name: string; projectId: string | null },
  version: string,
  baseId: string,
  base: PipelineExport,
  options: { isTheRecord: boolean; now?: number },
): string {
  const subject = `${pipeline.id}:${baseId}`;
  if (hasMessageAbout(db, UNKNOWN_TEMPLATE_BASE_SOURCE, subject)) return subject;
  const template = base.template === null ? "its template" : `the ${base.template.title} template`;
  sendMessageHere(
    db,
    {
      projectId: pipeline.projectId,
      source: UNKNOWN_TEMPLATE_BASE_SOURCE,
      subject,
      body:
        `EO cannot apply template updates to "${pipeline.name}". It records version ${version} of ${template} as what it was made from, but that is not a version this copy of EO ships, and its steps match none that it does, so EO cannot tell what the template changed from what you changed. ` +
        `The pipeline keeps working as it is; only its template's updates are not applied.`,
    },
    options.isTheRecord,
    options.now,
  );
  return subject;
}
