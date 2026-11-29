import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { sql } from "drizzle-orm";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { UNCHANGED_SINCE_APPROVAL_RESULT, uuidv7, type Uuid } from "@eo/core";
import type { DbHandle } from "../db/client.js";
import {
  createPipeline,
  createStep,
  getPipeline,
  getPipelineOrigin,
  getSetting,
  listAgents,
  listPipelines,
  listRoutesForPipeline,
  listStepsForPipeline,
  recordPipelineOrigin,
  type TemplateDocument,
} from "../db/repos/index.js";
import { openMessageAbout } from "../db/repos/messagesRepo.js";
import { withKind } from "../stepAgents.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { loadTemplateHistory, type TemplateHistory } from "./history.js";
import { templateHistoryUpTo } from "./historyTestHelpers.js";
import { backfillPipelineOrigins, matchTemplateVersion, ORIGINS_BACKFILLED_KEY, rebaseUnknownOrigins, UNKNOWN_TEMPLATE_BASE_SOURCE } from "./origins.js";
import { applyTemplateUpdates } from "./templateUpdates.js";

/**
 * Origins for pipelines that predate them (EO-531): matched once, by
 * step id, against the template versions the app ships.
 */

const GALLERY_DIRECTORY = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", "resources", "gallery");
const SOFTWARE = "software-feature-to-merge";

/** EO's own Delivery: the template's steps from `worktree` to `ready_to_merge`, and no `pull_request_watch`. */
const DELIVERY_BEFORE_EO_461 = ["worktree", "repository_index", "todo", "review", "merge_request", "ready_to_merge"];

let handle: DbHandle;
let history: TemplateHistory;

beforeEach(() => {
  handle = openMigratedTestDb();
  history = loadTemplateHistory(GALLERY_DIRECTORY);
});

afterEach(() => {
  handle.close();
});

describe("matching step ids against the history", () => {
  it("maps a pipeline shaped like EO's Delivery, with no pull_request_watch, to the version before EO-461", () => {
    const match = matchTemplateVersion(DELIVERY_BEFORE_EO_461, history);
    expect(match?.version.slug).toBe(SOFTWARE);
    expect(match?.version.version).toBe("1.0");
    expect(match?.stepIds).toEqual(Object.fromEntries(DELIVERY_BEFORE_EO_461.map((id) => [id, id])));
  });

  it("maps the same shape to 1.0 when the person has added a step of their own", () => {
    expect(matchTemplateVersion([...DELIVERY_BEFORE_EO_461, uuidv7()], history)?.version.version).toBe("1.0");
  });

  it("maps a pipeline that watches its pull request to the current version, when only its step ids are known", () => {
    expect(matchTemplateVersion([...DELIVERY_BEFORE_EO_461, "pull_request_watch"], history)?.version.version).toBe("1.3");
  });

  /**
   * 1.1 and 1.2 have the same step ids (EO-571), so the ids cannot tell
   * them apart. The steps can: a watch that gives up after a week is
   * 1.1's, and one that never gives up is 1.2's — or 1.3's, which differs
   * from 1.2 only in the question first run asks (EO-664), so the newest
   * of the two is the one.
   */
  it("tells two versions with the same steps apart by what the steps are set to", () => {
    // Matched with the kind each step's agent brings, as `backfillPipelineOrigins` reads them (EO-875).
    const agents = listAgents(handle.db);
    const steps = listStepsForPipeline(handle.db, "default").map((step) => withKind(agents, step));
    const ids = steps.map((step) => step.id);
    expect(steps.find((step) => step.id === "pull_request_watch")?.watch).toEqual({ everyMinutes: 5, giveUpAfterHours: 168 });
    expect(matchTemplateVersion(ids, history, steps)?.version.version).toBe("1.1");

    const neverGivesUp = steps.map((step) => (step.id === "pull_request_watch" ? { ...step, watch: { everyMinutes: 5, giveUpAfterHours: 168, neverGivesUp: true } } : step));
    expect(matchTemplateVersion(ids, history, neverGivesUp)?.version.version).toBe("1.3");
  });

  /**
   * 1.4 and 1.5 have the same steps set the same way (EO-921): 1.5 only
   * puts a limit of 4 on Review → Changes requested. So the routes'
   * limits tell them apart, and a Delivery shaped as 1.4 is not taken for
   * 1.5 and left without the update that brings the limit.
   */
  it("tells 1.4 from 1.5 by the limit on Review → Changes requested", () => {
    const upTo14 = templateHistoryUpTo(GALLERY_DIRECTORY, SOFTWARE, "1.4");
    backfillPipelineOrigins(handle.db, upTo14);
    applyTemplateUpdates(handle.db, upTo14, { isTheRecord: false });
    const agents = listAgents(handle.db);
    const steps = listStepsForPipeline(handle.db, "default").map((step) => withKind(agents, step));
    const ids = steps.map((step) => step.id);
    const routes = listRoutesForPipeline(handle.db, "default");
    expect(routes.some((route) => route.traversalLimit !== null)).toBe(false);

    expect(matchTemplateVersion(ids, history, steps, routes)?.version.version).toBe("1.4");
    const limited = routes.map((route) => (route.fromStepId === "review" && route.resultKey === "changes_requested" ? { ...route, traversalLimit: 4 } : route));
    expect(matchTemplateVersion(ids, history, steps, limited)?.version.version).toBe("1.5");
  });

  /**
   * 1.5 and 1.6 have the same steps set the same way (EO-930): 1.6 only
   * adds To Do → Merge Request on `unchanged_since_approval`. So a route
   * the version has and the pipeline lacks tells them apart, and a
   * Delivery shaped as 1.5 is not taken for 1.6 and left without it.
   */
  it("tells 1.5 from 1.6 by To Do's route past Review", () => {
    const upTo15 = templateHistoryUpTo(GALLERY_DIRECTORY, SOFTWARE, "1.5");
    backfillPipelineOrigins(handle.db, upTo15);
    applyTemplateUpdates(handle.db, upTo15, { isTheRecord: false });
    const agents = listAgents(handle.db);
    const steps = listStepsForPipeline(handle.db, "default").map((step) => withKind(agents, step));
    const ids = steps.map((step) => step.id);
    const routes = listRoutesForPipeline(handle.db, "default");
    expect(routes.some((route) => route.resultKey === UNCHANGED_SINCE_APPROVAL_RESULT)).toBe(false);

    expect(matchTemplateVersion(ids, history, steps, routes)?.version.version).toBe("1.5");
    const withSkip = [...routes, { fromStepId: "todo", resultKey: UNCHANGED_SINCE_APPROVAL_RESULT, traversalLimit: null }];
    expect(matchTemplateVersion(ids, history, steps, withSkip)?.version.version).toBe("1.6");
  });

  /**
   * 1.6 and 1.7 have the same steps and differ only on Done (EO-937):
   * 1.7 takes Approve off its results and its route on `approved`. Done's
   * results tell them apart, so a Delivery shaped as 1.6 is matched to
   * 1.6, not tied with 1.7 and taken for the newer, and so it gets the
   * update that takes Approve away.
   */
  it("tells 1.6 from 1.7 by Done's Approve, and the update to 1.7 leaves Done with Send back alone", () => {
    const upTo16 = templateHistoryUpTo(GALLERY_DIRECTORY, SOFTWARE, "1.6");
    backfillPipelineOrigins(handle.db, upTo16);
    applyTemplateUpdates(handle.db, upTo16, { isTheRecord: false });
    expect(getPipelineOrigin(handle.db, "default")?.version).toBe("1.6");
    const agents = listAgents(handle.db);
    const steps = listStepsForPipeline(handle.db, "default").map((step) => withKind(agents, step));
    const ids = steps.map((step) => step.id);
    const routes = listRoutesForPipeline(handle.db, "default");
    const done = () => listStepsForPipeline(handle.db, "default").find((step) => step.id === "ready_to_merge")!;
    const outOfDone = () => listRoutesForPipeline(handle.db, "default").filter((route) => route.fromStepId === "ready_to_merge");
    expect(done().results.map((result) => result.key)).toEqual(["approved", "send_back"]);
    expect(outOfDone().map((route) => route.resultKey)).toEqual(["approved", "send_back"]);

    // Against everything that ships, 1.7 included.
    expect(matchTemplateVersion(ids, history, steps, routes)?.version.version).toBe("1.6");
    const sendBackOnly = steps.map((step) => (step.id === "ready_to_merge" ? { ...step, results: step.results.filter((result) => result.key !== "approved") } : step));
    const withoutApprove = routes.filter((route) => !(route.fromStepId === "ready_to_merge" && route.resultKey === "approved"));
    expect(matchTemplateVersion(ids, history, sendBackOnly, withoutApprove)?.version.version).toBe("1.7");
    // And the backfill itself, given the whole history, records 1.6.
    handle.db.run(sql`UPDATE pipelines SET template_slug = NULL, template_version = NULL, template_base_id = NULL WHERE id = 'default'`);
    handle.db.run(sql`DELETE FROM app_settings WHERE key = ${ORIGINS_BACKFILLED_KEY}`);
    expect(backfillPipelineOrigins(handle.db, history).recorded).toContainEqual({ pipelineId: "default", slug: SOFTWARE, version: "1.6" });

    expect(applyTemplateUpdates(handle.db, history, { isTheRecord: false })).toContainEqual(expect.objectContaining({ pipelineId: "default", outcome: "applied", from: "1.6", to: "1.7" }));
    expect(getPipelineOrigin(handle.db, "default")?.version).toBe("1.7");
    expect(done().results).toEqual([{ key: "send_back", label: "Send back", tone: "warning", requiresComment: true }]);
    expect(outOfDone().map((route) => [route.resultKey, route.target])).toEqual([["send_back", "todo"]]);
  });

  it("still matches a pipeline the person removed a step from, and leaves that step out of the map", () => {
    const held = DELIVERY_BEFORE_EO_461.filter((id) => id !== "repository_index");
    const match = matchTemplateVersion(held, history);
    expect(match?.version.version).toBe("1.0");
    expect(match?.stepIds).not.toHaveProperty("repository_index");
  });

  it("matches nothing for a pipeline somebody drew", () => {
    expect(matchTemplateVersion([uuidv7(), uuidv7(), uuidv7()], history)).toBeNull();
  });

  it("matches nothing for a pipeline holding only a minority of a version's steps", () => {
    expect(matchTemplateVersion(["todo", "review", uuidv7()], history)).toBeNull();
  });
});

describe("the one-time backfill", () => {
  /**
   * Migrations seed the 1.1 graph, whose watch gives up after a week, and
   * 1.2 (EO-571) is a template version rather than a migration. So the
   * seed's origin is the version it is, and `applyTemplateUpdates`
   * brings it to 1.2 like any other pipeline made from 1.1.
   */
  it("gives the seeded Delivery of a new installation the version the seed is — the first-run seed's origin", () => {
    const result = backfillPipelineOrigins(handle.db, history);

    expect(result.ran).toBe(true);
    expect(result.recorded).toEqual([{ pipelineId: "default", slug: SOFTWARE, version: "1.1" }]);
    const origin = getPipelineOrigin(handle.db, "default");
    expect(origin?.slug).toBe(SOFTWARE);
    expect(origin?.version).toBe("1.1");
    expect(origin?.base).toEqual(history.get(SOFTWARE)![1]!.document);
    expect(Object.keys(origin!.stepIds).sort()).toEqual(listStepsForPipeline(handle.db, "default").map((step) => step.id).sort());
  });

  it("gives a Delivery with no pull_request_watch the version before EO-461, with that version stored as its base", () => {
    // EO's own Delivery: its Merge Request routes into a Merge pipeline
    // rather than to Done, so migration 0123 never gave it the step.
    // Retiring it is the shortest way to that graph.
    handle.db.run(sql`UPDATE pipeline_steps SET retired_version = 1 WHERE id = 'pull_request_watch'`);
    expect(listStepsForPipeline(handle.db, "default").map((step) => step.id).sort()).toEqual([...DELIVERY_BEFORE_EO_461].sort());

    backfillPipelineOrigins(handle.db, history);

    const origin = getPipelineOrigin(handle.db, "default");
    expect(origin?.version).toBe("1.0");
    expect(origin?.base.steps.map((step) => step.id)).toEqual(DELIVERY_BEFORE_EO_461);
    expect(origin?.base.routes.find((route) => route.fromStepId === "merge_request" && route.resultKey === "opened")?.target).toBe("ready_to_merge");
  });

  it("leaves a pipeline that matches no template without an origin", () => {
    const drawn = createPipeline(handle.db, { projectId: null, name: "Drawn here" });
    for (const [position, name] of ["Write", "Check", "Done"].entries()) {
      createStep(handle.db, { pipelineId: drawn.id as Uuid, position, name, type: "user", isTerminal: name === "Done" });
    }

    const result = backfillPipelineOrigins(handle.db, history);

    expect(result.recorded.map((origin) => origin.pipelineId)).not.toContain(drawn.id);
    expect(getPipelineOrigin(handle.db, drawn.id)).toBeNull();
  });

  it("runs once: a later launch matches nothing again", () => {
    backfillPipelineOrigins(handle.db, history);
    expect(getSetting<number | null>(handle.db, ORIGINS_BACKFILLED_KEY, null)).not.toBeNull();

    handle.db.run(sql`UPDATE pipelines SET template_slug = NULL, template_version = NULL, template_base_id = NULL WHERE id = 'default'`);
    const again = backfillPipelineOrigins(handle.db, history);

    expect(again).toEqual({ ran: false, recorded: [] });
    expect(getPipelineOrigin(handle.db, "default")).toBeNull();
  });

  it("does not count as run where no history shipped, so a build that ships it still matches", () => {
    expect(backfillPipelineOrigins(handle.db, new Map())).toEqual({ ran: false, recorded: [] });
    expect(getSetting<number | null>(handle.db, ORIGINS_BACKFILLED_KEY, null)).toBeNull();
    expect(backfillPipelineOrigins(handle.db, history).recorded).toHaveLength(1);
  });
});

/**
 * A base recorded under a version this build's history lacks, or has with
 * another graph (EO-939). The unmerged EO-885 branches moved a Delivery and
 * its Pull request comments board to their own 1.8, whose graph is 1.4's
 * with other role prompts, and main then shipped 1.5, 1.6 and 1.7 — each
 * skipped as older than 1.8 until the base is moved onto the 1.4 it is.
 */
describe("re-basing a base the history does not have", () => {
  /** Delivery and its Pull request comments board on 1.4, as a launch of that release leaves them. */
  function onOneFour(): { comments: string } {
    const upTo14 = templateHistoryUpTo(GALLERY_DIRECTORY, SOFTWARE, "1.4");
    backfillPipelineOrigins(handle.db, upTo14);
    applyTemplateUpdates(handle.db, upTo14, { isTheRecord: false });
    expect(getPipelineOrigin(handle.db, "default")?.version).toBe("1.4");
    const comments = listPipelines(handle.db).find((pipeline) => pipeline.id !== "default" && getPipelineOrigin(handle.db, pipeline.id)?.slug === SOFTWARE);
    expect(comments?.name).toBe("Pull request comments");
    return { comments: comments!.id };
  }

  /** The 1.4 document under another version number and slug, its role prompts its own: what a build of another branch stored. */
  function variant(changes: { version?: string; slug?: string; steps?: (document: TemplateDocument) => Partial<TemplateDocument> } = {}): TemplateDocument {
    const shipped = history.get(SOFTWARE)!.find((version) => version.version === "1.4")!.document;
    return {
      ...shipped,
      template: { ...shipped.template, version: changes.version ?? shipped.template.version, slug: changes.slug ?? shipped.template.slug },
      roles: shipped.roles.map((role) => ({ ...role, prompt: role.prompt === null ? null : `${role.prompt}\n\nAs the EO-885 branch had it.` })),
      ...(changes.steps?.(shipped) ?? {}),
    };
  }

  /** Records `document` as each pipeline's base, keeping its step map and when its base last moved. */
  function rebaseOnto(document: TemplateDocument, ...pipelineIds: string[]): void {
    for (const pipelineId of pipelineIds) {
      const origin = getPipelineOrigin(handle.db, pipelineId)!;
      recordPipelineOrigin(handle.db, { pipelineId, document, stepIds: origin.stepIds, baseMovedAt: origin.baseMovedAt });
    }
  }

  const route = (fromStepId: string, resultKey: string) => listRoutesForPipeline(handle.db, "default").find((each) => each.fromStepId === fromStepId && each.resultKey === resultKey);

  it("re-bases Delivery and Pull request comments from the branch's 1.8 onto 1.4, and the same launch updates Delivery to 1.7", () => {
    const { comments } = onOneFour();
    rebaseOnto(variant({ version: "1.8" }), "default", comments);
    const before = [getPipelineOrigin(handle.db, "default")!, getPipelineOrigin(handle.db, comments)!];
    // Without the re-base, every version shipped is older than 1.8, and nothing is compared.
    expect(applyTemplateUpdates(handle.db, history, { isTheRecord: false })).toEqual([]);

    expect(rebaseUnknownOrigins(handle.db, history, { isTheRecord: false })).toEqual([
      { pipelineId: "default", outcome: "rebased", slug: SOFTWARE, from: "1.8", to: "1.4" },
      { pipelineId: comments, outcome: "rebased", slug: SOFTWARE, from: "1.8", to: "1.4" },
    ]);
    for (const old of before) {
      const origin = getPipelineOrigin(handle.db, old.pipelineId)!;
      expect(origin.version).toBe("1.4");
      expect(origin.base).toEqual(history.get(SOFTWARE)!.find((version) => version.version === "1.4")!.document);
      expect(origin.stepIds).toEqual(old.stepIds);
      expect(origin.baseMovedAt).toBe(old.baseMovedAt);
    }

    expect(applyTemplateUpdates(handle.db, history, { isTheRecord: false })).toContainEqual(expect.objectContaining({ pipelineId: "default", outcome: "applied", from: "1.4", to: "1.7" }));
    expect(route("review", "changes_requested")?.traversalLimit).toBe(4);
    expect(route("todo", UNCHANGED_SINCE_APPROVAL_RESULT)?.target).toBe("merge_request");
    const done = listStepsForPipeline(handle.db, "default").find((step) => step.id === "ready_to_merge")!;
    expect(done.results.map((result) => result.key)).toEqual(["send_back"]);
    // And a later launch finds both bases known.
    expect(rebaseUnknownOrigins(handle.db, history, { isTheRecord: false })).toEqual([]);
  });

  it("holds the update as a conflict, rather than skipping it, where the person changed a route the template changes", () => {
    const { comments } = onOneFour();
    handle.db.run(sql`UPDATE step_routes SET traversal_limit = 2 WHERE pipeline_id = 'default' AND from_step_id = 'review' AND result_key = 'changes_requested'`);
    expect(route("review", "changes_requested")?.traversalLimit).toBe(2);
    rebaseOnto(variant({ version: "1.8" }), "default", comments);

    rebaseUnknownOrigins(handle.db, history, { isTheRecord: false });

    expect(applyTemplateUpdates(handle.db, history, { isTheRecord: false })).toContainEqual(expect.objectContaining({ pipelineId: "default", outcome: "conflict", from: "1.4", to: "1.7" }));
    expect(route("review", "changes_requested")?.traversalLimit).toBe(2);
    expect(getPipelineOrigin(handle.db, "default")?.version).toBe("1.4");
  });

  it("leaves a base that is a shipped version's graph under its own number, whatever its role prompts", () => {
    onOneFour();
    rebaseOnto(variant(), "default");
    const before = getPipelineOrigin(handle.db, "default")!;
    expect(before.base.roles).not.toEqual(history.get(SOFTWARE)!.find((version) => version.version === "1.4")!.document.roles);

    expect(rebaseUnknownOrigins(handle.db, history, { isTheRecord: false })).toEqual([]);
    expect(getPipelineOrigin(handle.db, "default")).toEqual(before);
  });

  it("re-bases a base under a shipped number whose graph is another version's", () => {
    onOneFour();
    // 1.4's graph, recorded as 1.6.
    rebaseOnto(variant({ version: "1.6" }), "default");

    expect(rebaseUnknownOrigins(handle.db, history, { isTheRecord: false })).toEqual([{ pipelineId: "default", outcome: "rebased", slug: SOFTWARE, from: "1.6", to: "1.4" }]);
  });

  it("never re-bases a pipeline made from a template with no bundled history", () => {
    onOneFour();
    // The same graph under a slug nothing here ships: one from the fetched gallery.
    rebaseOnto(variant({ slug: "fetched-delivery", version: "1.8" }), "default");
    const before = getPipelineOrigin(handle.db, "default")!;

    expect(rebaseUnknownOrigins(handle.db, history, { isTheRecord: false })).toEqual([]);
    expect(getPipelineOrigin(handle.db, "default")).toEqual(before);
  });

  /** 1.4's document with the first board's steps renamed, so no shipped version's steps match it. */
  const unrecognisable = (version: string) =>
    variant({
      version,
      steps: (shipped) => ({
        steps: shipped.steps.map((step) => ({ ...step, id: `eo885_${step.id}` })),
        routes: shipped.routes.map((each) => ({ ...each, fromStepId: `eo885_${each.fromStepId}` })),
      }),
    });

  it("compares a base no shipped version matches with nothing, even where its number is below the newest", () => {
    const { comments } = onOneFour();
    rebaseOnto(unrecognisable("0.9"), comments);
    const before = getPipelineOrigin(handle.db, comments)!;

    expect(rebaseUnknownOrigins(handle.db, history, { isTheRecord: false })).toEqual([{ pipelineId: comments, outcome: "unmatched", slug: SOFTWARE, from: "0.9" }]);
    const updates = applyTemplateUpdates(handle.db, history, { isTheRecord: false });
    expect(updates.map((update) => update.pipelineId)).not.toContain(comments);
    expect(updates).toContainEqual(expect.objectContaining({ pipelineId: "default", outcome: "applied", from: "1.4", to: "1.7" }));
    expect(getPipelineOrigin(handle.db, comments)).toEqual(before);
    // Nor on a later launch, or a retry of the updates.
    rebaseUnknownOrigins(handle.db, history, { isTheRecord: false });
    expect(applyTemplateUpdates(handle.db, history, { isTheRecord: false }).map((update) => update.pipelineId)).not.toContain(comments);
    expect(getPipelineOrigin(handle.db, comments)).toEqual(before);
  });

  it("resolves the message once a later build ships the base it could not place", () => {
    onOneFour();
    const drawn = unrecognisable("1.8");
    rebaseOnto(drawn, "default");
    const baseId = getPipelineOrigin(handle.db, "default")!.baseId;
    rebaseUnknownOrigins(handle.db, history, { isTheRecord: false });
    expect(openMessageAbout(handle.db, UNKNOWN_TEMPLATE_BASE_SOURCE, `default:${baseId}`)).toBeDefined();

    // A build whose history has that 1.8.
    const later: TemplateHistory = new Map([...history].map(([slug, versions]) => [slug, slug === SOFTWARE ? [...versions, { slug, version: "1.8", notes: "Shipped at last.", document: drawn }] : versions]));
    expect(rebaseUnknownOrigins(handle.db, later, { isTheRecord: false })).toEqual([]);
    expect(openMessageAbout(handle.db, UNKNOWN_TEMPLATE_BASE_SOURCE, `default:${baseId}`)).toBeUndefined();
    const told = handle.db.get<{ handled_how: string | null }>(sql`SELECT handled_how FROM messages WHERE source = ${UNKNOWN_TEMPLATE_BASE_SOURCE}`);
    expect(told.handled_how).toBe("resolved");
  });

  it("resolves the message once a later build's history matches the base, and re-bases it", () => {
    onOneFour();
    const drawn = unrecognisable("1.8");
    rebaseOnto(drawn, "default");
    const baseId = getPipelineOrigin(handle.db, "default")!.baseId;
    rebaseUnknownOrigins(handle.db, history, { isTheRecord: false });

    const later: TemplateHistory = new Map([...history].map(([slug, versions]) => [slug, slug === SOFTWARE ? [...versions, { slug, version: "1.9", notes: "Renamed steps.", document: { ...drawn, template: { ...drawn.template, version: "1.9" } } }] : versions]));
    expect(rebaseUnknownOrigins(handle.db, later, { isTheRecord: false })).toEqual([{ pipelineId: "default", outcome: "rebased", slug: SOFTWARE, from: "1.8", to: "1.9" }]);
    expect(openMessageAbout(handle.db, UNKNOWN_TEMPLATE_BASE_SOURCE, `default:${baseId}`)).toBeUndefined();
  });

  it("keeps a base no shipped version matches, and tells the person once that its updates cannot be applied", () => {
    onOneFour();
    rebaseOnto(unrecognisable("1.8"), "default");
    const before = getPipelineOrigin(handle.db, "default")!;

    expect(rebaseUnknownOrigins(handle.db, history, { isTheRecord: false })).toEqual([{ pipelineId: "default", outcome: "unmatched", slug: SOFTWARE, from: "1.8" }]);
    expect(getPipelineOrigin(handle.db, "default")).toEqual(before);
    const message = openMessageAbout(handle.db, UNKNOWN_TEMPLATE_BASE_SOURCE, `default:${before.baseId}`);
    expect(message?.body).toContain(`EO cannot apply template updates to "${getPipeline(handle.db, "default")!.name}"`);
    expect(message?.body).toContain("version 1.8 of the Software feature to merge template");

    // A later launch finds it unmatched again, and says nothing more.
    rebaseUnknownOrigins(handle.db, history, { isTheRecord: false });
    const count = handle.db.get<{ n: number }>(sql`SELECT count(*) AS n FROM messages WHERE source = ${UNKNOWN_TEMPLATE_BASE_SOURCE}`);
    expect(count.n).toBe(1);
  });
});
