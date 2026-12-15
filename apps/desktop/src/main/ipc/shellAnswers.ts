import { sectionLockedRefusal, type IpcChannel, type Item, type Uuid } from "@eo/core";
import { z } from "zod";
import type { Db } from "../db/client.js";
import { isProjectReplica, isReplica } from "../db/recordRole.js";
import { getItem } from "../db/repos/itemsRepo.js";
import { sectionLockFor } from "../managed/locks.js";

/**
 * What a handler answered in the Tauri shell asks of this backend (apps/shell/LINK.md, `ask`).
 *
 * The facts that live in this process's memory rather than in the database: whether this
 * desktop is linked to an organisation's record, and so whether an item or project is a
 * replica, and whether a published section locks a write. A Rust handler asks rather than
 * re-deriving them, so the answer is always the one this backend's own handlers act on.
 *
 * And, until the developer pack's run-time surface moves (rust/CORE.md, W5), what only the pack
 * can work out: the branch an item's pull request targets, which a module's `ctx.itemByKey()`
 * reports and which asks the forge or git whether a dependency merged. Handed in by the
 * composition root, which is the one place that may name the pack.
 */
const ItemArgs = z.object({ itemId: z.string().nullable() });
const ProjectArgs = z.object({ projectId: z.string().nullable() });
const LockArgs = z.object({ channel: z.string(), payload: z.unknown() });
const TargetArgs = z.object({ itemId: z.string() });

export interface ShellAnswerOptions {
  /** The developer pack's `pullRequestTargetBranch`; absent, every target is unknown (null). */
  targetBranch?: (item: Item) => Promise<string | null>;
}

export function shellAnswers(db: Db, options: ShellAnswerOptions = {}): Record<string, (args: unknown) => unknown> {
  return {
    /** `isReplica(db, itemId)`; `itemId: null` asks about the desktop as a whole. */
    isReplica: (args) => {
      const { itemId } = ItemArgs.parse(args);
      return itemId === null ? isReplica(db) : isReplica(db, itemId as Uuid);
    },
    /** `isProjectReplica(db, projectId)`. */
    isProjectReplica: (args) => isProjectReplica(db, ProjectArgs.parse(args).projectId as Uuid | null),
    /**
     * What `handleIpcRequest` answers before anything else: the section-locked refusal, or
     * null when no published section locks this write.
     */
    sectionLock: (args) => {
      const { channel, payload } = LockArgs.parse(args);
      const lock = sectionLockFor(db, channel as IpcChannel, payload);
      return lock === null ? null : sectionLockedRefusal(lock);
    },
    /**
     * `pullRequestTargetBranch(db, item)`, as `moduleItemReader`'s `read` asks it: null for an
     * item that is gone, and for a forge that could not be asked, as that read reads a failure.
     */
    pullRequestTargetBranch: async (args) => {
      const { itemId } = TargetArgs.parse(args);
      const item = getItem(db, itemId as Uuid);
      if (item === undefined || options.targetBranch === undefined) return null;
      try {
        return await options.targetBranch(item);
      } catch {
        return null;
      }
    },
  };
}
