import { MemoryExtractionSchema, MemorySelectionSchema, type AgentEvent, type AgentProvider, type AgentSideCallOptions } from "@eo/core";
import { z } from "zod";
import { afterEach, beforeEach, it, vi } from "vitest";
import { MEMORY_EXTRACT_SYSTEM } from "../memory/extraction.js";
import { createSideCaller, type SideCallRequest } from "../sideCalls/sideCall.js";
import type { SideCallSlots } from "../sideCalls/slots.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * W7d, S10a (rust/W7D.md): a side call (`sideCalls/sideCall.ts`, EO-477) from its first line to
 * the row it leaves, recorded for the Rust core's side caller (`rust/eo-core/src/core/supervisor/
 * side_call.rs`) into `ported-side-calls.json` and replayed by `apps/shell/tests/ported/
 * side_calls.rs`.
 *
 * Each case makes one call with `createSideCaller` on a scripted runtime: the provider's stream is
 * the case's events (or a throw), the small model, the default model, the sign-in and its
 * reachability are the case's answers, and the budgets and spend readings are the case's. What is
 * recorded is what the call answered, the one `side_calls` row it wrote (`recordSideCall`), what
 * the provider was asked (the options' data: no signal, no wind-down, the directory written
 * `<cwd>`), whether a global slot was taken, how long it was held, and every plan reading passed
 * on. No timer fires in any case: a timeout, an abort and a wind-down that is not answered are
 * held by the Rust side's own tests.
 *
 * Beside the cases: what each memory side call's answer schema is, as JSON Schema handed to a
 * backend, and what the extraction's system prompt says.
 */

const recorded = vi.hoisted(() => ({
  rows: [] as unknown[],
  quota: [] as unknown[],
  runs: new Map<string, { itemId: string }>(),
  spent: { item: 0, day: 0 },
}));

vi.mock("../db/repos/sideCallsRepo.js", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  recordSideCall: (_db: unknown, input: unknown) => {
    recorded.rows.push(input);
    return input;
  },
}));
vi.mock("../db/repos/index.js", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getRun: (_db: unknown, id: string) => recorded.runs.get(id),
  sumCostCentsForItem: () => recorded.spent.item,
  sumCostCentsSince: () => recorded.spent.day,
}));
vi.mock("../planUsage/store.js", () => ({ planUsage: { record: (event: unknown) => recorded.quota.push(event) } }));

const NOW = Date.UTC(2026, 5, 1, 9, 0, 0);
const SCHEMAS = { selection: MemorySelectionSchema, extraction: MemoryExtractionSchema } as const;

type Step = AgentEvent | { throw: string };

/** A request as the case writes it: ids as plain strings, the schema by name, `giveWay` as its answer. */
interface CaseRequest {
  purpose: SideCallRequest<unknown>["purpose"];
  backend: string;
  schema: keyof typeof SCHEMAS;
  system: string;
  input: string;
  model?: SideCallRequest<unknown>["model"];
  itemId?: string;
  projectId: string | null;
  timeoutMs: number;
  insideRunId?: string;
  maxOutputTokens?: number;
  giveWay?: boolean;
}

interface Case {
  what: string;
  request: CaseRequest;
  /** The provider's stream; absent, the backend makes no side calls. */
  events?: Step[];
  smallModel?: string | null;
  defaultModel?: string | null;
  signedIn?: boolean;
  signInUnreachable?: string;
  guards?: { perItemBudgetCents: number | null; dailyBudgetCents: number | null };
  spent?: { item: number; day: number };
  runs?: Record<string, { itemId: string }>;
}

const extract = (overrides: Partial<CaseRequest> = {}): CaseRequest => ({
  purpose: "memory_extract",
  backend: "claude",
  schema: "extraction",
  system: "The system.",
  input: "The run.",
  itemId: "item-1",
  projectId: "project-1",
  timeoutMs: 60_000,
  insideRunId: "run-1",
  ...overrides,
});
const withoutItem = (request: CaseRequest): CaseRequest => {
  const copy = { ...request };
  delete copy.itemId;
  return copy;
};
const select = (overrides: Partial<CaseRequest> = {}): CaseRequest => ({ ...extract(overrides), purpose: "memory_select", schema: "selection", ...overrides });
const consolidate = (overrides: Partial<CaseRequest> = {}): CaseRequest => ({
  purpose: "memory_consolidate",
  backend: "claude",
  schema: "extraction",
  system: "The system.",
  input: "The run.",
  projectId: "project-1",
  timeoutMs: 600_000,
  ...overrides,
});
const usage = (tokensIn: number, tokensOut: number, extra: Record<string, unknown> = {}): AgentEvent => ({ type: "usage", scope: "turn", tokensIn, tokensOut, ...extra }) as AgentEvent;
const answer = (data: unknown): AgentEvent => ({ type: "result", data });
const failed = (message: string, extra: Record<string, unknown> = {}): AgentEvent => ({ type: "error", message, retryable: false, ...extra }) as AgentEvent;
const NOTES = { notes: [{ scope: "project", text: "Seed the fixtures first.", extra: 1 }, { scope: "w1", text: "Builds use make.", replaces: ["m1"] }] };

const CASES: Case[] = [
  {
    what: "an extraction answered: the model the backend reported, the spend, and replaces defaulted",
    request: extract(),
    events: [{ type: "thread_started", threadId: "t", model: "reported-at-start" }, { type: "output_delta", stream: "text", text: "{\"notes\"" }, usage(120, 40, { costMicrocents: 1_234_567, cacheReadTokens: 100 }), answer(NOTES)],
    smallModel: "small-one",
  },
  { what: "a usage reading's model wins over the thread's", request: extract(), events: [{ type: "thread_started", threadId: "t", model: "at-start" }, usage(1, 1, { model: "from-usage" }), answer({ notes: [] })], smallModel: "small-one" },
  { what: "a selection's extra keys are left out", request: select(), events: [answer({ ids: ["a", "b"], why: "because" })], smallModel: null },
  { what: "a selection that is not an object", request: select(), events: [answer(["a"])] },
  { what: "a selection with too many ids", request: select(), events: [answer({ ids: ["1", "2", "3", "4", "5", "6", "7", "8", "9"] })] },
  { what: "a selection whose ids are not strings", request: select(), events: [answer({ ids: [1, "b", null] })] },
  { what: "a selection with no ids", request: select(), events: [answer({})] },
  { what: "a selection answered null", request: select(), events: [answer(null)] },
  { what: "an extraction with too many notes and a bad one", request: extract(), events: [answer({ notes: [1, 2, 3, 4, 5, { scope: 3 }] })] },
  { what: "an extraction whose note has no text and replaces that are not strings", request: extract(), events: [answer({ notes: [{ scope: "project", replaces: [1] }] })] },
  { what: "an extraction whose notes are not an array", request: extract(), events: [answer({ notes: "none" })] },
  { what: "a sign-in failure said as the answer", request: extract(), events: [answer("Not logged in · Please run /login")] },
  { what: "a string answer that is no sign-in failure", request: extract(), events: [answer("I could not find anything.")] },
  { what: "a fatal error", request: extract(), events: [usage(5, 0), failed("The CLI exited with code 1.")] },
  { what: "a non-fatal error is not a failure", request: extract(), events: [failed("Retrying.", { fatal: false }), answer({ notes: [] })] },
  { what: "an error at the budget", request: extract(), events: [failed("Turn budget reached.", { budget: true })] },
  { what: "a plan refusal", request: extract(), events: [{ type: "quota", provider: "claude", window: "five_hour", status: "rejected" } as AgentEvent, failed("You have hit your limit.")] },
  { what: "a plan refusal without an error", request: extract(), events: [{ type: "quota", provider: "claude", window: "five_hour", status: "rejected" } as AgentEvent] },
  { what: "a plan reading that allows", request: extract(), events: [{ type: "quota", provider: "claude", window: "five_hour", status: "allowed" } as AgentEvent, answer({ notes: [] })] },
  { what: "an error saying the backend is signed out", request: extract(), events: [failed("Invalid API key · Fix external API key")] },
  { what: "an error saying the answer never fitted", request: extract(), events: [failed("error_max_structured_output_retries")] },
  { what: "an error saying the model cannot be run, the model named", request: extract(), events: [failed("There's an issue with the selected model (x). It may not exist.")], smallModel: "small-one" },
  { what: "an error saying the model cannot be run, none named", request: extract(), events: [failed("model_not_found")], smallModel: null },
  { what: "a stream that throws", request: extract(), events: [usage(3, 1), { throw: "Claude Code process exited with code 1" }] },
  { what: "a stream that ends with nothing", request: extract(), events: [usage(3, 1)] },
  { what: "the day's budget spent", request: extract(), events: [answer({ notes: [] })], guards: { perItemBudgetCents: null, dailyBudgetCents: 100 }, spent: { item: 0, day: 100 } },
  { what: "the item's budget spent", request: extract(), events: [answer({ notes: [] })], guards: { perItemBudgetCents: 50, dailyBudgetCents: null }, spent: { item: 60, day: 0 } },
  { what: "what is left of both budgets, the smaller", request: extract(), events: [answer({ notes: [] })], guards: { perItemBudgetCents: 50, dailyBudgetCents: 100 }, spent: { item: 20, day: 90 } },
  { what: "the item read off the run", request: withoutItem(extract()), events: [answer({ notes: [] })], guards: { perItemBudgetCents: 50, dailyBudgetCents: null }, spent: { item: 60, day: 0 }, runs: { "run-1": { itemId: "item-9" } } },
  { what: "a backend with no side calls", request: extract({ backend: "fake" }) },
  { what: "a sign-in no home of the side calls' can reach", request: extract({ backend: "codex" }), events: [answer({ notes: [] })], signInUnreachable: "Codex keeps its sign-in in the keyring." },
  { what: "a backend not signed in", request: extract(), events: [answer({ notes: [] })], signedIn: false },
  { what: "a turn on the run's own agent is refused", request: extract({ purpose: "learning_review" }), events: [answer({ notes: [] })] },
  { what: "a call on the system agent's model with none given", request: consolidate(), events: [answer({ notes: [] })] },
  { what: "a call on the system agent's model, its default and effort", request: consolidate({ model: { model: null, reasoningEffort: "high" } }), events: [answer({ notes: [] })], defaultModel: "agents-default" },
  { what: "a call on the system agent's named model", request: consolidate({ model: { model: "named-one", reasoningEffort: null } }), events: [answer({ notes: [] })], defaultModel: "agents-default" },
  { what: "a call on its own takes a global slot", request: consolidate({ model: { model: "named-one", reasoningEffort: null } }), events: [answer({ notes: [] })] },
  { what: "a call on its own gives way to pipeline work", request: consolidate({ model: { model: "named-one", reasoningEffort: null }, giveWay: true }), events: [answer({ notes: [] })] },
  {
    what: "an answer past its output cap is cut off, its spend recorded",
    request: extract({ maxOutputTokens: 10 }),
    events: [{ type: "output_delta", stream: "text", text: "four" }, { type: "output_delta", stream: "text", text: "and more than ten" }, answer({ notes: [] }), usage(50, 30, { costMicrocents: 900 })],
  },
  { what: "a usage reading past the cap cuts it off", request: extract({ maxOutputTokens: 10 }), events: [usage(5, 11), answer({ notes: [] })] },
];

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
});
afterEach(() => {
  vi.useRealTimers();
});

it("records what a side call does, from its first line to its row, as apps/shell's side caller must", async () => {
  const cases = [];
  for (const recordedCase of CASES) {
    recorded.rows.length = 0;
    recorded.quota.length = 0;
    recorded.runs = new Map(Object.entries(recordedCase.runs ?? {}));
    recorded.spent = recordedCase.spent ?? { item: 0, day: 0 };
    const asked: unknown[] = [];
    const slots = { acquired: 0, released: 0 };
    const held: number[] = [];
    const provider: AgentProvider | null =
      recordedCase.events === undefined
        ? null
        : ({
            id: "scripted",
            async *sideCall(opts: AgentSideCallOptions) {
              const data: Record<string, unknown> = { ...opts };
              delete data["signal"];
              asked.push({ ...data, cwd: opts.cwd === undefined ? null : "<cwd>", windDown: opts.windDown !== undefined });
              for (const step of recordedCase.events ?? []) {
                if ("throw" in step) throw new Error(step.throw);
                yield step;
              }
            },
          } as unknown as AgentProvider);
    const sideCaller = createSideCaller({
      db: {} as never,
      provider: () => provider,
      smallModel: async () => recordedCase.smallModel ?? null,
      defaultModel: async () => recordedCase.defaultModel ?? null,
      signedIn: async () => recordedCase.signedIn ?? true,
      signInUnreachable: () => recordedCase.signInUnreachable ?? null,
      guards: () => recordedCase.guards ?? { perItemBudgetCents: null, dailyBudgetCents: null },
      slots: {
        acquire: async () => {
          slots.acquired += 1;
          return () => {
            slots.released += 1;
          };
        },
      } as unknown as SideCallSlots,
      workDirectory: () => ({ path: "/tmp/eo-side-call-case", remove: () => {} }),
    });
    const { schema, giveWay, ...request } = recordedCase.request;
    const result = await sideCaller.sideCall({
      ...(request as Omit<SideCallRequest<unknown>, "schema">),
      schema: SCHEMAS[schema] as z.ZodType<unknown>,
      ...(giveWay === undefined ? {} : { giveWay: () => giveWay }),
      onSlotHeld: (ms) => held.push(ms),
    });
    cases.push({
      what: recordedCase.what,
      request: recordedCase.request,
      runtime: {
        provider: recordedCase.events !== undefined,
        events: recordedCase.events ?? [],
        smallModel: recordedCase.smallModel ?? null,
        defaultModel: recordedCase.defaultModel ?? null,
        signedIn: recordedCase.signedIn ?? true,
        signInUnreachable: recordedCase.signInUnreachable ?? null,
        guards: recordedCase.guards ?? { perItemBudgetCents: null, dailyBudgetCents: null },
        spent: recordedCase.spent ?? { item: 0, day: 0 },
        runs: recordedCase.runs ?? {},
      },
      now: NOW,
      result,
      rows: [...recorded.rows],
      asked,
      slots,
      held,
      quota: [...recorded.quota],
    });
  }
  holdTo("ported-side-calls.json", {
    constants: {
      MEMORY_EXTRACT_SYSTEM,
      selectionSchema: z.toJSONSchema(MemorySelectionSchema, { io: "output" }),
      extractionSchema: z.toJSONSchema(MemoryExtractionSchema, { io: "output" }),
    },
    cases,
  });
});
