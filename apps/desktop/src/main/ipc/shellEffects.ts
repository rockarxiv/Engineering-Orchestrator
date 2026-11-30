import type { Uuid } from "@eo/core";
import { z } from "zod";
import type { Db } from "../db/client.js";
import { notifyCommentPinned, notifyCommentPosted, notifyCommentsRemoved, notifyMentionSettled, onCommentPinned, onCommentPosted, onCommentsRemoved, onMentionSettled } from "../db/commentEvents.js";
import { getComment } from "../db/repos/commentsRepo.js";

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
  ];
  observed.add(listener);
  return () => {
    observed.delete(listener);
    for (const stop of stops) stop();
  };
}
