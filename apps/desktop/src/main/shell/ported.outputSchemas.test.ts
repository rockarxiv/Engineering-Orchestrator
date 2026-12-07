import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { sql } from "drizzle-orm";
import { SCHEMAS_BY_ACTION, zodOutputSchema } from "@eo/core";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { Db } from "../db/client.js";
import { openMigratedTestDb } from "../db/testHelpers.js";
import { defaultPacks } from "../engine.js";
import { foldPacks } from "../packs/pack.js";
import { useRegistry } from "../registry.js";
import { FIXTURES, holdTo } from "../testing/portedRecorder.js";
import { REGISTRY_TABLES, registryAnswers } from "./coreLoop.js";

/**
 * An action's output schema, as the core answers it (rust/eo-core/src/core/output_schemas/,
 * rust/W8.md R4): `registry.outputSchemaFor` and `registry.validateActionResult`, which
 * `packAnswers` answers with `@eo/core`'s zod and ajv (`shell/coreLoop.ts`' `registryAnswers`).
 *
 * Two things are held here.
 *
 * **The developer pack's schemas as data.** The core cannot run zod, so the pack declares each of
 * its roles' schemas (`SCHEMAS_BY_ACTION`) in `rust/eo-pack-developer/src/output_schemas/
 * schemas.json`: the document `toJsonSchema()` hands a provider, `mayBeAbsent`, and the zod schema
 * itself walked from `_zod.def` into the parts the core reads (`zod.rs`'s `Node`). A schema with
 * any other part — a refinement, a transform, a regex, a custom message, a catchall, a union
 * without a discriminator — is written with `zod: null`, and Node reads its results. The file is
 * rewritten with `EO_UPDATE_PORTED=1`; otherwise it must be what this walk writes, byte for byte.
 *
 * **The answers.** Every `outputSchemaFor` and `validateActionResult` call the scenarios made,
 * gathered as `ported.registryFold.test.ts` gathers them (the `m9` configuration with
 * `EO_REGISTRY_CAPTURE`, passed here as `EO_REGISTRY_CAPTURE_FILE` with `EO_UPDATE_PORTED=1`),
 * and results the scenarios never send, made on their rows: refused for a wrong type, a missing
 * field, an enum or a discriminator missed, a nested field, too long (in code points, both
 * ways), fenced, wrapped in `outcome`, with a tag bled into a field; a role's own definition, a
 * leaf's `refine` (the clarify shape), a decomposition, a classification, an action with no
 * schema. A case the core hands to Node is marked `node`. apps/shell's
 * `tests/ported/output_schemas.rs` replays them.
 */
vi.mock("electron", () => {
  throw new Error("The output schemas loaded Electron.");
});

const FIXTURE = "ported-output-schemas.json";
const PACK_SCHEMAS = join(import.meta.dirname, "../../../../../rust/eo-pack-developer/src/output_schemas/schemas.json");
/** At most this many cases a method, action and answer, each a different call. */
const PER_GROUP = 4;

/** A zod schema, as `SCHEMAS_BY_ACTION` holds them. */
type ZodSchema = (typeof SCHEMAS_BY_ACTION)[string];

interface Case {
  what: string;
  method: string;
  args: Record<string, unknown>;
  tables: Record<string, unknown[]>;
  node?: true;
  answer?: unknown;
  thrown?: string;
}

type Asked = Omit<Case, "answer" | "thrown">;

// ── The pack's schemas as data ───────────────────────────────────────────────────────────────

/** What `_zod.def` holds of the parts walked here. */
interface ZodDef {
  type: string;
  checks?: { _zod: { def: { check: string; minimum?: number; maximum?: number; abort?: boolean; error?: unknown } } }[];
  error?: unknown;
  coerce?: boolean;
  shape?: Record<string, ZodSchema>;
  catchall?: unknown;
  element?: ZodSchema;
  innerType?: ZodSchema;
  defaultValue?: unknown;
  values?: unknown[];
  entries?: Record<string, unknown>;
  discriminator?: string;
  unionFallback?: boolean;
  options?: ZodSchema[];
}

const defOf = (schema: ZodSchema): ZodDef => (schema as unknown as { _zod: { def: ZodDef } })._zod.def;

/** A value that is JSON as it stands, so the core holds the same thing. */
const isJson = (value: unknown): boolean => value !== undefined && JSON.stringify(JSON.parse(JSON.stringify(value))) === JSON.stringify(value);

/** The length checks, as `[kind, n]`; null for any other check, or one with its own words. */
function lengthChecks(def: ZodDef): [string, number][] | null {
  const checks: [string, number][] = [];
  for (const check of def.checks ?? []) {
    const { check: kind, minimum, maximum, abort, error } = check._zod.def;
    if (abort === true || error !== undefined) return null;
    if (kind === "min_length" && typeof minimum === "number") checks.push(["min", minimum]);
    else if (kind === "max_length" && typeof maximum === "number") checks.push(["max", maximum]);
    else return null;
  }
  return checks;
}

/** The schema as `zod.rs` reads it, or null where it has a part the core does not read. */
function zodNode(schema: ZodSchema): unknown {
  const def = defOf(schema);
  if (def.error !== undefined || def.coerce === true) return null;
  const inner = (): unknown => (def.innerType === undefined ? null : zodNode(def.innerType));
  switch (def.type) {
    case "object": {
      if (def.catchall !== undefined || (def.checks ?? []).length > 0 || def.shape === undefined) return null;
      const shape: [string, unknown][] = [];
      for (const [key, child] of Object.entries(def.shape)) {
        const node = zodNode(child);
        if (node === null) return null;
        shape.push([key, node]);
      }
      return { k: "object", shape };
    }
    case "string": {
      const checks = lengthChecks(def);
      return checks === null ? null : { k: "string", checks };
    }
    case "boolean":
      return (def.checks ?? []).length > 0 ? null : { k: "boolean" };
    case "literal": {
      const values = def.values ?? [];
      return values.every((value) => ["string", "number", "boolean"].includes(typeof value) || value === null) ? { k: "literal", values } : null;
    }
    case "enum": {
      const values = Object.values(def.entries ?? {});
      return values.every((value) => typeof value === "string") ? { k: "enum", values } : null;
    }
    case "array": {
      const checks = lengthChecks(def);
      const element = def.element === undefined ? null : zodNode(def.element);
      return checks === null || element === null ? null : { k: "array", element, checks };
    }
    case "optional":
    case "nullable": {
      const node = inner();
      return node === null ? null : { k: def.type, inner: node };
    }
    case "default": {
      const node = inner();
      const value = def.defaultValue;
      return node === null || !isJson(value) ? null : { k: "default", inner: node, value };
    }
    case "union": {
      if (typeof def.discriminator !== "string" || def.unionFallback === true || (def.checks ?? []).length > 0) return null;
      const options: unknown[] = [];
      for (const option of def.options ?? []) {
        const node = zodNode(option) as { k?: string; shape?: [string, { k?: string; values?: unknown[] }][] } | null;
        const tag = node?.shape?.find(([key]) => key === def.discriminator)?.[1];
        if (node?.k !== "object" || tag?.k !== "literal" || !(tag.values ?? []).every((value) => typeof value === "string")) return null;
        options.push(node);
      }
      return { k: "union", discriminator: def.discriminator, options };
    }
    default:
      return null;
  }
}

/** `schemas.json`, as the walk writes it. */
function packSchemasText(): string {
  const schemas: Record<string, unknown> = {};
  for (const [action, schema] of Object.entries(SCHEMAS_BY_ACTION)) {
    const wrapped = zodOutputSchema(schema);
    schemas[action] = { document: wrapped.toJsonSchema(), mayBeAbsent: wrapped.mayBeAbsent === true, zod: zodNode(schema) };
  }
  const file = {
    $comment:
      "The developer pack's output schemas (SCHEMAS_BY_ACTION) as data, for rust/eo-core/src/core/output_schemas (rust/W8.md R4). Written by apps/desktop/src/main/shell/ported.outputSchemas.test.ts with EO_UPDATE_PORTED=1; do not edit by hand.",
    schemas,
  };
  return JSON.stringify(file, null, 2) + "\n";
}

// ── The answers ──────────────────────────────────────────────────────────────────────────────

let handle: ReturnType<typeof openMigratedTestDb>;

beforeAll(() => {
  vi.spyOn(console, "warn").mockImplementation(() => {});
  handle = openMigratedTestDb();
});

afterAll(() => {
  handle.close();
});

const METHODS = new Set(["outputSchemaFor", "validateActionResult"]);

/** Where the core hands a call to Node: a result read by a schema it does not read (the assistant's is read since W8 C8a). */
function handedOn(method: string, args: Record<string, unknown>): boolean {
  return method === "validateActionResult" && String(args.action) === "scenario";
}

/** The scenarios' calls, the same call on the same rows kept once, a few of each answer. */
function gathered(file: string): Asked[] {
  const seen = new Set<string>();
  const groups = new Map<string, Asked[]>();
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (line.trim() === "") continue;
    const call = JSON.parse(line) as { method: string; args: Record<string, unknown>; answer: unknown; tables: Record<string, unknown[]> };
    if (!METHODS.has(call.method)) continue;
    const key = JSON.stringify([call.method, call.args, call.tables]);
    if (seen.has(key)) continue;
    seen.add(key);
    const answered = call.answer as { ok?: boolean } | null;
    const group = JSON.stringify([call.method, call.args.action, call.args.role, answered === null ? null : (answered.ok ?? "schema")]);
    groups.set(group, [...(groups.get(group) ?? []), { what: "", method: call.method, args: call.args, tables: call.tables }]);
  }
  return [...groups.values()].flatMap((calls) => calls.slice(0, PER_GROUP));
}

/** Results and questions the scenarios never send, on the rows of calls they did make. */
function madeHere(kept: Asked[]): Asked[] {
  const base = kept.find((call) => call.args.action === "implement" && (call.tables.items ?? []).length === 1);
  if (base === undefined) return [];
  const item = base.tables.items![0] as Record<string, unknown>;
  const types = (base.tables.item_types ?? []) as Record<string, unknown>[];
  const typeOf = (container: boolean) => types.find((type) => type.project_id === item.project_id && type.container === (container ? 1 : 0)) ?? types.find((type) => type.container === (container ? 1 : 0));
  const leaf = typeOf(false);
  const container = typeOf(true);
  const definition = (action: string, fields: Record<string, unknown>) => ({
    id: `01900000-0000-7000-8000-00000000d${action.length}1`,
    role: "implementer",
    action,
    description: "Checks the work.",
    results: JSON.stringify([
      { key: "pass", label: "Pass", meaning: "It works." },
      { key: "fail", label: "Fail", meaning: "It does not." },
    ]),
    fields: JSON.stringify(fields),
    created_at: 1,
    updated_at: 1,
  });
  const defined = {
    ...base.tables,
    action_definitions: [
      definition("qa", {
        type: "object",
        properties: {
          notes: { type: "string", maxLength: 5, description: "What was checked." },
          checks: { type: "array", minItems: 1, items: { type: "object", properties: { name: { type: "string", minLength: 1 }, passed: { type: "boolean" } }, required: ["name", "passed"], additionalProperties: false } },
          score: { type: ["integer", "null"], minimum: 0, maximum: 10 },
          level: { type: "string", enum: ["low", "high"] },
        },
        required: ["notes", "checks"],
      }),
    ],
  };
  const patterned = { ...base.tables, action_definitions: [definition("lint", { properties: { notes: { type: "string", pattern: "[" } } })] };
  const onType = (type: Record<string, unknown> | undefined) => (type === undefined ? base.tables : { ...base.tables, items: [{ ...item, type_id: type.id }] });
  const missing = { ...base.tables, items: [] };
  const asked = (what: string, method: string, args: Record<string, unknown>, tables: Record<string, unknown[]>, node?: true): Asked => ({ what, method, args, tables, ...(node ? { node } : {}) });
  const about = (action: string, role: string | null, raw?: unknown) => ({ itemId: item.id, action, role, ...(raw === undefined ? {} : { raw }), runId: "01900000-0000-7000-8000-0000000000f9" });
  const schema = (what: string, action: string, role: string | null, tables: Record<string, unknown[]>, node?: true) => asked(what, "outputSchemaFor", about(action, role), tables, node);
  const result = (what: string, action: string, role: string | null, raw: unknown, tables: Record<string, unknown[]> = base.tables, node?: true) =>
    asked(what, "validateActionResult", about(action, role, raw), tables, node);
  const implemented = { branch: "eo/SC-1", summary: "Done.", handoff: "Nothing else." };
  const checks = [{ name: "lint", passed: true }];
  return [
    // The pack's zod schemas, refused in zod's words.
    result("implement: a wrong type", "implement", "implementer", { ...implemented, branch: 3, tests_run: "yes" }),
    result("implement: a missing field", "implement", "implementer", { branch: "eo/SC-1", summary: "Done." }),
    result("implement: nested", "implement", "implementer", { ...implemented, replies: [{ comment_id: "", reply: 4 }, "x"] }),
    result("implement: not an object", "implement", "implementer", ["eo/SC-1"]),
    result("implement: an empty string", "implement", "implementer", { ...implemented, handoff: "" }),
    result("implement: an array for a string", "implement", "implementer", { ...implemented, handoff: [] }),
    result("implement: defaults put in, unknown keys dropped", "implement", "implementer", { ...implemented, extra: { a: 1 }, memoryUsed: ["m1"] }),
    result("implement: fenced", "implement", "implementer", "```json\n" + JSON.stringify(implemented) + "\n```"),
    result("implement: wrapped in outcome", "implement", "implementer", { outcome: implemented }),
    result("implement: a tag bled into a field", "implement", "implementer", { ...implemented, summary: "Done.\n</summary></invoke>" }),
    result("implement: emoji", "implement", "implementer", { ...implemented, branch: "😀" }),
    result("review: an enum missed", "review", "reviewer", { verdict: "reject", feedback: "No.", criteria_coverage: [{ criterion: "Works", result: "maybe" }], blocking_issues: ["It fails."] }),
    result("review: no blocking issue", "review", "reviewer", { verdict: "reject", feedback: "No.", criteria_coverage: [], blocking_issues: [] }),
    result("review: a discriminator missed", "review", "reviewer", { verdict: "meh", feedback: "Hmm." }),
    result("review: no discriminator", "review", "reviewer", { feedback: "Hmm." }),
    result("review: approved", "review", "reviewer", { verdict: "approve", feedback: "Fine.", pull_request_body: "Body" }),
    result("respond", "respond", "implementer", { message: "" }),
    result("interpret", "interpret", "system", { status: "acted", summary: "Retried.", retry: "no" }),
    result("plan_comment_response: nullable", "plan_comment_response", "implementer", { summary: "Plan.", comments: [{ comment_id: "c1", change: null, reply: "No change." }, { comment_id: "c2", change: "", reply: "x" }] }),
    result("review_plan", "review_plan", "reviewer", { verdict: "reject", feedback: "No.", blocking_issues: [""] }),
    ...["respond", "interpret", "plan_comment_response", "review_plan", "assist", "scenario", "clarify"].map((action) => schema(`${action}: its schema`, action, "system", base.tables)),
    // A leaf's refine is the clarify shape; a container's is the composed decomposition.
    schema("refine on a leaf", "refine", "system", onType(leaf)),
    result("refine on a leaf: too short", "refine", "system", { ready: true, understanding: "" }, onType(leaf)),
    result("refine on a leaf: not ready", "refine", "system", { ready: false, understanding: "Yes." }, onType(leaf)),
    schema("refine on a container", "refine", "system", onType(container)),
    result("refine on a container", "refine", "system", { children: [] }, onType(container)),
    // A decomposition's graph, past what the schema says (`validateRefineGraph`, W8 LA-2).
    ...(
      [
        ["a graph that holds", [[], [0], [0, 1]]],
        ["an index past the end", [[3], [], [1, 1]]],
        ["a child on itself", [[0]]],
        ["a cycle", [[2], [0], [1], []]],
      ] as const
    ).map(([what, edges]) =>
      result(
        `refine on a container: ${what}`,
        "refine",
        "system",
        { children: edges.map((depends_on, index) => ({ type: leaf?.slug ?? "story", title: `Part ${index}`, body: `Do part ${index}.`, acceptance_criteria: ["It works."], depends_on })) },
        onType(container),
      ),
    ),
    // A classification, composed from the project's types.
    schema("intake", "intake", "system", base.tables),
    result("intake: understood", "intake", "system", { type: container?.slug ?? "feature", ready: true, understanding: "Understood.", decisions: [] }),
    result("intake: no branch", "intake", "system", { type: "nope", ready: false }),
    result("intake: a leaf with no title", "intake", "system", { type: leaf?.slug ?? "story", ready: true, body: 3 }),
    // A role's own definition, held by ajv.
    schema("qa: a role's own definition", "qa", "implementer", defined),
    result("qa: passes, at five code points", "qa", "implementer", { result: "pass", summary: "Ok.", notes: "😀😀😀😀😀", checks, extra: 1 }, defined),
    result("qa: too long", "qa", "implementer", { result: "pass", summary: "Ok.", notes: "😀😀😀😀😀😀", checks }, defined),
    result("qa: a result not offered", "qa", "implementer", { result: "maybe", summary: "Ok.", notes: "x", checks }, defined),
    result("qa: missing fields", "qa", "implementer", { result: "pass" }, defined),
    result("qa: wrong types", "qa", "implementer", { result: 1, summary: null, notes: 5, checks: "all", score: 1.5, level: 3 }, defined),
    result("qa: nested", "qa", "implementer", { result: "fail", summary: "No.", notes: "x", checks: [{ name: "", passed: "yes", more: 1 }, 7], score: 11 }, defined),
    result("qa: fenced", "qa", "implementer", "```json\n" + JSON.stringify({ result: "pass", summary: "Ok.", notes: "x", checks }) + "\n```", defined),
    schema("qa, asked of another role", "qa", "reviewer", defined),
    // An action no role declares a schema for: nothing to hold the result to.
    schema("an action with no schema", "lint", "implementer", base.tables),
    result("an action with no schema", "lint", "implementer", { outcome: { lint: "Clean.</lint>" } }),
    // Where the core cannot vouch.
    schema("a definition outside the grammar", "lint", "implementer", patterned, true),
    result("a definition outside the grammar", "lint", "implementer", { result: "pass", summary: "x" }, patterned, true),
    result("assist's preprocess", "assist", "system", { message: "Hi." }, base.tables, true),
    // The core says the TypeScript's own throw (`requireItem`, rust/W8.md LD-1).
    schema("an item that is not there", "implement", "implementer", missing),
    result("an item that is not there", "implement", "implementer", implemented, missing),
  ];
}

/** What the cases on a trial are named by, so the recording's own are made again here. */
const ON_TRIAL = "a trial proposing actions";

/**
 * A trial whose draft proposes actions, laid over the installation's by the core since rust/W8.md
 * LE-2 (`registry_answers::item_definitions`), made on the rows of a call the scenarios made: an
 * action the trial leaves alone, the one it proposes (its schema, a result it reads and one it
 * refuses), and a proposal whose answer document the core cannot vouch ajv compiles, still Node's.
 */
function onTrial(kept: Asked[]): Asked[] {
  const base = kept.find((call) => call.args.action === "implement" && (call.tables.items ?? []).length === 1);
  const pipeline = (base?.tables.pipelines ?? [])[0] as Record<string, unknown> | undefined;
  if (base === undefined || pipeline === undefined) return [];
  const item = base.tables.items![0] as Record<string, unknown>;
  const proposing = (actions: unknown[]) => ({ ...base.tables, items: [{ ...item, trial_at: 1 }], pipelines: [{ ...pipeline, trial_at: 1, trial_actions: JSON.stringify(actions) }] });
  const audit = { role: "reviewer", action: "audit", description: "", results: [{ key: "ok", label: "OK", meaning: "" }], fields: {} };
  const trial = proposing([audit]);
  const noted = proposing([{ ...audit, results: [{ key: "ok", label: "OK", meaning: "Fine." }, { key: "no", label: "No", meaning: "Not fine." }], fields: { type: "object", properties: { notes: { type: "string", minLength: 2 } }, required: ["notes"] } }]);
  const unvouched = proposing([{ ...audit, fields: { properties: { notes: { type: "string", pattern: "[" } } } }]);
  const about = (action: string, role: string | null, raw?: unknown) => ({ itemId: item.id, action, role, ...(raw === undefined ? {} : { raw }), runId: "01900000-0000-7000-8000-0000000000f9" });
  const asked = (what: string, method: string, args: Record<string, unknown>, tables: Record<string, unknown[]>, node?: true): Asked => ({ what: `${ON_TRIAL}: ${what}`, method, args, tables, ...(node ? { node } : {}) });
  const implemented = { branch: "eo/SC-1", summary: "Done.", handoff: "Nothing else." };
  return [
    asked("implement", "outputSchemaFor", about("implement", "implementer"), trial),
    asked("implement", "validateActionResult", about("implement", "implementer", implemented), trial),
    asked("audit", "outputSchemaFor", about("audit", "reviewer"), trial),
    asked("audit, read", "validateActionResult", about("audit", "reviewer", { result: "ok", summary: "Fine." }), trial),
    asked("audit with notes", "outputSchemaFor", about("audit", "reviewer"), noted),
    asked("audit with notes, read", "validateActionResult", about("audit", "reviewer", { result: "no", summary: "Not yet.", notes: "Missing a test." }), noted),
    asked("audit with notes, refused", "validateActionResult", about("audit", "reviewer", { result: "maybe", notes: "x" }), noted),
    asked("audit, asked of another role", "outputSchemaFor", about("audit", "implementer"), noted),
    asked("a proposal outside the grammar", "outputSchemaFor", about("audit", "reviewer"), unvouched, true),
    asked("a proposal outside the grammar, read", "validateActionResult", about("audit", "reviewer", { result: "ok", summary: "x" }), unvouched, true),
  ];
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

describe("an action's output schema, as the core answers it", () => {
  it("declares the developer pack's schemas as the walk of its zod writes them", () => {
    const text = packSchemasText();
    if (process.env.EO_UPDATE_PORTED === "1") writeFileSync(PACK_SCHEMAS, text);
    expect(existsSync(PACK_SCHEMAS), `${PACK_SCHEMAS} is missing: run this test with EO_UPDATE_PORTED=1`).toBe(true);
    expect(readFileSync(PACK_SCHEMAS, "utf8"), "the developer pack's schemas changed: rerun with EO_UPDATE_PORTED=1, then apps/shell's cargo test").toBe(text);
    const written = JSON.parse(text) as { schemas: Record<string, { zod: unknown }> };
    // The ones every agent step's answer is read by, which the core must be able to read.
    for (const action of ["implement", "review", "respond", "interpret", "clarify", "plan_comment_response", "review_plan"]) {
      expect(written.schemas[action]?.zod, action).not.toBeNull();
    }
  });

  it("answers as the TypeScript backend's packAnswers does", () => {
    const capture = process.env.EO_REGISTRY_CAPTURE_FILE;
    const fixture = join(FIXTURES, FIXTURE);
    const asked: Asked[] =
      capture !== undefined && capture !== "" && process.env.EO_UPDATE_PORTED === "1"
        ? (() => {
            const kept = gathered(capture).map((call) => (handedOn(call.method, call.args) ? { ...call, node: true as const } : call));
            return [...kept, ...madeHere(kept), ...onTrial(kept)];
          })()
        : existsSync(fixture)
          ? (() => {
              const held = (JSON.parse(readFileSync(fixture, "utf8")) as { cases: Case[] }).cases
                .filter((one) => !one.what.startsWith(ON_TRIAL))
                .map(({ what, method, args, tables, node }) => ({ what, method, args, tables, ...(node ? { node } : {}) }));
              return [...held, ...onTrial(held)];
            })()
          : [];
    const { db } = handle;
    const packs = defaultPacks({ db });
    const folded = foldPacks(packs);
    useRegistry(folded.registry);
    const answers = registryAnswers({ db, packs, installed: folded });
    const counts = new Map<string, number>();
    const cases: Case[] = asked.map(({ what, method, args, tables, node }) => {
      const number = (counts.get(method) ?? 0) + 1;
      counts.set(method, number);
      load(db, tables);
      const answer = answers[`registry.${method}`]!;
      const named = what === "" ? `${method} ${String(args.action)} ${number}` : what;
      const marked = node ? { node } : {};
      try {
        const answered = answer(args);
        return { what: named, method, args, tables, ...marked, answer: answered === undefined ? null : answered };
      } catch (error) {
        return { what: named, method, args, tables, ...marked, thrown: error instanceof Error ? error.message : String(error) };
      }
    });
    expect(cases.some((one) => (one.answer as { ok?: boolean } | undefined)?.ok === false)).toBe(true);
    holdTo(FIXTURE, { tables: REGISTRY_TABLES, cases });
  });
});
