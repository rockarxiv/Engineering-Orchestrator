import { and, count, eq, gte } from "drizzle-orm";
import {
  acceptanceCriteriaOf,
  GIT_WORKTREE_KIND,
  effectiveReference,
  effectiveReviewers,
  gitStateOf,
  ITEM_COMMENTS_PAGE,
  ITEM_SECTIONS,
  jiraStateOf,
  LOCAL_PERSON_ID,
  parsedResultOf,
  qualifiedItemType,
  specFields,
  type Agent,
  type Comment,
  type CommentView,
  type InboxItem,
  type ItemDetail,
  type DependencyWait,
  type ItemDep,
  type ItemSection,
  type ArchivedItemListFilters,
  type IpcPayload,
  type IpcResponse,
  type ItemListFilters,
  type Person,
  type PipelineStep,
  type PipelineStepView,
  type PipelineVersion,
  type WaitingOn,
  type Run,
  type RunView,
  type Item,
  type ItemReviewers,
  type ItemSummary,
  type Uuid,
  type WorkspaceBadge,
  type WorkspaceKindSlug,
  type Job,
  SCRATCH_KIND,
  INBOX_HANDLED_MESSAGES_SHOWN,
  entryRefusalSentence,
  entryRuleWords,
  shownEntryRule,
  stepAgentKind,
  stepAgentOf,
  stepAgentProblem,
} from "@eo/core";
import type { Db } from "../db/client.js";
import type { Project } from "../db/repos/projectsRepo.js";
import { featureIsDone, featureProgress } from "../roles/featureLifecycle.js";
import { refuseIfUntouchable } from "../roles/itemGuards.js";
import { waitableSteps } from "../roles/itemDependencies.js";
import { comments, commentMentions } from "../db/schema.js";
import { runEvents } from "../db/schema.js";
import {
  itemsOnArchivedProjects,
  getPipeline,
  getPipelineVersion,
  listChildItemsIncludingArchived,
  pipelineHasWebhookEntry,
  getItem,
  getItemType,
  listActiveRuns,
  listAgents,
  gateArrivals,
  listAllDependencies,
  listCommentsForItem,
  countCommentsForItem,
  threadHoldsComment,
  listDependencies,
  latestRunForItem,
  currentOutputOf,
  type CommentWindow,
  listRunsForItem,
  boundGraphForItem,
  getStep,
  getRun,
  getProject,
  listItemTypes,
  listItemsIncludingArchived,
  jiraBaseUrlFor,
  listWorkspaces,
  listItems,
  listArchivedItems,
  listItemsForProject,
  listItemsByIds,
  getItemByKey,
  listTransitionsForItem,
  stepEntryTimes,
  isSoloMode,
  getGroup,
  getPerson,
  listPeople,
  listPipelineSteps,
  listProjects,
  listPipelines,
  listRoutableStepsElsewhere,
  listRoutesForPipeline,
  listIncomingHandOffs,
  listStepsForPipeline,
  listRetiredStepsForPipeline,
  currentVersion,
  itemsOnOlderVersions,
  listPipelineVersions,
  offBoardStepIds,
  needsAttention,
  projectWorkspaceList,
  openMentionsForHuman,
  asGitWorkspace,
  getJiraBinding,
  getWorkspace,
  workspaceLabel,
  isJiraConnected,
  listAttachmentsForItem,
  listItemAttachments,
  pendingPushesForItem,
  finishedItemIds,
  stepForItem,
  stepsByItemVersion,
  versionAuthorName,
  getModuleBySlug,
  listModules,
} from "../db/repos/index.js";
import { actingCaller, visibleProjectIds } from "../identity/acting.js";
import { viewerFor, viewerIds } from "../identity/viewer.js";
import { listOpenMessages, listRecentlyHandledMessages } from "../db/repos/messagesRepo.js";
import { decisionsFor } from "./decisions.js";
import { outputFor } from "./outputCommands.js";
import { originIndex, originOfItem } from "../jobs/origin.js";
import { projectWorkspaceKind, stepWorkspaceKind, resolveItemWorkspace } from "../supervisor/workspaceResolution.js";
import { verificationOfKind } from "../workspaceKinds.js";
import { activeProjectId } from "./repositoryCommands.js";
import { workspaceView } from "./workspaceCommands.js";
import { providerSteersLiveTurns } from "../providers/capabilities.js";
import { cardRunStatus, currentWatch, currentWatchViews, itemWatchView } from "../supervisor/watches.js";
import { gateRefusalLine, gateWords, touchesHoldLine, type WaitingOnOverlap } from "../supervisor/dispatchBlockers.js";
import { installedCapacityKeyOf, installedGateRefusal } from "../installedGate.js";
import { touchesHoldsOf } from "../supervisor/buildTickInput.js";
import { watchIntervalMs } from "@eo/engine";
import { runActionName } from "../modules/runName.js";
import { registry, registryForProject } from "../registry.js";
import { outsideReachForSteps } from "../trials/stepModes.js";

/**
 * A link to the mirrored issue, so a key on a card is clickable (J-02).
 *
 * Built here rather than stored: the base URL belongs to the connection
 * the project's binding names and can change when a site is renamed, and
 * a stored link would then point somewhere that no longer exists.
 */
function jiraUrlFor(db: Db, item: Item): string | null {
  const key = jiraStateOf(item).key;
  if (!key || !item.projectId) return null;
  const baseUrl = jiraBaseUrlFor(db, item.projectId);
  return baseUrl ? `${baseUrl}/browse/${key}` : null;
}

/**
 * Display name for a comment's author — "you", a colleague's name, the
 * agent's name, "EO", or "a module".
 *
 * A human comment says "you" unless it names somebody who is not the
 * reader (EO-326). `author_id` is null on every comment a desktop has
 * ever written, so that is still every row there; on a server it is the
 * person who posted, and an admin reading another team's thread has to
 * be told whose words they are — "you" on Anna's comment would be the
 * screen claiming the reader had said it.
 */
export function authorName(comment: Comment, agentsById: Map<string, Agent>, people?: Map<string, Person>, viewerId: string = LOCAL_PERSON_ID): string {
  if (comment.authorType === "human") {
    if (comment.authorId === null || comment.authorId === viewerId) return "you";
    return people?.get(comment.authorId)?.name ?? "somebody else";
  }
  if (comment.authorType === "engine") return "EO";
  // Generic here and specific in the body (EO-75). The module's name is
  // written into the comment itself, because that is the only part Jira
  // receives — resolving it a second time for the header would name the
  // same module twice on the same card.
  if (comment.authorType === "module") return "a module";
  return (
    (comment.authorId && agentsById.get(comment.authorId)?.name) ??
    "unknown agent"
  );
}

function agentIndex(db: Db): Map<string, Agent> {
  return new Map(listAgents(db).map((agent) => [agent.id as string, agent]));
}

/**
 * Every item, shaped for a project card.
 *
 * `needsAttention` and `openDependencyCount` are computed here rather
 * than stored (ARCHITECTURE.md, "Needs-attention is derived"): a stored flag drifts the moment a
 * mention is
 * dismissed or a dependency lands, and the project is exactly where that
 * drift would be visible.
 */
/**
 * The project's items, for one repository or all of them.
 *
 * `repositoryId` is `undefined` for "every repository", which is what the
 * internal callers want; the IPC handler passes the active one, because
 * a project showing two repositories' columns interleaved is not a useful
 * picture of either (U-07).
 */
/**
 * The project's items (KAN-17).
 *
 * Scoped by project rather than by workspace since a project may span
 * several — and a workspace outlives the project it was attached to — so
 * neither derives from the other and the item has to say which project
 * it is on.
 */
export function listItemSummaries(
  db: Db,
  projectId: Uuid | null,
  filters: ItemListFilters = {},
): IpcResponse<"items:list"> {
  if (!isNarrowed(filters)) return summarise(db, onTheBoard(db, listItemsForProject(db, projectId)));
  // Every filter is a term of the statement that reads the rows (EO-539),
  // so what is hydrated and summarised is what matched and nothing else.
  const rows = onTheBoard(db, listItemsForProject(db, projectId, filters));
  return summarise(db, rows, containerStories(db, rows, (parentIds) => onTheBoard(db, listItemsForProject(db, projectId, { parentIds }))));
}

/**
 * What the board, and every list a person or an agent browses, shows of
 * these rows: not an archived project's, and never a trial item (EO-582,
 * ARCHITECTURE.md, "Trial pipelines"). A trial item was filed to test a
 * draft, on a pipeline no switcher lists, and is deleted with its trial;
 * the conversation it came from is where it is watched.
 *
 * Not `withoutArchivedProjects` itself, which the item detail reads too:
 * a trial item can still be opened by its id from that conversation.
 */
function onTheBoard(db: Db, items: Item[]): Item[] {
  return withoutArchivedProjects(db, items).filter((item) => item.trialAt === null);
}

/**
 * Whether a list call named any filter at all (EO-539).
 *
 * A call that named none is answered by exactly the path it was before
 * the filters existed, so an unfiltered board is the same answer it was.
 */
function isNarrowed(filters: ItemListFilters | ArchivedItemListFilters): boolean {
  return Object.values(filters).some((value) => value !== undefined);
}

/**
 * The stories a narrowed list's containers count their progress over.
 *
 * Unnarrowed, a container's progress is counted over the very rows being
 * listed, which are every item of the project. Narrowed, those rows are
 * no longer every item — a list of features alone holds none of their
 * stories — so the stories are read for the containers that were kept,
 * from the same set they would have been counted in: what the
 * unnarrowed list would have held. Absent when no container was kept.
 */
function containerStories(db: Db, rows: Item[], read: (parentIds: string[]) => Item[]): Item[] | undefined {
  const containers = rows.filter((item) => item.stepId === null).map((item) => item.id as string);
  return containers.length === 0 ? undefined : read(containers);
}

/**
 * The items left once every archived project's are taken out (EO-347).
 *
 * Asked of the rows rather than of the project id a read was scoped
 * to, because the id is not always the window's: `items:list` and
 * `inbox:list` take one explicitly — `tickets_list` passes whatever an
 * agent names — and a board or an Inbox drawn for an archived project
 * would be exactly the thing archiving takes out of sight. An item's
 * project is archived or it is not, so for a read scoped to one project
 * this is all of it or none of it.
 */
function withoutArchivedProjects(db: Db, items: Item[]): Item[] {
  const archived = itemsOnArchivedProjects(db);
  return archived.size === 0 ? items : items.filter((item) => !archived.has(item.id));
}

/** What the project has put away (KAN-33), newest first — same shape as the project's own rows. */
export function listArchivedSummaries(
  db: Db,
  projectId: Uuid | null,
  filters: ArchivedItemListFilters = {},
): IpcResponse<"items:listArchived"> {
  if (!isNarrowed(filters)) return summarise(db, withoutArchivedProjects(db, listArchivedItems(db, projectId)));
  const rows = withoutArchivedProjects(db, listArchivedItems(db, projectId, filters));
  return summarise(db, rows, containerStories(db, rows, (parentIds) => withoutArchivedProjects(db, listArchivedItems(db, projectId, { parentIds }))));
}

/**
 * The item a key names, through the project whose prefix it carries
 * (EO-539).
 *
 * Keys are unique across the installation, so the row is found by key
 * alone; the prefix is what decides whether it is the row the key
 * *means*. An item on a project carries that project's prefix, so it
 * is found only through that project. An item on no project carries the
 * default prefix, and is found by it only where no project has taken
 * that prefix for its own — otherwise the key means that project's item.
 *
 * Upper-cased first, because a prefix is stored upper-cased and a
 * person typing `eo-486` meant `EO-486`. Archived items are found:
 * this is a lookup, not a policy.
 */
export function resolveItemKey(db: Db, { key }: IpcPayload<"items:resolveKey">): IpcResponse<"items:resolveKey"> {
  const wanted = key.trim().toUpperCase();
  const dash = wanted.lastIndexOf("-");
  if (dash <= 0 || !/^\d+$/.test(wanted.slice(dash + 1))) {
    return { itemId: null, problem: `"${key}" is not an item key: a key is a project's prefix, a hyphen and a number, like EO-486.` };
  }
  const prefix = wanted.slice(0, dash);
  const project = listProjects(db).find((candidate) => candidate.keyPrefix === prefix);
  const item = getItemByKey(db, wanted);
  if (project === undefined && (item === undefined || item.projectId !== null)) {
    return { itemId: null, problem: `"${key}" names no item: no project's keys begin "${prefix}-". projects_list names every project.` };
  }
  if (item === undefined || item.projectId !== (project?.id ?? null)) {
    return { itemId: null, problem: `"${key}" names no item: ${project === undefined ? "nothing" : `nothing on ${project.name}`} has that key. items_list lists the keys there are.` };
  }
  return { itemId: item.id, problem: null };
}

/**
 * The steps another item may wait for this one to reach (EO-779): the
 * list `judgeGate` judges a `reached` rule against, read off the item's
 * current pipeline. Not `pipelineSteps:list`, which leaves out the steps
 * the board draws no column for — a discussion step is one, and waiting
 * for it is as valid as waiting for any other.
 */
export function listWaitSteps(db: Db, { itemId }: IpcPayload<"items:waitSteps">): IpcResponse<"items:waitSteps"> {
  return { steps: waitableSteps(db, getItem(db, itemId as Uuid)?.pipelineId ?? null) };
}

/**
 * What to call where an item is.
 *
 * An item on a step is called that step's name. A feature is on none
 * (ARCHITECTURE.md, "One work entity"), and "which column" was always the wrong question for a
 * container — so it says how far the work under it has got, which is the
 * only state it has ever really had.
 *
 * `stories` is what a feature's progress is counted over where the
 * caller has already read it — every live item, or the part of it that
 * is this feature's (EO-556) — so a board of fifty features does not read
 * every item fifty times. Absent, it is read here.
 */
function stepLabel(db: Db, item: Item, step?: PipelineStep | undefined, stories?: Item[]): string {
  // The step as *this item's* version has it (EO-327): a name is what a
  // person reads the card by, and a step renamed under an item that
  // entered before the rename is not the step it is standing on.
  if (item.stepId !== null) return (step ?? stepForItem(db, item))?.name ?? item.stepId;
  const progress = featureProgress(db, item.id, stories);
  if (progress.total === 0) return "No stories yet";
  return featureIsDone(progress) ? "Done" : `${progress.done} of ${progress.total} done`;
}

/**
 * Is this item finished — so that anything waiting on it can proceed?
 *
 * For work, that is a terminal step. For a feature it is every story
 * being finished, since a dependency on a feature means "when all of that
 * is done", not "when someone moved a card". `stories` as for
 * `stepLabel`: the items already read, rather than every item again.
 */
function isFinished(db: Db, item: Item, finished: ReadonlySet<string>, stories: Item[]): boolean {
  // By the item's own version (EO-327, ARCHITECTURE.md, "Publish, lock and versions") —
  // `finishedItemIds` is
  // where that is decided, once for the whole listing. Whether work is
  // done is what everything waiting on it is waiting for, so a later
  // save marking a step terminal must not release the dependents of an
  // item that entered before it said so, nor hold back the dependents
  // of one that finished on a step a later save unmarked.
  if (item.stepId !== null) return finished.has(item.id);
  return featureIsDone(featureProgress(db, item.id, stories));
}

/**
 * Who is working on this item, or last did (ARCHITECTURE.md, "Vocabulary").
 *
 * Derived from the newest run rather than stored: the scheduler picks an
 * agent per dispatch, so an assignee written down at any earlier moment
 * would be a guess about a decision that had not been made yet. Null
 * before anything has run — nobody has picked it up.
 */
function assigneeOf(latest: Run | undefined, agentsById: Map<string, Agent>): string | null {
  if (!latest) return null;
  // A built-in step has no agent because EO itself acted.
  return latest.agentId === null ? "EO" : (agentsById.get(latest.agentId)?.name ?? null);
}

/**
 * Everyone EO knows, by id — for the two views that name one (EO-305).
 *
 * `agentIndex`'s counterpart, and built for its reason: a board of
 * fifty cards would otherwise be fifty reads of a table holding one row.
 */
function personIndex(db: Db): Map<string, Person> {
  return new Map(listPeople(db).map((person) => [person.id as string, person]));
}

/**
 * The person on a card, and whether it offers "Claim" (EO-305, ARCHITECTURE.md, "The board").
 *
 * Read off the *step*, not off the column. `items.assignee_id` is
 * deliberately left standing when an item leaves a human step — an
 * arrival on an agent step says nothing about the assignee, so the
 * person who last approved it is still written down — and a card that
 * showed that person while an agent was working would be naming the
 * wrong worker on the wrong step. The original design says which it is by where the
 * item is: "an agent's name on an agent step, a person's avatar on a
 * human step". So a person is offered only where a person is what the
 * step is waiting for, and the retained column becomes visible again
 * the moment the item comes back to one.
 *
 * Both fields are silent in solo mode as well, and that is the whole of
 * what "the surface is quiet" means in this story. There is one person:
 * an avatar on every card would be the same face fifty times, and a
 * Claim button would be asking the only pair of hands there is to
 * volunteer. So the mechanism is built, the column is written on
 * arrival, and neither is *displayed* until 7b brings colleagues —
 * which is exactly what makes the developer board unchanged (and what
 * the snapshot test holds to).
 *
 * **Except on a step that names a group** (EO-323). Solo mode is a fact
 * about *people* — how many this installation can name — and a step
 * offered to a team is not about a person at all: somebody has said "the
 * Support team takes this", the column head says "anyone claims", and a
 * card with no way to claim would be that head describing a gesture the
 * board does not offer.
 *
 * It is also the case that made the silence wrong rather than quiet. A
 * desktop signed in to an organisation holds one local row — itself —
 * so it is "solo" by this count while working against a list of
 * colleagues, and every card at its team's step was drawn unclaimable
 * under a head inviting anybody to claim it.
 *
 * Claimable is computed here rather than left to the renderer as
 * "human step and no assignee", so that "is there a Claim anywhere?" is
 * one question with one answer, askable by a test.
 */
function personAssignment(
  item: Item,
  step: PipelineStep | undefined,
  people: Map<string, Person>,
  solo: boolean,
): { assigneePerson: { id: string; name: string } | null; claimable: boolean } {
  const team = step?.type === "user" && step.ownerGroupId !== null;
  if (solo && !team) return { assigneePerson: null, claimable: false };
  const person = personOnStep(item, step, people);
  return {
    assigneePerson: person === undefined ? null : { id: person.id, name: person.name },
    // An agent step is never claimable either — its assignee is
    // whichever agent ran, which is not a thing to volunteer for.
    claimable: step?.type === "user" && person === undefined,
  };
}

/**
 * The person an item is with *right now*, or nobody (EO-305).
 *
 * The one place the step gates the column, so the card and the inbox
 * cannot come to different conclusions about the same item. An item
 * Anna approved and sent on to an agent is nobody's while the agent
 * has it: the column still names her, because that is what arriving
 * somewhere an agent works does not change, and this is what makes the
 * two readings of that column distinct rather than contradictory.
 */
function personOnStep(item: Item, step: PipelineStep | undefined, people: Map<string, Person>): Person | undefined {
  if (step?.type !== "user" || item.assigneeId === null) return undefined;
  return people.get(item.assigneeId);
}

/**
 * What to call the workspace this item is on, where there still is one
 * (EO-299).
 *
 * `repositoryName` in the view and the repository's own name until this
 * story, which is a field name the shape keeps and a question every
 * kind now answers: a folder workspace is called by its path. Null for
 * an item on no workspace, and for one naming a row that has gone.
 */
function workspaceNameOf(db: Db, workspaceId: Uuid | null): string | null {
  if (workspaceId === null) return null;
  const workspace = getWorkspace(db, workspaceId);
  return workspace ? workspaceLabel(workspace) : null;
}

/**
 * Version id → version number, for every version these items are on
 * that is not its pipeline's current one (EO-327, ARCHITECTURE.md, "Publish, lock and versions").
 *
 * A miss means "the current version", which is what the card wears
 * nothing for. Built from the items rather than from the pipelines so
 * that a board with a hundred versions behind it costs what its cards
 * cost, not what its history does.
 */
function olderVersionIndex(db: Db, rows: Item[]): Map<string, number> {
  const index = new Map<string, number>();
  const pipelineIds = new Set(rows.flatMap((item) => (item.pipelineId === null ? [] : [item.pipelineId as string])));
  for (const pipelineId of pipelineIds) {
    const current = currentVersion(db, pipelineId)?.id ?? null;
    for (const version of listPipelineVersions(db, pipelineId)) {
      if (version.id !== current) index.set(version.id, version.number);
    }
  }
  return index;
}

/** The feature a story belongs to, for the tag on its card (ARCHITECTURE.md, "One work entity"). */
function parentOf(db: Db, item: Item): Item | undefined {
  return item.parentId === null ? undefined : getItem(db, item.parentId);
}

/**
 * Who is asked to review the pull request `item` opens, and where that
 * list came from (EO-742): its own, its feature's, or its repository's
 * default — `[]` from the repository when it is on none. `effectiveReviewers`
 * is what decides, and the Merge Request step asks it too.
 */
export function itemReviewers(db: Db, item: Item): ItemReviewers {
  const repository = item.workspaceId === null ? undefined : asGitWorkspace(getWorkspace(db, item.workspaceId));
  return effectiveReviewers(item, parentOf(db, item), repository?.config.forgeReviewers ?? []);
}

/**
 * The reviewers the Merge Request step will request for `item`
 * (EO-742): `itemReviewers`' list on an item in a git repository, and
 * `[]` on one that is not, where no pull request is ever opened.
 */
function pullRequestReviewersOf(db: Db, item: Item): string[] {
  const inRepository = item.workspaceId !== null && asGitWorkspace(getWorkspace(db, item.workspaceId)) !== undefined;
  return inRepository ? itemReviewers(db, item).value : [];
}

/**
 * The read a summary takes of what happened to its rows rather than of
 * the rows themselves (EO-540): the dependency edges out of the rows.
 *
 * The board reads every edge there is, once. One item's own fields read
 * that item's edges alone.
 *
 * The run that names a card's status and assignee is read the same way
 * on both — `latestRunForItem`, one row per card (EO-556). The board
 * used to hydrate each card's whole run history, every result parsed, to
 * keep the head of it.
 */
interface SummaryReads {
  edges: (rows: Item[]) => ItemDep[];
}

function boardReads(db: Db): SummaryReads {
  return { edges: () => listAllDependencies(db) };
}

function oneItemReads(db: Db): SummaryReads {
  return { edges: (rows) => rows.flatMap((row) => listDependencies(db, row.id)) };
}

/**
 * One item's summary, as the board would give it, read for that item
 * alone (EO-540).
 *
 * The same rows the board would list, narrowed in the query to this
 * item's key (EO-539) — so an item the board leaves out, a conversation
 * or one on an archived project, has no summary here either — and the
 * same `summarise`, with its runs and edges read for this item only.
 */
function summaryOf(db: Db, item: Item): ItemSummary | undefined {
  const rows = withoutArchivedProjects(db, listItemsForProject(db, item.projectId, { keys: [item.key] }));
  const stories = containerStories(db, rows, (parentIds) => withoutArchivedProjects(db, listItemsForProject(db, item.projectId, { parentIds })));
  return summarise(db, rows, stories, oneItemReads(db)).items.find((entry) => entry.id === item.id);
}

/**
 * `stories` is what each container's progress is counted over, where
 * that is not `rows` itself — a narrowed list (EO-539), whose rows are
 * no longer every item a container's stories could be among.
 */
function summarise(db: Db, rows: Item[], stories: Item[] = rows, reads: SummaryReads = boardReads(db)): { items: ItemSummary[] } {
  const states = new Map(
    listPipelineSteps(db).map((state) => [state.id, state]),
  );
  const projectNames = new Map(
    listWorkspaces(db).map((workspace) => [
      workspace.id as string,
      workspaceLabel(workspace),
    ]),
  );
  // Both callers — the project and the archive — ask "what work is
  // there?", and a discussion is an item only so that it can
  // host runs and cost. Filtered here rather than in the two callers so
  // there is one place this can be got wrong.
  const offBoard = offBoardStepIds(db);
  // Asked once for the whole board rather than per card: both are reads
  // of a table with one row in it in solo mode, and fifty of each is
  // fifty answers that cannot differ.
  const people = personIndex(db);
  const solo = isSoloMode(db);
  // An item on no step is a feature (ARCHITECTURE.md, "One work entity"), which is real work to
  // show;
  // an off-board step is a conversation, which is not.
  const all = rows.filter((item) => item.stepId === null || !offBoard.has(item.stepId));
  const deps = reads.edges(all);
  const agentsById = agentIndex(db);
  // Which job filed each card, in one query rather than one per card —
  // the same index `view:current` narrows this board with, so the cards
  // drawn and the cards reported cannot be two different sets.
  const origins = originIndex(db, all.map((item) => item.id));
  // When each card arrived on its step (EO-570), for the whole listing
  // in one query. A miss is an item that has never moved, which arrived
  // when it was created.
  const enteredAt = stepEntryTimes(db, all.map((item) => item.id));
  // Which version ids are *not* the current one, by pipeline, and what
  // number each is (EO-327). Built once for the whole listing rather
  // than asked per card: a card on the current version is the ordinary
  // case and must cost nothing, and the map answers it with a miss.
  const olderVersionNumbers = olderVersionIndex(db, all);
  // Each row's step **as its own version defines it** (EO-327, ARCHITECTURE.md, "Publish, lock and
  // versions"),
  // where that is not the live one. A miss is an item on the current
  // version, which is every item until somebody edits a pipeline — so
  // the live map below is still what nearly every card is read from.
  //
  // Three answers on this row turn on it: what the step is called, who
  // the item is assigned to, and whether it is *finished* — which is
  // what everything waiting on it is waiting for. A save that marks a
  // step terminal must not release the dependents of work that entered
  // before it said so.
  const boundSteps = stepsByItemVersion(db, all);
  const stepOf = (item: Item): PipelineStep | undefined =>
    item.stepId === null ? undefined : (boundSteps.get(item.id) ?? states.get(item.stepId));
  // The watch on each card's step (EO-699), for the whole listing at
  // once: the card says when it checks next rather than "Done".
  const watches = currentWatchViews(db, all, stepOf);
  // Which of these the overlap hold keeps back (EO-912), for the whole
  // listing at once, so a card can say whom it waits for and which path.
  const overlapHolds = touchesHoldsOf(db, all, installedCapacityKeyOf(db));

  /**
   * What a dependency edge resolves against, which is *not* this board
   * (EO-335).
   *
   * `rows` is one project's live work with the conversations filtered
   * out; `listAllDependencies` is every edge there is. So an edge
   * routinely points at an item that is not on this board — archived
   * (KAN-33), on another project, or off-board — and reading that miss
   * as "not finished" made all three of them look like an open
   * dependency for ever. The archived one is the worst of the three,
   * because *finishing* the dependency is what causes it: the sweep
   * takes the item away, the edge stays, and the count goes to 1 and
   * never comes down. This has to agree with `scheduler.ts`, which is
   * the other half of the same question — one decides what runs, this
   * decides what the person is told about it.
   *
   * Every item, once for the whole listing rather than per card, and the
   * finished set over the same rows — so an archived dependency is still
   * judged by the version it entered on (EO-327) rather than by whatever
   * a later save did to the step it stopped on. A superset of this
   * board rather than a second set beside one scoped to it: two sets
   * answering the same question is how the two halves drifted apart in
   * the first place.
   */
  //
  // Every item *these rows depend on*, rather than every item there is
  // (EO-539): an edge from a row not listed is never read below, so a
  // list narrowed to three items reads three items' dependencies and not
  // the whole installation. The finished set is over the listed rows as
  // well, which `atTerminalStep` below is read from.
  //
  // The edges out of each listed row, grouped once for the whole listing
  // (EO-556) rather than filtered out of every edge there is for every
  // card.
  const listedIds = new Set(all.map((item) => item.id as string));
  const edgesOut = new Map<string, ItemDep[]>();
  for (const edge of deps) {
    if (!listedIds.has(edge.itemId)) continue;
    const out = edgesOut.get(edge.itemId);
    if (out === undefined) edgesOut.set(edge.itemId, [edge]);
    else out.push(edge);
  }
  const dependencyIds = new Set([...edgesOut.values()].flatMap((out) => out.map((edge) => edge.dependsOnId as string)));
  const dependencyById = new Map(listItemsByIds(db, [...dependencyIds]).map((item) => [item.id as string, item]));
  const finished = finishedItemIds(db, [...dependencyById.values(), ...all.filter((item) => !dependencyById.has(item.id))]);
  // Where each `reached` edge's dependency has arrived (EO-776), read as
  // the scheduler's input reads it, so the count and the scheduler agree.
  const arrivals = gateArrivals(db, [...edgesOut.values()].flat());

  // What a feature's *name* and a feature *dependency* are counted over:
  // every live item, as `featureProgress` reads when asked alone — read
  // once for the whole listing (EO-556), and only if a feature is asked
  // about, then grouped by parent so each feature is handed its own
  // stories rather than filtering every item again. Not `stories`, which
  // is what the `progress` field is counted over: the two have always
  // been separate questions and this keeps them so.
  let liveStoriesByParent: Map<string, Item[]> | undefined;
  const liveStoriesOf = (featureId: string): Item[] => {
    if (liveStoriesByParent === undefined) {
      liveStoriesByParent = new Map();
      for (const candidate of listItems(db)) {
        if (candidate.parentId === null) continue;
        const siblings = liveStoriesByParent.get(candidate.parentId);
        if (siblings === undefined) liveStoriesByParent.set(candidate.parentId, [candidate]);
        else siblings.push(candidate);
      }
    }
    return liveStoriesByParent.get(featureId) ?? [];
  };

  const items: ItemSummary[] = all.map((item) => {
    const openDeps = (edgesOut.get(item.id) ?? []).filter((edge) => {
      const dependency = dependencyById.get(edge.dependsOnId);
      // An edge pointing at no item at all — the dependency was
      // deleted. Nothing will ever finish it, so it is not something
      // this item is waiting for; saying otherwise blocks it for good
      // and tells the person to go and wait for a ghost.
      if (dependency === undefined) return false;
      // The edge's own rule (EO-776), as `hasOpenDep` in `scheduler.ts`
      // reads it: `none` never holds, and `reached` stops holding once
      // the dependency has arrived at its step.
      if (edge.wait === "none") return false;
      if (edge.wait === "reached" && edge.waitStepId !== null && arrivals.get(edge.dependsOnId)?.has(edge.waitStepId)) return false;
      return !isFinished(db, dependency, finished, dependency.stepId === null ? liveStoriesOf(dependency.id) : []);
    });

    // The latest to start, a run not started yet counting as the oldest,
    // ties broken by the larger id — asked of the database as one row.
    const latest = latestRunForItem(db, item.id);

    // Looked up rather than read from these rows: a parent is not necessarily
    // in this result set — it can be filtered out here, and once a feature
    // stops being work on a pipeline (ARCHITECTURE.md, "One work entity") it will not be in one at
    // all.
    const parent = parentOf(db, item);

    return {
      id: item.id,
      key: item.key,
      type: item.type,
      typeLabel: item.typeLabel,
      container: item.container,
      parentId: item.parentId,
      parentKey: parent?.key ?? null,
      parentTitle: parent?.title ?? null,
      repositoryId: item.workspaceId,
      repositoryName:
        item.workspaceId === null
          ? null
          : (projectNames.get(item.workspaceId) ?? null),
      projectId: item.projectId,
      title: item.title,
      pipelineId: item.pipelineId,
      stepId: item.stepId,
      // The chip a card wears when its pipeline has moved on without it
      // (EO-327, ARCHITECTURE.md, "Publish, lock and versions"). Null — nothing drawn — for
      // everything on the
      // current version, which is every card on a board nobody has
      // edited since.
      pipelineVersion: olderVersionNumbers.get(item.pipelineVersionId ?? "") ?? null,
      // What the step is called — or, for a feature, how far its stories
      // have got, because that is the only sense in which a container has
      // a state at all (ARCHITECTURE.md, "One work entity").
      stepName: stepLabel(db, item, stepOf(item), item.stepId === null ? liveStoriesOf(item.id) : undefined),
      progress: item.stepId === null ? featureProgress(db, item.id, stories) : null,
      priority: item.priority,
      // The extension whole, not two fields picked out of it (KAN-169):
      // a view that flattened it would have to be widened again by the
      // next kind with state of its own.
      git: gitStateOf(item),
      workspace: workspaceBadge(db, item),
      jiraKey: jiraStateOf(item).key,
      jiraUrl: jiraUrlFor(db, item),
      updatedAt: item.updatedAt,
      stepEnteredAt: enteredAt.get(item.id) ?? item.createdAt,
      heldAt: item.heldAt,
      // What filed it, where a job did (EO-308): the card names it on
      // hover with what the occurrence cost, and the board filtered by
      // job is exactly the cards this is set on.
      origin: origins.get(item.id) ?? null,
      needsAttention: needsAttention(db, item.id),
      // Standing on a terminal step of its own version (EO-384) — the
      // same set the dependencies above are judged by, so the rail's
      // finished count and "what is this waiting for" cannot disagree.
      atTerminalStep: finished.has(item.id),
      // A preview, which every surface draws a banner for (EO-313,
      // ARCHITECTURE.md, "Preview"). Derived from the item's own mark rather than from
      // anything the caller knows, so the card and the rail say the
      // same thing about the same item.
      preview: item.previewAt !== null,
      openDependencyCount: openDeps.length,
      // The open `reached` edges in words (EO-776), from the same
      // sentence the item page's "why is this not moving" says, so the
      // card and the page cannot word one gate two ways.
      openDependencyGates: openDeps.flatMap((edge) => {
        const dependency = dependencyById.get(edge.dependsOnId)!;
        const words = gateWords({
          wait: edge.wait,
          dependencyKey: dependency.key,
          nowAt: stepForItem(db, dependency)?.name ?? null,
          gateStepName: edge.waitStepId === null ? null : (getStep(db, edge.waitStepId)?.name ?? null),
        });
        return words === null ? [] : [words];
      }),
      // What the installed pack turns this step away with (EO-781), asked
      // of the gate the scheduler is given, so the card and the tick
      // cannot disagree about whether it is held.
      dispatchHold: dispatchHoldOf(db, item, stepOf(item), overlapHolds),
      // Read past a failed check the watch has since got past (EO-3), so
      // a card does not stay red after its watch's checks come good.
      latestRunStatus: cardRunStatus(latest, watches.get(item.id)),
      watch: watches.get(item.id) ?? null,
      // Who is actually on it (ARCHITECTURE.md, "Vocabulary"): the agent that ran most recently,
      // not
      // whichever agent happens to hold the step's role. Two implementers
      // are two different assignees, and a card that always named the
      // first one was telling you about the pipeline, not the item.
      assigneeName: assigneeOf(latest, agentsById),
      // Who *actually* has it where a person does, and the Claim
      // affordance where nobody does (EO-305, ARCHITECTURE.md, "The board"). The agent above and
      // the person here are two different facts about two kinds of step,
      // and the card reads whichever its step makes true.
      ...personAssignment(item, stepOf(item), people, solo),
    };
  });

  return { items };
}

/**
 * The installed gate's refusal of the step an item stands on, as its card
 * says it, or else the overlap hold keeping it back (EO-912); null on
 * neither, or on a terminal step.
 */
function dispatchHoldOf(db: Db, item: Item, step: PipelineStep | undefined, overlapHolds: ReadonlyMap<string, WaitingOnOverlap>): string | null {
  if (step === undefined || step.isTerminal) return null;
  const refusal = installedGateRefusal(db, item, step);
  if (refusal !== null) return gateRefusalLine(refusal);
  const overlap = overlapHolds.get(item.id);
  return overlap === undefined ? null : touchesHoldLine(overlap);
}

/** Which comments still have an open mention waiting on the human — drives the `!` in a thread. */
function commentsAwaitingHuman(db: Db, itemId: Uuid): Set<string> {
  const rows = db
    .select({ commentId: commentMentions.commentId })
    .from(commentMentions)
    .innerJoin(comments, eq(comments.id, commentMentions.commentId))
    .where(
      and(
        eq(comments.itemId, itemId),
        eq(commentMentions.targetType, "human"),
        // The person, by id (EO-302, ARCHITECTURE.md, "Identity"). `isNull` said the same
        // thing while a human mention had no target to name.
        eq(commentMentions.targetId, LOCAL_PERSON_ID),
        eq(commentMentions.status, "open"),
      ),
    )
    .all();
  return new Set(rows.map((row) => row.commentId));
}

/**
 * One item as the screens draw it (`items:get`).
 *
 * Every section whole but the thread, which is its newest
 * `ITEM_COMMENTS_PAGE` comments and the count of the ones before them
 * (EO-559): a live thread can be megabytes, and the item page reads this
 * again on every push. Older pages are `getEarlierItemComments`.
 *
 * With `from` — the page's start, held still once history has been read
 * back behind it — the thread is that comment and everything after it,
 * so a page that would otherwise slide forward as comments arrive
 * leaves no gap between itself and the history. A `from` no longer in
 * the thread (deleted since) is answered as the newest page, which
 * starts with some other comment: that is how the caller sees its
 * anchor went.
 */
export function getItemDetail(
  db: Db,
  { itemId, from }: IpcPayload<"items:get">,
): IpcResponse<"items:get"> {
  const context = itemDetailContext(db, itemId);
  if (context === null) return null; // a deleted item is a legitimate answer, not an error
  const anchored = from !== undefined && threadHoldsComment(db, context.item.id, from);
  const detail = itemDetail(db, context, anchored ? { from } : { newest: ITEM_COMMENTS_PAGE });
  const first = detail.comments[0];
  return { ...detail, earlierComments: first === undefined ? 0 : countCommentsForItem(db, context.item.id, first.id) };
}

/**
 * One item read whole — every section, the whole thread — which is what
 * `item_get` answers when it is asked for nothing narrower (EO-540). The
 * screens read the thread a page at a time instead (`getItemDetail`);
 * what an MCP client is handed did not change with that (EO-559).
 */
function wholeItemDetail(db: Db, itemId: string): ItemDetail | null {
  const context = itemDetailContext(db, itemId);
  return context === null ? null : itemDetail(db, context, undefined);
}

/**
 * Every section `getItemSections` can leave out, built without leaving
 * any out, the thread as `window` narrows it. The screens and `item_get`
 * share each section's builder, so a field added to one part of the
 * detail cannot reach the screens and miss `item_get`, or the other way
 * about.
 */
function itemDetail(db: Db, context: ItemDetailContext, window: CommentWindow | undefined): ItemDetail {
  const { item, step, agentsById } = context;
  const own = ownFieldsSection(db, context);
  const thread = threadSection(db, context, window);
  return {
    item: own.item,
    comments: thread.comments,
    transitions: transitionsSection(db, item),
    runs: runsSection(db, item, agentsById, undefined),
    // What a person may decide here and now (EO-310, ARCHITECTURE.md, "The item"). Derived
    // from the step rather than stored on the item: it is the step's
    // declaration, so an item whose step gained a result a moment ago
    // has the button on the next read.
    decision: decisionsFor(db, item, step),
    // What the item has produced, where a person may act on it (EO-311,
    // ARCHITECTURE.md, "The output is a comment", "The item"). Null on an agent step and on an item
    // that has
    // produced nothing; the thread carries every output either way.
    currentOutput: thread.currentOutput,
    dependsOn: dependsOnSection(db, item),
    watch: own.watch,
    attachmentSync: own.attachmentSync,
  };
}

/**
 * The parts of one item a caller asked for (EO-540) — `item_get`.
 *
 * A call naming none of `include`, `commentsLimit`, `commentsSince`,
 * `pinnedOnly` or `runsLimit` is answered with the whole item, thread
 * and all, so it is the answer it always was — the screens' own read is
 * windowed (EO-559), and this is not. Otherwise each section is built only
 * when it is included: a part left out is not read from the database at
 * all, which is what makes leaving it out cheaper and not only shorter.
 * The limits are terms of the statements that read the comments and the
 * runs, for the same reason.
 *
 * The output lifted above the thread travels with `comments`, because it
 * is one of them (EO-311, "The output is a comment"); the watch and the
 * attachments' sync state travel with `ticket`, because they are facts
 * about the item rather than lists on it.
 */
export function getItemSections(db: Db, request: IpcPayload<"items:getSections">): IpcResponse<"items:getSections"> {
  const { itemId, include, commentsLimit, commentsSince, pinnedOnly, runsLimit } = request;
  if (include === undefined && commentsLimit === undefined && commentsSince === undefined && pinnedOnly === undefined && runsLimit === undefined) {
    return wholeItemDetail(db, itemId);
  }

  const context = itemDetailContext(db, itemId);
  if (context === null) return null;
  const { item, step, agentsById } = context;
  const wanted = new Set<ItemSection>(include ?? ITEM_SECTIONS);
  const own = wanted.has("ticket") ? ownFieldsSection(db, context) : undefined;
  const thread = wanted.has("comments") ? threadSection(db, context, { since: commentsSince, pinnedOnly, newest: commentsLimit }) : undefined;
  return {
    ...(own === undefined ? {} : { item: own.item }),
    ...(thread === undefined ? {} : { comments: thread.comments }),
    ...(wanted.has("transitions") ? { transitions: transitionsSection(db, item) } : {}),
    ...(wanted.has("runs") ? { runs: runsSection(db, item, agentsById, runsLimit) } : {}),
    ...(wanted.has("decision") ? { decision: decisionsFor(db, item, step) } : {}),
    ...(thread === undefined ? {} : { currentOutput: thread.currentOutput }),
    ...(wanted.has("dependsOn") ? { dependsOn: dependsOnSection(db, item) } : {}),
    ...(own === undefined ? {} : { watch: own.watch, attachmentSync: own.attachmentSync }),
  };
}

/** One item a module's item is related to (EO-709): enough to name it, and to know whether it is done. */
export interface ModuleItemRelation {
  key: string;
  title: string;
  type: string;
  /** The step's name by the item's own version, or a container's progress — what a card reads. */
  stepName: string;
  finished: boolean;
}

/**
 * One item a module's item waits for (EO-777): the relation, and the
 * rule the edge waits by — `finished`, `reached` with the name of the
 * step it waits for, or `none`. `waitStep` is null but for `reached`,
 * and for a `reached` edge whose step no longer exists.
 */
export interface ModuleItemDependency extends ModuleItemRelation {
  wait: DependencyWait;
  waitStep: string | null;
}

/** One comment, as `ctx.item().comments` has always carried it (EO-74). */
export interface ModuleItemComment {
  id: string;
  parentId: string | null;
  author: { type: string; name: string | null };
  kind: string;
  body: string;
  pinned: boolean;
  createdAt: number;
}

/**
 * Everything EO holds about one item, as a module reads it through
 * `ctx.item()` and `ctx.itemByKey()` (EO-709).
 *
 * Built here, beside the sections `item_get` is built from and with the
 * same helpers, because a module reading what EO holds has to read what
 * the screens and the agents read — and because the module host used to
 * answer these with SQL of its own, which no migration ever updated.
 * The host normalises and freezes this; it adds nothing.
 *
 * The names a module approved before this story reads — `key` to
 * `comments` — keep their meaning. Secrets are not here, and cannot be:
 * nothing below reads the secrets store or an environment.
 */
export interface ModuleItemView {
  id: string;
  key: string;
  type: string;
  title: string;
  body: string | null;
  parentKey: string | null;
  branch: string | null;
  prUrl: string | null;
  jiraKey: string | null;
  createdAt: number;
  updatedAt: number;
  comments: ModuleItemComment[];
  spec: Record<string, unknown>;
  fields: { name: string; kind: string; required: boolean }[];
  priority: number;
  heldAt: number | null;
  archivedAt: number | null;
  trial: boolean;
  createdBy: string | null;
  pipeline: { id: string; name: string } | null;
  /**
   * `ownerRole` is the kind of the agent the step names (EO-875), kept
   * under the name modules and tools already read; `agentId` is the agent.
   */
  step: { id: string; name: string; kind: string; ownerRole: string | null; agentId: string | null } | null;
  pipelineVersion: { id: string; number: number } | null;
  git: {
    branch: string | null;
    baseBranch: string | null;
    namedBranch: boolean;
    attachedAt: string | null;
    pullRequest: string | null;
    reference: string | null;
    targetBranch: string | null;
    /** Its own list as stored: null when it inherits, `[]` when set to nobody (EO-742). */
    reviewers: string[] | null;
    /** Who the pull request step will ask to review it — own, feature's or repository's; `[]` off a repository (EO-742). */
    pullRequestReviewers: string[];
  };
  extensions: Record<string, unknown>;
  parent: ModuleItemRelation | null;
  children: ModuleItemRelation[];
  dependsOn: ModuleItemDependency[];
  dependedOnBy: ModuleItemRelation[];
  attachments: { id: string; name: string; mimeType: string; size: number; commentId: string | null; createdAt: number }[];
}

/**
 * `ModuleItemView` for one item. `targetBranch` is worked out by the
 * caller, because the code that decides it is the developer pack's
 * (`pullRequestTargetBranch`) and asks the forge — which is not this
 * file's to do, nor something every reader of an item should wait on.
 */
export function moduleItemView(db: Db, item: Item, targetBranch: string | null): ModuleItemView {
  const agentsById = agentIndex(db);
  const type = getItemType(db, item.typeId);
  const pipeline = item.pipelineId === null ? undefined : getPipeline(db, item.pipelineId);
  const step = stepForItem(db, item);
  const version = item.pipelineVersionId === null ? undefined : getPipelineVersion(db, item.pipelineVersionId);
  const { branch, pullRequest, baseBranch, namedBranch, attachedAt, reference, reviewers } = gitStateOf(item);

  const edges = listAllDependencies(db);
  const byId = (id: string): Item[] => {
    const found = getItem(db, id as Uuid);
    return found === undefined ? [] : [found];
  };
  const parent = item.parentId === null ? [] : byId(item.parentId);
  const children = listChildItemsIncludingArchived(db, item.id);
  const outgoing = edges.filter((edge) => edge.itemId === item.id).flatMap((edge) => byId(edge.dependsOnId).map((other) => ({ edge, other })));
  const dependsOn = outgoing.map(({ other }) => other);
  const dependedOnBy = edges.filter((edge) => edge.dependsOnId === item.id).flatMap((edge) => byId(edge.itemId));
  // Once for every related item, as the board reads a column of cards,
  // and by each one's own version (EO-327).
  const finished = finishedItemIds(db, [...parent, ...children, ...dependsOn, ...dependedOnBy]);
  let stories: Item[] | undefined;
  const relation = (related: Item): ModuleItemRelation => ({
    key: related.key,
    title: related.title,
    type: related.type,
    stepName: stepLabel(db, related),
    finished: isFinished(db, related, finished, (stories ??= listItems(db))),
  });

  return {
    id: item.id,
    key: item.key,
    type: item.type,
    title: item.title,
    body: item.body,
    parentKey: parent[0]?.key ?? null,
    branch,
    prUrl: pullRequest,
    jiraKey: jiraStateOf(item).key,
    createdAt: item.createdAt,
    updatedAt: item.updatedAt,
    comments: listCommentsForItem(db, item.id).map((comment) => ({
      id: comment.id,
      parentId: comment.parentId,
      // The agent's name where an agent wrote it, and null otherwise —
      // what the host's own read answered, and a module may branch on.
      author: { type: comment.authorType, name: (comment.authorId && agentsById.get(comment.authorId)?.name) || null },
      kind: comment.kind,
      body: comment.body,
      pinned: comment.pinned,
      createdAt: comment.createdAt,
    })),
    spec: item.spec ?? {},
    // The type's fields, so a module can tell a field left unset from
    // one set to `false` — the spec alone cannot say.
    fields: (type === undefined ? [] : specFields(type.specShape)).map(({ name, kind, required }) => ({ name, kind, required })),
    priority: item.priority,
    heldAt: item.heldAt,
    archivedAt: item.archivedAt,
    trial: item.trialAt !== null,
    createdBy: item.createdBy === null ? null : (getPerson(db, item.createdBy)?.name ?? null),
    pipeline: pipeline === undefined ? null : { id: pipeline.id, name: pipeline.name },
    step:
      step === undefined
        ? null
        : { id: step.id, name: step.name, kind: step.type, ownerRole: stepAgentKind(listAgents(db), step), agentId: step.type === "agent" ? step.agentId : null },
    pipelineVersion: version === undefined ? null : { id: version.id, number: version.number },
    git: {
      branch,
      baseBranch,
      namedBranch,
      attachedAt,
      pullRequest,
      reference,
      targetBranch,
      reviewers: reviewers === null ? null : [...reviewers],
      pullRequestReviewers: pullRequestReviewersOf(db, item),
    },
    extensions: { ...item.extensions },
    parent: parent[0] === undefined ? null : relation(parent[0]),
    children: children.map(relation),
    dependsOn: outgoing.map(({ edge, other }) => ({ ...relation(other), wait: edge.wait, waitStep: waitStepName(db, edge) })),
    dependedOnBy: dependedOnBy.map(relation),
    // Every file on the item, its comments' included; `commentId` says
    // which. What a file holds is not here: reading one is its own call.
    attachments: listAttachmentsForItem(db, item.id).map((attachment) => ({
      id: attachment.id,
      name: attachment.name,
      mimeType: attachment.mimeType,
      size: attachment.size,
      commentId: attachment.commentId,
      createdAt: attachment.createdAt,
    })),
  };
}

/** A step a module's history names (EO-710): its id, and its name as the item's own version gives it — null where no version EO holds has it any more. */
export interface ModuleStepRef {
  id: string;
  name: string | null;
}

/** One run on an item, as `ctx.runs()` answers it (EO-710). */
export interface ModuleRunView {
  id: string;
  step: ModuleStepRef | null;
  action: string;
  /** "EO" where EO ran the step itself — a builtin or a module — as `ticket_get` names it. */
  agentName: string;
  status: string;
  /** The declared result the run produced, as the code that routed it reads it; null where it produced none. */
  resultKey: string | null;
  /** The run's whole structured answer, as validated; null before it answered. */
  answer: unknown;
  error: string | null;
  attempt: number;
  startedAt: number | null;
  endedAt: number | null;
  costCents: number | null;
}

/** One step move, as `ctx.transitions()` answers it (EO-710). */
export interface ModuleTransitionView {
  /** Null for the move that put the item on its first step. */
  from: ModuleStepRef | null;
  to: ModuleStepRef;
  /** The agent's name where an agent moved it; otherwise as the row says it — "human", "engine" … */
  actor: string;
  reason: string | null;
  at: number;
}

/** One item as `ctx.items()` lists it (EO-710). `ctx.itemByKey()` reads one whole. */
export interface ModuleItemSummary {
  key: string;
  title: string;
  type: string;
  pipelineName: string | null;
  /** The step's name by the item's own version, or a container's progress — what a card reads. */
  stepName: string;
  parentKey: string | null;
}

/** A page of `ModuleItemSummary`, and where the next one starts — null on the last. */
export interface ModuleItemPage {
  items: ModuleItemSummary[];
  total: number;
  nextOffset: number | null;
}

/**
 * Names a step id the way the item's own version names it (EO-327), and
 * the live row where that version has no such step — a run or a move
 * made on another pipeline, before the item was handed on.
 */
function moduleStepNamer(db: Db, item: Item): (id: string) => ModuleStepRef {
  const bound = boundGraphForItem(db, item);
  return (id) => ({ id, name: (bound?.steps.find((step) => step.id === id) ?? getStep(db, id))?.name ?? null });
}

/**
 * Every run on an item, oldest first, as a module reads them (EO-710).
 *
 * The runs `ticket_get` lists, with what a module needs that a screen
 * reads elsewhere: the step each was dispatched from, the result key it
 * produced and its whole answer. `resultKey` is the caller's, because
 * which key a run produced is a pack's reading of its answer — a review's
 * `verdict` is `approved` or `changes_requested` — and this file may not
 * reach into a pack (invariant #13).
 */
export function moduleRunsView(db: Db, item: Item, resultKey: (run: Run, item: Item) => string | null): ModuleRunView[] {
  const agentsById = agentIndex(db);
  const stepRef = moduleStepNamer(db, item);
  return listRunsForItem(db, item.id).map((run) => ({
    id: run.id,
    step: run.stepId === null ? null : stepRef(run.stepId),
    action: run.action,
    agentName: run.agentId === null ? "EO" : (agentsById.get(run.agentId)?.name ?? "unknown agent"),
    status: run.status,
    resultKey: run.result === null ? null : resultKey(run, item),
    answer: parsedResultOf(run.result) ?? null,
    error: run.error,
    attempt: run.attempt,
    startedAt: run.startedAt,
    endedAt: run.endedAt,
    costCents: run.costCents,
  }));
}

/** Every step move an item made, oldest first, as a module reads them (EO-710) — `ticket_get`'s transitions, with the steps named. */
export function moduleTransitionsView(db: Db, item: Item): ModuleTransitionView[] {
  const agentsById = agentIndex(db);
  const stepRef = moduleStepNamer(db, item);
  return listTransitionsForItem(db, item.id).map((transition) => ({
    from: transition.fromStepId === null ? null : stepRef(transition.fromStepId),
    to: stepRef(transition.toStepId),
    actor: agentsById.get(transition.actor)?.name ?? transition.actor,
    reason: transition.reason,
    at: transition.ts,
  }));
}

/**
 * A page of one project's items, narrowed by what `items_list` takes,
 * as a module reads them (EO-710).
 *
 * `listItemSummaries` is the read — the board's and `items_list`'s —
 * so a filter means here exactly what it means there; this keeps the
 * six fields a module is told and pages them in a fixed order, oldest
 * first, so the next page starts where this one stopped.
 */
export function moduleItemSummaries(db: Db, projectId: Uuid | null, filters: ItemListFilters, page: { offset: number; limit: number }): ModuleItemPage {
  const pipelineNames = new Map(listPipelines(db, undefined, true).map((pipeline) => [pipeline.id as string, pipeline.name]));
  // By id, which is a UUIDv7 and so the order the items were made in.
  const rows = listItemSummaries(db, projectId, filters).items
    .slice()
    .sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  const end = page.offset + page.limit;
  return {
    items: rows.slice(page.offset, end).map((summary) => ({
      key: summary.key,
      title: summary.title,
      type: summary.type,
      pipelineName: summary.pipelineId === null ? null : (pipelineNames.get(summary.pipelineId) ?? null),
      stepName: summary.stepName,
      parentKey: summary.parentKey,
    })),
    total: rows.length,
    nextOffset: end < rows.length ? end : null,
  };
}

/**
 * The run a module is on, the workspace it runs in and the project the
 * item belongs to (EO-711) — `ctx.run`, `ctx.workspace` and
 * `ctx.project`, built once when the run starts and sent with it.
 *
 * Nothing here is a secret: no environment variable, no keychain value,
 * no Jira connection and no forge token is read to build it. The
 * workspace's forge settings are the four a person sets on the
 * repository, and the remote is its name, not its URL.
 */
export interface ModuleRunContext {
  run: ModuleRunSnapshot;
  workspace: ModuleWorkspaceSnapshot;
  /** Null for an item no project holds. */
  project: ModuleProjectSnapshot | null;
}

export interface ModuleRunSnapshot {
  /** The step the module runs on, named by the item's own version. */
  step: ModuleStepRef | null;
  pipeline: { id: string; name: string } | null;
  /** Which attempt at this step this run is: 1 on the first. */
  attempt: number;
  /**
   * What brought the item onto this step: the step it left and the
   * result that routed it, as `ctx.runs()` reads a run's result. Both
   * null where it has stood here since it was made; `result` null where
   * a person moved it, or the move was not a run's.
   */
  cameFrom: { step: ModuleStepRef | null; result: string | null };
  /** Whether the item is a trial's test item. */
  trial: boolean;
  /** On a step that keeps checking: since when, how long so far, and how often. Null on any other. */
  watch: { startedAt: number; waitingMs: number; intervalMs: number } | null;
}

export interface ModuleWorkspaceSnapshot {
  /** The slug of the kind that prepared the run's directory: `git-worktree`, `folder`, `scratch`, `none` … */
  kind: string;
  id: string | null;
  name: string | null;
  /** On a git repository; null on every other kind. */
  git: {
    repositoryName: string;
    /** Where the repository's own checkout is. */
    mainCheckout: string;
    /** This run's directory — the same as `ctx.cwd`. */
    worktreePath: string;
    baseBranch: string;
    testCommand: string | null;
    lintCommand: string | null;
    buildCommand: string | null;
    forge: {
      /** As configured, else worked out from the remote; null where neither says. */
      kind: "github" | "gitlab" | null;
      /** The remote's name, like `origin`. */
      remote: string;
      draft: boolean;
      /**
       * Always true: EO always opens a pull request (EO-2). Kept so modules
       * written while it was a per-repository setting still read it.
       */
      opensPullRequests: true;
    };
  } | null;
}

export interface ModuleProjectSnapshot {
  id: string;
  name: string;
  keyPrefix: string;
  workspaces: { kind: string; id: string; name: string }[];
  /** `slug` is the word `ctx.item().type` holds. */
  itemTypes: { id: string; slug: string; label: string; container: boolean; fields: { name: string; kind: string; required: boolean }[] }[];
  pipelines: { id: string; name: string; steps: { id: string; name: string; kind: string }[] }[];
}

/**
 * `ModuleRunContext` for a run that is about to start. `resultKey` is
 * the caller's for `moduleRunsView`'s reason, and `guessedForgeKind` is
 * what the remote says where the repository names no forge — worked out
 * by the caller, because asking the remote is git's and a pack's.
 */
export function moduleRunContext(
  db: Db,
  input: { item: Item; runId: string; workspace: { cwd: string; kind: WorkspaceKindSlug; workspaceId: string | null }; now: number },
  resolve: { resultKey: (run: Run, item: Item) => string | null; guessedForgeKind: "github" | "gitlab" | null },
): ModuleRunContext {
  const { item } = input;
  const stepRef = moduleStepNamer(db, item);
  const step = stepForItem(db, item);
  const pipeline = item.pipelineId === null ? undefined : getPipeline(db, item.pipelineId);

  // The move that put the item where it stands: the newest one into its step.
  const arrival = item.stepId === null ? undefined : listTransitionsForItem(db, item.id).filter((transition) => transition.toStepId === item.stepId).at(-1);
  const routedBy = arrival?.runId == null ? undefined : getRun(db, arrival.runId as Uuid);
  const watching = step?.watch == null ? undefined : currentWatch(db, item, step.id);

  const row = input.workspace.workspaceId === null ? undefined : getWorkspace(db, input.workspace.workspaceId as Uuid);
  const git = asGitWorkspace(row);
  const project = item.projectId === null ? undefined : getProject(db, item.projectId);

  return {
    run: {
      step: step === undefined ? null : { id: step.id, name: step.name },
      pipeline: pipeline === undefined ? null : { id: pipeline.id, name: pipeline.name },
      // A check of a step that keeps checking has no row until it has
      // something to record, and is a first attempt when it gets one.
      attempt: getRun(db, input.runId as Uuid)?.attempt ?? 1,
      cameFrom: {
        step: arrival?.fromStepId == null ? null : stepRef(arrival.fromStepId),
        result: routedBy === undefined || routedBy.result === null ? null : resolve.resultKey(routedBy, item),
      },
      trial: item.trialAt !== null,
      watch:
        watching === undefined || step?.watch == null
          ? null
          : { startedAt: watching.startedAt, waitingMs: Math.max(0, input.now - watching.startedAt), intervalMs: watchIntervalMs(step.watch) },
    },
    workspace: {
      kind: input.workspace.kind,
      id: row?.id ?? null,
      name: row === undefined ? null : workspaceLabel(row),
      git:
        git === undefined
          ? null
          : {
              repositoryName: git.config.name,
              mainCheckout: git.config.repoPath,
              worktreePath: input.workspace.cwd,
              baseBranch: git.config.baseBranch,
              testCommand: git.config.testCommand,
              lintCommand: git.config.lintCommand,
              buildCommand: git.config.buildCommand,
              forge: {
                kind: git.config.forgeKind ?? resolve.guessedForgeKind,
                remote: git.config.forgeRemote,
                draft: git.config.forgeDraft,
                opensPullRequests: true,
              },
            },
    },
    project: project === undefined ? null : moduleProjectSnapshot(db, project),
  };
}

/** `ctx.project` (EO-711): the project, its workspaces, its item types and its pipelines. */
function moduleProjectSnapshot(db: Db, project: Project): ModuleProjectSnapshot {
  return {
    id: project.id,
    name: project.name,
    keyPrefix: project.keyPrefix,
    workspaces: projectWorkspaceList(db, project.id).map((workspace) => ({ kind: workspace.kind, id: workspace.id, name: workspaceLabel(workspace) })),
    itemTypes: listItemTypes(db, project.id).map((type) => ({
      id: type.id,
      slug: type.slug,
      label: type.label,
      container: type.container,
      fields: specFields(type.specShape).map(({ name, kind, required }) => ({ name, kind, required })),
    })),
    pipelines: listPipelines(db, project.id).map((each) => ({
      id: each.id,
      name: each.name,
      steps: listStepsForPipeline(db, each.id).map((pipelineStep) => ({ id: pipelineStep.id, name: pipelineStep.name, kind: pipelineStep.type })),
    })),
  };
}

/**
 * `ModuleRunContext` for a watch job's intake check (EO-752, EO-753),
 * which has no item: no step and nowhere it came from, the job's
 * pipeline, the job's project, and a scratch directory made for the
 * check. `watch` says since when the job has been checking and how often.
 */
export function intakeRunContext(
  db: Db,
  input: { job: Pick<Job, "projectId" | "pipelineId" | "createdAt">; intervalMs: number; now: number },
): ModuleRunContext {
  const pipeline = input.job.pipelineId === null ? undefined : getPipeline(db, input.job.pipelineId);
  const project = input.job.projectId === null ? undefined : getProject(db, input.job.projectId as Uuid);
  const startedAt = input.job.createdAt;
  return {
    run: {
      step: null,
      pipeline: pipeline === undefined ? null : { id: pipeline.id, name: pipeline.name },
      attempt: 1,
      cameFrom: { step: null, result: null },
      trial: false,
      watch: { startedAt, waitingMs: Math.max(0, input.now - startedAt), intervalMs: input.intervalMs },
    },
    workspace: { kind: SCRATCH_KIND, id: null, name: null, git: null },
    project: project === undefined ? null : moduleProjectSnapshot(db, project),
  };
}

/** What every section of an item's detail reads off: its row, the step it stands on, and who the agents are. */
interface ItemDetailContext {
  item: Item;
  step: PipelineStep | undefined;
  agentsById: Map<string, Agent>;
}

function itemDetailContext(db: Db, itemId: string): ItemDetailContext | null {
  const item = getItem(db, itemId as Uuid);
  if (!item) return null;
  // The step the item is on, asked once. Three of the answers below
  // turn on what kind of step it is: who the item is assigned to, what
  // may be decided here, and whether what it has produced is offered
  // where a person could act on it.
  return { item, step: stepForItem(db, item), agentsById: agentIndex(db) };
}

/** The `ticket` section: the item's own fields, the watch on its step, and its attachments' sync state. */
function ownFieldsSection(db: Db, { item, step }: ItemDetailContext) {
  // The item's own project. This used to be the *active* repository's
  // summaries, so opening an item belonging to another one silently
  // fell through to the bare fallback below and lost its derived
  // fields — needsAttention, the dependency count, the run status.
  //
  // Read for this item alone (EO-540): the board's own summary, without
  // summarising the rest of the board or reading this item's whole run
  // history to name its latest run.
  const summary = summaryOf(db, item);
  // The type this item's row points at — asked once, and by id, because
  // both things read off it are things a slug cannot answer (KAN-147):
  // which property holds the criteria, and which pack's shape the
  // detail's editor should draw when two packs ship the word.
  const type = getItemType(db, item.typeId);
  const criteria = acceptanceCriteriaOf(item, type?.specShape);
  const attachmentPushes = pendingPushesForItem(db, item.id, "jira").filter(
    (entry) =>
      entry.kind === "attachment_upload" || entry.kind === "attachment_delete",
  );

  return {
    item: {
      ...(summary ?? {
        id: item.id,
        key: item.key,
        type: item.type,
        typeLabel: item.typeLabel,
        container: item.container,
        parentId: item.parentId,
        parentKey: parentOf(db, item)?.key ?? null,
        parentTitle: parentOf(db, item)?.title ?? null,
        repositoryId: item.workspaceId,
        repositoryName: workspaceNameOf(db, item.workspaceId),
        projectId: item.projectId,
        title: item.title,
        pipelineId: item.pipelineId,
        stepId: item.stepId,
        // This branch is for an item the board does not summarise — a
        // conversation, or one on no pipeline at all — and neither is
        // ever on an older version (EO-327).
        pipelineVersion: null,
        stepName: stepLabel(db, item),
        progress: item.stepId === null ? featureProgress(db, item.id) : null,
        priority: item.priority,
        git: gitStateOf(item),
        workspace: workspaceBadge(db, item),
        jiraKey: jiraStateOf(item).key,
        jiraUrl: jiraUrlFor(db, item),
        updatedAt: item.updatedAt,
        stepEnteredAt: stepEntryTimes(db, [item.id]).get(item.id) ?? item.createdAt,
        heldAt: item.heldAt,
        origin: null,
        needsAttention: false,
        // Read off the step in front of it, like `preview` below: a
        // fact about the item's own row rather than one this branch
        // has not computed.
        atTerminalStep: step?.isTerminal === true,
        openDependencyCount: 0,
        openDependencyGates: [],
        dispatchHold: null,
        latestRunStatus: null,
        assigneeName: null,
        // The item's own mark (EO-313, ARCHITECTURE.md, "Preview"). Not a default of `false`
        // like the two above it: those are facts this branch genuinely
        // has not computed, and this one is written on the row in front
        // of it — a conversation started from a preview is a preview,
        // and a banner that appeared on the board and not on the detail
        // would be the surface a person actually reads dropping it.
        preview: item.previewAt !== null,
        // The same answer the board would give (EO-305), asked the same
        // way: this branch is for an item the board does not summarise —
        // a conversation, or one on no step — and a detail that said
        // "nobody" where the card says "Anna" would be two screens
        // disagreeing about one column.
        ...personAssignment(item, step, personIndex(db), isSoloMode(db)),
      }),
      body: item.body,
      acceptanceCriteria: criteria,
      // By the pack and the word, which is what the renderer's registry
      // is keyed by. The bare slug stays beside it as the word a person
      // reads; a type whose row has gone answers with the slug alone,
      // which resolves to nothing and draws nothing — the same as an
      // unknown type.
      typeKey: type === undefined ? item.type : qualifiedItemType(type),
      // The item's structured fields, whole (KAN-147). What the detail's
      // spec editor draws, against the shape the renderer holds from
      // `registry:get` — which is why this is the spec as stored rather
      // than a set of fields picked out here.
      spec: item.spec,
      createdAt: item.createdAt,
      // The item's own files (EO-702), beside its description because
      // that is what they are part of. A comment's files stay on the
      // comment, in the thread.
      attachments: listItemAttachments(db, item.id).map((attachment) => ({
        id: attachment.id,
        itemId: attachment.itemId,
        commentId: null,
        kind: attachment.kind,
        name: attachment.name,
        mimeType: attachment.mimeType,
        size: attachment.size,
        syncStatus: attachment.jiraSyncError ? ("error" as const) : attachment.jiraAttachmentId ? ("synchronized" as const) : ("local" as const),
        syncError: attachment.jiraSyncError,
      })),
      // Outside the summary spread, because it belongs to neither
      // branch of it: the rail reads the switch off the item's own row
      // (EO-122 stores it there, and there is no dynamic inheritance to
      // resolve), whether or not this item had a summary to spread.
      jiraSync: jiraStateOf(item).sync,
      // Whether the rail draws its Jira row at all (EO-126). The same
      // predicate every Jira-shaped thing asks first (J-01), rather than
      // `jiraUrl !== null`: that is null for any item without a key,
      // and an item without a key on a connected project is the one
      // case the row exists for.
      jiraConnected: isJiraConnected(item.projectId === null ? undefined : getJiraBinding(db, item.projectId)),
      // Its own Reference, or its feature's when it has none (EO-637) —
      // read live off the parent, so changing the feature's changes what
      // every story under it without one of its own shows.
      reference: effectiveReference(item, parentOf(db, item)),
      // Its own reviewers, its feature's, or its repository's (EO-742),
      // read live for the Reference's reason.
      reviewers: itemReviewers(db, item),
      // Whether its content may change right now, by the rule every
      // door that changes it is held to (EO-779), so the page offers no
      // editor that would only be refused.
      contentRefusal: refuseIfUntouchable(db, item, "content"),
      // Which job made it (EO-304, ARCHITECTURE.md, "What a job records"). Resolved through the
      // occurrence that created it rather than read off a column,
      // because the occurrence is already the record of the firing.
      //
      // Asked again after the spread rather than taken from the summary,
      // because the branch above it may be the *fallback* — an item the
      // board does not summarise, a conversation or a job's own thread
      // — and those have provenance too.
      origin: originOfItem(db, item.id),
    },
    // When the watch on this item's step last checked and checks next
    // (EO-456). Null on every item that is not on a step that keeps
    // checking, which is nearly all of them.
    watch: itemWatchView(db, item, step),
    attachmentSync: {
      pending: attachmentPushes.length,
      error:
        attachmentPushes
          .map((entry) => entry.lastError)
          .find((error): error is string => error !== null) ?? null,
    },
  };
}

/**
 * Older comments of an item, a page at a time (`items:earlierComments`,
 * EO-559): the newest `limit` before `before`, drawn as the thread is,
 * and how many are older still. A deleted item, or a `before` that is
 * not in its thread, is an empty page.
 */
export function getEarlierItemComments(db: Db, { itemId, before, limit }: IpcPayload<"items:earlierComments">): IpcResponse<"items:earlierComments"> {
  const context = itemDetailContext(db, itemId);
  if (context === null) return { comments: [], earlier: 0 };
  const commentView = commentViewer(db, context);
  const page = listCommentsForItem(db, context.item.id, { before, newest: limit }).map(commentView);
  const oldest = page[0];
  return { comments: page, earlier: oldest === undefined ? 0 : countCommentsForItem(db, context.item.id, oldest.id) };
}

/**
 * The `comments` section: the thread, or the window of it a caller
 * asked for, and the output lifted above it.
 */
function threadSection(db: Db, context: ItemDetailContext, window: CommentWindow | undefined) {
  const { item, step } = context;
  const commentView = commentViewer(db, context);

  // Built before the return rather than inside it, because the output
  // below is one of these comments (EO-311): the panel above the thread
  // is the same row lifted, and resolving its author and its
  // attachments a second time would be a second answer to what is on
  // one comment.
  const commentViews = listCommentsForItem(db, item.id, window).map(commentView);

  // The output is looked up on its own (`currentOutputOf`), so a window
  // that left it out still answers with it — and with its author and
  // its attachments, which is the one view the window has to add back.
  let views = commentViews;
  if (window !== undefined && step?.type === "user") {
    const current = currentOutputOf(db, item.id);
    if (current !== undefined && !commentViews.some((view) => view.id === current.id)) views = [...commentViews, commentView(current)];
  }
  return { comments: commentViews, currentOutput: outputFor(db, item, step, views) };
}

/** How one comment of this item is drawn: its author named, its attachments with their sync state, and whether it waits on the person. */
function commentViewer(db: Db, { item, agentsById }: ItemDetailContext): (comment: Comment) => CommentView {
  const awaiting = commentsAwaitingHuman(db, item.id);
  const attachmentsById = new Map(
    listAttachmentsForItem(db, item.id).map((attachment) => [
      attachment.id as string,
      attachment,
    ]),
  );

  return function commentView(comment: Comment): CommentView {
    return {
      id: comment.id,
      authorType: comment.authorType,
      authorName: authorName(comment, agentsById),
      authorRole: comment.authorId
        ? (agentsById.get(comment.authorId)?.role ?? null)
        : null,
      runId: comment.runId,
      parentId: comment.parentId,
      body: comment.body,
      kind: comment.kind,
      options: comment.options,
      attachments: (comment.attachments ?? []).flatMap((attachment) => {
        if (!attachment.id || !attachment.itemId || !attachment.commentId)
          return [];
        const stored = attachmentsById.get(attachment.id);
        const syncStatus = stored?.jiraSyncError
          ? ("error" as const)
          : stored?.jiraAttachmentId
            ? ("synchronized" as const)
            : jiraStateOf(item).key
              ? ("pending" as const)
              : ("local" as const);
        return [
          {
            id: attachment.id,
            itemId: attachment.itemId,
            commentId: attachment.commentId,
            kind: attachment.kind,
            name: attachment.name,
            mimeType: attachment.mimeType,
            size: attachment.size,
            syncStatus,
            syncError: stored?.jiraSyncError ?? null,
          },
        ];
      }),
      pinned: comment.pinned,
      createdAt: comment.createdAt,
      awaitingHuman: awaiting.has(comment.id),
      mirroredInJira: comment.jiraCommentId !== null,
      // Never from this screen. Approving a decomposition is the
      // assistant's "Create item" (ARCHITECTURE.md, "A column is a responsibility, not a status") — the R-04
      // newest-plan-only rule lives in
      // `conversationView`, which is the surface that still offers it.
      //
      // This used to read `… && item.stepId === "pending_approval"`,
      // and migration 0030 deleted that step. The conjunct had been
      // unconditionally false ever since, so this is what the screen has
      // actually been doing — now said outright rather than left as a
      // rule a reader would take for live.
      canApprove: false,
    };
  };
}

/** The `transitions` section: every move the item has made, oldest first. */
function transitionsSection(db: Db, item: Item) {
  return listTransitionsForItem(db, item.id).map((transition) => ({
    id: transition.id,
    fromStepId: transition.fromStepId,
    toStepId: transition.toStepId,
    actor: transition.actor,
    reason: transition.reason,
    ts: transition.ts,
  }));
}

/** The `runs` section: every run against the item, or only the newest few, oldest first. */
function runsSection(db: Db, item: Item, agentsById: Map<string, Agent>, newest: number | undefined) {
  return listRunsForItem(db, item.id, newest).map((run) =>
    // "EO" for a builtin run: it has no agent because EO itself acted,
    // which is a different thing from an agent row having gone missing.
    runView(db, run, run.agentId === null ? "EO" : (agentsById.get(run.agentId)?.name ?? "unknown agent")),
  );
}

/** The name of the step a `reached` edge waits for (EO-777); null for any other rule, or a step that no longer exists. */
function waitStepName(db: Db, edge: Pick<ItemDep, "wait" | "waitStepId">): string | null {
  return edge.wait === "reached" && edge.waitStepId !== null ? (getStep(db, edge.waitStepId)?.name ?? null) : null;
}

/** The `dependsOn` section: what the item waits for, each with the name of the step it is on. */
function dependsOnSection(db: Db, item: Item) {
  return listAllDependencies(db)
    .filter((edge) => edge.itemId === item.id)
    .flatMap((edge) => {
      const dependency = getItem(db, edge.dependsOnId);
      return dependency
        ? [
            {
              id: dependency.id as string,
              key: dependency.key,
              title: dependency.title,
              stepId: dependency.stepId,
              // Resolved here, not in the renderer: a dependency can be
              // in another pipeline entirely (cross-pipeline blocking is
              // legitimate), so the item's own steps cannot name it.
              stepName: stepLabel(db, dependency),
              // The edge's rule (EO-777), its step by id and by name, for
              // the same reason: the step is on the dependency's pipeline.
              wait: edge.wait,
              waitStepId: edge.wait === "reached" ? edge.waitStepId : null,
              waitStepName: waitStepName(db, edge),
            },
          ]
        : [];
    });
}

/**
 * A page of a run's event log.
 *
 * `nextSeq` is null when the caller has reached the end, which is what
 * lets a transcript view (U-05) follow a live run by polling forward
 * from where it stopped rather than refetching the whole log.
 */
/**
 * The checks a run's verification skipped because no command is
 * configured for them (EO-927), by name, read off the stored JSON the way
 * `verificationOk` is: the steps marked `skipped`, and on a run verified
 * before the mark existed, the steps carrying the exact detail the
 * verifier wrote for a missing command then. From what the run recorded,
 * never from today's repository settings.
 *
 * The same reading as the developer pack's `isSkippedStep`, written again
 * here because this file may not reach into the pack (invariant 13).
 */
function notCheckedOf(verification: unknown): string[] {
  const steps = typeof verification === "object" && verification !== null ? (verification as { steps?: unknown }).steps : undefined;
  if (!Array.isArray(steps)) return [];
  return steps.flatMap((step: unknown) => {
    const { name, ok, skipped, detail } = typeof step === "object" && step !== null ? (step as { name?: unknown; ok?: unknown; skipped?: unknown; detail?: unknown }) : {};
    if (typeof name !== "string") return [];
    const legacy = ok === true && ["test", "lint", "build"].includes(name) && detail === `No ${name} command configured — skipped.`;
    return skipped === true || legacy ? [name] : [];
  });
}

/**
 * One run as a screen reads it.
 *
 * A function of its own since EO-392, when the debug window became the
 * second reader: it lists runs across items, and two mappings of one row
 * are how a field comes to be on one screen and missing from the other.
 */
export function runView(db: Db, run: Run, agentName: string): RunView {
  return {
    id: run.id,
    agentId: run.agentId,
    agentName,
    action: run.action,
    actionName: runActionName(db, run),
    status: run.status,
    attempt: run.attempt,
    threadId: run.threadId,
    error: run.error,
    tokensIn: run.tokensIn,
    tokensOut: run.tokensOut,
    cacheReadTokens: run.cacheReadTokens,
    cacheWriteTokens: run.cacheWriteTokens,
    turns: run.turns,
    turnsScope: run.turnsScope,
    costCents: run.costCents,
    startedAt: run.startedAt,
    endedAt: run.endedAt,
    verificationOk: run.verification
      ? Boolean((run.verification as { ok?: boolean }).ok)
      : null,
    verificationNotChecked: notCheckedOf(run.verification),
    // What the workspace kind actually looked at, for the sidebar's
    // step block (EO-312, ARCHITECTURE.md, "The item"). The verdict above says whether the
    // branch check passed; this says what was checked, which is the
    // half invariant 5 gained when it was reworded.
    checks: run.checks ?? [],
    // Asked of the provider this run is actually on rather than of the
    // agent's current setting: somebody who switched an agent to Codex
    // mid-afternoon has not changed what the Claude run still going in
    // the background can be told (EO-176). Null means a run old enough
    // to predate the column, and "no" is the safe reading of that.
    steerable: run.provider !== null && providerSteersLiveTurns(run.provider),
  };
}

export function listRunEventsPage(
  db: Db,
  { runId, fromSeq, limit }: IpcPayload<"runs:listEvents">,
): IpcResponse<"runs:listEvents"> {
  const rows = db
    .select()
    .from(runEvents)
    .where(and(eq(runEvents.runId, runId), gte(runEvents.seq, fromSeq)))
    .orderBy(runEvents.seq)
    .limit(limit + 1) // one extra: its presence is how we know there's more
    .all();

  const page = rows.slice(0, limit);
  const hasMore = rows.length > limit;

  const lastSeq = page.at(-1)?.seq;
  return {
    events: page.map((row) => ({
      seq: row.seq,
      ts: row.ts,
      type: row.type,
      payload: row.payload,
    })),
    nextSeq: hasMore && lastSeq !== undefined ? lastSeq + 1 : null,
    total: db.select({ lines: count() }).from(runEvents).where(eq(runEvents.runId, runId)).get()?.lines ?? 0,
  };
}

/**
 * Which of the design's three sentences a row reads (EO-305).
 *
 * The item's assignee first, because that is who the work is with:
 * "Waiting on Anna" is the row that tells you it is in hands, and you
 * were copied in. Then "Unclaimed" for work sitting on a human step
 * that nobody has taken — the state a triaging team needs and the one
 * the Unassigned filter lists.
 *
 * And "Waiting on you" for everything else, which is every row in solo
 * mode and most rows anywhere: an agent asked a question halfway
 * through a run, the item is on its step with an agent on it, and the
 * person it is waiting on is the one this mention names. Falling back to
 * the mention's target rather than to "Unclaimed" is the difference
 * between an inbox that says what it wants from you and one that
 * describes the board.
 */
function waitingOnFor(item: Item, step: PipelineStep | undefined, people: Map<string, Person>, solo: boolean, viewerId: string = LOCAL_PERSON_ID): WaitingOn {
  // Through the same gate the card reads (`personOnStep`): an item Anna
  // approved and sent on to an agent is not waiting on Anna, whatever
  // the column still says, and a row telling you otherwise would be
  // pointing at somebody who is not holding anything up.
  const person = personOnStep(item, step, people);
  // "You" is whoever is reading, which on a desktop is the local person
  // and has never been anybody else. On a server it is the signed-in
  // caller, and the difference is the whole of why this takes an
  // argument: an admin reading every project's mentions must be told
  // "waiting on Anna" about Anna's work and "waiting on you" about their
  // own, and a row that named the reader back to themselves would be the
  // one sentence in the list that says nothing.
  if (person !== undefined && person.id !== viewerId) return { who: "person", personId: person.id, name: person.name };
  // Never in solo mode: the one person is who every human step assigns
  // to, and a row reading "Unclaimed" beside a board with no Claim
  // button on it would be describing an affordance that is not there.
  //
  // Which is exactly why a step naming a group is the exception here
  // too (EO-323): the board *does* draw a Claim on one, whatever this
  // machine knows about people, so an inbox saying "Waiting on you"
  // about it would be the two screens disagreeing about the same card.
  // The pair is `personAssignment`'s `team`, and the two must move
  // together or one of them is describing the other's board.
  const team = step?.type === "user" && step.ownerGroupId !== null;
  if (person === undefined && step?.type === "user" && (!solo || team)) return { who: "unclaimed" };
  return { who: "you" };
}

/**
 * The inbox is this query (ARCHITECTURE.md, "Needs-attention is derived") — open mentions aimed at
 * the human,
 * newest first. Not a subsystem, and nothing about it is stored.
 *
 * An item is `blocking` when its item has a run parked awaiting input:
 * that is the difference between "nothing moves until you answer" and an
 * FYI, and it is what decides whether to interrupt someone.
 */
/**
 * Who "you" is, for one row.
 *
 * A caller that named itself is the reader — a browser served by a
 * server, where the machine is a server and has no "you" of its own.
 * Otherwise it is whichever of this machine's two identities holds this
 * item, which is EO-325's question and the same one the rows were
 * fetched by.
 */
function readerOf(db: Db, reader: Uuid | undefined, item: Item): string {
  return reader ?? viewerFor(db, item.id);
}

/**
 * Every open mention, as rows, paired with the item each is about.
 *
 * Pulled out of `listInbox` when the admin's cross-project view arrived
 * (EO-326, ARCHITECTURE.md, "Identity"): the two lists ask the same question of the same table
 * and differ only in whose mentions they want and how wide they look.
 * Two copies of this loop would be two answers to "what is unaddressed",
 * free to drift the first time either gained a field.
 */
function openMentionRows(
  db: Db,
  /**
   * Whose rows to fetch. `undefined` is "this machine's own", which is
   * every caller on a desktop and is what lets EO-325's per-item
   * identity decide — naming a person here instead would override it
   * and empty a kept project's inbox in silence.
   */
  viewer: Uuid | "anybody" | undefined,
  inScope: (item: Item) => boolean,
  /**
   * Who the rows are *written for*, which is not always who they are
   * fetched by: the admin's cross-project view fetches `anybody` and is
   * still read by one person, and "waiting on you" has to mean them.
   * Absent falls back to this machine's per-item answer.
   */
  reader?: Uuid,
): { item: Item; row: InboxItem }[] {
  const agentsById = agentIndex(db);
  const people = personIndex(db);
  const solo = isSoloMode(db);

  return openMentionsForHuman(db, viewer).flatMap(({ comment }) => {
    const item = getItem(db, comment.itemId);
    // Never a trial item (EO-582, ARCHITECTURE.md, "Trial pipelines"): on a
    // trial the assistant stands in for the person, and what only the
    // person can answer it brings to them in its own conversation.
    if (!item || item.heldAt !== null || item.trialAt !== null || !inScope(item)) return [];
    const blocking = listRunsForItem(db, item.id).some(
      (run) => run.status === "awaiting_input",
    );
    return [
      {
        item,
        row: {
          commentId: comment.id,
          itemId: item.id,
          itemKey: item.key,
          itemTitle: item.title,
          itemTypeLabel: item.typeLabel,
          itemState: item.stepId,
          authorName: authorName(comment, agentsById, people, readerOf(db, reader, item)),
          body: comment.body,
          kind: comment.kind,
          options: comment.options,
          createdAt: comment.createdAt,
          blocking,
          // Who "you" is, for the sentence on the row. A caller that
          // named itself is the reader; otherwise it is whichever of this
          // machine's two identities holds *this item* (EO-325), which is
          // the same question the rows were fetched by.
          // The step as this item's version has it (EO-327): who is
          // waiting at a step is part of what a version says, and an
          // inbox row is a sentence about the item rather than about the
          // pipeline as it stands.
          waitingOn: waitingOnFor(item, stepForItem(db, item), people, solo, readerOf(db, reader, item)),
          // Kept in the list and out of the counts below (EO-313, ARCHITECTURE.md, "Preview").
          // A preview that reaches a human step is waiting on somebody to
          // press a button, and a row nobody could see would be a preview
          // that stopped walking — which is the whole of what it was made
          // to do. What it must not do is put a number on the badge.
          preview: item.previewAt !== null,
        },
      },
    ];
  });
}

export function listInbox(
  db: Db,
  projectId?: Uuid | null,
  /**
   * Whose inbox, where somebody other than this machine is asking
   * (EO-326, ARCHITECTURE.md, "Identity").
   *
   * Absent on a desktop, and that absence is load-bearing: it is what
   * leaves EO-325's per-item question in charge, so a signed-in desktop
   * still answers its kept projects on the local person and its managed
   * ones on the organisation's. Passing a single person here instead —
   * which an earlier draft did, defaulting to `LOCAL_PERSON_ID` — empties
   * a managed project's inbox without anything looking broken.
   */
  viewer?: Uuid,
  /**
   * Whose messages (EO-725): the people this read answers for. Absent is
   * the reader where one was named and this machine's identities
   * otherwise; `inbox:list` passes `messageRecipientsFor`, which also
   * knows an operator's key is nobody.
   */
  recipients: readonly string[] = viewer ? [viewer] : viewerIds(db),
): IpcResponse<"inbox:list"> {
  const states = new Map(
    listPipelineSteps(db).map((state) => [state.id, state]),
  );
  // Scoped like the project: an inbox mixing projects would make you read
  // the repository name on every row to know what you were answering.
  // `undefined` means every item, which is what notifications want —
  // every item on a live project, that is (EO-347). An archived
  // project's items are paused and out of sight, and a dock badge that
  // went on counting their open questions would be asking for attention
  // to work somebody deliberately put away. Filtered for a scoped read
  // too, since the project a read names is not always the window's.
  const inScope = new Set(
    withoutArchivedProjects(db, projectId === undefined ? listItems(db) : listItemsForProject(db, projectId)).map(
      (item) => item.id as string,
    ),
  );

  const items: InboxItem[] = openMentionRows(db, viewer, (item) => inScope.has(item.id), viewer).map(({ row }) => row);
  // EO's messages to this person that belong to no item (EO-725). A
  // project read keeps the ones about that project and the ones about
  // none; an unscoped read — the badge and the notifications — keeps all.
  const messages = listOpenMessages(db, recipients).filter(
    (message) => projectId === undefined || message.projectId === null || message.projectId === projectId,
  );
  // And the last few handled (EO-918), so whoever answered for the person
  // — the assistant, an outside MCP client — is seen to have.
  const handledMessages = listRecentlyHandledMessages(db, recipients, INBOX_HANDLED_MESSAGES_SHOWN, projectId);

  // "Everything is blocked" means every item the engine could still
  // move is waiting on a human. Items already finished don't count —
  // a project of completed work isn't a stalled pipeline.
  //
  // Nor do conversations. A chat thread is never terminal and never
  // blocking — nobody is waiting on you to reply to a chat — so leaving
  // it in would mean one open conversation permanently answering "no"
  // to "is everything blocked?".
  // A feature is excluded too, and for the same reason a conversation is:
  // nothing is waiting on you to answer a container, and it is finished
  // exactly when its stories are — counting it would double every feature.
  // Nor a preview, which is the same argument once more (EO-313, ARCHITECTURE.md, "Preview"):
  // nobody is waiting on you to answer something that was never real,
  // and one preview parked on a human step would otherwise answer "yes"
  // to "is everything blocked?" for as long as it sat there. Nor a trial
  // item (EO-582), which is not on any board to be blocked.
  // Each item by its own version (EO-327, the original design). "Everything is
  // blocked" is a claim about what the engine could still move, and an
  // item that finished on v1's terminal step has not become movable
  // again because v2 unmarked that step — nor has one that entered on v1
  // finished because v2 marked the step it is standing on.
  // Nor anything on an archived project (EO-347): the engine is not
  // going to move it whatever anybody answers, so an item there that
  // is not waiting on a human would keep "everything is blocked" false
  // for work nobody can see.
  const rows = withoutArchivedProjects(db, listItems(db));
  const finished = finishedItemIds(db, rows);
  const boundSteps = stepsByItemVersion(db, rows);
  const live = rows.filter((item) => {
    if (item.stepId === null || item.heldAt !== null || item.previewAt !== null || item.trialAt !== null) return false;
    if (finished.has(item.id)) return false;
    return !(boundSteps.get(item.id) ?? states.get(item.stepId))?.offBoard;
  });
  // Counted over the real rows only (EO-313, ARCHITECTURE.md, "Preview"). The list keeps its
  // preview rows so the preview can be answered and carry on; the badge,
  // which is EO deciding whether to interrupt somebody, counts what is
  // actually waiting on them.
  const real = items.filter((item) => !item.preview);
  const blockedItemIds = new Set(
    real.filter((item) => item.blocking).map((item) => item.itemId),
  );
  const everythingBlocked =
    live.length > 0 && live.every((item) => blockedItemIds.has(item.id));

  return {
    items,
    messages,
    handledMessages,
    summary: {
      // A message is waiting on you as much as a question is, and counts.
      openCount: real.length + messages.length,
      blockingCount: blockedItemIds.size,
      everythingBlocked,
    },
  };
}

/**
 * Every unaddressed mention the caller may see, across projects
 * (EO-326, ARCHITECTURE.md, "Identity").
 *
 * The admin's counterpart to the inbox, and the one question the inbox
 * cannot be asked. An inbox narrows to one project and one person
 * because the person reading it is working; this widens to every project
 * the caller may see and every person on them, because the person
 * reading it is not — "the admin sees every project's board and inbox".
 * So each row carries its project, and `waitingOn` carries the person,
 * which is what turns a list of unanswered questions into a list of who
 * to go and ask.
 *
 * Scoped by `visibleProjectIds`, which for an admin is everything and for
 * anybody else is their own projects — so this is a wider view of the
 * same rows and never a way around that rule. An item on no project at
 * all is in the answer for whoever sees every project and out of it
 * otherwise: it belongs to nobody's list, and putting it in everybody's
 * would be the one row on this screen with no team behind it.
 *
 * Not paged. Its bound is the number of *unaddressed* mentions on a
 * record, which is a queue people are working down rather than a log
 * that grows — an installation where this is long has a problem that
 * pagination would hide rather than solve.
 */
export function listOpenMentions(
  db: Db,
  allowedProjectIds: Set<string> | null,
  /** Who is reading, for the "waiting on you" half. Absent on a desktop — see `openMentionRows`. */
  reader?: Uuid,
): IpcResponse<"mentions:open"> {
  const projectNames = new Map(listProjects(db).map((project) => [project.id as string, project.name]));
  // Not on an archived project (EO-347), for the Inbox's reason.
  const archived = itemsOnArchivedProjects(db);
  const rows = openMentionRows(
    db,
    "anybody",
    (item) =>
      !archived.has(item.id) &&
      (allowedProjectIds === null || (item.projectId !== null && allowedProjectIds.has(item.projectId))),
    reader,
  );

  return {
    mentions: rows.map(({ item, row }) => ({
      ...row,
      projectId: item.projectId,
      projectName: item.projectId === null ? null : (projectNames.get(item.projectId) ?? null),
    })),
  };
}

/** `mentions:open`, with the caller resolved — see `listOpenMentions`. */
export function openMentionsCommand(db: Db, payload?: IpcPayload<"mentions:open">): IpcResponse<"mentions:open"> {
  const caller = actingCaller(db, payload?.actingDeviceId);
  // Named only where somebody authenticated. On a desktop the reader is
  // whichever identity holds each item, which `readerOf` answers per row.
  const reader = caller.served ? (caller.person?.id as Uuid | undefined) : undefined;
  return listOpenMentions(db, visibleProjectIds(db, caller), reader);
}

/**
 * Every agent, archived ones included (EO-186).
 *
 * The listing answers two questions and only one of them is about
 * pickers: a transcript header and a transition line resolve an agent's
 * name from here, and those are read long after an agent is retired.
 * Dropping the row would print a UUID where a name belongs, which is the
 * history archiving exists to keep. `archivedAt` travels instead, and
 * the screens that offer an agent to be *chosen* filter on it.
 */
export function listAgentViews(db: Db): IpcResponse<"agents:list"> {
  return {
    agents: listAgents(db).map((agent) => ({
      id: agent.id,
      name: agent.name,
      role: agent.role,
      provider: agent.provider,
      model: agent.model,
      enabled: agent.enabled,
      archivedAt: agent.archivedAt,
      // So a step naming a tombstone says "deleted" (EO-876).
      deletedAt: agent.deletedAt,
      // So a step whose agent moved to another project says nothing runs there (EO-876).
      projectId: agent.projectId,
    })),
  };
}

/**
 * Where this item's work happens, as the card says it (EO-296, ARCHITECTURE.md, "The board").
 *
 * The same resolution the dispatch itself uses, asked one turn earlier —
 * which is the point. A badge derived from anything else would be a
 * second opinion about where an agent is about to be pointed, and the
 * moment the two disagreed the card would be quietly lying about
 * whether a branch was cut.
 *
 * `mode` is null for anything that is not a git workspace, because a
 * mode is a git thing: `none` has no branch to work on and nothing to
 * read, and a kind a pack contributed has whatever it has.
 */
function workspaceBadge(db: Db, item: Item): WorkspaceBadge {
  const resolved = resolveItemWorkspace(db, item);
  if (resolved.kind !== GIT_WORKTREE_KIND) return { kind: resolved.kind, mode: null, label: null };
  // The base branch in read mode, because that is what an agent reading
  // the checkout actually sees — not the item's own, which for a
  // discussion or a container is null and for anything else would name
  // a branch this run is not on.
  const { branch } = gitStateOf(item);
  const label =
    resolved.mode === "read" ? (asGitWorkspace(resolved.workspace)?.config.baseBranch ?? null) : branch;
  return { kind: resolved.kind, mode: resolved.mode, label };
}

function toStepView(step: PipelineStep): PipelineStepView {
  return {
    id: step.id,
    pipelineId: step.pipelineId,
    position: step.position,
    name: step.name,
    type: step.type,
    agentId: step.agentId,
    entryAction: step.entryAction,
    instructionsSummary: step.instructionsSummary,
    isTerminal: step.isTerminal,
    planMode: step.planMode,
    workspaceMode: step.workspaceMode,
    workspaceId: step.workspaceId,
    inputs: step.inputs,
    timeoutMs: step.timeoutMs,
    // Keep checking (EO-456): the editor sets it and the column head
    // reads it.
    watch: step.watch,
    // What a person may decide here (EO-310). On the wire because the
    // configuration screen edits them beside the routes they are held
    // to — a screen that could not see them would publish a graph with
    // its buttons silently cleared.
    results: step.results,
    // The module version a module step runs (EO-770): what the step's
    // head shows, and what a save sends back to keep the pin.
    moduleVersion: step.moduleVersion,
    // What the decision's details show on a person step (EO-827).
    brief: step.brief,
  };
}

/**
 * The other pipelines a route out of this one may name, each under its own
 * name (EO-69).
 *
 * Grouped rather than flattened because step names collide across
 * pipelines: "Merge" under a "Merge" heading cannot be mistaken for a step
 * of the pipeline being edited, and a bare list of both would make the two
 * indistinguishable.
 *
 * A subset of what `validationInput` gives the validator, never a superset
 * (EO-72): everything offered here saves, and the steps left out — those of
 * a pipeline with no entry step, and the off-dashboard ones that host
 * conversations rather than work — are somewhere a route may still point
 * but nowhere the screen should propose sending work.
 *
 * Scoped to the same project the validator scopes to, and by the same
 * reading of the active project: a picker offering another project's
 * pipeline would be offering a hand-off that `validationInput` then refuses.
 */
function handOffTargets(db: Db, pipelineId: string): IpcResponse<"pipelineSteps:list">["elsewhere"] {
  const names = new Map(listPipelines(db).map((pipeline) => [pipeline.id as string, pipeline.name]));
  const grouped = new Map<string, PipelineStepView[]>();
  for (const step of listRoutableStepsElsewhere(db, pipelineId, activeProjectId(db))) {
    const steps = grouped.get(step.pipelineId) ?? [];
    steps.push(toStepView(step));
    grouped.set(step.pipelineId, steps);
  }
  return [...grouped].map(([id, steps]) => ({ pipelineId: id, pipelineName: names.get(id) ?? id, steps }));
}

/**
 * What each of this pipeline's steps would take with it (EO-167).
 *
 * The editor's answer to "can this step be removed?", and for the items
 * it has to be the same answer `validatePipeline` gives at Publish — so
 * it counts what `validationInput` counts: every item whose `stepId` is
 * this step, archived ones included. The foreign key from `items.stepId`
 * is real whether or not the dashboard is showing the item, so a step
 * holding only archived work is still a step nothing can delete.
 *
 * `running` is the narrower and stronger case, and separate because it
 * asks for a different sentence: an item sitting on a step can be moved,
 * a run in flight on it has to be stopped first. Counted the way
 * `deletePipelineCommand` counts it — the active runs, matched to the
 * items on the step.
 *
 * `routesIn` is the half no validator covers. A route out of another
 * pipeline may name a step of this one (EO-58), and neither the editor
 * nor `validatePipeline` is given that route — both see this pipeline's.
 * Removing its target would leave it pointing at nothing, in a pipeline
 * nobody had open, found when an item next takes that branch.
 *
 * Steps with nothing on them are left out rather than reported as zero:
 * the caller asks by step id and treats a missing entry as empty, which
 * is also what a step the editor invented but has not published is.
 */
function stepOccupancy(db: Db, pipelineId: string): IpcResponse<"pipelineSteps:list">["holds"] {
  const mine = new Set(listStepsForPipeline(db, pipelineId).map((step) => step.id));
  const active = new Set(listActiveRuns(db).map((run) => run.itemId));

  const held = new Map<string, IpcResponse<"pipelineSteps:list">["holds"][number]>();
  const entry = (stepId: string) => {
    const existing = held.get(stepId) ?? { stepId, items: 0, running: 0, archived: 0, routesIn: [] };
    held.set(stepId, existing);
    return existing;
  };

  for (const item of listItemsIncludingArchived(db)) {
    if (item.stepId === null || !mine.has(item.stepId)) continue;
    const step = entry(item.stepId);
    step.items += 1;
    if (active.has(item.id)) step.running += 1;
    // Apart from the total, so the editor can send a person to the
    // Archive for these rather than to a board that cannot show them
    // (EO-230).
    if (item.archivedAt !== null) step.archived += 1;
  }

  // The same list `validationInput` judges the publish against, from the
  // same function: a screen that refuses on one reading while the save
  // refuses on another is worse than either alone.
  for (const handOff of listIncomingHandOffs(db, pipelineId)) {
    entry(handOff.target).routesIn.push({ pipelineName: handOff.pipelineName, label: handOff.label });
  }

  return [...held.values()];
}

/**
 * One pipeline's steps and its routes, together (KAN-59).
 *
 * Together rather than as two channels because the dashboard and the
 * configuration screen both always want both, and fetching them separately
 * would let the two disagree for a render.
 */
/**
 * The workspaces a step of this pipeline may be pointed at (EO-301).
 *
 * The project's own, and nothing else. An installation with no project
 * at all — EO before anything is configured — offers none, which leaves
 * the picker with the two answers that need no row: inherit the
 * ticket's workspace, or no disk.
 */
function pickableWorkspaces(db: Db, projectId: Uuid | null): IpcResponse<"pipelineSteps:list">["workspaces"] {
  if (projectId === null) return [];
  return projectWorkspaceList(db, projectId).map((workspace) => workspaceView(db, workspace));
}

/**
 * What each step's head says stands behind it (EO-312, ARCHITECTURE.md, "What 'EO checks' means on
 * a step", "The board").
 *
 * Resolved per step, because a step names its own workspace since
 * EO-301 and a pipeline that drafts in `scratch` and publishes to a
 * repository is exactly the board this line exists for.
 *
 * A human step is asked a different question and answers it here rather
 * than in the renderer: who is waiting. Silent in solo mode, like every
 * other person on this screen (EO-305) — the head then reads "You
 * approve here", which is true and says nothing about anybody.
 */
function stepVerifications(db: Db, steps: readonly PipelineStep[], inherited: WorkspaceKindSlug): IpcResponse<"pipelineSteps:list">["verification"] {
  const solo = isSoloMode(db);
  return steps.map((step) => {
    const owner = step.ownerPersonId === null || solo ? undefined : getPerson(db, step.ownerPersonId);
    // A group, and *not* silenced by solo mode (EO-323, ARCHITECTURE.md, "Identity"). The
    // silence is about telling one person their own name fifty times;
    // "Support team · anyone claims" is not that. A solo installation
    // that has made a group and pointed a step at it has said something
    // about who is expected to act, and hiding it would leave a head
    // reading "You approve here" on a step that is waiting for a team.
    const group = step.ownerGroupId === null ? undefined : getGroup(db, step.ownerGroupId);
    const waitsOn = group?.name ?? owner?.name ?? null;
    // The step, not only its action: the folder kind checks the files
    // this step says it produces, and a step that says nothing is
    // checked for nothing (EO-312).
    const kind = verificationOfKind(stepWorkspaceKind(db, step, inherited), step);
    return {
      stepId: step.id,
      // Nothing runs on a human step, so there is no action for a kind
      // to answer for and no claim to check. Its head names the person
      // instead, and reporting a workspace's checks beside that would be
      // describing a run that never happens.
      checks: step.type === "user" ? [] : [...kind.checks],
      verifiesAction: step.type === "user" ? false : kind.verifiesAction,
      kindVerifies: step.type === "user" ? false : kind.kindVerifies,
      waitsOn,
      // Absent rather than null when nobody is named, because absent is
      // what every client already understood — see `waitsOnKind`.
      ...(group === undefined ? {} : { waitsOnKind: "group" as const }),
      // The id the picker on the head sends back. Null on a step naming
      // nobody, and null in solo mode on a step naming a person, because
      // the head is silent about that person and a control pre-filled
      // with a name the head does not show is a control that disagrees
      // with the screen it is on.
      waitsOnId: group?.id ?? owner?.id ?? null,
    };
  });
}

export function listPipelineStepViews(
  db: Db,
  input: IpcPayload<"pipelineSteps:list">,
): IpcResponse<"pipelineSteps:list"> {
  // Off-dashboard steps are not columns. `discussion` would otherwise render
  // as one, at the far left, holding every conversation ever had.
  const onBoard = listStepsForPipeline(db, input.pipelineId).filter((step) => !step.offBoard);
  // The project this pipeline is being configured in, which for a
  // project-less one is not its own (EO-72's shape, one field over).
  // `default` is project-less and belongs to *every* project, so
  // asking with its own `null` answered "a pipeline on no disk" about
  // the one pipeline everybody starts with — and took the mode control
  // off every step of it, in a project with a repository attached.
  // The active project is read here for the reason `elsewhere` reads
  // it: it is the context the screen is open in.
  const projectId = getPipeline(db, input.pipelineId)?.projectId ?? activeProjectId(db);
  const inheritedKind = projectWorkspaceKind(db, projectId);
  const { entryRules = [], name: pipelineName = "" } = getPipeline(db, input.pipelineId) ?? {};
  const moduleNames = new Map(listModules(db, true).map((module) => [module.id as string, module.name]));
  const agents = listAgents(db);
  const stepAgents: NonNullable<IpcResponse<"pipelineSteps:list">["stepAgents"]> = {};
  for (const step of onBoard) {
    if (step.type !== "agent") continue;
    const agent = stepAgentOf(agents, step);
    stepAgents[step.id] = {
      name: agent?.name ?? null,
      kind: agent?.role ?? null,
      provider: agent?.provider ?? null,
      model: agent?.model ?? null,
      // Asked of the pipeline's own project, not the active one: an agent
      // that works for another project is refused by dispatch here.
      problem: stepAgentProblem(agents, step, getPipeline(db, input.pipelineId)?.projectId ?? null),
    };
  }
  return {
    steps: onBoard.map(toStepView),
    stepAgents,
    pipelineProjectId: getPipeline(db, input.pipelineId)?.projectId ?? null,
    // Where work enters, alongside the graph it enters: the configuration
    // screen edits and publishes all three together (ARCHITECTURE.md, "Vocabulary").
    entryStepId: getPipeline(db, input.pipelineId)?.entryStepId ?? null,
    // What it asks of work coming in (EO-610), and the sentence a refusal
    // would say, composed here for `pipeline_get` and the graph alike.
    entryRules,
    // A module rule by its module's name (EO-736).
    entrySentence: entryRules.length === 0 ? null : entryRefusalSentence(pipelineName, entryRules.map((rule) => entryRuleWords(rule, registry.entryRuleKinds, moduleNames))),
    entryRuleLines: entryRules.map((rule) => shownEntryRule(rule, moduleNames, registry.entryRuleKinds)),
    routes: listRoutesForPipeline(db, input.pipelineId).map((route) => ({
      id: route.id,
      pipelineId: route.pipelineId,
      fromStepId: route.fromStepId,
      resultKey: route.resultKey,
      label: route.label,
      tone: route.tone,
      target: route.target,
      position: route.position,
      // How often it may be taken (EO-921): what the editor shows and `pipeline_get` reports.
      traversalLimit: route.traversalLimit,
    })),
    // What the pipeline's steps inherit when they name no disk of their
    // own, resolved above so that the per-step answer below and this one
    // cannot come apart.
    workspaceKind: inheritedKind,
    // What a step's picker may offer (EO-301). The same project the
    // line above resolves, for the same reason and by the same
    // fallback: a project-less pipeline belongs to every project, so the
    // one it is open in is the one whose disks it may name.
    //
    // A subset of what the save will accept, never a superset — the rule
    // `elsewhere` states one line down. `pipeline:save` refuses a step
    // whose workspace is another project's, so offering one here would
    // be the editor proposing something the save rejects.
    workspaces: pickableWorkspaces(db, projectId),
    // What each column head says is checked, and who a human step waits
    // on (EO-312). Only the steps that are columns: nothing draws a head
    // for `discussion`, and `verification_failed` is not a route
    // anybody edits on a step the editor never shows.
    verification: stepVerifications(db, onBoard, inheritedKind),
    elsewhere: handOffTargets(db, input.pipelineId),
    // Off-dashboard steps are counted here even though they are not
    // listed above: the editor never shows `discussion`, never submits
    // it, and so can never remove it — but a caller asking what a step
    // holds should not be told "nothing" about one that holds every
    // conversation ever had.
    holds: stepOccupancy(db, input.pipelineId),
    // Which version this is, what is finishing on older ones, and which
    // steps are ghosts (EO-327, ARCHITECTURE.md, "Publish, lock and versions"). `currentVersion`
    // rather than
    // `ensureCurrentVersion`: reading a board is not a reason to write a
    // row, and a pipeline that has never been saved has nothing to say.
    version: versionView(db, input.pipelineId),
    finishingOn: itemsOnOlderVersions(db, input.pipelineId).map((older) => ({ number: older.number, items: older.items })),
    ghosts: ghostColumns(db, input.pipelineId),
    // Whether a webhook job files here, and whether somebody has let
    // what it delivers be sent on unread (EO-405). The first is derived
    // and decides whether the editor shows the control at all; the
    // second is the stored setting, which the board's header states.
    webhook: {
      entry: pipelineHasWebhookEntry(db, input.pipelineId),
      unattended: getPipeline(db, input.pipelineId)?.webhookUnattended ?? false,
    },
    // Which steps send or create outside EO (EO-584), classified as the
    // webhook refusal classifies them, with the registry the validator
    // judges this project's pipelines by.
    outsideReach: outsideReachForSteps(db, onBoard, registryForProject(db, projectId)),
  };
}

/** This pipeline's current version, with the name to put in "by Dana". */
function versionView(db: Db, pipelineId: string): PipelineVersion | null {
  const version = currentVersion(db, pipelineId);
  if (!version) return null;
  return {
    ...version,
    // Resolved here rather than stored on the row, so a person who
    // changes their name changes it everywhere at once.
    createdByName: versionAuthorName(version.createdBy, (personId) => getPerson(db, personId as Uuid)?.name ?? null, (slug) => getModuleBySlug(db, slug)?.name ?? null),
  };
}

/**
 * The steps drawn to the right of the board because they are not on it
 * any more (EO-327, ARCHITECTURE.md, "Publish, lock and versions").
 *
 * A retired step holding live work, and nothing else: a retired step
 * with nothing on it is a step that has finished being anything, and the
 * column disappears the moment the last item leaves — which is the
 * whole of the third acceptance criterion.
 *
 * Archived items are not counted, for `itemsOnOlderVersions`' reason:
 * this is a column on a board, and a ghost saying "2 finishing" over an
 * empty space would be a column describing the Archive.
 */
function ghostColumns(db: Db, pipelineId: string): IpcResponse<"pipelineSteps:list">["ghosts"] {
  const live = listItems(db).filter((item) => item.stepId !== null);
  return listRetiredStepsForPipeline(db, pipelineId).flatMap((retired) => {
    const holding = live.filter((item) => item.stepId === retired.step.id).length;
    return holding === 0 ? [] : [{ stepId: retired.step.id, name: retired.step.name, version: retired.retiredVersion, holding }];
  });
}

export function listPipelineViews(
  db: Db,
  input: IpcPayload<"pipelines:list">,
): IpcResponse<"pipelines:list"> {
  // A pipeline whose every step is off-dashboard holds something other than
  // work — the discussion is the shipped one — so it is not
  // something anyone picks from the sidebar. Derived from the steps rather
  // than from a hard-coded `discussion` id, for the reason invariant #7 gives:
  // the next such pipeline should need no code change either.
  const holdsWork = (pipelineId: string) => {
    const steps = listStepsForPipeline(db, pipelineId);
    return steps.length === 0 || steps.some((step) => !step.offBoard);
  };

  return {
    pipelines: listPipelines(db, (input.projectId as Uuid | null | undefined) ?? undefined, input.includeArchived ?? false)
      .filter((pipeline) => (input.includeArchived ? true : holdsWork(pipeline.id)))
      .map((pipeline) => ({
        id: pipeline.id,
        projectId: pipeline.projectId,
        name: pipeline.name,
        icon: pipeline.icon,
        entryStepId: pipeline.entryStepId,
        position: pipeline.position,
        archivedAt: pipeline.archivedAt,
      })),
  };
}

/** Exported for the item-detail handler; `parsedResultOf` keeps A-02's raw/parsed split out of the UI. */
export { parsedResultOf };
