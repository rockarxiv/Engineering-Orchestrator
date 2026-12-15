import type { Item } from "@eo/core";
import type { Db } from "../db/client.js";
import type { RouteLimitNote, RouteOverrun } from "../supervisor/routeLimits.js";

/**
 * A route limit's hold, as the packs add to it (EO-921), split as rust/W8.md R3 splits it.
 *
 * Node's half, while the packs' notes are Node's (`routeLimitNotes.ts`, P5): each installed pack's
 * paragraph asked one at a time, as it said it — a string, nothing, or the message it threw with —
 * for the link's `call pack.routeLimit.notes` (`coreLoop.ts`). The core's half, which lines go
 * into the hold's comment and what is warned of, is `routeLimitNoteLines`, the core's
 * `route_limit_note_lines` (`supervisor/route_limits.rs`), held to it by
 * `ported.routeLimitNotes.test.ts`.
 */
export type RouteLimitNoteAnswer = string | null | { failed: string };

export function routeLimitNoteAnswers(notes: readonly RouteLimitNote[], db: Db, item: Item, overrun: RouteOverrun): RouteLimitNoteAnswer[] {
  return notes.map((note) => {
    try {
      return note(db, item, overrun) ?? null;
    } catch (error) {
      return { failed: error instanceof Error ? error.message : String(error) };
    }
  });
}

/**
 * The core's half: the lines a hold's comment carries, each pack's paragraph that says something,
 * and a warning for each that failed — a pack's paragraph is extra, so the core's comment holds
 * without it. What `coreLoop.ts` answered `routeLimit.notes` with until R3.
 */
export function routeLimitNoteLines(answers: readonly unknown[]): { lines: string[]; warnings: string[] } {
  const lines: string[] = [];
  const warnings: string[] = [];
  for (const answer of answers) {
    if (typeof answer === "string") {
      if (answer.trim() !== "") lines.push(answer);
    } else if (typeof answer === "object" && answer !== null && "failed" in answer) {
      warnings.push(`[eo] a pack's note on a route limit failed: ${String((answer as { failed: unknown }).failed)}`);
    }
  }
  return { lines, warnings };
}
