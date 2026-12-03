import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { agentSandboxed, GIT_WORKTREE_KIND, PLAN_COMMENT_RESPONSE_ACTION, PlanCommentResponseOutputSchema, gitStateOf, type Agent, type BuiltinRole, type CallFence, type Item, type Uuid } from "@eo/core";
import type { Db } from "../../../db/client.js";
import { asGitWorkspace, getGitWorkspace, getItem, stepForItem, type Workspace } from "../../../db/repos/index.js";
import { emitPush } from "../../../ipc/push.js";
import { verifier } from "../../../supervisor/workspaceKind.js";
import type { Artifact, Check, PreparedWorkspace, ReferenceCheckoutRequest, VerifiableRun, WorkspaceAttachment, WorkspaceKind, ReleaseRequest } from "../../../supervisor/workspaceKind.js";
import { workspaceFor } from "../../../supervisor/workspaceResolution.js";
import {
  repositoryQueryServerFor,
  syncRepositoryIndexAtHandover,
  type RepositoryIntelligenceFactory,
} from "../repositoryIntelligence/index.js";
import { borrowedFromSiblings } from "./borrowed.js";
import { commentsAwaitingPlan, planningRound } from "../forge/commentPlans.js";
import { withoutRepositoryIndex } from "../repositoryIntelligence/indexPaths.js";
import { createWorktreeWorkspace, forgetIndexesForReleasedWorktrees, releaseStaleWorktrees, releaseWorktreeFor, restackFor, startPointFor } from "./dispatchWorkspace.js";
import { git, remoteUrl, statusPorcelain } from "./git.js";
import { parseRemoteUrl } from "../forge/remote.js";
import { referenceCheckoutFor, releaseReferenceCheckouts, releaseStaleReferenceCheckouts } from "./referenceCheckouts.js";
import { commitNamingCheck } from "./commitNaming.js";
import { sandboxWritablePaths } from "./sandboxWritable.js";
import { recordBranchHead } from "./branchHead.js";
import { createImplementationVerifier, createVerifiedRange } from "./implementationVerifier.js";
import { notCheckedSteps, type VerificationResult, type VerifyOptions } from "./verify.js";

/** What the git kind needs from the process in order to be built. */
export interface GitWorkspaceKindOptions {
  db: Db;
  /** Where item worktrees are cut. `~/.eo/worktrees` when nobody says. */
  worktreeRoot?: string;
  /**
   * How a repository index is resolved (EO-149).
   *
   * One spelling, shared with the builtin that builds an index: the
   * step that builds one, the dispatch that hands one to an agent and
   * the sync at handover must not be able to disagree about which index
   * exists.
   */
  intelligenceFor: RepositoryIntelligenceFactory;
  /** The wrapper that bounds a delivered MCP server's life by the backend that started it (EO-151). */
  mcpServerSupervisorPath?: string;
  /**
   * How long the implementation check's commands may take, and how much
   * of their output is kept.
   *
   * A seam for a test that cannot wait ten minutes to watch a hung
   * command fail. The app passes nothing and gets `verify.ts`'s own
   * defaults, which are sized for a real suite.
   */
  verifyOptions?: VerifyOptions;
  /**
   * How the working tree's state is read, for the plan-mode check.
   *
   * A seam of the same kind `createWorktreeWorkspace` takes a `CliRunner`
   * for: what the check *decides* given a dirty tree is worth testing
   * without building one.
   */
  readStatus?: typeof statusPorcelain;
  /**
   * Whether a directory is inside a Git repository, for the question
   * asked before every turn (EO-386).
   *
   * The same kind of seam as `readStatus`, for a test whose worktree is
   * a path that names one without one existing. The app passes nothing
   * and the disk is read.
   */
  isGitRepository?: (cwd: string) => boolean;
}

/**
 * A repository EO drives, as a workspace kind (EO-295,
 * ARCHITECTURE.md, "The four kinds", "The interface").
 *
 * Nothing below is new behaviour. Every method wraps functions this
 * directory already had — the ones that were eight options on the run
 * supervisor, each typed on a worktree path — and the whole of the
 * change is that they are now five methods on a value the supervisor
 * looks up by the slug an item's workspace row names. A dispatch on a
 * workspace of any other kind never reaches any of this.
 *
 * Two modes, not two kinds (EO-296, ARCHITECTURE.md, "The four kinds"). **Isolated** is a branch
 * cut
 * per item, a worktree of its own, verification against that tree.
 * **Read** is the repository's own checkout handed over as it stands,
 * which Discussions, the assistant and a container item have always
 * worked in; `prepare` is where the two part company, and everything
 * else here is written for either. A person attached one repository and
 * thinks of it as one repository, so it is one kind with a segmented
 * control on the step rather than two entries in a picker.
 */
export function gitWorkspaceKind(options: GitWorkspaceKindOptions): WorkspaceKind {
  const { db, worktreeRoot, intelligenceFor } = options;
  const insideRepository = options.isGitRepository ?? isInsideGitRepository;
  const verifyImplementation = createImplementationVerifier(db, worktreeRoot, options.verifyOptions ?? {});
  const verifiedRange = createVerifiedRange(db, worktreeRoot);

  const lend = async (item: Item, agent: Agent, workspace: PreparedWorkspace): Promise<Pick<WorkspaceAttachment, "mcpServers" | "notices" | "sandboxWritable">> => {
    const delivery = await repositoryQueryServerFor(intelligenceFor, {
      db,
      item,
      worktreePath: workspace.cwd,
      agentName: agent.name,
      // EO's own answer to "no orphan survives" (EO-151). Without it a
      // delivered server outlives its backend whenever that backend
      // was killed rather than asked to stop, which is what a cancel
      // and the wall-clock guard both do.
      ...(options.mcpServerSupervisorPath ? { superviseWith: options.mcpServerSupervisorPath } : {}),
    });
    // What a sandboxed agent may write here (EO-934), worked out only
    // for one: an agent that is not sandboxed asks git nothing more.
    const writable = await sandboxWritableOption(db, agent, workspace);
    return {
      mcpServers: delivery.server === null ? [] : [delivery.server],
      notices: [...(delivery.notice === null ? [] : [delivery.notice]), ...(writable?.problem ? [writable.problem] : [])],
      ...(writable ? { sandboxWritable: writable.paths } : {}),
    };
  };
  const syncIndex = (item: Item, agent: Agent, workspace: PreparedWorkspace, signal: AbortSignal) =>
    syncRepositoryIndexAtHandover(intelligenceFor, { db, item, worktreePath: workspace.cwd, agentName: agent.name, signal });

  return {
    slug: GIT_WORKTREE_KIND,

    /**
     * `~/.eo/worktrees/<KEY>` on `eo/<KEY>`, cut from the right start
     * point and recorded on the item (G-01).
     *
     * A refusal here — a dirty base repository, a clashing branch, a
     * dependency whose stack target EO will not guess at — escalates
     * before any agent starts, which is the whole reason preparation
     * happens ahead of the run row.
     */
    prepare: createWorktreeWorkspace(db, worktreeRoot),

    /**
     * The repository index, and what keeps it describing the code the
     * next agent will read (EO-151, EO-153).
     *
     * Three supervisor hooks until this story: the query server, the
     * sentence to post when there is none, and the sync at handover.
     * They were always one thing — what this checkout lends the agent
     * working in it — and the gate is inside the factory, so with the
     * feature off this resolves no binary, reads no row and posts no
     * comment.
     *
     * The server is deliberately not part of what a provider is cached
     * on: a provider is cached per agent and this is per item, so it
     * rides on the turn.
     */
    async attach(item: Item, agent: Agent, workspace: PreparedWorkspace): Promise<WorkspaceAttachment> {
      await markPlanningRoundStart(db, item, workspace.cwd);
      const lent = await lend(item, agent, workspace);
      return {
        mcpServers: lent.mcpServers,
        // Not this kind's to lend, and deliberately: the worktree skills
        // a Codex agent reads are written into the checkout by the
        // adapter at spawn, out of the agent's own attachments (EO-207).
        skills: [],
        notices: lent.notices,
        sync: (signal) => syncIndex(item, agent, workspace, signal),
        ...fenceOption(db, item, agent, workspace),
        ...(lent.sandboxWritable ? { sandboxWritable: lent.sandboxWritable } : {}),
      };
    },

    /**
     * `attach` without the planning round's start, the fence or the
     * sync, for the Rust git kind that writes and reads those itself
     * (rust/W8.md P1a): the query server, the sentence where there is
     * none, and what a sandboxed agent may write.
     */
    lend,

    /** `attach`'s `sync`, asked by value by the Rust git kind (rust/W8.md P1a). */
    syncIndex,

    /** Where `prepare` cuts a new branch from, for the Rust git kind (rust/W8.md P1a). */
    async startPoint(item: Item, workspaceId: string, signal: AbortSignal) {
      const workspace = getGitWorkspace(db, workspaceId as Uuid);
      if (!workspace) return { ok: false as const, reason: `The repository this ticket was to work in (${workspaceId}) is not attached any more.` };
      return startPointFor(db, workspace, item, signal);
    },

    /** The restack `prepare` runs on a branch already cut, for the Rust git kind (rust/W8.md P1a). */
    async restack(item: Item, workspaceId: string, worktreePath: string, signal: AbortSignal) {
      const workspace = getGitWorkspace(db, workspaceId as Uuid);
      if (!workspace) return { ok: false as const, reason: `The repository this ticket was to work in (${workspaceId}) is not attached any more.` };
      return restackFor(db, workspace, item, worktreePath, signal);
    },

    /**
     * What a branch can be asked for itself, against the one action a
     * branch can answer for.
     *
     * `implement` and nothing else. That is the transition the design
     * identifies as the one the engine can check for itself — a branch,
     * commits, a rebase, a test suite are observable facts. `refine`
     * produces stories the engine cannot invent or judge and `review` is
     * the reviewer's own opinion, so claiming to verify either would be
     * theatre. Until EO-297 that was `if (run.action !== "implement")` at
     * the top of one method and again at the top of the verifier beneath
     * it; it is a key in a table now, which is the same decision said
     * once and said where something other than this function can read it.
     *
     * `review` has an entry since EO-930 that still checks nothing and
     * says so: it is where EO reads the commit a review was of.
     */
    verifiers: {
      /**
       * Three checks: the mechanical verification of the implementation
       * (G-02), whether the tree was left alone by a run that was asked
       * only to propose (KAN-18), and whether any file on the branch was
       * copied out of another item's unmerged work (KAN-27). Three hooks
       * until EO-295, fired at three different moments and in three
       * different voices. A fourth, only where a Reference names the work:
       * that no commit the item added names its EO or Jira keys (EO-768).
       *
       * The phrases are what a column head says (EO-312): one per thing
       * looked at, in the order they are looked at, so "EO checks:
       * commits, tests ran, the tree is clean, nothing borrowed from
       * another ticket" is a true account of this function rather than a
       * slogan about it. "tests ran" covers the configured test, lint
       * and build commands, and an installation that configured none has
       * a head saying more than it should — which is the argument for
       * naming what is checked here rather than what was found.
       */
      implement: verifier(["commits", "tests ran", "the tree is clean", "nothing borrowed from another ticket", "commit messages name only the Reference"], async (item: Item, run: VerifiableRun): Promise<readonly Check[]> => {
        // An `implement` the dispatched role defined for itself is not
        // the action this entry vouches for (EO-422). It answered in the
        // role's own shape and promised no commits, so holding it to a
        // branch would fail work for not being something it never
        // claimed to be — and plan mode, which the clean-tree check
        // below polices, was never asked of it.
        if (run.packAction === false) return [];

        // A run that stopped to ask has claimed nothing, so there is
        // nothing to verify — but plan mode's whole bargain is that the
        // proposal came *instead of* the work, and a prompt is a request
        // rather than a constraint (KAN-18).
        if (run.ended === "escalated") {
          const check = await cleanTreeCheck(db, item, run.workspace, options.readStatus ?? statusPorcelain);
          return check === null ? [] : [check];
        }

        const verified = await verifyImplementation(item);
        const implementation: Check = verified.ok
          ? { key: "implementation", passed: true, blocks: true, describes: describeVerified(verified.verification), ...evidence(verified.verification) }
          : {
              key: "implementation",
              passed: false,
              blocks: true,
              describes: verified.reason,
              ...(verified.comment ? { comment: verified.comment } : {}),
              ...evidence(verified.verification),
            };
        // Stopped at the first failing check, for the reason
        // `verifyImplementation` stops at its own first failing step: a
        // tree that failed verification is not a tree worth reporting
        // borrowed files from, and the supervisor did not run either
        // report on a failed run before this story either.
        if (!implementation.passed) return [implementation];

        // Where the branch ended up, once verification has rebased it, so a
        // later pass through To Do can be told from git whether it is still
        // the commit Review approved (EO-930). A record, not a check: it
        // passes or fails nothing, and the run's checks are as they were.
        await recordBranchHead(db, item, run.id);

        const checks: Check[] = [implementation];
        // Read off the verification rather than asked of git a second
        // time: "nothing left uncommitted" is one of the steps it just
        // ran, and a branch that passed it is clean by the same evidence.
        const clean = verified.verification?.steps.find((step) => step.name === "clean");
        if (clean) checks.push({ key: "clean-tree", passed: true, describes: `Nothing was left uncommitted in ${item.key}'s worktree.` });
        checks.push(await borrowedCheck(db, item, run.workspace, worktreeRoot));
        // Over the range just verified, which is after its rebase, so the
        // hashes it names are the ones on the branch the next attempt gets.
        // Absent unless a Reference names the work (EO-768).
        const naming = await commitNamingCheck(db, getItem(db, item.id) ?? item, await verifiedRange(item));
        if (naming) checks.push(naming);
        return checks;
      }),
      /**
       * Nothing about a review is checked: the verdict is the reviewer's
       * own opinion, and claiming to verify it would be theatre. So this
       * says it checks nothing — no phrase on the column head, no
       * `verification_failed` offered — and returns no checks.
       *
       * What it does is read which commit the branch is on as the review
       * ends, and record it on the run (EO-930), because that is the
       * commit an approval approved. A To Do run that leaves the branch
       * on it skips Review where the pipeline routes
       * `unchanged_since_approval`, and the commit is EO's reading of git,
       * never the reviewer's word.
       */
      review: verifier([], async (item: Item, run: VerifiableRun): Promise<readonly Check[]> => {
        if (run.packAction === false || run.ended !== "succeeded") return [];
        await recordBranchHead(db, item, run.id);
        return [];
      }),
      /**
       * A plan for other accounts' pull request comments (EO-760): that it
       * changed nothing, and that it answers for exactly the comments
       * awaiting a plan. Both block, so a plan that broke either fails the
       * run and the planner's next attempt reads why — the plan is not
       * posted, reviewed or offered to anybody to approve.
       *
       * The tree is checked whatever the run ended as: a planner that
       * stopped to ask has claimed no plan, but a prompt is a request, and
       * the change it was told not to make is just as made. "Untouched" is
       * the status and the branch both: a commit leaves a clean status
       * behind, so the branch is held to the commit the round started on.
       */
      [PLAN_COMMENT_RESPONSE_ACTION]: verifier(["the tree is untouched", "every comment awaiting a plan is planned for"], async (item: Item, run: VerifiableRun): Promise<readonly Check[]> => {
        if (run.packAction === false) return [];
        const untouched = await untouchedTreeCheck(db, item, run.workspace, options.readStatus ?? statusPorcelain);
        if (run.ended === "escalated" || !untouched.passed) return [untouched];
        return [untouched, planCoverageCheck(db, item, run.result)];
      }),
    },

    /**
     * A finished item lets go of its checkout without waiting for a
     * relaunch (G-03), and the sweep collects what nothing is working in
     * any more (E-04).
     *
     * The branch is untouched either way — that is the deliverable — and
     * a worktree with uncommitted work in it is kept and said out loud
     * rather than removed.
     */
    async release(request: ReleaseRequest) {
      // A branch is the deliverable and a worktree holds it, so nothing
      // here is EO's to throw away because a run's output was copied
      // out (EO-299). Said explicitly rather than left to fall through
      // to the sweep below, which is what an unhandled third kind of
      // request would have done.
      if (request.what === "collected") return {};

      if (request.what === "settled") {
        const outcome = await releaseWorktreeFor(db, request.item, worktreeRoot);
        if (outcome.released) {
          console.log(`[eo] released the worktree for ${request.item.key}`);
          emitPush("config:changed", {}); // an open settings screen would otherwise still list it
        }
        return "reason" in outcome ? { keptReason: outcome.reason } : {};
      }

      const { removed, keptWithChanges, removalFailed } = await releaseStaleWorktrees(db, request.hasActiveRun, worktreeRoot);
      if (removed.length > 0) console.log(`[eo] released stale worktrees: ${removed.join(", ")}`);
      if (keptWithChanges.length > 0) console.log(`[eo] kept worktrees with uncommitted work: ${keptWithChanges.join(", ")}`);
      // Said apart from the line above, and in different words: these
      // hold no unsaved work as far as anyone knows — they are
      // checkouts EO could not get rid of, still on disk, and the
      // reason names what to do about it (issue #131).
      for (const failed of removalFailed) console.error(`[eo] could not release the worktree for ${failed.itemKey}, and it is still on disk: ${failed.reason}`);

      // And the records for checkouts that are already gone (EO-174).
      // A release forgets its own record now, so this is here for the
      // ones released before it did — and for a worktree somebody
      // removed by hand while EO was not running. After the releases
      // above, so a tree freed on this pass is judged by what is on
      // disk now rather than by what was there when the app started.
      // Reference checkouts of finished and deleted items (EO-632). Not
      // the item folder's business: they live in each repository's git
      // directory, so the worktree sweep above never sees them.
      const references = await releaseStaleReferenceCheckouts(db);
      if (references.length > 0) console.log(`[eo] removed reference checkouts: ${references.join(", ")}`);

      const forgotten = forgetIndexesForReleasedWorktrees(db, worktreeRoot);
      if (forgotten.length > 0) {
        console.log(`[eo] forgot index records for released worktrees: ${forgotten.join(", ")}`);
        emitPush("config:changed", {}); // the settings screen lists these, and reconciliation can run under an open one
      }
      return {};
    },

    /**
     * What the run produced: the diff of the branch over the range the
     * implementation check measured (EO-298).
     *
     * Three dots rather than two, which is the difference between "what
     * this ticket did" and "what this ticket did plus everything the
     * base branch has done since" — the second is not this run's work
     * and would be unreadable on a base that has moved.
     *
     * Only `implement`, which is the same action `verifiers` above has
     * an entry for and the same judgement behind it. Asked inside the
     * method rather than declared as a table, because unlike a check
     * there is nothing here for a *caller* to read off: EO-297 made the
     * verifiers a table so that the supervisor could ask "does this kind
     * vouch for this action at all" before reading a route for a branch
     * that could never be taken, and nothing asks that question of an
     * artifact. If something ever does, this is the line it becomes a
     * table for.
     *
     * A reviewer's run works in the same worktree on the same branch, so
     * asking git what that branch did would answer with the
     * implementer's diff a second time — and posting it would supersede
     * the implementer's output with a copy of itself, over a review
     * whose product is an opinion rather than a change. `refine` and the
     * conversational actions produce nothing on disk at all.
     *
     * The supervisor posts what this returns as the item's output, which
     * is what puts the change in front of the reviewer as a thing on the
     * ticket rather than as something it has to go and derive.
     */
    async artifacts(item: Item, run: VerifiableRun): Promise<readonly Artifact[]> {
      // `packAction` for the verifier's reason (EO-422): a role's own
      // `implement` was not checked against the branch, and the diff is
      // the output of the action that was.
      if (run.action !== "implement" || run.packAction === false || run.workspace.workspaceId === null) return [];
      const workspace = getGitWorkspace(db, run.workspace.workspaceId);
      const range = await verifiedRange(item);
      if (!workspace || range === null) return [];

      const diff = await git(["diff", `${range.from}...${range.to}`], workspace.config.repoPath);
      if (!diff.ok || diff.stdout === "") return [];
      return [{ kind: "diff", name: `${item.key}.diff`, mediaType: "text/x-diff", body: diff.stdout }];
    },

    /**
     * The checkout, in either mode (EO-296, ARCHITECTURE.md, "Capacity and concurrency").
     *
     * One checkout, one index, one set of refs: that is what two
     * concurrent runs would collide in, and it is the workspace rather
     * than the item. Read mode answers the same way even though nothing
     * it does can conflict — the runs share a *tree*, and a cap keyed on
     * a shared filesystem that quietly excused the readers would be a
     * cap that does not mean what its name says.
     *
     * The *resolved* workspace, so an item with none of its own is in
     * the bucket of the checkout it actually reads rather than in no
     * bucket. That resolution used to be the empty-string bucket every
     * item with no repository shared, on the grounds that they all ran
     * in the same process directory. Nothing runs there any more.
     *
     * The row rather than the whole resolution, deliberately: this is
     * asked for every item on every tick, and which bucket a run is in
     * does not depend on how the workspace is used.
     */
    capacityKeyOf(item: Item): string | null {
      return workspaceFor(db, item)?.id ?? null;
    },

    /**
     * A turn on a repository runs inside one, in either mode (EO-386).
     *
     * `prepare` hands over a worktree it cut or the repository's own
     * checkout, so this only ever refuses when something has gone wrong
     * between then and now: a worktree removed by hand while its run was
     * parked, a repository moved after it was attached, a run row whose
     * directory is not the one this item's checkout is in. Each of those
     * is an agent about to be let loose in some other directory, and
     * which backend it runs on has nothing to do with whether that is
     * acceptable.
     */
    refusesTurn(item: Item, workspace: PreparedWorkspace): string | null {
      if (insideRepository(workspace.cwd)) return null;
      return (
        `${item.key} works in a Git repository, and the directory this turn was to run in is not inside one: ` +
        `\`${workspace.cwd}\`. Nothing was started there. Check that the repository attached to this ticket's project ` +
        `is still where EO expects it and that the ticket's worktree has not been removed, then reply to retry.`
      );
    },

    /**
     * A detached checkout of a branch of any repository on the item's
     * project, its own included (EO-632). `referenceCheckouts.ts` says
     * where it lives and why it is detached.
     */
    referenceCheckout(item: Item, request: ReferenceCheckoutRequest) {
      return referenceCheckoutFor(db, item, request);
    },

    /** Removes them when the item settles, saying on it what was written to any (EO-632). */
    async releaseReferenceCheckouts(item: Item) {
      await releaseReferenceCheckouts(db, item);
    },

    /**
     * The path its forge remote names (EO-857): `remote.ts`'s reading of
     * `git remote get-url`, so a watch finding naming
     * `owner/repo` is matched to this repository as a pull request
     * would be opened on it. Null where the remote is missing or names
     * no forge path.
     */
    async forgePath(workspace: Workspace) {
      const git = asGitWorkspace(workspace);
      if (git === undefined) return null;
      const url = await remoteUrl(git.config.repoPath, git.config.forgeRemote);
      return url.ok ? (parseRemoteUrl(url.stdout)?.path ?? null) : null;
    },
  };
}

/**
 * Is this directory inside a Git repository?
 *
 * Read the way `codex exec` read it, since that is the check this
 * replaces: a `.git` entry — a directory, or the file a linked worktree
 * has — in the directory or in any parent. No `git` process, because
 * this is asked before every turn.
 */
export function isInsideGitRepository(cwd: string): boolean {
  for (let directory = resolve(cwd); ; directory = dirname(directory)) {
    if (existsSync(join(directory, ".git"))) return true;
    if (dirname(directory) === directory) return false;
  }
}

/** The verification result, where there is one, as the evidence a check carries onto the run row. */
function evidence(verification: VerificationResult | undefined): { evidence?: Record<string, unknown> } {
  return verification === undefined ? {} : { evidence: verification as unknown as Record<string, unknown> };
}

/**
 * One sentence for a verification that passed, naming the steps it
 * actually ran — and, apart from them, the checks it could not run
 * because no command is configured (EO-927), which passed nothing.
 */
export function describeVerified(verification: VerificationResult | undefined): string {
  if (verification === undefined) return "Nothing was checked: this ticket has no repository to check against.";
  const ran = verification.steps.filter((step) => step.skipped !== true).map((step) => step.name);
  const notChecked = notCheckedSteps(verification);
  const checked = `Checked the branch — ${ran.join(", ")} — and every step passed.`;
  return notChecked.length === 0 ? checked : `${checked} Not checked, because no command is configured: ${notChecked.join(", ")}.`;
}

/**
 * Was a run that was asked to propose left without writing anything
 * (KAN-18)?
 *
 * Null when the question does not arise: outside plan mode nobody asked
 * the implementer to hold off, and an item on no project has no step to
 * read the setting from. An unreadable status is not evidence of a
 * violation, so it passes.
 *
 * It reports rather than reverts. Throwing the work away would be a
 * second surprise on top of the first, and the person reading the plan
 * is the one who should decide.
 */
async function cleanTreeCheck(db: Db, item: Item, workspace: PreparedWorkspace, readStatus: typeof statusPorcelain): Promise<Check | null> {
  if (item.projectId === null || item.stepId === null || !stepForItem(db, item)?.planMode) return null;

  const status = await readStatus(workspace.cwd);
  if (!status.ok || status.stdout === "") {
    return { key: "clean-tree", passed: true, describes: `${item.key}'s worktree was left alone, which is what plan mode asked for.` };
  }
  return {
    key: "clean-tree",
    passed: false,
    describes: `This run was asked to propose without changing anything, and ${item.key}'s worktree is not clean.`,
    comment:
      `This project is in plan mode, so this run was asked to propose without changing anything — but its worktree is not clean.\n\n` +
      `Uncommitted changes in the worktree:\n\n\`\`\`\n${status.stdout.trim()}\n\`\`\`\n\n` +
      `Nothing has been discarded. Read the plan above with this in mind: what is described may not be all that was done.`,
  };
}

/**
 * Did this story copy another item's unmerged work (KAN-27)?
 *
 * The worktree is where an implementer is pointed, not a fence it is
 * held behind — it can read every other item's checkout, and a real run
 * showed it will: one story vendored a file verbatim out of a sibling's
 * unmerged branch, cited the commit, and passed review.
 *
 * Reports rather than blocks, like every other check here that is not
 * the verification itself. Copying can be the right answer — two
 * repositories with no registry between them leave few options — but it
 * should never be discovered later. What makes it worth saying is *what*
 * was copied from: work nobody has approved, which can still change or
 * be dropped entirely.
 */
async function borrowedCheck(db: Db, item: Item, prepared: PreparedWorkspace, worktreeRoot?: string): Promise<Check> {
  const workspace = prepared.workspaceId === null ? undefined : getGitWorkspace(db, prepared.workspaceId);
  if (!workspace) return borrowedFilesCheck([]);
  return borrowedFilesCheck(
    await borrowedFromSiblings({
      worktreePath: prepared.cwd,
      itemKey: item.key,
      baseBranch: workspace.config.baseBranch,
      ...(worktreeRoot ? { worktreeRoot } : {}),
    }),
  );
}

/**
 * The sentence, apart from the scan that finds the files.
 *
 * Split so that what a person reads can be tested without a worktree to
 * copy out of, and so that `borrowed.ts` — which decides what counts as
 * borrowed — stays the one place that knows how to look.
 */
export function borrowedFilesCheck(borrowed: readonly { path: string; fromItemKey: string }[]): Check {
  if (borrowed.length === 0) {
    return { key: "borrowed-files", passed: true, describes: "No file on this branch is byte-identical to another ticket's unmerged work." };
  }

  const sources = [...new Set(borrowed.map((file) => file.fromItemKey))];
  return {
    key: "borrowed-files",
    passed: false,
    describes:
      `${borrowed.length === 1 ? "A file" : `${borrowed.length} files`} on this branch ` +
      `${borrowed.length === 1 ? "is" : "are"} byte-identical to ${sources.join(", ")}'s unmerged work.`,
    comment:
      `${borrowed.length === 1 ? "A file" : `${borrowed.length} files`} on this branch ` +
      `${borrowed.length === 1 ? "is" : "are"} byte-identical to ${sources.join(", ")}'s working copy:\n` +
      `${borrowed.map((file) => `- ${file.path} (from ${file.fromItemKey})`).join("\n")}\n\n` +
      `That work is not merged and may still change or be dropped. Copying across repositories is sometimes the only option — ` +
      `but if this outlives what it was copied from, it is now the only copy, and nobody decided that.`,
  };
}

/**
 * Where a planning round's starting commit is kept (EO-760): a ref per
 * worktree, named for the watch answer that began the round.
 *
 * In the checkout rather than in memory, because the planner it holds to
 * account can commit, stop to ask and be resumed after EO restarts — and
 * in git rather than on a run row, because what it records is a fact about
 * the branch and `refs/worktree/` is git's own place for one: private to
 * this worktree, never pushed, gone with the worktree.
 */
const PLAN_ROUND_REFS = "refs/worktree/eo/plan-round/";

/**
 * Records the commit the item's planning round started on, the first time
 * a turn is opened in it (EO-760).
 *
 * Asked on every turn, since `attach` is what every path that opens one
 * calls — a fresh dispatch, a reply and a recovery alike — but written only
 * once a round: a later turn of the same round, the planner's retry or a
 * revision among them, finds the ref already there and leaves it, so a
 * commit a planner made is never taken for where the round began. A new
 * round replaces the last one's ref. Nothing here fails a turn: a ref that
 * could not be written is a baseline that cannot be established, and the
 * planning check fails closed on that.
 */
async function markPlanningRoundStart(db: Db, item: Item, cwd: string): Promise<void> {
  const round = planningRound(db, item.id);
  if (round === null) return;
  const listed = await git(["for-each-ref", "--format=%(refname)", PLAN_ROUND_REFS], cwd);
  if (!listed.ok) return;
  const refs = listed.stdout === "" ? [] : listed.stdout.split("\n");
  if (refs.includes(PLAN_ROUND_REFS + round)) return;
  for (const ref of refs) await git(["update-ref", "-d", ref], cwd);
  // The empty old value makes this a create: it refuses rather than move a ref already there.
  await git(["update-ref", PLAN_ROUND_REFS + round, "HEAD", ""], cwd);
}

/**
 * Did a run that was to change nothing leave the worktree as it found it
 * (EO-760)?
 *
 * Unlike plan mode's check, this blocks: a plan is the whole of what
 * `plan_comment_response` produces, and changes left beside it would be
 * work nobody approved, on the branch the approved plan is carried out on.
 * Two ways to leave one, so two things are read. Changes left uncommitted
 * show in the status. Changes to the branch — a commit, and as much a reset,
 * rebase or checkout that takes commits away — leave a clean status, and
 * show as `HEAD` no longer being the commit the planning round started on,
 * which is the only `HEAD` that passes. The generated repository index is
 * not a change, as it is not for the implementation's own check.
 *
 * It fails closed: a status that cannot be read, a round with no recorded
 * start, and a `HEAD` that cannot be compared with it are none of them
 * taken for an untouched tree. A planner that moved the branch is held to
 * the round's start on every later turn of the round, whatever restarted
 * in between, until the branch is put back.
 */
async function untouchedTreeCheck(db: Db, item: Item, workspace: PreparedWorkspace, readStatus: typeof statusPorcelain): Promise<Check> {
  const unreadable = (why: string): Check => ({
    key: "untouched-tree",
    passed: false,
    blocks: true,
    describes: `EO could not read whether this planning run left ${item.key}'s worktree as it found it: ${why}`,
    comment:
      `This run was asked to plan a response to the pull request comments and change nothing, and EO could not confirm that it did: ${why} ` +
      "So the run failed, and its plan was not posted.",
  });
  const status = await readStatus(workspace.cwd);
  if (!status.ok) return unreadable(status.error);
  const changes = withoutRepositoryIndex(status.stdout);

  const round = planningRound(db, item.id);
  if (round === null) return unreadable(`${item.key} is in no planning round, so there is no commit the plan was to leave the branch on.`);
  const start = await git(["rev-parse", "--verify", "--quiet", `${PLAN_ROUND_REFS + round}^{commit}`], workspace.cwd);
  if (!start.ok || start.stdout === "") {
    return unreadable(`the commit this planning round started on was not recorded in the worktree (\`${PLAN_ROUND_REFS + round}\`), so commits made during it cannot be told apart.`);
  }
  const head = await git(["rev-parse", "--verify", "HEAD^{commit}"], workspace.cwd);
  if (!head.ok || head.stdout === "") return unreadable(head.ok ? "the worktree has no `HEAD` commit." : head.error);
  const moved = head.stdout !== start.stdout;

  if (changes === "" && !moved) {
    return { key: "untouched-tree", passed: true, blocks: true, describes: `This planning run left ${item.key}'s worktree as it found it.` };
  }

  // Either way off the round's start: commits added on top of it, and
  // commits it had that the branch no longer has — a reset, a rebase or a
  // checkout of another commit takes work away as surely as a commit adds it.
  const was = start.stdout.slice(0, 12);
  const is = head.stdout.slice(0, 12);
  const sections: string[] = [];
  if (moved) {
    const added = await git(["log", "--oneline", `${start.stdout}..${head.stdout}`], workspace.cwd);
    const removed = await git(["log", "--oneline", `${head.stdout}..${start.stdout}`], workspace.cwd);
    sections.push(`The branch was on ${was} when this planning round started, and it is on ${is} now.`);
    if (added.ok && added.stdout !== "") sections.push(`Commits added since the round started:\n\n\`\`\`\n${added.stdout}\n\`\`\``);
    if (removed.ok && removed.stdout !== "") sections.push(`Commits the branch had when the round started and no longer has:\n\n\`\`\`\n${removed.stdout}\n\`\`\``);
  }
  if (changes !== "") sections.push(`Changes in the worktree:\n\n\`\`\`\n${changes.trimEnd()}\n\`\`\``);

  const what = moved && changes !== "" ? `moved ${item.key}'s branch and left changes in its worktree` : moved ? `moved ${item.key}'s branch` : `left changes in ${item.key}'s worktree`;
  return {
    key: "untouched-tree",
    passed: false,
    blocks: true,
    describes: `This planning run was to change nothing, and it ${what}, so it failed.`,
    comment:
      `This run was asked to plan a response to the pull request comments and change nothing, and it ${what}. ` +
      `So the run failed, and its plan was not posted.\n\n${sections.join("\n\n")}\n\n` +
      `Nothing has been discarded or reverted. Whoever plans again must put the worktree and the branch back as they were first${moved ? ` — the branch on ${was}` : ""}: a plan proposes, and changes are made only once a person approves it.`,
  };
}

/**
 * Does the plan answer for exactly the comments awaiting one (EO-760)?
 *
 * The comments awaiting a plan are what the watch handed to planning
 * (`commentsAwaitingPlan`), which the engine knows first-hand; the plan is
 * the planner's claim about them. One left out is a comment nobody would
 * answer, and one that is not awaiting a plan is a comment the plan has no
 * business deciding about.
 */
function planCoverageCheck(db: Db, item: Item, result: unknown): Check {
  const awaiting = commentsAwaitingPlan(db, item.id).map((comment) => comment.id);
  const parsed = PlanCommentResponseOutputSchema.safeParse(result);
  const named = parsed.success ? parsed.data.comments.map((entry) => entry.comment_id) : [];
  const missing = awaiting.filter((id) => !named.includes(id));
  const unknown = [...new Set(named.filter((id) => !awaiting.includes(id)))];
  const twice = [...new Set(named.filter((id, index) => named.indexOf(id) !== index && awaiting.includes(id)))];
  if (parsed.success && missing.length === 0 && unknown.length === 0 && twice.length === 0) {
    return { key: "plan-coverage", passed: true, blocks: true, describes: `The plan answers for each of the ${awaiting.length} comment${awaiting.length === 1 ? "" : "s"} awaiting a plan, and for nothing else.` };
  }
  const list = (ids: readonly string[]): string => ids.map((id) => `\`${id}\``).join(", ");
  const problems = [
    ...(parsed.success ? [] : ["The answer could not be read as a plan."]),
    ...(missing.length === 0 ? [] : [`It leaves out ${missing.length === 1 ? "a comment" : "comments"} awaiting a plan: ${list(missing)}.`]),
    ...(unknown.length === 0 ? [] : [`It names ${unknown.length === 1 ? "a comment" : "comments"} not awaiting a plan: ${list(unknown)}.`]),
    ...(twice.length === 0 ? [] : [`It plans for ${twice.length === 1 ? "a comment" : "comments"} more than once: ${list(twice)}.`]),
  ];
  return {
    key: "plan-coverage",
    passed: false,
    blocks: true,
    describes: `The plan does not answer for exactly the comments awaiting one, so it was refused.`,
    comment:
      `The plan was refused: it must answer once for every comment awaiting a plan, and for no other. ${problems.join(" ")}\n\n` +
      (awaiting.length === 0 ? "No comment is awaiting a plan." : `The comments awaiting a plan: ${list(awaiting)}.`),
  };
}

/** The roles whose turns are fenced (EO-926), and whether each may push. */
const FENCED_ROLES: Readonly<Partial<Record<BuiltinRole, "own_branch" | "none">>> = { implementer: "own_branch", reviewer: "none" };

/**
 * The fence around an implementer's or a reviewer's turn (EO-926,
 * `callFence.ts`): writes only inside this checkout, and a push only to
 * the item's own branch for the implementer — read off the item as
 * `prepare` recorded it, never from anything the agent says — and none
 * for the reviewer. On by default with no switch to turn it off: the
 * feature's decision. Any other role gets none.
 */
function fenceOption(db: Db, item: Item, agent: Agent, workspace: PreparedWorkspace): { fence?: CallFence } {
  const pushes = FENCED_ROLES[agent.role as BuiltinRole];
  if (pushes === undefined) return {};
  // Read again: `prepare` records the branch on the row, and the item this
  // dispatch holds may be from before its first one.
  const branch = pushes === "own_branch" ? gitStateOf(getItem(db, item.id) ?? item).branch : null;
  return { fence: { root: workspace.cwd, pushBranch: branch } };
}

/**
 * What a sandboxed agent may write in this checkout (EO-934,
 * `sandboxWritable.ts`): the worktree, its git directories as a commit
 * needs them, and the repository's extra writable paths, read off the
 * repository's row as it is now. Null for an agent that is not
 * sandboxed, which lends nothing.
 */
async function sandboxWritableOption(db: Db, agent: Agent, workspace: PreparedWorkspace): Promise<{ paths: string[]; problem: string | null } | null> {
  if (!agentSandboxed(agent)) return null;
  const repository = workspace.workspaceId === null ? undefined : getGitWorkspace(db, workspace.workspaceId);
  return sandboxWritablePaths(workspace.cwd, repository?.config.repoPath ?? null, repository?.config.extraWritablePaths ?? []);
}
