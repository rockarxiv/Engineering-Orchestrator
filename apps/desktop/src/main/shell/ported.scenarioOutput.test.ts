import { ScenarioOutputSchema, validateResultAgainst, zodOutputSchema } from "@eo/core";
import { describe, it, vi } from "vitest";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * A module scenario chat's result, judged as the registry judges it
 * (`registry.validateActionResult` → `validateResultAgainst(ScenarioOutputSchema, "scenario", raw)`),
 * for the core's (`rust/eo-core/src/core/roles/scenario_output.rs`, W8 LF-1). A result zod
 * refuses is refused in zod's issues and words, which go into the scenario chat's thread; one it
 * accepts is what the chat posts. apps/shell's `tests/ported/scenario_output.rs` replays
 * `ported-scenario-output.json`.
 */
vi.mock("electron", () => {
  throw new Error("The scenario output recorder loaded Electron.");
});

const FIXTURE = "ported-scenario-output.json";

const question = { id: "q1", question: "Which?", why: "It matters.", options: ["a", "b"] };
const diagnosis = { scripted: ["git status"], made: ["git status"], lines: [{ from: 1, to: 2 }] };
const manifest = { description: "Counts things." };
const change = { summary: "Fix it.", code: "export default () => 1;" };

const CASES: Array<[string, unknown]> = [
  ["a message alone", { message: "Done." }],
  ["everything given", { message: "Here.", questions: [], testId: "t1", diagnosis, change: { ...change, manifest }, changeProposalId: null, extra: 1 }],
  ["fenced", "```json\n{\"message\":\"Fenced.\"}\n```"],
  ["wrapped in outcome", { outcome: { message: "Wrapped." } }],
  ["a proposal id trimmed", { message: "m", changeProposalId: "  p-1  " }],
  ["not an object", "just prose"],
  ["null", null],
  ["an array", [1]],
  ["a number", 3],
  ["nothing at all", {}],
  ["an empty message", { message: "" }],
  ["a message that is a number", { message: 4 }],
  ["questions not an array", { message: "m", questions: "q" }],
  ["questions null", { message: "m", questions: null }],
  ["seven questions", { message: "m", questions: Array.from({ length: 7 }, () => question) }],
  ["a question missing everything", { message: "m", questions: [{}] }],
  ["a question with one option", { message: "m", questions: [{ ...question, options: ["a"] }] }],
  ["a question with six options", { message: "m", questions: [{ ...question, options: ["a", "b", "c", "d", "e", "f"] }] }],
  ["a question with an empty option", { message: "m", questions: [{ ...question, options: ["a", ""] }] }],
  ["a question that is a string", { message: "m", questions: ["what?"] }],
  ["a test id that is empty", { message: "m", testId: "" }],
  ["a test id that is a number", { message: "m", testId: 1 }],
  ["a diagnosis without a test id", { message: "m", diagnosis }],
  ["a diagnosis that is a string", { message: "m", testId: "t", diagnosis: "broken" }],
  ["a diagnosis missing everything", { message: "m", testId: "t", diagnosis: {} }],
  ["a diagnosis with no lines", { message: "m", testId: "t", diagnosis: { ...diagnosis, lines: [] } }],
  ["a diagnosis with seven lines", { message: "m", testId: "t", diagnosis: { ...diagnosis, lines: Array.from({ length: 7 }, () => ({ from: 1, to: 1 })) } }],
  ["a diagnosis with bad lines", { message: "m", testId: "t", diagnosis: { ...diagnosis, lines: [{ from: 0, to: 1.5 }, { from: "1" }, 4] } }],
  ["a diagnosis with too many calls", { message: "m", testId: "t", diagnosis: { ...diagnosis, made: Array.from({ length: 41 }, () => "x") } }],
  ["a diagnosis with an empty call", { message: "m", testId: "t", diagnosis: { ...diagnosis, scripted: ["", 2] } }],
  ["a line past the safe integers", { message: "m", testId: "t", diagnosis: { ...diagnosis, lines: [{ from: 1e300, to: 2 }] } }],
  ["a change missing everything", { message: "m", change: {} }],
  ["a change that is a string", { message: "m", change: "diff" }],
  ["a change with an empty summary", { message: "m", change: { ...change, summary: "" } }],
  ["a change with a manifest that is a string", { message: "m", change: { ...change, manifest: "m" } }],
  ["a change with a manifest missing its description", { message: "m", change: { ...change, manifest: {} } }],
  ["a change with a manifest with bad needs", { message: "m", change: { ...change, manifest: { description: "d", needs: { bin: [""], env: ["1A"], network: "yes" } } } }],
  ["a change and a proposal id", { message: "m", change, changeProposalId: "p-1" }],
  ["a proposal id that is blank", { message: "m", changeProposalId: "   " }],
  ["a proposal id that is a number", { message: "m", changeProposalId: 7 }],
  ["questions and a change", { message: "m", questions: [question], change }],
  ["questions and a proposal id", { message: "m", questions: [question], changeProposalId: "p-1" }],
  ["questions, a change and a proposal id", { message: "m", questions: [question], change, changeProposalId: "p-1" }],
  ["a diagnosis without a test id, a change and a proposal id", { message: "m", diagnosis, change, changeProposalId: "p-1" }],
  ["every refinement broken at once", { message: "m", questions: [question], diagnosis, change, changeProposalId: "p-1" }],
  ["a field wrong and a refinement broken", { message: "", diagnosis }],
  ["a field wrong and the change given twice", { message: 1, change, changeProposalId: "p-1" }],
  ["a nested field wrong and a refinement broken", { message: "m", questions: [{ ...question, id: "" }], change }],
  ["a manifest wrong and the change given twice", { message: "m", change: { ...change, manifest: {} }, changeProposalId: "p-1" }],
  ["a proposal id blank and a change", { message: "m", change, changeProposalId: " " }],
  ["explicit nulls", { message: "m", testId: null, diagnosis: null, change: null, changeProposalId: null }],
  ["a clarification", { status: "clarification_required", questions: [{ id: "q", question: "?", why: "w" }] }],
];

describe("ported scenario output", () => {
  it("records how a scenario chat's result is judged", () => {
    const schema = zodOutputSchema(ScenarioOutputSchema);
    const cases = CASES.map(([what, raw]) => ({ what, raw, answer: validateResultAgainst(schema, "scenario", raw) }));
    holdTo(FIXTURE, { cases });
  });
});
