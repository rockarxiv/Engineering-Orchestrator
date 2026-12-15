import type { MemoryEntryView } from "@eo/core";
import { it } from "vitest";
import {
  closestEntries,
  duplicateSimilarity,
  exactDuplicateOperations,
  exactDuplicates,
  likelyDuplicatesOf,
  nearDuplicateGroups,
  normalisedBody,
} from "../memory/duplicates.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W7d, S10a (rust/W7D.md): `memory/duplicates.ts`, recorded call by call for the Rust core's
 * `core/memory/duplicates.rs` into `ported-memory-duplicates.json` and replayed by
 * `apps/shell/tests/ported/memory_duplicates.rs`. Pure: each call's arguments and what it
 * returned. A `Map` crosses as `{ "$map": [[key, value], …] }`; similarities as numbers.
 */

const entry = (id: string, body: string, extra: Partial<MemoryEntryView> = {}): MemoryEntryView => ({
  id,
  scope: { kind: "project", id: "p" },
  body,
  source: { type: "run", runId: "r", itemId: "i" },
  createdAt: 100 + Number(id.replace(/\D/g, "") || 0),
  updatedAt: 0,
  retiredAt: null,
  retiredReason: null,
  consolidationId: null,
  contradictsRepositoryFile: false,
  ...extra,
});
const person = { source: { type: "person" as const, personId: null } };

const BODIES = [
  "Run `pnpm install` first, in a fresh worktree.",
  "run PNPM INSTALL first in a fresh worktree…",
  "Run pnpm install first; in a fresh worktree:",
  "Straße names fold: STRASSE.",
  "ﬁle names are NFKC-folded: file.",
  "   spaced\tout\n\nbody  ",
  "`",
  "...",
  "",
  "Exports are streamed, never buffered.",
  "Exports are streamed and never buffered in memory.",
  "Builds use make.",
  "Builds use make, not ninja.",
  "Ünïcödé — and emoji 🚀🚀 too.",
];

const ENTRIES = [
  entry("m1", BODIES[0]!),
  entry("m2", BODIES[1]!),
  entry("m3", BODIES[2]!, { createdAt: 102 }),
  entry("m4", BODIES[0]!, person),
  entry("m5", BODIES[9]!),
  entry("m6", BODIES[10]!),
  entry("m7", BODIES[11]!),
  entry("m8", BODIES[12]!),
  entry("m9", BODIES[9]!, { contradictsRepositoryFile: true }),
  entry("m10", BODIES[9]!, { contradictsRepositoryFile: true, createdAt: 109 }),
  entry("m11", BODIES[13]!),
];

const NEIGHBOURS: [string, string[]][] = [
  ["m1", ["m2", "m3", "m4", "m99", "m1"]],
  ["m2", ["m1", "m3"]],
  ["m5", ["m6", "m9"]],
  ["m6", ["m5"]],
  ["m7", ["m8"]],
  ["m11", ["m7"]],
];

type Call = { fn: string; args: unknown[] };

const CALLS: Call[] = [
  ...BODIES.map((body) => ({ fn: "normalisedBody", args: [body] })),
  { fn: "exactDuplicates", args: [ENTRIES] },
  { fn: "exactDuplicates", args: [[]] },
  { fn: "exactDuplicateOperations", args: [exactDuplicates(ENTRIES)] },
  ...BODIES.flatMap((a) => BODIES.slice(0, 5).map((b) => ({ fn: "duplicateSimilarity", args: [a, b] }))),
  ...BODIES.map((body) => ({ fn: "closestEntries", args: [body, ENTRIES] })),
  { fn: "nearDuplicateGroups", args: [ENTRIES, { $map: NEIGHBOURS }, { maxEntries: 30, maxChars: 15_000 }] },
  { fn: "nearDuplicateGroups", args: [ENTRIES, { $map: NEIGHBOURS }, { maxEntries: 2, maxChars: 15_000 }] },
  { fn: "nearDuplicateGroups", args: [ENTRIES, { $map: NEIGHBOURS }, { maxEntries: 30, maxChars: 90 }] },
  { fn: "nearDuplicateGroups", args: [ENTRIES, null, { maxEntries: 30, maxChars: 15_000 }] },
  { fn: "likelyDuplicatesOf", args: [nearDuplicateGroups(ENTRIES, new Map(NEIGHBOURS))] },
];

function call({ fn, args }: Call): unknown {
  switch (fn) {
    case "normalisedBody":
      return normalisedBody(args[0] as string);
    case "exactDuplicates":
      return exactDuplicates(args[0] as MemoryEntryView[]);
    case "exactDuplicateOperations":
      return exactDuplicateOperations(args[0] as ReturnType<typeof exactDuplicates>);
    case "duplicateSimilarity":
      return duplicateSimilarity(args[0] as string, args[1] as string);
    case "closestEntries":
      return closestEntries(args[0] as string, args[1] as MemoryEntryView[]);
    case "nearDuplicateGroups": {
      const marked = args[1] as { $map: [string, string[]][] } | null;
      return nearDuplicateGroups(args[0] as MemoryEntryView[], marked === null ? null : new Map(marked.$map), args[2] as { maxEntries: number; maxChars: number });
    }
    case "likelyDuplicatesOf":
      return { $map: [...likelyDuplicatesOf(args[0] as MemoryEntryView[][]).entries()] };
    default:
      throw new Error(`no function ${fn}`);
  }
}

it("records what memory's duplicate finders do, as apps/shell's core/memory/duplicates.rs must", () => {
  holdTo("ported-memory-duplicates.json", { calls: CALLS.map((recorded) => ({ ...recorded, returned: call(recorded) })) });
});
