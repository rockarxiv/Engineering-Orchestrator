import { mkdirSync, mkdtempSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterAll, describe, it } from "vitest";
import { learningReviewEvent, learningReviewSkippedEvent, type LearningReviewOutcome } from "../memory/learningReview.js";
import { holdNoteIn, type HeldNotes } from "../supervisor/runSupervisor.js";
import { filesUnder } from "../supervisor/workspaceFiles.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The pure parts of S10b (rust/W7D.md), for apps/shell/tests/ported/reviews.rs
 * (`ported-reviews.json`): a quiet chat's review holding its notes (`holdNoteIn`, EO-788) call by
 * call, with what it asks `supersedeProblem` and what it holds after each; the `learning_review`
 * event a quiet chat's review appends with the notes it commits (`recordQuietReview`), and the one
 * a skip appends (EO-911); and the files a run on a folder or scratch workspace produced
 * (`filesUnder`, which the core's kinds now answer themselves).
 */

const scratch = mkdtempSync(join(tmpdir(), "eo-ported-reviews-"));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));

interface NoteCall {
  scope: string;
  body: string;
  replaces: string[];
}

/** One review's notes, in the order its `memory_note` calls came, with what `supersedeProblem` refuses. */
const scripts: { what: string; refuses: Record<string, string>; calls: NoteCall[] }[] = [
  {
    what: "two notes, neither replacing anything",
    refuses: {},
    calls: [
      { scope: "p-1", body: "Watch jobs keep their schedule.", replaces: [] },
      { scope: "w-1", body: "The folder is shared.", replaces: [] },
    ],
  },
  {
    what: "an entry replaced by one held note, and claimed again by the next",
    refuses: {},
    calls: [
      { scope: "p-1", body: "The new rule.", replaces: ["m-1"] },
      { scope: "p-1", body: "Another take on it.", replaces: ["m-1"] },
      { scope: "p-1", body: "A third, on something else.", replaces: ["m-2", "m-2"] },
    ],
  },
  {
    what: "a replaced entry the note rules refuse",
    refuses: { "m-person": "The memory entry \"m-person\" was written by a person, and a note never replaces a person's entry.", "m-gone": "No memory entry has the id \"m-gone\"." },
    calls: [
      { scope: "p-1", body: "Over a person's entry.", replaces: ["m-person"] },
      { scope: "p-1", body: "Over nothing at all.", replaces: ["m-1", "m-gone"] },
      { scope: "p-1", body: "Fine.", replaces: ["m-1"] },
    ],
  },
  {
    what: "a held note replaced by a later one, which takes over what it retired",
    refuses: {},
    calls: [
      { scope: "p-1", body: "First take.", replaces: ["m-2"] },
      { scope: "p-1", body: "Second take, replacing the first.", replaces: ["held-1", "m-3"] },
      { scope: "p-1", body: "Naming the first again.", replaces: ["held-1"] },
      { scope: "p-1", body: "Third take, replacing the second.", replaces: ["held-2", "held-2"] },
      { scope: "w-1", body: "Claiming what the third retires.", replaces: ["m-2"] },
      { scope: "w-1", body: "Naming an id nobody issued.", replaces: ["held-9"] },
    ],
  },
];

describe("S10b's pure parts, recorded for the Rust core", () => {
  it("are what the TypeScript answers", () => {
    const holds = scripts.map((script) => {
      const held: HeldNotes = { notes: [], issued: new Set() };
      let minted = 0;
      const steps = script.calls.map((call) => {
        const asked: string[][] = [];
        const answer = holdNoteIn(
          held,
          call,
          (external) => {
            asked.push([...external]);
            for (const id of external) if (script.refuses[id] !== undefined) return script.refuses[id]!;
            return null;
          },
          () => `held-${String((minted += 1))}`,
        );
        return { call, asked, answer, held: { notes: held.notes.map((note) => ({ ...note, replaces: [...note.replaces] })), issued: [...held.issued] } };
      });
      return { what: script.what, refuses: script.refuses, steps };
    });

    const notes = [
      { id: "held-1", scope: "p-1", text: "Watch jobs keep their schedule.", replaces: [] },
      { id: "held-2", scope: "w-1", text: "The folder is shared.", replaces: ["m-1"] },
    ];
    const outcomes: LearningReviewOutcome[] = [
      { kind: "written", entryIds: ["held-1", "held-2"], skillIds: [], forkThreadId: "fork-1" },
      { kind: "written", entryIds: ["held-1"], skillIds: ["skill-1"], forkThreadId: "fork-1", fork: { mode: "prediction" } } as LearningReviewOutcome,
      { kind: "failed", entryIds: ["held-1"], skillIds: [], reason: "The learning review ran past its 5-minute limit and was stopped.", forkThreadId: "fork-3", fork: { mode: "plain", fallbackReason: "no prediction" } } as LearningReviewOutcome,
      { kind: "nothing_to_save", forkThreadId: "fork-2" },
      { kind: "failed", entryIds: [], skillIds: [], reason: "The learning review's turn failed: it ended without saying why.", forkThreadId: null },
      { kind: "fell_back", reason: "The run has no thread to fork." },
    ];
    const events = [];
    for (const outcome of outcomes) {
      for (const review of ["full", "skills_only"] as const) {
        for (const committed of [[], notes]) {
          events.push({ outcome, review, notes: committed, event: { ...learningReviewEvent(outcome, review), ...(committed.length === 0 ? {} : { notes: [...committed] }) } });
        }
      }
    }
    const skipped = [];
    for (const review of ["full", "skills_only"] as const) {
      for (const role of ["system", "implementer", null]) skipped.push({ review, role, action: "assist", event: learningReviewSkippedEvent(review, role as never, "assist") });
    }
    holdTo("ported-reviews.json", { holds, events, skipped });
  });

  it("lists a workspace's files as the TypeScript does", async () => {
    const root = join(scratch, "workspace");
    const files: { path: string; text: string; mtime: number }[] = [
      { path: "b.txt", text: "b", mtime: 1_700_000_000 },
      { path: "A.md", text: "# A\n", mtime: 1_700_000_100 },
      { path: "a.md", text: "a", mtime: 1_700_000_200 },
      { path: "_under.txt", text: "under", mtime: 1_700_000_300 },
      { path: "10.txt", text: "ten", mtime: 1_700_000_400 },
      { path: "9.txt", text: "nine", mtime: 1_700_000_500 },
      { path: "é.txt", text: "accent", mtime: 1_700_000_600 },
      { path: "Zeta/x.csv", text: "x,y\n1,2\n", mtime: 1_700_000_700 },
      { path: "zeta/y.csv", text: "", mtime: 1_700_000_800 },
      { path: "sub dir/deeper/report.json", text: "{}", mtime: 1_700_000_900 },
      { path: "figures/q3.CSV", text: "q", mtime: 1_700_001_000 },
      { path: ".hidden", text: "h", mtime: 1_700_001_100 },
    ];
    for (const file of files) {
      const path = join(root, file.path);
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, file.text);
      utimesSync(path, file.mtime, file.mtime);
    }
    const links = [
      { path: "link-to-file.txt", target: "b.txt" },
      { path: "link-to-dir", target: "Zeta" },
      { path: "sub dir/dangling", target: "nowhere" },
    ];
    for (const link of links) symlinkSync(link.target, join(root, link.path));
    const listed = [];
    for (const since of [undefined, 1_700_000_500_000, 1_700_000_902_000, 1_700_000_902_001, 1_800_000_000_000]) {
      const found = await filesUnder(root, since === undefined ? {} : { since });
      listed.push({
        since: since ?? null,
        files: found.map((file) => ({ ...file, absolutePath: `<root>/${file.absolutePath.slice(root.length + 1)}` })),
      });
    }
    const missing = await filesUnder(join(root, "not-there"));
    holdTo("ported-reviews-files.json", { files, links, listed, missing });
  });
});
