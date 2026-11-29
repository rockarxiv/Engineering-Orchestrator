import {
  DEFAULT_SKILL_MAX_BODY_CHARS,
  eoToolName,
  LEARNING_REVIEW_EVENT,
  MAX_MEMORY_NOTE_CHARS,
  MEMORY_NOTE_DEFINITION,
  MEMORY_NOTE_REPLACES,
  MEMORY_NOTE_TOOL_NAME,
  MEMORY_READ_TOOL_NAME,
  SKILL_CREATE_TOOL_NAME,
  SKILL_FILE_REMOVE_TOOL_NAME,
  SKILL_FILE_WRITE_TOOL_NAME,
  SKILL_PATCH_TOOL_NAME,
  SKILL_VIEW_TOOL_NAME,
  type ForkCopy,
  type Item,
  type LearningReviewEvent,
  type LearningReviewKind,
  type Run,
} from "@eo/core";
import { extractionSkip, type ExtractionSkip, type RunProduce } from "./extraction.js";
import type { MemoryScopeInfo } from "./selection.js";
import { scopeLines } from "./writing.js";

/**
 * The learning review (EO-717, after Nous Research's Hermes Agent).
 *
 * When a run ends, EO forks the run's own thread and sends this one turn
 * on the fork. The fork has everything the run saw — every file it read,
 * every command, every correction — so it can judge what is worth
 * keeping far better than `memory_extract`, a side call that reads a
 * summary. The fork is a copy: the item's thread is not written to, and
 * the next dispatch resumes the original without this turn.
 *
 * The full review is served `memory_read`, `memory_note` and the skill
 * tools (EO-718, `reviewSkills.ts`) and no other write
 * (`AgentWriteBridgeAddress.writes`). Either review is sent the run's own
 * tools and answer schema, so the backend reads the thread from its
 * prompt cache, and every other call is refused as it is made (EO-732,
 * `refuseCallsExcept`) — which is why it may be asked to answer in the
 * run's format, and is told to give the run's answer again. Where the
 * thread cannot be forked,
 * `memory_extract` runs instead, as it did before this, and no skill is
 * written for that run.
 *
 * A run that called `memory_note` itself gets the skill half alone
 * (EO-731): it already wrote its notes, so the fork is served
 * `memory_read` and the skill tools and not `memory_note`, and is asked
 * about skills only. Where its thread cannot be forked nothing runs in
 * its place, since `memory_extract` writes memory alone.
 */

/**
 * Why no review was asked for: the runs `memory_extract` skips, less the
 * one it skips for a short answer and the one that wrote its own notes,
 * which still gets the skill half (EO-731).
 */
export type LearningReviewSkip = Exclude<ExtractionSkip, "little_prose" | "noted_itself"> | "action_off";

/**
 * Which review a run gets, or why it gets none. Pure. The runs
 * extraction skips — not ended on its own terms (cancelled),
 * interrupted, a preview, or no scope — get none; a run whose answer is
 * short is not skipped, since it may still have read and run plenty,
 * which is what the fork sees. A run that called `memory_note` itself
 * gets the skill half alone (EO-731): the skip that extraction made for
 * it is about memory, so only memory is skipped.
 *
 * And a run of an action whose learning review is off (EO-911) gets
 * none, for `action_off` — `reviewed` is `actionLearningReviewed`'s
 * answer for the run's role and action. Asked after the others, so a run
 * they skip is skipped for the reason it always was; and, unlike them,
 * answered with the review it would have had, which its `skipped` event
 * records (`learningReviewSkippedEvent`).
 */
export function learningReviewFor(
  run: Run,
  item: Pick<Item, "previewAt">,
  produce: RunProduce,
  scopes: readonly MemoryScopeInfo[],
  reviewed: boolean,
): { review: LearningReviewKind } | { skip: Exclude<LearningReviewSkip, "action_off"> } | { skip: "action_off"; review: LearningReviewKind } {
  const skip = extractionSkip(run, item, { ...produce, calledMemoryNote: false }, scopes);
  if (skip !== null && skip !== "little_prose" && skip !== "noted_itself") return { skip };
  const review = produce.calledMemoryNote ? "skills_only" : "full";
  if (!reviewed) return { skip: "action_off", review };
  return { review };
}

/**
 * The `learning_review` event of a run whose review was not run because
 * its action's learning review is off (EO-911): nothing was forked, and
 * nothing ran in its place.
 */
export function learningReviewSkippedEvent(review: LearningReviewKind, role: string, action: string): LearningReviewEvent {
  return {
    type: LEARNING_REVIEW_EVENT,
    outcome: "skipped",
    review,
    entryIds: [],
    skillIds: [],
    reason: `The learning review is off for the ${role} role's "${action}" action, so this run was not reviewed.`,
    forkThreadId: null,
    skip: "action_off",
  };
}

const MEMORY_NOTE = eoToolName(MEMORY_NOTE_TOOL_NAME);
const MEMORY_READ = eoToolName(MEMORY_READ_TOOL_NAME);
const SKILL_VIEW = eoToolName(SKILL_VIEW_TOOL_NAME);
const SKILL_CREATE = eoToolName(SKILL_CREATE_TOOL_NAME);
const SKILL_PATCH = eoToolName(SKILL_PATCH_TOOL_NAME);
const SKILL_FILE_WRITE = eoToolName(SKILL_FILE_WRITE_TOOL_NAME);
const SKILL_FILE_REMOVE = eoToolName(SKILL_FILE_REMOVE_TOOL_NAME);

/** One skill the review may read and change, as its prompt lists it (EO-718). */
export interface LearningReviewSkill {
  slug: string;
  description: string;
  /** Whether the reviewed run loaded it. */
  loaded: boolean;
  /** Whether a person locked it, so no write to it is taken. */
  locked: boolean;
}

/** What the review is told about skills: the ones it may change, and whether it may create one (only on an item with a project). */
export interface LearningReviewSkills {
  skills: readonly LearningReviewSkill[];
  canCreate: boolean;
  /** The longest body a write may leave a skill with (EO-792), the guardrail as it stood when the review was asked. Absent is the default. */
  maxBodyChars?: number;
}

/**
 * What the review turn is sent. What a note is comes from core
 * (`MEMORY_NOTE_DEFINITION`), word for word, as it does for an agent
 * writing its own notes and for `MEMORY_EXTRACT_SYSTEM`. Around it are
 * the rules that worked in Hermes: save only what the run can point to,
 * never infer what a person is like, and never save what describes this
 * run's circumstances rather than the project — an environment failure,
 * a claim that a tool does not work, an error that went away, an
 * approach that did not work. A later agent told any of those stops
 * trying what would work for it.
 *
 * Then skills (EO-718): the order Hermes keeps a library broad rather
 * than long — patch a skill the run loaded, then an existing broad one,
 * then add a `references/` file under one, and only then create a skill,
 * named for the kind of task. One lesson stated once, and wrong text
 * fixed where it stands.
 */
export function learningReviewPrompt(scopes: readonly MemoryScopeInfo[], skills: LearningReviewSkills = { skills: [], canCreate: false }): string {
  const limit = MAX_MEMORY_NOTE_CHARS.toLocaleString("en-US");
  return [
    ...REVIEW_HEAD,
    `You are asked one thing: whether this run learned something the next agent on this project should be told, and if it did, to write it down — a fact to memory with \`${MEMORY_NOTE}\`, a way of doing a kind of task to a skill (below). Use \`${MEMORY_READ}\` to see what memory already holds. ${DO_NOTHING_ELSE}`,
    "",
    NOTHING_IS_AN_ANSWER,
    "",
    MEMORY_NOTE_DEFINITION,
    "",
    `${SAVE_ONLY_EVIDENCE} A note is believed by agents that cannot ask you where it came from.`,
    "",
    "Never infer a person's traits, habits or preferences from how they wrote or what they asked for. What a person said about how work is done here may be a note, in what they said, and nothing read into it.",
    "",
    ...NEVER_SAVE,
    "",
    `One fact per note, in at most ${limit} characters. Give each note the scope it is true of:`,
    ...scopeLines(scopes),
    "",
    `A note that corrects an entry memory holds, or says again what one already says, names that entry's id in \`${MEMORY_NOTE_REPLACES}\`, and EO retires the entry when it writes the note. Name only entries an agent wrote, never a person's. Do not write again what memory already holds.`,
    "",
    ...skillsSection(skills),
    "",
    "Many runs teach nothing worth keeping. Then write nothing. Either way, end with one line saying what you saved, or that there was nothing to save.",
    "",
    ANSWER_AGAIN,
  ].join("\n");
}

/**
 * What the skill-only review is sent (EO-731), for a run that called
 * `memory_note` itself: the same opening, evidence rules and skills part
 * as the full review, and nothing about writing memory — not
 * `MEMORY_NOTE_DEFINITION`, not the scopes a note may go to. It says the
 * run already wrote its own notes, and that memory may be read to see
 * them, since a skill should not repeat what a note already holds.
 */
export function learningReviewSkillsPrompt(skills: LearningReviewSkills): string {
  return [
    ...REVIEW_HEAD,
    `You are asked one thing: whether this run worked out a way of doing a kind of task that the next agent on this project should be told, and if it did, to write it to a skill (below). This run already wrote its own notes to memory, so memory is not asked for here and you cannot write to it; use \`${MEMORY_READ}\` to see what it holds. ${DO_NOTHING_ELSE}`,
    "",
    NOTHING_IS_AN_ANSWER,
    "",
    SAVE_ONLY_EVIDENCE,
    "",
    ...NEVER_SAVE,
    "",
    ...skillsSection(skills),
    "",
    "Many runs teach nothing worth keeping. Then write nothing. Either way, end with one line saying what you saved, or that there was nothing to save.",
    "",
    ANSWER_AGAIN,
  ].join("\n");
}

/**
 * What either review may not do (EO-732): it has the run's tools, so that
 * the backend reads the thread from its cache, and EO refuses every other
 * call as it is made.
 */
const DO_NOTHING_ELSE = "Do nothing else — do not change files, run commands, post comments, load skills, or carry on the run's work. This turn has the run's tools, and EO refuses a call to any other as it is made.";

/** Either review is sent the run's answer schema (EO-732), so where that asks for an answer, the run's own is given again. */
const ANSWER_AGAIN = "Where this turn asks you to end with an answer in the format the run answered in, give the run's own answer again, unchanged: nobody reads this turn's answer.";

/** How either review opens: what this turn is, and is not. */
const REVIEW_HEAD = [
  "# Learning review",
  "",
  "The run above has ended. This turn is not part of its work: nothing you say here reaches the item, its thread or anybody on it, and the run's next turn will not see it.",
  "",
];

/**
 * Said in either review straight after what it is asked, before any rule
 * on how to write (EO-791): a review that reads as an order to produce
 * something writes in most runs, and most runs teach nothing worth keeping.
 */
const NOTHING_IS_AN_ANSWER = "Most runs teach nothing of that kind. Saving nothing is the expected answer, and it is a complete one, not a failure to do the job.";

/**
 * What a skill is for (EO-791): what makes the next agent do a kind of
 * task faster or with fewer corrections — including the rule that
 * prevents a mistake someone else had to catch — and never a record of
 * the run. "An earlier run on this item" because a reviewer's findings
 * reach a rework run as comments in the thread, with the fix after them.
 */
const WHAT_A_SKILL_IS_FOR = [
  "Write to a skill only what will make the next agent working in this project do a kind of task faster or better. Two examples of faster: the command that answers a question in one step, or the file that holds what a change has to touch. Two of better: the check that catches a mistake before review does, or the case a change of this kind has to handle. Ask whether an agent starting a different item here tomorrow would work quicker, or need fewer corrections, for having read it. If it would not, it is not a skill.",
  "",
  "A mistake is worth the most when someone else had to catch it. If a reviewer or a person pointed out something this run, or an earlier run on this item, got wrong, and the mistake could happen again on another item, write the rule that prevents it, as how to do that kind of task right. Do not write the story of the mistake. \"A new nullable field on an IPC response needs `: null` added to every renderer test that mocks that channel\" is a lesson. \"Forgot to handle null in `loadBoard`\" is a fix to one change, so leave it out.",
  "",
  "A skill is not a record of this run. Leave out what this run changed, what went wrong for it that says nothing about the project, and what was true only of its change. That covers a test that failed once and passed when rerun, a count of the files one change touched, a date, and \"main once did…\".",
];

const SAVE_ONLY_EVIDENCE =
  "Save only what this run can point to: a command it ran and what came of it, a file it read, an answer a person gave. Not what you suspect or expect, and not what the run assumed and never checked.";

/** What is never saved, in either review. */
const NEVER_SAVE = [
  "Never save any of these, however sure the run was of them:",
  "- An environment failure: a network or service outage, a missing credential, a full disk, a sandbox or permission refusing a command, a machine that was slow.",
  "- A claim that a tool, command or service does not work, or cannot do something.",
  "- An error that went away on its own or on a retry.",
  "- An approach that did not work. Where the run found what does work, save that instead.",
  "Each of these is about this run's circumstances, not the project, and a later agent told it stops trying what would work for it.",
];

/** The prompt's skills part (EO-718): what a skill is for, the order to prefer, the rules, and the skills this review may change. */
function skillsSection({ skills, canCreate, maxBodyChars = DEFAULT_SKILL_MAX_BODY_CHARS }: LearningReviewSkills): string[] {
  const listed =
    skills.length === 0
      ? ["This run's agent is given no skills here yet."]
      : [
          "The skills this run's agent is given here, which you may read and change:",
          ...skills.map((skill) => `- \`${skill.slug}\`${skill.loaded ? " (loaded in this run)" : ""}${skill.locked ? " (a person locked it: read it, but it cannot be changed)" : ""} — ${skill.description}`),
        ];
  return [
    "## Skills",
    "",
    "A skill is how to do a kind of task: a description saying when it applies, a body saying how, and files beside it. Memory holds facts; a skill holds a procedure.",
    "",
    ...WHAT_A_SKILL_IS_FOR,
    "",
    ...listed,
    "",
    "Where a lesson belongs in a skill, put it in the first of these that fits:",
    "1. Patch a skill this run loaded.",
    "2. Else patch an existing broad skill that covers this kind of task.",
    `3. Else add a file under \`references/\` in one of those skills with \`${SKILL_FILE_WRITE}\`, and say in its body when to read it.`,
    canCreate
      ? `4. Only then create a new skill with \`${SKILL_CREATE}\`, named after the kind of task — never after a ticket, an error string or a date.`
      : "4. Do not create a skill: this run's item is on no project, and a new skill belongs to one.",
    "",
    bodyLimit(maxBodyChars),
    "",
    `Read a skill with \`${SKILL_VIEW}\` before you change it, and a file before you overwrite it with \`${SKILL_FILE_WRITE}\` or remove it with \`${SKILL_FILE_REMOVE}\`: EO refuses a change to what this review has not read. \`${SKILL_PATCH}\` replaces text the body holds exactly once; to change several places, send them together as its \`edits\`, applied in order, so the change is one version.`,
    "",
    `A skill's description is all an agent reads when it chooses whether to load the skill. When a change widens or narrows what a skill covers, update its description to say so, with \`${SKILL_PATCH}\`'s \`description\`, in the same call as the change to the body.`,
    "",
    "State one lesson once: where a skill already says it, leave it. Where a skill says something wrong, fix that text in place rather than adding a correction beside it. Every change is kept as a version a person can see and restore, and a skill a person locked takes no change.",
  ];
}

/**
 * The body limit, as the skills part says it (EO-792): every run that
 * loads a skill reads its whole body, so what only some runs need goes in
 * a `references/` file the body points to.
 */
function bodyLimit(maxBodyChars: number): string {
  return `A skill's body holds at most ${maxBodyChars.toLocaleString("en-US")} characters, and EO refuses a change that would leave it longer; one that makes a longer body shorter is taken. Every run that loads a skill reads all of its body, so keep there what every run doing that kind of task needs. Detail only some runs need — a variant of the task, a long list of cases, a reference table — belongs in a file under \`references/\`, written with \`${SKILL_FILE_WRITE}\`, with one sentence in the body naming the file and saying when to read it.`;
}

/**
 * How a review ended, as its run event records it. `fork` is how the
 * backend copied the thread, where it says (EO-732): Codex's
 * prediction-mode fork, or the plain one it fell back to and why.
 */
export type LearningReviewOutcome =
  | { kind: "written"; entryIds: string[]; skillIds: string[]; forkThreadId: string; fork?: ForkCopy }
  | { kind: "nothing_to_save"; forkThreadId: string; fork?: ForkCopy }
  | { kind: "failed"; entryIds: string[]; skillIds: string[]; reason: string; forkThreadId: string | null; fork?: ForkCopy }
  | { kind: "fell_back"; reason: string };

/** The `learning_review` event an outcome is recorded as, which review it was (EO-731), and how the thread was copied (EO-732). */
export function learningReviewEvent(outcome: LearningReviewOutcome, review: LearningReviewKind): LearningReviewEvent {
  const fork = outcome.kind === "fell_back" ? undefined : outcome.fork;
  const copied = fork === undefined ? {} : { forkMode: fork.mode, ...(fork.fallbackReason === undefined ? {} : { forkFallbackReason: fork.fallbackReason }) };
  switch (outcome.kind) {
    case "written":
      return { type: LEARNING_REVIEW_EVENT, outcome: "written", review, entryIds: outcome.entryIds, skillIds: outcome.skillIds, reason: null, forkThreadId: outcome.forkThreadId, ...copied };
    case "nothing_to_save":
      return { type: LEARNING_REVIEW_EVENT, outcome: "nothing_to_save", review, entryIds: [], skillIds: [], reason: null, forkThreadId: outcome.forkThreadId, ...copied };
    case "failed":
      return { type: LEARNING_REVIEW_EVENT, outcome: "failed", review, entryIds: outcome.entryIds, skillIds: outcome.skillIds, reason: outcome.reason, forkThreadId: outcome.forkThreadId, ...copied };
    case "fell_back":
      return { type: LEARNING_REVIEW_EVENT, outcome: "fell_back", review, entryIds: [], skillIds: [], reason: outcome.reason, forkThreadId: null, ...copied };
  }
}

// >>> rust: desktop-memory-rs — these functions run as the Rust port in rust/desktop-memory-rs.
// EO_RUST=off (or EO_RUST_OFF=desktop-memory-rs) runs the TypeScript above instead. Written by scripts/rust-wasm.mjs --wire.
import { rustUnit as __rustUnit } from "@eo/rust";
const __rust = /* @__PURE__ */ __rustUnit("desktop-memory-rs");
if (__rust) {
  // @ts-expect-error -- TS2630: the declaration above is rebound to the Rust port
  learningReviewFor = __rust.learningReviewFor;
  // @ts-expect-error -- TS2630: the declaration above is rebound to the Rust port
  learningReviewSkippedEvent = __rust.learningReviewSkippedEvent;
  // @ts-expect-error -- TS2630: the declaration above is rebound to the Rust port
  learningReviewPrompt = __rust.learningReviewPrompt;
  // @ts-expect-error -- TS2630: the declaration above is rebound to the Rust port
  learningReviewSkillsPrompt = __rust.learningReviewSkillsPrompt;
  // @ts-expect-error -- TS2630: the declaration above is rebound to the Rust port
  learningReviewEvent = __rust.learningReviewEvent;
}
// <<< rust: desktop-memory-rs
