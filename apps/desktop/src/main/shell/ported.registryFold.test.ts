import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { defaultPacks } from "../engine.js";
import { foldPacks } from "../packs/pack.js";
import { useRegistry } from "../registry.js";
import { FIXTURES, holdTo } from "../testing/portedRecorder.js";
import { REGISTRY_TABLES, registryAnswers } from "./coreLoop.js";

/**
 * The registry the core answers over the pack link (`call pack.registry.<method>`), for
 * rust/eo-core/src/core/supervisor/registry_answers.rs (rust/W8.md R1), which answers it from the
 * fold the core installs and the same rows.
 *
 * The cases are every `registry.*` call the scenarios made, each with the rows it read, gathered
 * through `packAnswers` by running the `m9` configuration with `EO_REGISTRY_CAPTURE` naming a file
 * (`shell/coreLoop.ts`, where the core hands every call to the backend while it is set). Pass that
 * file as `EO_REGISTRY_CAPTURE_FILE` with `EO_UPDATE_PORTED=1` to gather them again; otherwise the
 * recording's own cases are asked again. Either way each case's answer is what `registryAnswers`
 * answers here, today, against those rows and the developer pack folded over the core's own
 * functions, as `createEngine` folds them — so a change to the TypeScript's answer fails this
 * test, and a change to the Rust's fails apps/shell's replay.
 */
vi.mock("electron", () => {
  throw new Error("The registry's answers loaded Electron.");
});

const FIXTURE = "ported-registry-fold.json";
/** At most this many cases a method, each a different answer where the scenarios gave several. */
const PER_METHOD = 12;

interface Case {
  what: string;
  method: string;
  args: Record<string, unknown>;
  tables: Record<string, unknown[]>;
  answer?: unknown;
  thrown?: string;
}

let handle: ReturnType<typeof openMigratedTestDb>;

beforeAll(() => {
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

/** The scenarios' calls, the same call on the same rows kept once, a method's spread over its answers. */
function gathered(file: string): Omit<Case, "what" | "answer" | "thrown">[] {
  const seen = new Set<string>();
  const byMethod = new Map<string, Map<string, Omit<Case, "what" | "answer" | "thrown">[]>>();
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (line.trim() === "") continue;
    const call = JSON.parse(line) as { method: string; args: Record<string, unknown>; answer: unknown; tables: Record<string, unknown[]> };
    const key = JSON.stringify([call.method, call.args, call.tables]);
    if (seen.has(key)) continue;
    seen.add(key);
    const answers = byMethod.get(call.method) ?? new Map<string, Omit<Case, "what" | "answer" | "thrown">[]>();
    const answer = JSON.stringify(call.answer);
    answers.set(answer, [...(answers.get(answer) ?? []), { method: call.method, args: call.args, tables: call.tables }]);
    byMethod.set(call.method, answers);
  }
  const kept: Omit<Case, "what" | "answer" | "thrown">[] = [];
  for (const answers of byMethod.values()) {
    const groups = [...answers.values()];
    let taken = 0;
    // Round robin over the answers, so a method's every answer is held before any is held twice.
    for (let round = 0; taken < PER_METHOD && groups.some((group) => group.length > round); round++) {
      for (const group of groups) {
        const call = group[round];
        if (call === undefined || taken >= PER_METHOD) continue;
        kept.push(call);
        taken++;
      }
    }
  }
  return [...kept, ...madeHere(kept), ...answeredWithNoBackend(kept)];
}

/**
 * What the scenarios never reach, made here on the rows of a call they did make: a role's own
 * definition (one the core can vouch ajv compiles, and one it cannot), a person's learning
 * review setting, a preview, a trial with proposed actions, and an assistant reply proposing
 * actions or none.
 */
function madeHere(kept: Omit<Case, "what" | "answer" | "thrown">[]): Omit<Case, "what" | "answer" | "thrown">[] {
  const base = kept.find((call) => call.method === "definedActionFor" && (call.tables.items ?? []).length === 1);
  if (base === undefined) return [];
  const item = base.tables.items![0] as Record<string, unknown>;
  const pipeline = (base.tables.pipelines ?? [])[0] as Record<string, unknown> | undefined;
  const definition = (action: string, fields: Record<string, unknown>) => ({
    id: `01900000-0000-7000-8000-00000000d${action.length}0`,
    role: "implementer",
    action,
    description: "Checks the work.",
    results: JSON.stringify([{ key: "pass", label: "Pass", meaning: "It works." }]),
    fields: JSON.stringify(fields),
    created_at: 1,
    updated_at: 1,
  });
  const plain = { ...base.tables, action_definitions: [definition("qa", { type: "object", properties: { notes: { type: "string" } } })] };
  const patterned = { ...base.tables, action_definitions: [definition("lint", { properties: { notes: { type: "string", pattern: "[" } } })] };
  const set = { ...plain, action_settings: [{ id: "01900000-0000-7000-8000-0000000000e1", role: "implementer", action: "qa", learning_review: 0, updated_at: 1 }] };
  const preview = { ...plain, items: [{ ...item, preview_at: 1 }] };
  const trial =
    pipeline === undefined
      ? undefined
      : {
          ...plain,
          items: [{ ...item, trial_at: 1 }],
          pipelines: [{ ...pipeline, trial_at: 1, trial_actions: JSON.stringify([{ role: "reviewer", action: "audit", description: "", results: [{ key: "ok", label: "OK", meaning: "" }], fields: {} }]) }],
        };
  const asked = (method: string, args: Record<string, unknown>, tables: Record<string, unknown[]>) => ({ method, args, tables });
  const about = (action: string, role: string | null = "implementer") => ({ itemId: item.id, role, action });
  return [
    ...["definedActionFor", "packMeaningInForce", "actionLearningReviewed"].flatMap((method) => [
      asked(method, about("qa"), plain),
      asked(method, about("qa", null), plain),
      asked(method, about("lint"), patterned),
      asked(method, about("qa"), set),
      asked(method, about("qa"), preview),
      asked(method, about("review", "reviewer"), plain),
      ...(trial === undefined ? [] : [asked(method, about("qa"), trial)]),
    ]),
    asked("proposedActionsProblem", { itemId: item.id, value: { reply: "Nothing to change." } }, plain),
    asked("proposedActionsProblem", { itemId: item.id, value: { actions: [] } }, plain),
    asked("proposedActionsProblem", { itemId: item.id, value: "not an object" }, plain),
    asked("proposedActionsProblem", { itemId: item.id, value: { actions: [{ role: "implementer", action: "qa" }] } }, plain),
    asked("builtin", { action: null }, plain),
    asked("builtin", { action: "no_such_function" }, plain),
    asked("dispatchRefusal", { role: null, action: "wait_until" }, plain),
    asked("dispatchRefusal", { role: null, action: "open_pull_request" }, plain),
    asked("reusesThreadPerItem", { agentId: "01900000-0000-7000-8000-0000000000f1", action: "implement" }, plain),
  ];
}

/**
 * What the core used to hand to Node and answers itself since rust/W8.md LD-1, made here on the
 * rows of a call the scenarios made: an item or agent that is not there (`requireItem`'s and
 * `requireAgent`'s throws), an assistant draft proposing actions (well formed, one a pack ships,
 * and ones the schema refuses), and a module's scenario chat's result.
 */
function answeredWithNoBackend(kept: Omit<Case, "what" | "answer" | "thrown">[]): Omit<Case, "what" | "answer" | "thrown">[] {
  const base = kept.find((call) => call.method === "definedActionFor" && (call.tables.items ?? []).length === 1);
  if (base === undefined) return [];
  const item = base.tables.items![0] as Record<string, unknown>;
  const tables = base.tables;
  const missing = "01900000-0000-7000-8000-000000000fff";
  const asked = (method: string, args: Record<string, unknown>) => ({ method, args, tables });
  const proposing = (actions: unknown) => asked("proposedActionsProblem", { itemId: item.id, value: { message: "Here is the draft.", actions } });
  const action = (role: string, named: string, extra: Record<string, unknown> = {}) => ({ role, action: named, results: [{ key: "pass" }], ...extra });
  const scenario = (raw: unknown) => asked("validateActionResult", { itemId: item.id, action: "scenario", role: "system", raw });
  return [
    ...["definedActionFor", "packMeaningInForce", "actionLearningReviewed", "outputSchemaFor", "validateActionResult"].map((method) =>
      asked(method, { itemId: missing, role: "implementer", action: "implement", raw: { outcome: {} } }),
    ),
    asked("proposedActionsProblem", { itemId: missing, value: { actions: [] } }),
    asked("definedActionFor", { role: "implementer", action: "implement" }),
    asked("reusesThreadPerItem", { action: "implement" }),
    proposing([action("implementer", "qa", { description: "Checks it.", fields: [{ name: "notes", type: "string" }] })]),
    proposing([action(" implementer ", "implement"), action("reviewer", "review"), action("implementer", "lint")]),
    proposing([action("implementer", "qa"), action("implementer ", "qa")]),
    proposing([action("implementer", "qa", { fields: [{ name: "summary", type: "string" }] })]),
    proposing([action("implementer", "qa", { fields: [{ name: "notes", type: "date" }] })]),
    proposing([action("implementer", "qa", { fields: [{ name: " ", type: "string" }] })]),
    proposing([action("implementer", "assist")]),
    proposing([action("implementer", "Q A")]),
    proposing([action("", "qa")]),
    proposing([{ role: "implementer", action: "qa", results: [] }]),
    proposing([{ role: "implementer", action: "qa", results: [{ key: "pass" }, { key: "pass" }] }]),
    proposing([action("implementer", "qa", { description: null })]),
    proposing("not a list"),
    proposing([action("reviewer", "review", { fields: [{ name: "notes", type: "string_list", required: true, description: " Why. " }] })]),
    scenario({ outcome: { message: "The case is written.", testId: "case-1" } }),
    scenario('```json\n{"message": "Two questions first.", "questions": [{"id": "q1", "question": "Which input?", "why": "It decides the case.", "options": ["a", "b"]}]}\n```'),
    scenario({ outcome: { message: "", testId: null } }),
  ];
}

/**
 * A trial's proposals, laid over the installation's by the core since rust/W8.md LE-2
 * (`registry_answers::item_definitions`), made here on the rows of a call the scenarios made: a
 * draft the core lays whole, one of whose definitions is refused (a pack's own action) so each is
 * laid on its own, one redefining an installed definition, and one whose answer document the core
 * cannot vouch ajv compiles, which is still Node's.
 */
function laidOverOnTrial(kept: Omit<Case, "what" | "answer" | "thrown">[]): Omit<Case, "what" | "answer" | "thrown">[] {
  const base = kept.find((call) => call.method === "definedActionFor" && (call.tables.items ?? []).length === 1);
  const pipeline = (base?.tables.pipelines ?? [])[0] as Record<string, unknown> | undefined;
  if (base === undefined || pipeline === undefined) return [];
  const item = base.tables.items![0] as Record<string, unknown>;
  const installed = {
    id: "01900000-0000-7000-8000-00000000d200",
    role: "implementer",
    action: "qa",
    description: "Checks the work.",
    results: JSON.stringify([{ key: "pass", label: "Pass", meaning: "It works." }]),
    fields: JSON.stringify({ type: "object", properties: { notes: { type: "string" } } }),
    created_at: 1,
    updated_at: 1,
  };
  const proposing = (actions: unknown[]) => ({
    ...base.tables,
    action_definitions: [installed],
    items: [{ ...item, trial_at: 1 }],
    pipelines: [{ ...pipeline, trial_at: 1, trial_actions: JSON.stringify(actions) }],
  });
  const audit = { role: "reviewer", action: "audit", description: "Audits it.", results: [{ key: "ok", label: "OK", meaning: "Fine." }], fields: { type: "object", properties: { notes: { type: "string" } } } };
  const whole = proposing([audit]);
  const mixed = proposing([audit, { role: "reviewer", action: "review", description: "Mine.", results: [{ key: "ok", label: "OK", meaning: "" }], fields: {} }]);
  const redefined = proposing([{ ...audit, role: "implementer", action: "qa" }]);
  const unvouched = proposing([{ ...audit, fields: { properties: { notes: { type: "string", pattern: "[" } } } }]);
  const about = (action: string, role: string | null) => ({ itemId: item.id, role, action });
  return ["definedActionFor", "packMeaningInForce", "actionLearningReviewed", "outputSchemaFor"].flatMap((method) =>
    [
      [about("audit", "reviewer"), whole],
      [about("qa", "implementer"), whole],
      [about("audit", null), whole],
      [about("audit", "reviewer"), mixed],
      [about("review", "reviewer"), mixed],
      [about("qa", "implementer"), redefined],
      [about("audit", "reviewer"), unvouched],
    ].map(([args, tables]) => ({ method, args: args as Record<string, unknown>, tables: tables as Record<string, unknown[]> })),
  );
}

/** Replaces every row of each recorded table, as apps/shell's `common::load` does. */
function load(db: Db, tables: Record<string, unknown[]>): void {
  db.run(sql.raw("PRAGMA foreign_keys = OFF"));
  for (const table of REGISTRY_TABLES) {
    db.run(sql.raw(`DELETE FROM "${table}"`));
    for (const row of (tables[table] ?? []) as Record<string, unknown>[]) {
      const columns = Object.keys(row);
      db.run(
        sql`INSERT INTO ${sql.identifier(table)} (${sql.join(
          columns.map((column) => sql.identifier(column)),
          sql`, `,
        )}) VALUES (${sql.join(
          columns.map((column) => sql`${row[column]}`),
          sql`, `,
        )})`,
      );
    }
  }
}

describe("the registry the core answers", () => {
  it("answers as the TypeScript backend's packAnswers does", () => {
    const capture = process.env.EO_REGISTRY_CAPTURE_FILE;
    const fixture = join(FIXTURES, FIXTURE);
    const recorded =
      capture !== undefined && capture !== "" && process.env.EO_UPDATE_PORTED === "1"
        ? gathered(capture)
        : existsSync(fixture)
          ? (JSON.parse(readFileSync(fixture, "utf8")) as { cases: Case[] }).cases.map(({ method, args, tables }) => ({ method, args, tables }))
          : [];
    // LD-1's and LE-2's cases, made on the recording's own rows where it was gathered before they were.
    const held = new Set(recorded.map((call) => JSON.stringify([call.method, call.args, call.tables])));
    const fresh = (call: Omit<Case, "what" | "answer" | "thrown">) => !held.has(JSON.stringify([call.method, call.args, call.tables]));
    const asked = [...recorded, ...answeredWithNoBackend(recorded).filter(fresh), ...laidOverOnTrial(recorded).filter(fresh)];
    const { db } = handle;
    const packs = defaultPacks({ db });
    const folded = foldPacks(packs);
    useRegistry(folded.registry);
    const answers = registryAnswers({ db, packs, installed: folded });
    const counts = new Map<string, number>();
    const cases: Case[] = asked.map(({ method, args, tables }) => {
      const number = (counts.get(method) ?? 0) + 1;
      counts.set(method, number);
      load(db, tables);
      const answer = answers[`registry.${method}`];
      if (answer === undefined) throw new Error(`the core asks registry.${method}, which packAnswers does not answer`);
      const what = `${method} ${number}`;
      try {
        const answered = answer(args);
        return { what, method, args, tables, answer: answered === undefined ? null : answered };
      } catch (error) {
        return { what, method, args, tables, thrown: error instanceof Error ? error.message : String(error) };
      }
    });
    holdTo(FIXTURE, { tables: REGISTRY_TABLES, cases });
  });
});
