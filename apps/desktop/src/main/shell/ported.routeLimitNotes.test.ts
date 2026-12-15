import type { Item } from "@eo/core";
import { describe, it } from "vitest";
import type { Db } from "../db/client.js";
import type { RouteLimitNote, RouteOverrun } from "../supervisor/routeLimits.js";
import { holdTo } from "../testing/portedRecorder.js";
import { routeLimitNoteAnswers, routeLimitNoteLines } from "./coreRouteLimitNotes.js";

/**
 * A route limit's hold as the packs add to it, split as rust/W8.md R3 splits it, for
 * apps/shell/tests/ported/route_limit_notes.rs (`ported-route-limit-notes.json`): what Node's half
 * answers the link's `call pack.routeLimit.notes` with for installed packs whose paragraphs say
 * something, nothing, blank lines or throw, and the lines and warnings the core's half makes of
 * that answer.
 */

const ITEM = { id: "item-1", key: "EO-1", title: "A held item" } as unknown as Item;
const OVERRUN = { hold: { fromStepName: "Review", label: "Changes requested", count: 4, limit: 3, since: null } } as unknown as RouteOverrun;
const DB = {} as Db;

const NOTES: Record<string, RouteLimitNote> = {
  says: (_db, item) => `The reviewer keeps sending ${item.key} back.`,
  multiline: () => "First line.\n\nSecond paragraph.",
  padded: () => "  padded but said  ",
  nothing: () => null,
  undefined: () => undefined as unknown as null,
  empty: () => "",
  blank: () => " \t\n ",
  nbsp: () => "  ",
  throws: () => {
    throw new Error("the pack's read failed");
  },
  throwsText: () => {
    throw "a bare string";
  },
  throwsObject: () => {
    throw { code: 7 };
  },
};

const SETS: string[][] = [
  [],
  ["says"],
  ["nothing"],
  ["says", "multiline", "padded"],
  ["empty", "blank", "nbsp", "undefined"],
  ["throws"],
  ["says", "throws", "multiline", "throwsText", "throwsObject", "blank"],
  ["throws", "throws"],
];

/** Answers the core may be handed that no pack in Node gives, read the same way. */
const RAW: unknown[] = [null, "not a list", { failed: 12 }, [3, true, { other: 1 }, { failed: null }, ["x"], "kept"]];

describe("routeLimit.notes, recorded for the core's half (rust/W8.md R3)", () => {
  it("records each pack's paragraph as said and the lines and warnings the core makes of them", () => {
    const cases: unknown[] = [];
    for (const set of SETS) {
      const answers = routeLimitNoteAnswers(
        set.map((name) => NOTES[name] as RouteLimitNote),
        DB,
        ITEM,
        OVERRUN,
      );
      cases.push({ packs: set, answers, ...routeLimitNoteLines(answers) });
    }
    for (const answers of RAW) cases.push({ packs: null, answers, ...routeLimitNoteLines(Array.isArray(answers) ? answers : []) });
    holdTo("ported-route-limit-notes.json", cases);
  });
});
