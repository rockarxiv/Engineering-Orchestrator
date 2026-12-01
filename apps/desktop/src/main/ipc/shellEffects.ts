import type { Uuid } from "@eo/core";
import { z } from "zod";
import type { Db } from "../db/client.js";
import { notifyCommentPinned, notifyCommentPosted, notifyCommentsRemoved, notifyMentionSettled, onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { getComment } from "../db/repos/commentsRepo.js";
import { notifyAssignmentAsked, onAssignmentAsked } from "../db/assignmentEvents.js";
import { notifyVersionMoveAsked, onVersionMoveAsked } from "../db/versionMoveEvents.js";
import { notifyItemAttachmentRemoved, notifyItemAttachmentsAdded, onItemAttachmentsChanged } from "../db/itemAttachmentEvents.js";
import { attachmentRecordOf, getAttachment, type AttachmentRecord } from "../db/repos/attachmentsRepo.js";
import { onRuntimeSignedIn, tellRuntimeSignedIn } from "../runtimes/signedIn.js";
import { notifyTransitionApplied, onTransitionApplied, type AppliedTransition } from "../db/transitionEvents.js";

/**
 * What a write made in Rust tells this backend it caused (apps/shell/LINK.md, `effect`), so the
 * reactions this process keeps in memory run exactly as they do after its own writes.
 *
 * A write's rows are the database's, and the shell writes those itself. What it cannot do is
 * reach what this process holds: the comment listeners (the outbound queue, the trials loop,
 * the UI's pushes), and the engine waiting to be told that something changed. Each effect here
 * is one of the announcements this backend's own write paths make, named as they are, and
 * applied by calling the same announcer, so a listener cannot tell a Rust write from a local
 * one.
 *
 * Recording uses the same vocabulary the other way round (`observeShellEffects`): the effects a
 * TypeScript handler caused are recorded beside its answer and its rows, and the Rust replay
 * must announce the same ones (apps/shell/tests/common: `replay_writes`).
 */
export const ShellEffectSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("stateChanged"), promptly: z.boolean() }),
  z.object({ kind: z.literal("commentPosted"), commentId: z.string(), staysHere: z.boolean(), endsRun: z.boolean() }),
  z.object({ kind: z.literal("commentPinned"), commentId: z.string(), itemId: z.string(), pinned: z.boolean() }),
  z.object({ kind: z.literal("commentsRemoved"), itemId: z.string() }),
  z.object({
    kind: z.literal("mentionSettled"),
    commentId: z.string(),
    itemId: z.string(),
    targetType: z.enum(["human", "agent"]),
    targetId: z.string().nullable(),
    status: z.string(),
    addressedBy: z.string().nullable(),
  }),
  /** `notifyAssignmentAsked`: a claim, assignment or takeover sent to the organisation's record. */
  z.object({
    kind: z.literal("assignmentAsked"),
    asked: z.discriminatedUnion("how", [
      z.object({ how: z.literal("claim"), itemId: z.string(), commentId: z.string() }),
      z.object({ how: z.literal("assign"), itemId: z.string(), personId: z.string(), commentId: z.string() }),
      z.object({ how: z.literal("takeover"), itemId: z.string(), fromPersonId: z.string(), commentId: z.string() }),
    ]),
  }),
  /** `notifyVersionMoveAsked`: a move to another pipeline version sent to the organisation's record. */
  z.object({ kind: z.literal("versionMoveAsked"), itemId: z.string(), version: z.number(), commentId: z.string(), note: z.string() }),
  /**
   * `notifyItemAttachmentsAdded` and `notifyItemAttachmentRemoved` (db/itemAttachmentEvents.ts):
   * an item's own files put on it, by id, read back once the write has committed, and files taken
   * off it, whole, since their rows are gone (rust/CORE.md W2, the Jira pull's files).
   */
  z.object({
    kind: z.literal("itemAttachmentsChanged"),
    itemId: z.string(),
    added: z.array(z.string()),
    removed: z.array(
      z.object({
        id: z.string(),
        itemId: z.string(),
        commentId: z.string().nullable(),
        path: z.string(),
        name: z.string(),
        mimeType: z.string(),
        size: z.number(),
        managed: z.boolean(),
        jiraAttachmentId: z.string().nullable(),
        jiraSyncError: z.string().nullable(),
        createdAt: z.number(),
      }),
    ),
  }),
  /**
   * `runtimeSignedIn` (runtimes/signedIn.ts, EO-795): a sign-in EO ran finished, so whatever waits
   * on that runtime — the supervisor's runtime blocks (EO-796) — hears it (rust/CORE.md W3, the
   * Rust core's sign-ins). The runtime's cached answer is the core's, forgotten before this is sent.
   */
  z.object({ kind: z.literal("runtimeSignedIn"), runtime: z.enum(["claude", "codex"]) }),
  /**
   * `notifyTransitionApplied` (db/transitionEvents.ts): a move, as written — the audit row, the
   * pipeline the move named and, where the caller knew it, the result it was made on — for the
   * listeners that hear every move (the record's queue, the dependency gates, the trial loop).
   * Rust → Node once the core's store makes moves (rust/W7D.md, the flip's effects); Node → Rust
   * for the core's subscribers until then.
   */
  z.object({
    kind: z.literal("transitionApplied"),
    transition: z.object({
      id: z.string(),
      itemId: z.string(),
      fromStepId: z.string().nullable(),
      toStepId: z.string(),
      actor: z.string(),
      runId: z.string().nullable(),
      reason: z.string().nullable(),
      ts: z.number(),
      toPipelineId: z.string().nullable(),
      resultKey: z.string().nullable().optional(),
    }),
  }),
]);
export type ShellEffect = z.infer<typeof ShellEffectSchema>;

/** What the effects reach besides the database: the engine, when there is one. */
export interface EffectTargets {
  db: Db;
  notifyStateChange?: (options?: { promptly?: boolean }) => void;
}

/**
 * Applies one effect the shell announced. Answers the problem, said rather than thrown: a
 * malformed or stale effect is the shell's mistake to log, and the write it followed is
 * already committed.
 */
export function applyShellEffect(targets: EffectTargets, raw: unknown): string | null {
  const parsed = ShellEffectSchema.safeParse(raw);
  if (!parsed.success) return `not an effect this backend knows: ${parsed.error.issues.map((issue) => issue.message).join("; ")}`;
  const effect = parsed.data;
  switch (effect.kind) {
    case "stateChanged":
      targets.notifyStateChange?.(effect.promptly ? { promptly: true } : undefined);
      return null;
    case "commentPosted": {
      const comment = getComment(targets.db, effect.commentId as Uuid);
      if (comment === undefined) return `the comment ${effect.commentId} is not in the database`;
      notifyCommentPosted(targets.db, comment, { staysHere: effect.staysHere, ...(effect.endsRun ? { endsRun: true } : {}) });
      return null;
    }
    case "commentPinned":
      notifyCommentPinned(targets.db, { commentId: effect.commentId as Uuid, itemId: effect.itemId as Uuid, pinned: effect.pinned });
      return null;
    case "commentsRemoved":
      notifyCommentsRemoved(targets.db, effect.itemId as Uuid);
      return null;
    case "assignmentAsked":
      notifyAssignmentAsked(targets.db, effect.asked as Parameters<typeof notifyAssignmentAsked>[1]);
      return null;
    case "versionMoveAsked":
      notifyVersionMoveAsked(targets.db, { itemId: effect.itemId as Uuid, version: effect.version, commentId: effect.commentId as Uuid, note: effect.note });
      return null;
    case "itemAttachmentsChanged": {
      if (effect.added.length > 0) {
        const added = effect.added.map((id) => getAttachment(targets.db, id as Uuid)).filter((record): record is AttachmentRecord => record !== undefined);
        if (added.length < effect.added.length) return `an attachment of ${effect.itemId} is not in the database`;
        notifyItemAttachmentsAdded(targets.db, effect.itemId as Uuid, added);
      }
      for (const removed of effect.removed) notifyItemAttachmentRemoved(targets.db, attachmentRecordOf(removed));
      return null;
    }
    case "runtimeSignedIn":
      tellRuntimeSignedIn(effect.runtime);
      return null;
    case "transitionApplied":
      notifyTransitionApplied(targets.db, appliedTransitionOf(effect.transition));
      return null;
    case "mentionSettled":
      notifyMentionSettled(targets.db, {
        commentId: effect.commentId as Uuid,
        itemId: effect.itemId as Uuid,
        targetType: effect.targetType,
        targetId: effect.targetId,
        status: effect.status,
        addressedBy: effect.addressedBy,
      });
      return null;
  }
}

/**
 * Every effect this backend's own writes cause, as the shell would announce it: the comment
 * announcements, from their listeners, and the engine's nudges, from `notifyStateChange`, which
 * `startMain` routes through `observed` for the purpose.
 */
export function observeShellEffects(db: Db, observed: Set<(effect: ShellEffect) => void>, listener: (effect: ShellEffect) => void): () => void {
  const stops = [
    onCommentPosted(db, (comment, context) => listener({ kind: "commentPosted", commentId: comment.id, staysHere: context.staysHere === true, endsRun: context.endsRun === true })),
    onCommentPinned(db, (pinned) => listener({ kind: "commentPinned", ...pinned })),
    onCommentsRemoved(db, (itemId) => listener({ kind: "commentsRemoved", itemId })),
    onMentionSettled(db, (settled) => listener({ kind: "mentionSettled", ...settled })),
    onAssignmentAsked(db, (asked) => listener({ kind: "assignmentAsked", asked })),
    onVersionMoveAsked(db, (asked) => listener({ kind: "versionMoveAsked", ...asked })),
    onItemAttachmentsChanged(db, {
      added: (itemId, files) => listener({ kind: "itemAttachmentsChanged", itemId, added: files.map((file) => file.id), removed: [] }),
      removed: (file) => listener({ kind: "itemAttachmentsChanged", itemId: file.itemId, added: [], removed: [attachmentFields(file)] }),
    }),
    onRuntimeSignedIn((runtime) => listener({ kind: "runtimeSignedIn", runtime })),
    onTransitionApplied(db, (transition) => listener({ kind: "transitionApplied", transition: transitionFields(transition) })),
  ];
  observed.add(listener);
  return () => {
    observed.delete(listener);
    for (const stop of stops) stop();
  };
}

type TransitionFields = Extract<ShellEffect, { kind: "transitionApplied" }>["transition"];

/** What `transitionApplied` carries of a move: the listeners' `AppliedTransition`, field for field (`resultKey` only where the caller knew it). */
function transitionFields(transition: AppliedTransition): TransitionFields {
  return {
    id: transition.id,
    itemId: transition.itemId,
    fromStepId: transition.fromStepId,
    toStepId: transition.toStepId,
    actor: transition.actor,
    runId: transition.runId,
    reason: transition.reason,
    ts: transition.ts,
    toPipelineId: transition.toPipelineId,
    ...(transition.resultKey === undefined ? {} : { resultKey: transition.resultKey }),
  };
}

/** The move an effect carries, as `transitionItem` hands it to its listeners. */
function appliedTransitionOf(fields: TransitionFields): AppliedTransition {
  return {
    id: fields.id as Uuid,
    itemId: fields.itemId as Uuid,
    fromStepId: fields.fromStepId,
    toStepId: fields.toStepId,
    actor: fields.actor,
    runId: fields.runId as Uuid | null,
    reason: fields.reason,
    ts: fields.ts,
    toPipelineId: fields.toPipelineId,
    ...(fields.resultKey === undefined ? {} : { resultKey: fields.resultKey }),
  };
}

/** What `itemAttachmentsChanged` carries of a removed file: its row, without what is derived from it. */
function attachmentFields(file: AttachmentRecord): Extract<ShellEffect, { kind: "itemAttachmentsChanged" }>["removed"][number] {
  return {
    id: file.id,
    itemId: file.itemId,
    commentId: file.commentId,
    path: file.path,
    name: file.name,
    mimeType: file.mimeType,
    size: file.size,
    managed: file.managed,
    jiraAttachmentId: file.jiraAttachmentId,
    jiraSyncError: file.jiraSyncError,
    createdAt: file.createdAt,
  };
}
