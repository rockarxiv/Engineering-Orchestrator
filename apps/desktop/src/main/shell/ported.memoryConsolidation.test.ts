import type { MemoryEntryView, MemoryScope } from "@eo/core";
import { z } from "zod";
import { it } from "vitest";
import {
  checkRewriteReasons,
  consolidationAnswerSchema,
  consolidationInput,
  containerDoneAnswerSchema,
  containerDoneInput,
  containerDoneOperations,
  crossBatchMergeInput,
  droppedRewritesNote,
  MEMORY_CONSOLIDATE_SYSTEM,
  MEMORY_CONTAINER_DONE_SYSTEM,
  MEMORY_CROSS_BATCH_MERGE_SYSTEM,
  MEMORY_PROPOSE_SKILLS_SYSTEM,
  namesNewerEntry,
  quotesRepositoryFile,
  replacesRelativeDate,
  rewriteReasonProblem,
  skillProposalsAnswerSchema,
  skillProposalsInput,
} from "../memory/consolidation.js";
import {
  firstLine,
  MEMORY_MERGE_CANDIDATES_SYSTEM,
  mergeCandidatesInput,
  mergeCandidatesSchema,
  pickCandidateGroups,
  planBatches,
  planNewEntryBatches,
} from "../memory/consolidationBatches.js";
import { holdTo } from "../testing/portedRecorder.js";
import { json } from "../testing/unportedRecorder.js";

/**
 * W7d, S10c (rust/W7D.md): the memory consolidator's pure half — `consolidation.ts`'s prompts,
 * rewrite checks and answer schemas, and `consolidationBatches.ts` — recorded call by call for
 * the Rust core (`core/memory/consolidation_prompts.rs`, `core/memory/consolidation_answers.rs`,
 * and `desktop-memory-rs`'s batching) into `ported-memory-consolidation.json`, replayed by
 * `apps/shell/tests/ported/memory_consolidation.rs`.
 *
 * Each call is its arguments and what it returned (a `Map` and a `Set` as `{ "$map" }` and
 * `{ "$set" }`). An answer schema is recorded as the JSON Schema a backend is handed and, for each
 * answer, what zod 4's `safeParse` kept or every issue it found (`path`, `message`).
 */

const P = "01900000-0000-7000-8000-000000000091";
const DAY = 86_400_000;
const T0 = Date.UTC(2026, 4, 10, 8, 0, 0);

const entry = (id: string, body: string, extra: Partial<MemoryEntryView> = {}): MemoryEntryView => ({
  id,
  scope: { kind: "project", id: P },
  body,
  source: { type: "run", runId: "r1", itemId: "i1" },
  createdAt: T0 + Number(id.replace(/\D/g, "") || 0) * DAY,
  updatedAt: T0,
  retiredAt: null,
  retiredReason: null,
  consolidationId: null,
  contradictsRepositoryFile: false,
  ...extra,
});

const ENTRIES = [
  entry("e1", "Run `pnpm install` before the tests.\nThen run `pnpm test`."),
  entry("e2", "Yesterday the build broke on CI; fixed by pinning node 22.", { source: { type: "run", runId: "r2", itemId: null } }),
  entry("e3", "The API counts rate limits per key in UTC minutes.", { contradictsRepositoryFile: true }),
  entry("e4", "Deploys go out on Tuesdays.", { source: { type: "person", personId: null } }),
  entry("e5", "   Straße — naïve café 🚀 notes   ", { source: { type: "run", runId: "r3", itemId: "i9" } }),
  entry("e6", "x".repeat(260)),
  entry("e7", "Corrects e3: limits are counted per account, not per key."),
];

const FILES = [
  { name: "CLAUDE.md", text: "# Rules\n\n- Run `pnpm install` first.\n> Never push to main.\r\n  indented line  \n", truncated: false },
  { name: "AGENTS.md", workspace: "shop", text: "Use node 22.", truncated: true },
];

const scope: MemoryScope = { kind: "project", id: P };
const fresh = new Set(["e2", "e7"]);
const likely = new Map<string, string[]>([
  ["e1", ["e7", "missing"]],
  ["e7", ["e1"]],
  ["e9", ["e1"]],
]);

type Call = { fn: string; args: unknown[] };

const RELATIVE = [
  ["Yesterday the build broke.", "2026-05-11 the build broke."],
  ["Yesterday the build broke.", "2026-02-30 the build broke."],
  ["Yesterday the build broke.", "Yesterday the build broke."],
  ["Fixed yesterday, and again 3 days ago.", "Fixed 2026-05-11, and again 3 days ago."],
  ["Fixed yesterday, and again 3 days ago.", "Fixed 2026-05-11, and again 2026-05-09."],
  ["Fixed yesterday, and again 3 days ago.", "Fixed 2026-05-11, and again 2026-05-09!"],
  ["It moved last  week.", "It moved 2026-05-03."],
  ["It moved LAST WEEK.", "It moved 2026-05-03."],
  ["Due in 2 days.", "Due 2026-05-12."],
  ["Due in 2 days.", "Due in 2026-05-12."],
  ["...yesterday...", "...2026-05-11..."],
  ["1,000 days ago", "1,2026-05-11"],
  ["1.5 days ago it ran", "1.2026-05-11 it ran"],
  ["5 days ago it ran", "2026-05-05 it ran"],
  ["todays news", "2026-05-12s news"],
  ["no dates here", "no dates here"],
  ["See (today) and naïve tomorrow.", "See (2026-05-12) and naïve 2026-05-13."],
  ["Released this month, next month too.", "Released 2026-05-01, next month too."],
  ["2 weeks ago\nand today", "2026-04-28\nand 2026-05-12"],
  ["a.b*c? yesterday", "a.b*c? 2026-05-11"],
  ["2026 yesterday", "2026 2026-05-11"],
  ["yesterday", "2025-02-29"],
  ["yesterday", "2024-02-29"],
  ["yesterday", "0000-01-01"],
];

const QUOTES: [string, { name: string; text: string }[]][] = [
  ["CLAUDE.md says: - Run `pnpm install` first.", FILES],
  ["CLAUDE.md says: > Never push to main.", FILES],
  ["CLAUDE.md says: indented line", FILES],
  ["CLAUDE.md says nothing quoted.", FILES],
  ["AGENTS.md: Use node 22.", FILES],
  ["- Run `pnpm install` first.", FILES],
  ["CLAUDE.md: # Rules", FILES],
  ["CLAUDE.md", [{ name: "CLAUDE.md", text: "\n\n   \n" }]],
  ["anything", []],
];

const GIVEN = ENTRIES.map((given) => ({ id: given.id, body: given.body, createdAt: given.createdAt, contradictsRepositoryFile: given.contradictsRepositoryFile }));

const REWRITES = [
  { id: "e2", body: "2026-05-11 the build broke on CI; fixed by pinning node 22.", reason: "relative_date", contradictsRepositoryFile: false },
  { id: "e2", body: "Yesterday the build broke on CI; fixed by pinning node 22.", reason: "relative_date", contradictsRepositoryFile: false },
  { id: "e3", body: "The API counts rate limits per key in UTC minutes.", reason: "relative_date", contradictsRepositoryFile: false },
  { id: "e1", body: "Per CLAUDE.md: - Run `pnpm install` first.", reason: "repository_file", contradictsRepositoryFile: false },
  { id: "e1", body: "Run it first.", reason: "repository_file", contradictsRepositoryFile: false },
  { id: "e3", body: "Corrected by e7.", reason: "newer_entry", contradictsRepositoryFile: false },
  { id: "e3", body: "Corrected by e70.", reason: "newer_entry", contradictsRepositoryFile: false },
  { id: "e7", body: "Corrected by e3.", reason: "newer_entry", contradictsRepositoryFile: false },
  { id: "e3", body: "Corrected by (e7).", reason: "newer_entry", contradictsRepositoryFile: false },
  { id: "e3", body: "Corrected by e7-b.", reason: "newer_entry", contradictsRepositoryFile: false },
  { id: "missing", body: "x", reason: "newer_entry", contradictsRepositoryFile: false },
] as const;

const ANSWER = {
  retire: [{ id: "e6", reason: "stale" }],
  merge: [{ from: ["e1", "e5"], body: "Merged.", contradictsRepositoryFile: false }],
  rewrite: [...REWRITES.slice(0, 2), REWRITES[5]],
};

const SCHEMA_ANSWERS = {
  consolidation: [
    ANSWER,
    { retire: [], merge: [], rewrite: [] },
    { retire: [{ id: "e1", reason: "  dup  " }], merge: [], rewrite: [], skills: [], extra: true },
    { retire: [{ id: "e1", reason: "  " }], merge: [{ from: ["e2"], body: "x".repeat(1001), contradictsRepositoryFile: false }], rewrite: [] },
    { retire: [{ id: "nope", reason: "r" }, { id: "e1", reason: "r" }], merge: [{ from: ["e1", "e2"], body: "b", contradictsRepositoryFile: false }], rewrite: [{ id: "e2", body: "b", reason: "relative_date", contradictsRepositoryFile: false }] },
    { retire: [], merge: [], rewrite: [{ id: "e2", body: "b", contradictsRepositoryFile: false }] },
    { retire: [], merge: [], rewrite: [{ id: "e2", body: "b", reason: "shorter", contradictsRepositoryFile: "no" }] },
    { retire: [{ id: 3, reason: "r" }], merge: "none", rewrite: [] },
    { retire: [] },
    null,
    [],
    "text",
    { retire: [{ id: "e1", reason: "x".repeat(301) }], merge: [{ from: [], body: "", contradictsRepositoryFile: true }], rewrite: [{ id: "e1", body: "  ok  ", reason: "newer_entry", contradictsRepositoryFile: true }] },
  ],
  containerDone: [
    { keep: [{ from: ["e1"], body: "  Kept.  " }, { from: ["e2", "e3"], body: "Two." }] },
    { keep: [] },
    { keep: [{ from: [], body: "x" }] },
    { keep: [{ from: ["e1", "e1"], body: "x" }, { from: ["zz"], body: "y" }] },
    { keep: [{ from: ["e1"], body: "" }, { from: ["e2"], body: "x".repeat(1001) }] },
    { keep: [{ from: ["e1"] }] },
    { keep: "all" },
    {},
  ],
  mergeCandidates: [
    { groups: [{ ids: ["e1", "e2"] }, { ids: ["e3", "e5", "e6"] }] },
    { groups: [] },
    { groups: [{ ids: ["e1"] }] },
    { groups: [{ ids: ["e1", "e2"] }, { ids: ["e2", "zz"] }] },
    { groups: [{ ids: [1, "e2"] }] },
    { groups: [{ ids: "e1" }], extra: 1 },
    { nope: true },
  ],
};

const BODY = "## Trigger\nWhen tests fail.\n\n## Steps\n1. Run it.\n\n## Verification\nIt passes.";
const proposal = (extra: Record<string, unknown> = {}): Record<string, unknown> => ({
  kind: "new",
  slug: "run-tests",
  name: "Run the tests",
  description: "When the tests need running.",
  scope: { kind: "project", id: P },
  evidence: { entryIds: ["e1"], itemIds: ["i1"] },
  body: BODY,
  ...extra,
});

const SKILL_ANSWERS = [
  { skills: [] },
  { skills: [proposal()] },
  { skills: [proposal({ name: "  Run  ", description: "  When.  ", body: `  ${BODY}  ` })] },
  { skills: [proposal(), proposal({ kind: "improvement", target: "old-skill", slug: "run-tests" })] },
  { skills: [proposal({ kind: "improvement", target: "run-tests" })] },
  { skills: [proposal({ evidence: { entryIds: ["e1", "zz"], itemIds: ["i1", "i9", "i7"] }, scope: { kind: "workspace", id: "w" } })] },
  { skills: [proposal({ evidence: { entryIds: ["e2", "e5"], itemIds: ["i9"] } })] },
  { skills: [proposal({ slug: "Run Tests", name: "", description: "two\nlines", body: "## Steps\nonly" })] },
  { skills: [proposal({ slug: "x".repeat(65), name: "n".repeat(81), description: "d".repeat(301), body: `${BODY}${"b".repeat(12_000)}` })] },
  { skills: [proposal({ kind: "other" })] },
  { skills: [{ slug: "x" }] },
  { skills: [proposal({ evidence: { entryIds: [], itemIds: "i1" } })] },
  { skills: [proposal({ scope: { kind: "folder", id: "" } })] },
  { skills: [proposal({ kind: "improvement" })] },
  { skills: [proposal({ kind: "improvement", target: "" })] },
  { skills: [proposal(), proposal({ slug: "b" }), proposal({ slug: "c" }), proposal({ slug: "d" })] },
  { skills: [proposal({ body: "### Trigger:\nx\n# steps\ny\n###### VERIFICATION :  \nz" })] },
  { skills: [proposal({ body: "##Trigger\n## Steps\n## Verification" })] },
  { skills: "none" },
  "skills",
];

const FACTS = { scope, sourceItems: new Map(ENTRIES.map((given) => [given.id, given.source.type === "run" ? given.source.itemId : null])) };

function parsed(schema: z.ZodType<unknown>, answer: unknown): unknown {
  const result = schema.safeParse(answer);
  return result.success ? { ok: true, value: result.data } : { ok: false, issues: result.error.issues.map((issue) => ({ path: issue.path.map(String), message: issue.message })) };
}

const BATCHABLE = Array.from({ length: 40 }, (_, at) => ({ id: `b${String(at).padStart(2, "0")}`, body: "y".repeat(100 + ((at * 37) % 700)), createdAt: T0 + ((at * 7) % 13) * 1000 }));
const NEAR = { $map: BATCHABLE.map((one, at) => [one.id, [BATCHABLE[(at + 5) % 40]!.id, BATCHABLE[(at * 3) % 40]!.id, "zz"]]) };

const CALLS: Call[] = [
  { fn: "consolidationInput", args: [{ scopeLabel: 'the project "Shop"', entries: ENTRIES, repositoryFiles: FILES, now: T0 + 3 * DAY }] },
  { fn: "consolidationInput", args: [{ scopeLabel: 'the project "Shop"', entries: ENTRIES.slice(0, 3), repositoryFiles: [], likelyDuplicates: likely, now: T0 }] },
  { fn: "consolidationInput", args: [{ scopeLabel: "x", entries: ENTRIES, batch: { index: 2, count: 3, scopeEntries: 70, scopeChars: 12_345 }, repositoryFiles: FILES.slice(1), likelyDuplicates: likely, now: T0 }] },
  { fn: "consolidationInput", args: [{ scopeLabel: "x", entries: ENTRIES, batch: { index: 1, count: 1, scopeEntries: 9, scopeChars: 900, fresh }, repositoryFiles: [], now: T0 }] },
  { fn: "consolidationInput", args: [{ scopeLabel: "x", entries: ENTRIES, batch: { index: 1, count: 2, scopeEntries: 9, scopeChars: 900, fresh }, repositoryFiles: [], likelyDuplicates: new Map(), now: T0 }] },
  { fn: "consolidationInput", args: [{ scopeLabel: "x", entries: [], repositoryFiles: [], now: T0 }] },
  {
    fn: "skillProposalsInput",
    args: [
      {
        scopeLabel: "x",
        scope,
        entries: ENTRIES,
        skills: [
          { id: "s1", slug: "deploy", description: "When deploying.", scopeLabel: "global", body: "## Steps\nGo." },
          { id: "s2", slug: "long", description: "Long.", scopeLabel: "this project", body: "z".repeat(6_100) },
        ],
        discarded: [{ slug: "old", description: "Old one." }],
        now: T0,
      },
    ],
  },
  { fn: "skillProposalsInput", args: [{ scopeLabel: "y", scope: { kind: "workspace", id: "w" }, entries: [], skills: [], discarded: [], now: T0 }] },
  {
    fn: "skillProposalsInput",
    args: [{ scopeLabel: "y", scope, entries: ENTRIES.slice(0, 1), skills: Array.from({ length: 32 }, (_, at) => ({ id: `s${at}`, slug: `s-${at}`, description: "d", scopeLabel: "global", body: "b" })), discarded: [], now: T0 }],
  },
  { fn: "crossBatchMergeInput", args: [{ scopeLabel: "x", groups: [ENTRIES.slice(0, 2), ENTRIES.slice(4, 7)], now: T0 }] },
  { fn: "crossBatchMergeInput", args: [{ scopeLabel: "x", groups: [], now: T0 }] },
  { fn: "containerDoneInput", args: [{ containerLabel: 'the container SHOP-9 "Launch"', projectLabel: 'the project "Shop"', entries: ENTRIES, now: T0 }] },
  { fn: "containerDoneInput", args: [{ containerLabel: "c", projectLabel: "p", entries: ENTRIES.slice(1, 3), batch: { index: 1, count: 2, scopeEntries: 50 }, now: T0 }] },
  { fn: "mergeCandidatesInput", args: [{ scopeLabel: "x", entries: ENTRIES }] },
  ...ENTRIES.map((given) => ({ fn: "firstLine", args: [given.body] })),
  { fn: "firstLine", args: ["\n\n  first  \r\nsecond"] },
  { fn: "firstLine", args: [`${"é".repeat(250)}`] },
  ...RELATIVE.map(([original, rewrite]) => ({ fn: "replacesRelativeDate", args: [original, rewrite] })),
  ...QUOTES.map(([rewrite, files]) => ({ fn: "quotesRepositoryFile", args: [rewrite, files] })),
  { fn: "namesNewerEntry", args: [GIVEN[2], "See e7.", GIVEN] },
  { fn: "namesNewerEntry", args: [GIVEN[2], "See e1.", GIVEN] },
  { fn: "namesNewerEntry", args: [GIVEN[2], "See e3.", GIVEN] },
  { fn: "namesNewerEntry", args: [GIVEN[2], "See e7_x.", GIVEN] },
  ...REWRITES.map((rewrite) => ({ fn: "rewriteReasonProblem", args: [rewrite, { given: GIVEN, repositoryFiles: FILES }] })),
  { fn: "checkRewriteReasons", args: [ANSWER, { given: GIVEN, repositoryFiles: FILES }] },
  { fn: "checkRewriteReasons", args: [{ retire: [], merge: [], rewrite: [...REWRITES] }, { given: GIVEN, repositoryFiles: [] }] },
  { fn: "droppedRewritesNote", args: [[]] },
  { fn: "droppedRewritesNote", args: [[{ id: "e1", reason: "newer_entry", problem: "does not name a newer entry it was given" }]] },
  {
    fn: "droppedRewritesNote",
    args: [
      [
        { id: "e1", reason: "relative_date", problem: "p" },
        { id: "e2", reason: "repository_file", problem: "q" },
      ],
    ],
  },
  { fn: "containerDoneOperations", args: [ENTRIES, { keep: [{ from: ["e1"], body: "One." }, { from: ["e2", "e3"], body: "Two." }] }] },
  { fn: "containerDoneOperations", args: [ENTRIES.slice(0, 2), { keep: [] }] },
  { fn: "planBatches", args: [ENTRIES, null, { maxEntries: 30, maxChars: 15_000 }, []] },
  { fn: "planBatches", args: [BATCHABLE, null, { maxEntries: 30, maxChars: 15_000 }, []] },
  { fn: "planBatches", args: [BATCHABLE, NEAR, { maxEntries: 7, maxChars: 3_000 }, []] },
  { fn: "planBatches", args: [BATCHABLE, NEAR, { maxEntries: 7, maxChars: 3_000 }, [BATCHABLE.slice(2, 5), BATCHABLE.slice(30, 39), [{ id: "zz" }]]] },
  { fn: "planNewEntryBatches", args: [BATCHABLE.slice(0, 6), BATCHABLE, NEAR, { maxEntries: 5, maxChars: 2_000 }] },
  { fn: "planNewEntryBatches", args: [BATCHABLE.slice(10, 20), BATCHABLE, null, { maxEntries: 30, maxChars: 15_000 }] },
  { fn: "planNewEntryBatches", args: [[], BATCHABLE, NEAR, { maxEntries: 30, maxChars: 15_000 }] },
  { fn: "pickCandidateGroups", args: [[{ ids: ["b01", "b02"] }, { ids: ["b03", "zz"] }, { ids: ["b04", "b05", "b06", "b07"] }, { ids: ["b08", "b09"] }], BATCHABLE, { maxEntries: 5, maxChars: 15_000 }] },
  { fn: "pickCandidateGroups", args: [[{ ids: ["b01", "b02"] }], BATCHABLE, { maxEntries: 30, maxChars: 100 }] },
];

function call({ fn, args }: Call): unknown {
  const a = (index: number): never => args[index] as never;
  const neighbours = (value: unknown) => (value === null ? null : new Map((value as { $map: [string, string[]][] }).$map));
  switch (fn) {
    case "consolidationInput":
      return consolidationInput(a(0));
    case "skillProposalsInput":
      return skillProposalsInput(a(0));
    case "crossBatchMergeInput":
      return crossBatchMergeInput(a(0));
    case "containerDoneInput":
      return containerDoneInput(a(0));
    case "mergeCandidatesInput":
      return mergeCandidatesInput(a(0));
    case "firstLine":
      return firstLine(a(0));
    case "replacesRelativeDate":
      return replacesRelativeDate(a(0), a(1));
    case "quotesRepositoryFile":
      return quotesRepositoryFile(a(0), a(1));
    case "namesNewerEntry":
      return namesNewerEntry(a(0), a(1), a(2));
    case "rewriteReasonProblem":
      return rewriteReasonProblem(a(0), a(1));
    case "checkRewriteReasons":
      return checkRewriteReasons(a(0), a(1));
    case "droppedRewritesNote":
      return droppedRewritesNote(a(0));
    case "containerDoneOperations":
      return containerDoneOperations(a(0), a(1));
    case "planBatches":
      return planBatches(a(0), neighbours(a(1)), a(2), a(3));
    case "planNewEntryBatches":
      return planNewEntryBatches(a(0), a(1), neighbours(a(2)), a(3));
    case "pickCandidateGroups":
      return pickCandidateGroups(a(0), a(1), a(2));
    default:
      throw new Error(`no function ${fn}`);
  }
}

/** The calls with what each returned; a `Set` or `Map` argument as its marker. */
function recordCalls(): unknown[] {
  return CALLS.map((recorded) => ({ fn: recorded.fn, args: json(recorded.args), returned: json(call(recorded)) }));
}

it("records what the consolidator's prompts, checks, batches and answer schemas do, as apps/shell's core/memory must", () => {
  const sent = ENTRIES.map((given) => ({ id: given.id, body: given.body }));
  holdTo("ported-memory-consolidation.json", {
    systems: {
      consolidate: MEMORY_CONSOLIDATE_SYSTEM,
      proposeSkills: MEMORY_PROPOSE_SKILLS_SYSTEM,
      crossBatchMerge: MEMORY_CROSS_BATCH_MERGE_SYSTEM,
      containerDone: MEMORY_CONTAINER_DONE_SYSTEM,
      mergeCandidates: MEMORY_MERGE_CANDIDATES_SYSTEM,
    },
    calls: recordCalls(),
    schemas: {
      sent,
      facts: json(FACTS),
      consolidation: {
        json: z.toJSONSchema(consolidationAnswerSchema(sent), { io: "output" }),
        answers: SCHEMA_ANSWERS.consolidation.map((answer) => ({ answer, parsed: parsed(consolidationAnswerSchema(sent), answer) })),
      },
      containerDone: {
        json: z.toJSONSchema(containerDoneAnswerSchema(sent), { io: "output" }),
        answers: SCHEMA_ANSWERS.containerDone.map((answer) => ({ answer, parsed: parsed(containerDoneAnswerSchema(sent), answer) })),
      },
      mergeCandidates: {
        json: z.toJSONSchema(mergeCandidatesSchema(sent), { io: "output" }),
        answers: SCHEMA_ANSWERS.mergeCandidates.map((answer) => ({ answer, parsed: parsed(mergeCandidatesSchema(sent), answer) })),
      },
      skillProposals: {
        json: z.toJSONSchema(skillProposalsAnswerSchema(sent, FACTS), { io: "output" }),
        answers: SKILL_ANSWERS.map((answer) => ({ answer, parsed: parsed(skillProposalsAnswerSchema(sent, FACTS), answer) })),
      },
    },
  });
});
