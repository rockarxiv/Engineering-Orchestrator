import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { actionAnswerDocument, jsonSchemaOutputSchema, type JsonSchemaDocument } from "@eo/core";
import { describe, it, vi } from "vitest";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The core's JSON Schema judge (rust/eo-core/src/core/output_schemas/ajv, W8 LD-3) against what
 * `jsonSchemaOutputSchema` answers: whether a document compiles, ajv's message where it throws,
 * and the issues `parse` reports for each value held to it — in ajv's order and words, a missing
 * property at the property.
 *
 * The documents: every schema the gallery's packs carry (`schemasByAction`, current and
 * history), every document the developer pack declares (`schemas.json`), the answer documents a
 * few action definitions make (`actionAnswerDocument`), and cases made here for each keyword ajv
 * gives code to and each way a document is refused (not JSON Schema, a dialect EO does not read,
 * an empty `enum`, `nullable` without `type`, the retired `id`, a `$ref` that names nothing).
 * Each is held to the values it names and to a few of every type, and each value's issues are
 * recorded, or the message of what `parse` throws: a reference that comes back to the same value
 * fills ajv's stack, and `patternProperties` after a failed branch can set a name on nothing.
 *
 * A case the judge leaves to the backend (`Compiled::Unknown`) is marked `node`: a dynamic or recursive reference compiled both before and after its
 * anchor, or to an anchor set below the root beside `unevaluated*`, or beside an embedded `$id`
 * (`dynamic.rs` says why), `unevaluated*` where ajv's tracking
 * of what was evaluated crosses into a function of its own or reads past what is followed here,
 * a pattern with a property escape (`\p{…}`), a reference into a meta-schema (a pointer
 * or an anchor) or to one beside dynamic keywords.
 * apps/shell's `tests/ported/ajv_judge.rs` replays them.
 */
vi.mock("electron", () => {
  throw new Error("The JSON Schema judge loaded Electron.");
});

const FIXTURE = "ported-ajv-judge.json";
const GALLERY = join(import.meta.dirname, "../../../resources/gallery");
const PACK_SCHEMAS = join(import.meta.dirname, "../../../../../rust/eo-pack-developer/src/output_schemas/schemas.json");

/** Values shaped like schemas, most of which a meta-schema refuses somewhere. */
const SCHEMA_VALUES: unknown[] = [
  { type: "string", minLength: 1 },
  { type: "strin" },
  { type: ["string", 3] },
  { minLength: -1, maxItems: 1.5, required: ["a", "a"] },
  { properties: { a: { type: 5 }, b: true, c: { items: { enum: [] } } } },
  { $defs: { x: { $ref: 3 } }, anyOf: [], allOf: [{}, false, "x"] },
  { items: [{ type: "string" }], prefixItems: {}, contains: { minimum: "0" } },
  { $id: "#frag", $anchor: "1a", $dynamicRef: 2, $schema: 4 },
  { if: { const: 1 }, then: { pattern: 7 }, else: null, not: [] },
  { format: 1, contentMediaType: 2, title: [], default: { anything: 1 }, examples: "x" },
  { unevaluatedProperties: 1, dependentRequired: { a: ["b", 1] }, propertyNames: { maxLength: "2" } },
  { definitions: { a: 1 }, dependencies: { a: 1, b: ["c"] }, additionalItems: 2, $recursiveRef: 1 },
  { enum: [1, 1], uniqueItems: "yes", multipleOf: 0, exclusiveMinimum: true },
];

/** Every value is also held to one of each type. */
const PROBES: unknown[] = [null, true, 0, 1.5, -3, "", "text", [], [1, "a"], {}, { a: 1 }];

interface Made {
  what: string;
  document: unknown;
  values?: unknown[];
  node?: true;
  /**
   * The root's `$async` is truthy: `parse` passes every value, and the promise ajv returns
   * rejects for one the document refuses, with nobody to catch it. Only the values the same
   * document without any `$async` accepts are held to it.
   */
  async?: true;
}

interface Case {
  what: string;
  document: unknown;
  node?: true;
  /** Made at random: the core may leave it to the backend. */
  generated?: true;
  thrown?: string;
  results?: Result[];
}

/** A value held to a document: the issues `parse` reports, or the message of what it throws. */
type Result = { value: unknown; issues: unknown[] } | { value: unknown; throws: string };

const DIALECT = "https://json-schema.org/draft/2020-12/schema";
const D07 = "http://json-schema.org/draft-07/schema#";
const D19 = "https://json-schema.org/draft/2019-09/schema";
const X = "https://x.org/a/r.json";

const MADE: Made[] = [
  // Booleans and the empty document.
  { what: "true", document: true },
  { what: "false", document: false },
  { what: "the empty document", document: {} },
  { what: "not an object", document: 3 },
  { what: "a list", document: [] },
  { what: "null", document: null },
  // Types.
  { what: "each type", document: { type: "string" }, values: ["a"] },
  { what: "an integer", document: { type: "integer" }, values: [1, 1.0, 1.5, 1e21] },
  { what: "a number", document: { type: "number" }, values: [1, -0.5] },
  { what: "the null type", document: { type: "null" } },
  { what: "a boolean", document: { type: "boolean" } },
  { what: "an array type", document: { type: "array" } },
  { what: "an object type", document: { type: "object" } },
  { what: "a type union", document: { type: ["string", "null"] }, values: ["a", null, 2] },
  { what: "a type union with a group keyword", document: { type: ["string", "integer"], minLength: 2, minimum: 3 }, values: ["a", 1, 4, "abc", 2.5] },
  { what: "nullable", document: { type: "string", nullable: true }, values: [null, "a", 1] },
  { what: "nullable without type", document: { nullable: true } },
  { what: "nullable false on a null type", document: { type: "null", nullable: false } },
  // Numbers.
  {
    what: "number bounds",
    document: { type: "number", minimum: 1, maximum: 10, exclusiveMinimum: 0, exclusiveMaximum: 9 },
    values: [0, 1, 5, 9, 10, 11],
  },
  { what: "multipleOf", document: { multipleOf: 0.5 }, values: [1, 1.25, "a", 3] },
  { what: "multipleOf a third", document: { multipleOf: 3 }, values: [9, 10, 0] },
  { what: "number bounds without a type", document: { minimum: 2, maximum: 3 }, values: [1, 4, "zz", 2.5] },
  // Strings.
  { what: "string lengths", document: { type: "string", minLength: 2, maxLength: 3 }, values: ["a", "ab", "abcd", "😀😀", "😀😀😀😀", "é"] },
  { what: "a pattern", document: { type: "string", pattern: "^[a-z]+-\\d{2,}$" }, values: ["ab-12", "AB-12", "ab-1", "x-123"] },
  { what: "an unanchored pattern", document: { pattern: "b" }, values: ["abc", "xyz", 3] },
  { what: "a pattern with a class and a dot", document: { pattern: "^[\\w.-]+@[^\\s]+$" }, values: ["a.b@c", "a b@c", "a@b\nc"] },
  { what: "a pattern over code points", document: { pattern: "^.$" }, values: ["😀", "ab", "\n"] },
  { what: "a pattern with a lookahead", document: { pattern: "^(?=a)" }, values: ["ab", "ba", ""] },
  { what: "a pattern with a back reference", document: { pattern: "(a)\\1" }, values: ["aa", "ab", "baab"] },
  { what: "a password pattern", document: { type: "string", pattern: "^(?=.*\\d)(?=.*[a-z])(?!.*\\s).{6,}$" }, values: ["abc123", "abcdef", "abc 123", "a1"] },
  { what: "a pattern with lookbehinds", document: { pattern: "(?<=\\$)\\d+(?<!0)$" }, values: ["$10", "$12", "12", "x$3"] },
  { what: "a pattern with a named back reference", document: { pattern: "^(?<q>[\"'])[^\"']*\\k<q>$" }, values: ["'a'", "\"a'", "\"\"", "'"] },
  { what: "a pattern with a back reference before its group", document: { pattern: "^\\k<a>(?<a>x)$" }, values: ["x", "xx"] },
  { what: "a pattern with a back reference in a lookbehind", document: { pattern: "(?<=(a)\\1)b" }, values: ["aab", "ab", "b"] },
  { what: "a pattern with a capture cleared by a repeat", document: { pattern: "^(?:(a)|b)+\\1$" }, values: ["aba", "ab", "abb", "a"] },
  { what: "a pattern with \\B", document: { pattern: "\\Bb\\B" }, values: ["abc", "b", "ab", "a b c"] },
  { what: "a pattern with a lazy repeat and a lookahead", document: { pattern: "^a+?(?=a*$)\\b" }, values: ["aaa", "a", "ab"] },
  { what: "a pattern with an empty repeat", document: { pattern: "^(?:a?(?=b))*b$" }, values: ["b", "ab", "aab"] },
  { what: "patternProperties with a lookahead", document: { patternProperties: { "^(?!x-)": { type: "number" } }, additionalProperties: false }, values: [{ a: 1, "x-b": 2 }, { a: "s" }, { "x-": 1 }] },
  { what: "propertyNames with a back reference", document: { propertyNames: { pattern: "^(\\w)\\1" } }, values: [{ aa: 1, bb: 2 }, { ab: 1 }] },
  { what: "a pattern with a long text", document: { pattern: "^(?:(a)|b)*\\1$" }, values: ["ab".repeat(5_000) + "a", "ab".repeat(5_000)] },
  { what: "a pattern with a property escape", document: { pattern: "^\\p{L}+$" }, values: ["abc"], node: true },
  { what: "an invalid pattern", document: { pattern: "(" }, node: true },
  { what: "format is not read", document: { type: "string", format: "email" }, values: ["not an email"] },
  { what: "an unknown format", document: { format: "nonsense" }, values: [1] },
  // Values.
  { what: "const", document: { const: { a: [1, 2] } }, values: [{ a: [1, 2] }, { a: [2, 1] }, { a: [1, 2], b: 1 }] },
  { what: "const null", document: { const: null }, values: [null, 0] },
  { what: "enum", document: { enum: ["a", 1, null, { b: true }] }, values: ["a", 1, 1.0, null, { b: true }, "b"] },
  { what: "an empty enum", document: { enum: [] } },
  { what: "enum not a list", document: { enum: "a" } },
  { what: "a typed enum", document: { type: "string", enum: ["a", "b"] }, values: ["a", "c", 1] },
  // Applicators.
  { what: "not", document: { not: { type: "string" } }, values: ["a", 1] },
  { what: "anyOf", document: { anyOf: [{ type: "string" }, { type: "number", minimum: 3 }] }, values: ["a", 4, 2, null] },
  { what: "oneOf", document: { oneOf: [{ type: "integer" }, { type: "number", minimum: 2 }] }, values: [1, 3, 2.5, 1.5, "a"] },
  { what: "allOf", document: { allOf: [{ type: "object", required: ["a"] }, { required: ["b"] }] }, values: [{ a: 1, b: 2 }, { a: 1 }, {}, 3] },
  { what: "if then else", document: { if: { type: "string" }, then: { minLength: 2 }, else: { type: "number" } }, values: ["a", "ab", 1, null] },
  { what: "if without then", document: { if: { type: "string" }, else: { type: "number" } }, values: ["a", null] },
  { what: "then without if", document: { then: { type: "number" } }, values: ["a"] },
  // Arrays.
  { what: "items", document: { type: "array", items: { type: "integer" }, minItems: 1, maxItems: 3 }, values: [[], [1], [1, "a", 2.5], [1, 2, 3, 4]] },
  { what: "prefixItems", document: { prefixItems: [{ type: "string" }, { type: "number" }], items: false }, values: [["a", 1], ["a", "b"], ["a", 1, 2], [1]] },
  { what: "prefixItems then items", document: { prefixItems: [{ type: "string" }], items: { type: "number" } }, values: [["a", 1, 2], ["a", "b"]] },
  { what: "contains", document: { contains: { type: "string" } }, values: [[1, "a"], [1, 2], []] },
  { what: "contains with bounds", document: { contains: { type: "string" }, minContains: 2, maxContains: 3 }, values: [["a"], ["a", "b"], ["a", "b", "c", "d"], [1]] },
  { what: "minContains zero", document: { contains: { type: "string" }, minContains: 0 }, values: [[], [1]] },
  { what: "uniqueItems of scalars", document: { type: "array", items: { type: "number" }, uniqueItems: true }, values: [[1, 2, 1], [1, 2, 3], [3, 3, 3]] },
  { what: "uniqueItems of anything", document: { uniqueItems: true }, values: [[{ a: 1 }, { a: 1 }], [[1], [2]], [1, "1"], ["a", "b", "a"]] },
  { what: "items false", document: { items: false }, values: [[], [1]] },
  // Objects.
  {
    what: "properties and required",
    document: { type: "object", properties: { a: { type: "string" }, b: { type: "integer" } }, required: ["a", "b"] },
    values: [{ a: "x", b: 1 }, { a: 1 }, { b: "y" }, { a: "x", b: 1, c: null }],
  },
  {
    what: "additionalProperties false",
    document: { type: "object", properties: { a: { type: "string" } }, additionalProperties: false },
    values: [{ a: "x" }, { a: "x", b: 1, c: 2 }],
  },
  {
    what: "additionalProperties a schema",
    document: { properties: { a: true }, patternProperties: { "^x-": { type: "number" } }, additionalProperties: { type: "string" } },
    values: [{ a: 1, "x-a": 1, b: "s" }, { "x-b": "s", c: 2 }],
  },
  {
    what: "additionalProperties over many properties",
    document: {
      properties: Object.fromEntries(Array.from({ length: 10 }, (_, index) => [`p${index}`, { type: "number" }])),
      additionalProperties: false,
    },
    values: [{ p1: 1, p9: 2 }, { p1: "a", q: 1 }],
  },
  { what: "patternProperties", document: { patternProperties: { "^[0-9]+$": { type: "string" } } }, values: [{ "1": "a", "2": 3, x: 3 }] },
  { what: "propertyNames", document: { propertyNames: { maxLength: 2 } }, values: [{ ab: 1, abc: 2, abcd: 3 }, { a: 1 }] },
  { what: "object sizes", document: { minProperties: 1, maxProperties: 2 }, values: [{}, { a: 1 }, { a: 1, b: 2, c: 3 }] },
  { what: "dependentRequired", document: { dependentRequired: { a: ["b", "c"] } }, values: [{ a: 1 }, { a: 1, b: 2, c: 3 }, { b: 1 }] },
  { what: "dependentSchemas", document: { dependentSchemas: { a: { required: ["b"] } } }, values: [{ a: 1 }, { a: 1, b: 2 }] },
  { what: "dependencies", document: { dependencies: { a: ["b"], c: { required: ["d"] } } }, values: [{ a: 1, c: 2 }, { a: 1, b: 2, c: 3, d: 4 }] },
  { what: "nested paths", document: { properties: { list: { items: { properties: { "a/b~c": { type: "number" } }, required: ["need"] } } } }, values: [{ list: [{ "a/b~c": "x" }, {}] }] },
  { what: "required twice", document: { required: ["a", "a"] } },
  { what: "a required that is not a list", document: { required: "a" } },
  { what: "a property named like Object.prototype", document: { properties: { constructor: { type: "string" } } }, values: [{}, { constructor: "x" }, { constructor: 1 }] },
  { what: "inherited: every method's name", document: { properties: Object.fromEntries(["constructor", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__", "hasOwnProperty", "isPrototypeOf", "propertyIsEnumerable", "toLocaleString", "toString", "valueOf"].map((name) => [name, { type: "object" }])) }, values: [{}, { valueOf: {} }] },
  { what: "inherited: const, enum and null", document: { properties: { toString: { const: null }, valueOf: { enum: [null, 1] }, constructor: { type: "null" }, hasOwnProperty: { type: ["null", "string"] }, isPrototypeOf: { type: "string", nullable: true } } }, values: [{}, { toString: null, valueOf: 1, constructor: null }] },
  { what: "inherited: a type's own group", document: { properties: { toString: { type: "string", minLength: 2 }, valueOf: { type: "object", required: ["a"] }, constructor: { minimum: 3, items: false } } }, values: [{}, { toString: "a", valueOf: {} }] },
  { what: "inherited: applicators", document: { properties: { toString: { anyOf: [{ type: "string" }, { not: { type: "number" } }] }, valueOf: { oneOf: [{}, { type: "array" }] }, constructor: { not: {} }, hasOwnProperty: { if: { type: "null" }, then: false, else: { const: 1 } }, isPrototypeOf: { allOf: [{ type: "boolean" }, { enum: [true] }] } } }, values: [{}, { constructor: 1 }] },
  { what: "inherited: a reference", document: { $defs: { s: { type: "string" } }, properties: { toString: { $ref: "#/$defs/s" }, valueOf: { $ref: "#" } } }, values: [{}, { valueOf: { toString: "a" } }, { valueOf: { valueOf: {} } }] },
  { what: "inherited: beside required and unevaluatedProperties", document: { required: ["constructor"], properties: { constructor: { type: "integer" } }, unevaluatedProperties: false }, values: [{}, { constructor: 1, a: 2 }] },
  { what: "inherited: nested", document: { properties: { a: { properties: { toLocaleString: { type: "string" } } } } }, values: [{ a: {} }, { a: [] }, { a: { toLocaleString: "x" } }] },
  { what: "inherited: draft-07", document: { $schema: D07, properties: { constructor: { type: "string" } } }, values: [{}] },
  { what: "required names an inherited property", document: { required: ["toString"] }, values: [{}, { toString: 1 }] },
  // A reference to a meta-schema ajv registers: its own compiled function for that document, as
  // the instance made it. Each is held to schema-shaped values the meta-schema refuses.
  { what: "a $ref to a meta-schema", document: { $ref: "https://json-schema.org/draft/2020-12/schema" }, values: SCHEMA_VALUES },
  { what: "meta: the meta-schema with a trailing #", document: { properties: { s: { $ref: "https://json-schema.org/draft/2020-12/schema#" } } }, values: SCHEMA_VALUES.map((s) => ({ s })) },
  { what: "meta: another name for it", document: { items: { $ref: "http://json-schema.org/schema" } }, values: [SCHEMA_VALUES] },
  { what: "meta: a vocabulary", document: { $ref: "https://json-schema.org/draft/2020-12/meta/applicator" }, values: SCHEMA_VALUES },
  { what: "meta: the validation vocabulary", document: { $ref: "https://json-schema.org/draft/2020-12/meta/validation", required: ["type"] }, values: SCHEMA_VALUES },
  { what: "meta: core beside other keywords", document: { type: "object", $ref: "https://json-schema.org/draft/2020-12/meta/core", properties: { x: { type: "string" } } }, values: SCHEMA_VALUES },
  { what: "meta: inside anyOf", document: { anyOf: [{ type: "string" }, { $ref: "https://json-schema.org/draft/2020-12/schema" }] }, values: SCHEMA_VALUES },
  { what: "meta: relative to a root id", document: { $id: "https://json-schema.org/draft/2020-12/x", $ref: "schema" }, values: SCHEMA_VALUES },
  { what: "meta: a root id that is the meta-schema's", document: { $id: "https://json-schema.org/draft/2020-12/schema", type: "string" }, values: ["s", 1] },
  { what: "meta: a root id that is a vocabulary's", document: { $id: "https://json-schema.org/draft/2020-12/meta/core", type: "string" }, values: ["s", 1] },
  { what: "meta: a nested id among them", document: { $defs: { a: { $id: "https://json-schema.org/draft/2020-12/y", type: "string" } }, $ref: "https://json-schema.org/draft/2020-12/y" }, values: ["s", 1] },
  { what: "meta: a nested id that takes the other name", document: { $defs: { a: { $id: "http://json-schema.org/schema", type: "number" } }, items: { $ref: "http://json-schema.org/schema" } }, values: [[1, "s"]] },
  { what: "meta: from an async root", document: { $async: true, properties: { s: { $ref: "https://json-schema.org/draft/2020-12/schema" } } }, values: [{ s: { type: "string" } }], async: true },
  { what: "meta: from a target compiled apart", document: { $defs: { t: { properties: { s: { $ref: "https://json-schema.org/draft/2020-12/schema" }, n: { $ref: "#/$defs/t" } } } }, $ref: "#/$defs/t" }, values: SCHEMA_VALUES.map((s) => ({ n: { s } })) },
  { what: "meta: an ambiguous meta id beside its own", document: { $id: "https://x.org/a.json", $defs: { a: { $id: "https://json-schema.org/draft/2020-12/schema", type: "string" } }, $ref: "https://json-schema.org/draft/2020-12/schema" }, values: ["s", 1] },
  { what: "meta: another dialect's", document: { $ref: "https://json-schema.org/draft/2019-09/schema" } },
  { what: "meta: draft-07's from 2020-12", document: { $ref: "http://json-schema.org/draft-07/schema#" } },
  { what: "meta: a page nobody registers", document: { $ref: "https://json-schema.org/draft/2020-12/nothing" } },
  { what: "meta: a pointer into it", document: { $ref: "https://json-schema.org/draft/2020-12/meta/validation#/$defs/simpleTypes" } },
  { what: "meta: a pointer to a reference inside it", document: { properties: { n: { $ref: "https://json-schema.org/draft/2020-12/meta/validation#/properties/minLength" } } }, values: [{ n: 2 }, { n: -1 }, { n: 1.5 }, { n: "2" }] },
  { what: "meta: a pointer to an object of schemas", document: { type: "object", properties: { s: { $ref: "https://json-schema.org/draft/2020-12/meta/validation#/$defs/stringArray" } } }, values: [{ s: ["a", "b"] }, { s: ["a", "a"] }, { s: [1] }, { s: "a" }] },
  { what: "meta: a pointer into 2019-09's", document: { $schema: D19, items: { $ref: "https://json-schema.org/draft/2019-09/meta/validation#/$defs/nonNegativeIntegerDefault0" } }, values: [[0, 3], [-1], [true]] },
  { what: "meta: a pointer into draft-07's", document: { $schema: D07, properties: { t: { $ref: "http://json-schema.org/draft-07/schema#/definitions/simpleTypes" }, u: { $ref: "http://json-schema.org/draft-07/schema#/definitions/nonNegativeIntegerDefault0" } } }, values: [{ t: "integer", u: 0 }, { t: "int" }, { u: -2 }] },
  { what: "meta: a pointer into draft-07's that is not there", document: { $schema: D07, properties: { u: { $ref: "http://json-schema.org/draft-07/schema#/definitions/positiveIntegerDefault0" } } } },
  { what: "meta: a pointer into it beside unevaluatedProperties", document: { properties: { a: true }, $ref: "https://json-schema.org/draft/2020-12/meta/validation#/$defs/simpleTypes", unevaluatedProperties: false }, values: [{ a: 1 }, { b: 1 }, "x"] },
  { what: "meta: a pointer to a schema of items beside unevaluatedItems", document: { $ref: "https://json-schema.org/draft/2020-12/meta/validation#/$defs/stringArray", unevaluatedItems: false }, values: [["a"], [1], ["a", "a"]] },
  { what: "meta: a pointer to a reference beside unevaluatedProperties", document: { properties: { a: true }, allOf: [{ $ref: "https://json-schema.org/draft/2020-12/meta/validation#/properties/minLength" }], unevaluatedProperties: false }, values: [{ a: 1 }, { a: 1, b: 2 }, 3, -1] },
  { what: "meta: a pointer to object schemas beside unevaluatedProperties", document: { $ref: "https://json-schema.org/draft/2020-12/meta/core#/properties/$vocabulary", unevaluatedProperties: false }, values: [{ "https://x": true }, { "https://x": 1 }, {}] },
  { what: "meta: a pointer to its dynamic reference", document: { $ref: "https://json-schema.org/draft/2020-12/meta/applicator#/properties/items" }, node: true },
  { what: "meta: a pointer that is not there", document: { $ref: "https://json-schema.org/draft/2020-12/meta/validation#/$defs/nothing" } },
  { what: "meta: a pointer through a name every object has", document: { $ref: "https://json-schema.org/draft/2020-12/meta/validation#/$defs/constructor" }, node: true },
  { what: "meta: an anchor in it", document: { $ref: "https://json-schema.org/draft/2020-12/schema#meta" }, node: true },
  { what: "meta: beside a dynamic anchor", document: { $dynamicAnchor: "meta", properties: { s: { $ref: "https://json-schema.org/draft/2020-12/schema" }, t: { $dynamicRef: "#meta" } } }, node: true },
  { what: "meta: beside unevaluatedProperties", document: { $ref: "https://json-schema.org/draft/2020-12/schema", unevaluatedProperties: false }, node: true },
  { what: "meta: 2019-09's from 2019-09", document: { $schema: D19, items: { $ref: "https://json-schema.org/draft/2019-09/schema" } }, values: [SCHEMA_VALUES] },
  { what: "meta: a 2019-09 vocabulary", document: { $schema: D19, $ref: "https://json-schema.org/draft/2019-09/meta/applicator" }, values: SCHEMA_VALUES },
  { what: "meta: 2020-12's from 2019-09", document: { $schema: D19, $ref: "https://json-schema.org/draft/2020-12/schema" } },
  { what: "meta: draft-07's from draft-07", document: { $schema: D07, properties: { s: { $ref: "http://json-schema.org/draft-07/schema#" } } }, values: SCHEMA_VALUES.map((s) => ({ s })) },
  { what: "meta: another name for draft-07's", document: { $schema: D07, $ref: "http://json-schema.org/schema" }, values: SCHEMA_VALUES },
  { what: "meta: draft-07's without the #", document: { $schema: D07, items: { $ref: "http://json-schema.org/draft-07/schema" } }, values: [SCHEMA_VALUES] },
  // What a value meets in more than one place.
  { what: "a float multipleOf", document: { multipleOf: 0.1 }, values: [0.3, 0.7, 1.1, 0.35, 1e-7] },
  { what: "const ignores key order", document: { const: { a: 1, b: [1, { c: 2 }] } }, values: [{ b: [1, { c: 2 }], a: 1 }, { a: 1, b: [1, { c: 3 }] }] },
  { what: "uniqueItems of objects in any key order", document: { uniqueItems: true }, values: [[{ a: 1, b: 2 }, { b: 2, a: 1 }], [1, 1.0], [null, null], [[], {}]] },
  {
    what: "anyOf inside properties",
    document: { type: "object", properties: { v: { anyOf: [{ type: "string", maxLength: 1 }, { type: "array", items: { type: "integer" } }] } } },
    values: [{ v: "ab" }, { v: [1, "x"] }, { v: 3 }, { v: "a" }],
  },
  {
    what: "oneOf of objects",
    document: { oneOf: [{ properties: { kind: { const: "a" } }, required: ["kind"] }, { properties: { kind: { const: "b" }, n: { type: "number" } }, required: ["kind", "n"] }] },
    values: [{ kind: "a" }, { kind: "b", n: 1 }, { kind: "b" }, { kind: "c" }, {}],
  },
  {
    what: "a discriminated shape",
    document: {
      type: "object",
      required: ["verdict"],
      properties: { verdict: { enum: ["approve", "reject"] } },
      if: { properties: { verdict: { const: "reject" } } },
      then: { required: ["reasons"], properties: { reasons: { type: "array", minItems: 1, items: { type: "string", minLength: 1 } } } },
    },
    values: [{ verdict: "approve" }, { verdict: "reject" }, { verdict: "reject", reasons: [""] }, { verdict: "maybe" }],
  },
  { what: "large numbers", document: { type: "integer", maximum: 9007199254740991 }, values: [9007199254740991, 1e300, -1e300, 0.1] },
  { what: "every keyword on an absent group", document: { minLength: 1, minItems: 1, minProperties: 1, minimum: 1 }, values: ["", [], {}, 0, null] },
  // References.
  {
    what: "a $ref to $defs",
    document: { $defs: { name: { type: "string", minLength: 1 } }, properties: { a: { $ref: "#/$defs/name" }, b: { type: "array", items: { $ref: "#/$defs/name" } } } },
    values: [{ a: "", b: ["x", 1] }, { a: "y" }],
  },
  { what: "a $ref beside other keywords", document: { $defs: { n: { type: "number" } }, $ref: "#/$defs/n", minimum: 3 }, values: [1, 4, "a"] },
  { what: "a $ref to the root", document: { type: "object", properties: { next: { $ref: "#" } } }, values: [{ next: { next: 1 } }, { next: {} }] },
  { what: "a $ref to definitions", document: { definitions: { a: { type: "boolean" } }, items: { $ref: "#/definitions/a" } }, values: [[true, 1]] },
  { what: "a $ref with an escaped pointer", document: { $defs: { "a/b": { type: "null" } }, $ref: "#/$defs/a~1b" }, values: [null, 1] },
  { what: "a $ref into properties", document: { properties: { a: { type: "integer" }, b: { $ref: "#/properties/a" } } }, values: [{ a: 1, b: "x" }] },
  { what: "a $ref that names nothing", document: { $ref: "#/$defs/missing" } },
  { what: "a $ref elsewhere", document: { $ref: "https://example.com/schema" } },
  { what: "an $id", document: { $id: "https://example.com/a", type: "string" }, values: ["a"] },
  { what: "an $anchor", document: { $defs: { a: { $anchor: "x", type: "string" } }, $ref: "#x" }, values: ["a", 1] },
  { what: "a $dynamicRef that calls itself", document: { $dynamicRef: "#meta" }, values: [1] },
  // Dynamic references, as ajv runs them: to the root where the root sets the anchor, to the
  // function the reference runs in where nothing does.
  { what: "dynamic: a tree", document: { $dynamicAnchor: "node", type: "object", properties: { value: { type: "number" }, children: { type: "array", items: { $dynamicRef: "#node" } } } }, values: [{ value: 1, children: [{ value: 2, children: [] }, { value: "x" }] }, { children: [3] }] },
  { what: "dynamic: a tree extended through $ref", document: { $dynamicAnchor: "node", $ref: "#/$defs/tree", properties: { extra: { type: "string" } }, $defs: { tree: { $dynamicAnchor: "node", properties: { children: { items: { $dynamicRef: "#node" } } } } } }, values: [{ children: [{ extra: 1, children: [{ extra: "y" }, { extra: false }] }] }] },
  { what: "dynamic: no anchor, so the root", document: { type: "object", required: ["b"], properties: { a: { $dynamicRef: "#nothing" } } }, values: [{ a: {} }, { a: { a: 1, b: 2 }, b: 1 }, { a: 3 }] },
  { what: "dynamic: no anchor, so the function it runs in", document: { type: "object", $ref: "#/$defs/t", $defs: { t: { required: ["v"], properties: { next: { $dynamicRef: "#x" } } } } }, values: [{ v: 1, next: {} }, { v: 1, next: { v: 2, next: 5 } }, { next: [] }] },
  { what: "dynamic: both references in one schema", document: { $dynamicAnchor: "a", properties: { p: { $dynamicRef: "#a", $recursiveRef: "#", minProperties: 2 } }, required: ["q"] }, values: [{ q: 1, p: { x: 1 } }, { p: { q: 1, r: 2 } }] },
  { what: "dynamic: a $recursiveAnchor root in 2020-12", document: { $recursiveAnchor: true, items: { $recursiveRef: "#" }, maxItems: 2 }, values: [[[1, 2, 3]], [[], [[1], 2, 3]]] },
  // An anchor set below the root: marked as ajv compiles, set as the validation runs, first come.
  { what: "dynamic: an anchor set elsewhere", document: { $defs: { a: { $dynamicAnchor: "x", type: "string" } }, items: { $dynamicRef: "#x" } }, values: [[[1]], [1, [2, "s"]]] },
  { what: "dynamic: an anchor compiled first through $ref", document: { $ref: "#/$defs/a", items: { $dynamicRef: "#x" }, $defs: { a: { $dynamicAnchor: "x", type: ["array", "string"] } } }, values: [["s", 1, []], [["x"]]] },
  { what: "dynamic: an anchor in a property run first", document: { properties: { a: { $dynamicAnchor: "x", type: "string" }, b: { $dynamicRef: "#x" } } }, values: [{ a: "s", b: 1 }, { b: 1 }, { b: { b: 2 } }, { a: "s", b: "t" }] },
  { what: "dynamic: an anchor in a property run after", document: { properties: { b: { $dynamicRef: "#x" }, a: { $dynamicAnchor: "x", type: "string" } } }, values: [{ a: "s", b: 1 }, { b: { a: 1 } }] },
  { what: "dynamic: an anchor below the root, the root's first", document: { $dynamicAnchor: "x", required: ["r"], properties: { a: { $dynamicAnchor: "x", type: "string" }, b: { $dynamicRef: "#x" } } }, values: [{ r: 1, a: "s", b: {} }, { r: 1, b: { a: 1 } }] },
  { what: "dynamic: an anchor in anyOf", document: { anyOf: [{ $dynamicAnchor: "x", type: "number" }, { type: "object", properties: { n: { $dynamicRef: "#x" } } }] }, values: [1, { n: 2 }, { n: "s" }, { n: { n: "t" } }] },
  { what: "dynamic: an anchor under items", document: { items: { $dynamicAnchor: "x", type: ["array", "number"], items: { $dynamicRef: "#x" } } }, values: [[1, [2, [3, "s"]]], [[["s"]]]] },
  { what: "dynamic: a recursive anchor below the root in 2019-09", document: { $schema: D19, properties: { a: { $recursiveAnchor: true, type: "object", properties: { n: { $recursiveRef: "#" } } } } }, values: [{ a: { n: { n: 1 } } }, { a: { n: {} } }] },
  { what: "dynamic: an anchor below the root beside unevaluatedProperties", document: { properties: { a: { $dynamicAnchor: "x" }, b: { $dynamicRef: "#x" } }, unevaluatedProperties: false }, node: true },
  { what: "dynamic: beside an embedded $id", document: { $dynamicAnchor: "x", $defs: { a: { $id: "https://x.org/a.json", type: "string" } }, items: { $dynamicRef: "#x" } }, node: true },
  { what: "dynamic: a reference that is not a fragment", document: { $dynamicRef: "meta" } },
  { what: "dynamic: a $recursiveAnchor that is not a boolean", document: { $recursiveAnchor: "x" } },
  { what: "dynamic: a $recursiveRef that is not a string", document: { properties: { a: { $recursiveRef: 1 } } } },
  { what: "dynamic: after a refusal earlier in the same schema", document: { $dynamicRef: "x", $ref: "#/$defs/missing" } },
  { what: "dynamic: a refusal in a reference compiled first", document: { $ref: "#/$defs/a", items: { $dynamicRef: "y" }, $defs: { a: { $dynamicRef: "z" } } } },
  { what: "unevaluatedProperties", document: { unevaluatedProperties: false }, values: [{ a: 1 }] },
  // `$async`: a truthy root makes `validate` async, and `parse` reads its promise as a pass.
  { what: "$async: a root that is async", document: { $async: true, type: "object", properties: { a: { type: "string" } }, required: ["a"] }, values: [{ a: "x" }, { a: 1 }, {}], async: true },
  { what: "$async: a truthy number", document: { $async: 1, minimum: 2 }, values: [3, 1], async: true },
  { what: "$async: false is not async", document: { $async: false, type: "string" }, values: ["a", 1] },
  { what: "$async: an empty string is not async", document: { $async: "", maximum: 1 }, values: [0, 2] },
  { what: "$async: a document ajv refuses", document: { $async: true, enum: [] } },
  { what: "$async: a document the meta-schema refuses", document: { $async: true, type: "strin" } },
  { what: "$async: with unevaluatedProperties", document: { $async: true, properties: { a: {} }, unevaluatedProperties: false }, values: [{ a: 1 }, { b: 1 }], async: true },
  { what: "$async: draft-07", document: { $schema: D07, $async: true, type: "number" }, values: [1, "x"], async: true },
  { what: "$async: 2019-09", document: { $schema: D19, $async: "yes", items: { type: "string" } }, values: [["a"], [1]], async: true },
  // Below the root, each function ajv compiles is async by its own top's `$async`.
  { what: "$async: below the root, alone", document: { properties: { a: { $async: true } } }, values: [{ a: 1 }] },
  { what: "$async: below the root, with a rule", document: { properties: { a: { $async: true, type: "string" } } } },
  { what: "$async: below the root, with $comment", document: { properties: { a: { $async: true, $comment: "x" } } } },
  { what: "$async: below the root, with a title", document: { properties: { a: { $async: true, title: "x" } } }, values: [{ a: 1 }] },
  { what: "$async: below the root, with an $id", document: { properties: { a: { $async: true, $id: "https://x.org/a" } } }, values: [{ a: 1 }] },
  { what: "$async: below the root, false", document: { properties: { a: { $async: false, type: "string" } } }, values: [{ a: 1 }] },
  { what: "$async: below the root, a string", document: { properties: { a: { $async: "yes", type: "string" } } } },
  { what: "$async: below the root, under not", document: { not: { $async: true, type: "string" } } },
  { what: "$async: below the root, in an unused $defs entry", document: { $defs: { s: { $async: true, type: "string" } } }, values: [1] },
  { what: "$async: below the root, draft-07", document: { $schema: D07, properties: { a: { $async: true, type: "string" } } } },
  { what: "$async: below an async root", document: { $async: true, properties: { a: { $async: true, type: "string" } } }, values: [{ a: "x" }], async: true },
  { what: "$async: beside a reference inlined", document: { $async: true, $defs: { s: { type: "string" } }, $ref: "#/$defs/s" }, values: ["x"], async: true },
  { what: "$async: beside a reference compiled apart", document: { $async: true, $defs: { s: { $ref: "#/$defs/t" }, t: { type: "string" } }, $ref: "#/$defs/s" }, values: ["x"], async: true },
  { what: "$async: a function compiled apart holding one", document: { $async: true, $defs: { s: { $ref: "#/$defs/t", properties: { q: { $async: true, type: "string" } } }, t: { type: "object" } }, $ref: "#/$defs/s" } },
  { what: "$async: a reference inlined from a sync root", document: { $defs: { s: { $async: true, type: "string" } }, $ref: "#/$defs/s" } },
  { what: "$async: a reference to an async function from a sync root", document: { $defs: { s: { $async: true, type: "string", $ref: "#/$defs/t" }, t: { minLength: 1 } }, properties: { p: { $ref: "#/$defs/s" } } } },
  { what: "$async: a reference to an async function from an async root", document: { $async: true, $defs: { s: { $async: true, type: "string", $ref: "#/$defs/t" }, t: { minLength: 1 } }, properties: { p: { $ref: "#/$defs/s" } } }, values: [{ p: "x" }], async: true },
  { what: "$async: a reference through a ref-only $async", document: { $defs: { s: { $async: true, $ref: "#/$defs/t" }, t: { type: "string" } }, $ref: "#/$defs/s" }, values: ["x", 1] },
  { what: "$async: an async root referring to itself", document: { $async: true, type: "object", properties: { a: { $ref: "#" } } }, values: [{ a: {} }], async: true },
  { what: "$async: a sync function compiled apart referring to an async root", document: { $async: true, $defs: { s: { $ref: "#/$defs/t", properties: { b: { $ref: "#" } } }, t: { type: "object" } }, properties: { a: { $ref: "#/$defs/s" } } } },
  { what: "$async: a sync function under an id referring to an async root", document: { $id: X, $async: true, $defs: { s: { $ref: "#/$defs/t", properties: { b: { $ref: "#" } } }, t: { type: "object" } }, properties: { a: { $ref: "#/$defs/s" } } }, values: [{ a: { b: {} } }], async: true },
  { what: "$async: a root that is false beside a reference", document: { $async: false, $ref: "#/$defs/s", $defs: { s: { type: "string" } } }, values: ["x", 1] },
  // What `Ajv2020` tracks of the properties and items a context evaluated, for `unevaluated*`.
  { what: "unevaluated: properties named", document: { properties: { a: {} }, unevaluatedProperties: false }, values: [{ a: 1 }, { a: 1, b: 2, c: 3 }, JSON.parse('{"constructor":1,"toString":2,"__proto__":3}')] },
  { what: "unevaluated: as a schema", document: { properties: { a: {} }, unevaluatedProperties: { type: "string", minLength: 2 } }, values: [{ a: 1, b: "x", c: "yy", d: 3 }] },
  { what: "unevaluated: true and {}", document: { allOf: [{ unevaluatedProperties: true }, { unevaluatedProperties: {} }], unevaluatedItems: true }, values: [{ a: 1 }, [1]] },
  { what: "unevaluated: patternProperties, inherited names", document: { patternProperties: { "^a": {} }, unevaluatedProperties: false }, values: [JSON.parse('{"a1":1,"constructor":2,"toString":3,"__proto__":4,"b":5}')] },
  { what: "unevaluated: patternProperties failing still evaluates", document: { patternProperties: { "^a": { type: "string" } }, unevaluatedProperties: false }, values: [{ a: 1, b: 2 }] },
  { what: "unevaluated: additionalProperties", document: { properties: { a: {} }, additionalProperties: { type: "number" }, unevaluatedProperties: false }, values: [{ a: 1, b: "x" }] },
  { what: "unevaluated: allOf", document: { allOf: [{ properties: { a: {} } }, { properties: { b: { type: "string" } } }], unevaluatedProperties: false }, values: [{ a: 1, b: 2, c: 3 }] },
  { what: "unevaluated: anyOf, the passing branches", document: { anyOf: [{ properties: { a: {} }, required: ["a"] }, { properties: { b: {} }, required: ["b"] }], unevaluatedProperties: false }, values: [{ a: 1, b: 2, c: 3 }, { a: 1, b: 2 }, { b: 2, a: 1 }, { c: 1 }] },
  { what: "unevaluated: anyOf, a failing branch loses what came first", document: { properties: { x: {} }, anyOf: [{ properties: { a: {} }, required: ["q"] }, { type: "object" }], unevaluatedProperties: false }, values: [{ x: 1, a: 2 }] },
  { what: "unevaluated: anyOf before allOf", document: { allOf: [{ properties: { a: {} } }], anyOf: [{ properties: { b: {} }, required: ["q"] }, { type: "object" }], unevaluatedProperties: false }, values: [{ a: 1, b: 2 }] },
  { what: "unevaluated: anyOf, a failing branch's patternProperties", document: { anyOf: [{ patternProperties: { "^a": { type: "string" } } }, { required: ["zz"] }], unevaluatedProperties: false }, values: [{ a: 1, b: 2 }, { a: "x", zz: 1 }] },
  { what: "unevaluated: anyOf of named variables", document: { anyOf: [{ patternProperties: { "^a": {} }, required: ["a"] }, { patternProperties: { "^b": {} } }], unevaluatedProperties: false }, values: [JSON.parse('{"a":1,"b":2,"c":3,"constructor":4}'), { b: 1, c: 2 }] },
  { what: "unevaluated: oneOf, until a second passes", document: { oneOf: [{ properties: { a: {} } }, { properties: { b: {} } }, { properties: { c: {} } }], unevaluatedProperties: false }, values: [{ a: 1, b: 1, c: 1 }] },
  { what: "unevaluated: oneOf, the one that passes", document: { oneOf: [{ properties: { a: {} }, required: ["a"] }, { properties: { b: {} }, required: ["b"] }], unevaluatedProperties: false }, values: [{ b: 1, c: 1 }, { a: 1, b: 1 }, { c: 1 }] },
  { what: "unevaluated: oneOf with an always-valid branch", document: { oneOf: [{ properties: { a: {} }, required: ["a"] }, true], unevaluatedProperties: false }, values: [{ a: 1, b: 2 }, { b: 2 }] },
  { what: "unevaluated: if and then", document: { if: { required: ["a"] }, then: { properties: { b: {} } }, unevaluatedProperties: false }, values: [{ a: 1, b: 2, c: 3 }, { b: 2, c: 3 }] },
  { what: "unevaluated: if's own, then and else", document: { if: { properties: { a: { const: 1 } } }, then: { properties: { t: {} } }, else: { properties: { e: {} }, required: ["z"] }, unevaluatedProperties: false }, values: [{ a: 1, t: 1, e: 1 }, { a: 2, t: 1, e: 1 }, { a: 2, e: 1, z: 1 }] },
  { what: "unevaluated: if without then or else", document: { if: { properties: { a: {} } }, then: true, unevaluatedProperties: false }, values: [{ a: 1 }] },
  { what: "unevaluated: dependentSchemas where present and passing", document: { dependentSchemas: { a: { properties: { b: {} } }, c: { properties: { d: {} }, required: ["z"] } }, unevaluatedProperties: false }, values: [{ a: 1, b: 1 }, { b: 1 }, { c: 1, d: 1 }, JSON.parse('{"constructor":1,"x":2}')] },
  { what: "unevaluated: 2019-09 dependencies as schemas", document: { $schema: D19, dependencies: { a: { properties: { b: {} } }, c: ["a"] }, unevaluatedProperties: false }, values: [{ a: 1, b: 1, c: 1 }, { b: 1 }] },
  { what: "unevaluated: an inlined $ref", document: { $defs: { base: { properties: { a: {} } } }, allOf: [{ $ref: "#/$defs/base" }], properties: { b: {} }, unevaluatedProperties: false }, values: [{ a: 1, b: 2, c: 3 }] },
  { what: "unevaluated: a $ref beside it", document: { $defs: { base: { properties: { a: {} } } }, $ref: "#/$defs/base", unevaluatedProperties: false }, values: [{ a: 1, c: 3 }] },
  { what: "unevaluated: nested contexts", document: { properties: { x: { properties: { a: {} }, unevaluatedProperties: false } }, allOf: [{ properties: { b: {} }, unevaluatedProperties: false }] }, values: [{ x: { a: 1, z: 2 }, b: 1 }] },
  { what: "unevaluated: type before the object's group", document: { type: "object", anyOf: [{ required: ["q"] }], unevaluatedProperties: false }, values: ["x", { q: 1, r: 2 }] },
  { what: "unevaluated: errors in order", document: { type: "object", required: ["a"], properties: { a: { type: "string" } }, unevaluatedProperties: { type: "number" }, minProperties: 3 }, values: [{ a: 1, b: "x", c: 2 }] },
  { what: "unevaluated: items past prefixItems", document: { prefixItems: [{ type: "string" }], unevaluatedItems: false }, values: [["a"], ["a", 1, 2], [1]] },
  { what: "unevaluated: items as a schema", document: { prefixItems: [{}], unevaluatedItems: { type: "number" } }, values: [["a", 1, "b", 2]] },
  { what: "unevaluated: items after items", document: { prefixItems: [{}], items: { type: "number" }, unevaluatedItems: false }, values: [["a", 1, "b"]] },
  { what: "unevaluated: items after contains", document: { contains: { type: "number" }, unevaluatedItems: false }, values: [[1, "a"], ["a"]] },
  { what: "unevaluated: items, contains ignored", document: { prefixItems: [{}], contains: { type: "number" }, minContains: 0, unevaluatedItems: false }, values: [[1, "a"]] },
  { what: "unevaluated: items, contains always valid", document: { contains: true, unevaluatedItems: false }, values: [[1, 2]] },
  { what: "unevaluated: items, the longer tuple", document: { prefixItems: [{}], allOf: [{ prefixItems: [{}, {}, {}] }], unevaluatedItems: false }, values: [[1, 2, 3, 4]] },
  { what: "unevaluated: items as true from anyOf", document: { anyOf: [{ items: { type: "number" } }, { type: "string" }], unevaluatedItems: false }, values: [[1, 2, 3], [1], ["a"]] },
  { what: "unevaluated: items, a failing branch", document: { anyOf: [{ prefixItems: [{ type: "string" }] }, { type: "string" }], unevaluatedItems: false }, values: [[1, 2], ["a", 2]] },
  { what: "unevaluated: items, a tuple before anyOf", document: { prefixItems: [{}], anyOf: [{ prefixItems: [{}, {}] }, true], unevaluatedItems: false }, values: [[1, 2, 3]] },
  { what: "unevaluated: items as a schema after anyOf", document: { anyOf: [{ items: { type: "number" } }, { type: "string" }], unevaluatedItems: { type: "string" } }, values: [[1, 2]], node: true },
  { what: "unevaluated: beside a reference compiled apart", document: { $defs: { a: { $ref: "#/$defs/b" }, b: { properties: { x: {} } } }, allOf: [{ $ref: "#/$defs/a" }], unevaluatedProperties: false }, values: [{ x: 1 }, { x: 1, y: 2 }] },
  { what: "unevaluated: beside an $id", document: { $id: X, $defs: { b: { $id: "b.json", properties: { x: {} } } }, $ref: "b.json", unevaluatedProperties: false }, values: [{ x: 1 }, { x: 1, y: 2 }] },
  // ajv throws (`Cannot set properties of undefined`) where patternProperties sets a name on what
  // a branch that did not pass left unassigned, with or without unevaluated keywords.
  { what: "tracking: patternProperties after then", document: { if: { required: ["a"] }, then: { patternProperties: { "^b": {} } }, patternProperties: { "^c": {} } }, values: [{ c: 1 }, { a: 1, c: 1 }, { b: 1 }] },
  { what: "tracking: patternProperties after anyOf", document: { anyOf: [{ required: ["a"], properties: { a: {} } }, { required: ["b"] }], patternProperties: { "^c": {} } }, values: [{ b: 1, c: 1 }, { a: 1, c: 1 }, { b: 1 }, { b: 1, d: 1 }] },
  { what: "tracking: patternProperties after anyOf, the first key a pattern matches", document: { anyOf: [{ required: ["a"], properties: { a: {} } }, { required: ["b"] }], patternProperties: { "^c": { type: "string" }, "^c2": false } }, values: [{ b: 1, c2: 2, c: 1 }, { b: 1, "1": 0, c: "x" }, { b: 1, d: 1, c2: "y" }] },
  { what: "tracking: patternProperties after an anyOf that evaluated all", document: { anyOf: [{ additionalProperties: { type: "number" } }, { required: ["zz"] }], patternProperties: { "^a": {} } }, values: [{ a: 1 }, { a: "s", zz: 1 }] },
  { what: "tracking: patternProperties after oneOf", document: { oneOf: [{ properties: { a: { type: "string" } }, required: ["a"] }, { required: ["b"] }], patternProperties: { "^[a-c]": { type: "number" } } }, values: [{ b: 1, c: 1 }, { a: "x", c: 1 }, { a: 1, b: 2 }] },
  { what: "tracking: patternProperties after an error", document: { type: "object", required: ["z"], anyOf: [{ required: ["a"], properties: { a: {} } }, { required: ["b"] }], patternProperties: { "^b": { type: "string" } } }, values: [{ b: 1 }, { a: 1, b: 2 }] },
  { what: "tracking: patternProperties whose key needs quoting", document: { anyOf: [{ required: ["a"], properties: { a: {} } }, { required: ["b"] }], patternProperties: { "'": {} } }, values: [{ b: 1, "it's": 1 }, { b: 1, ["x'".repeat(60)]: 1 }] },
  { what: "tracking: patternProperties in a property, 2019-09", document: { $schema: D19, properties: { p: { anyOf: [{ required: ["a"], properties: { a: {} } }, { required: ["b"] }], patternProperties: { "^c": {} } } } }, values: [{ p: { b: 1, c: 1 } }, { p: { b: 1 } }] },
  { what: "tracking: patternProperties after anyOf, draft-07", document: { $schema: D07, anyOf: [{ required: ["a"], properties: { a: {} } }, { required: ["b"] }], patternProperties: { "^c": {} } }, values: [{ b: 1, c: 1 }] },
  { what: "tracking: patternProperties after dependentSchemas", document: { dependentSchemas: { d: { properties: { e: {} }, required: ["x"] } }, anyOf: [{ properties: { a: {} }, required: ["a"] }, true], patternProperties: { "^c": {} } }, values: [{ d: 1, c: 1 }, { a: 1, c: 1 }] },
  { what: "tracking: patternProperties beside anyOf of required alone", document: { anyOf: [{ required: ["a"] }, { required: ["b"] }], patternProperties: { "^c": { type: "string" } } }, values: [{ b: 1, c: 1 }] },
  // A reference that comes back to the same value runs until JavaScript's stack is full, and
  // `parse` throws; one that comes back only for some values throws only for those.
  { what: "cycle: through properties to the same value", document: { $defs: { t: { type: "object", properties: { a: { $ref: "#/$defs/t" } }, anyOf: [{ $ref: "#/$defs/t" }, true] } }, $ref: "#/$defs/t" }, values: [{}, { a: {} }] },
  { what: "cycle: only where a property is there", document: { $defs: { t: { properties: { a: { $ref: "#/$defs/u" } } }, u: { allOf: [{ $ref: "#/$defs/u" }], minimum: 1 } }, $ref: "#/$defs/t" }, values: [{}, { b: 1 }, { a: 2 }] },
  { what: "cycle: inside not", document: { $defs: { n: { not: { $ref: "#/$defs/n" } } }, properties: { x: { $ref: "#/$defs/n" } } }, values: [{ y: 1 }, { x: 1 }] },
  { what: "cycle: inside if", document: { $defs: { c: { if: { $ref: "#/$defs/c" }, then: { type: "string" } } }, items: { $ref: "#/$defs/c" } }, values: [[], [1]] },
  { what: "cycle: after an error", document: { $defs: { e: { required: ["q"], properties: { z: { $ref: "#/$defs/z" } } }, z: { $ref: "#/$defs/zz" }, zz: { minLength: 3, allOf: [{ $ref: "#/$defs/z" }] } }, $ref: "#/$defs/e" }, values: [{ z: "a" }, { q: 1 }] },
  // Without `allErrors` (inside `not` and an `if`'s condition), ajv's code stops at the first
  // keyword that fails, and a dynamic reference leaves the rest of the group for any value unrun.
  { what: "dynamic: a reference inside not leaves the anchor after it unrun", document: { $schema: D19, items: { properties: { a: { $recursiveRef: "#" } } }, not: { items: { properties: { a: { $recursiveAnchor: true, $dynamicRef: "#n" } } } } }, values: [[{ a: {} }], [{ a: 1 }], []] },
  { what: "dynamic: a reference inside not leaves anyOf after it unrun", document: { $dynamicAnchor: "r", properties: { p: { not: { $dynamicRef: "#r", anyOf: [{ $ref: "#/properties/p" }] } } } }, values: [{ p: 1 }, { p: { p: 1 } }, {}] },
  { what: "dynamic: a recursion inside not after a failed property is never reached", document: { not: { properties: { a: { $dynamicAnchor: "k", $dynamicRef: "#m" }, c: { $dynamicRef: "#k" } } } }, values: [{ a: [], c: true }, { c: true }] },
  { what: "not: a failed keyword stops the rest of its group", document: { not: { minItems: 3, items: { $ref: "#/not" } } }, values: [[[]], [1, 2, 3], [[1, 2, 3]]] },
  { what: "not: a failed group stops the groups after it", document: { not: { type: "object", required: ["a"], properties: { b: { not: { const: 1 } } } } }, values: [{ b: 1 }, { a: 1, b: 1 }, { a: 1, b: 2 }, 1] },
  { what: "if: a failed item stops the loop over them", document: { if: { items: { type: "number" } }, then: { minItems: 2 }, else: { maxItems: 1 } }, values: [[1, 2], ["a", 2], [1], ["a"]] },
  { what: "not: a function it calls keeps allErrors", document: { $defs: { d: { required: ["b"] } }, anyOf: [{ not: { $recursiveRef: "#" }, $ref: "#/$defs/d" }] }, values: [{}, { b: 1 }] },
  { what: "draft-07: anyOf with a branch that always passes compiles nothing", document: { $schema: D07, not: { anyOf: [{ $async: true, type: "string" }, {}] } }, values: [1, "a"] },
  { what: "draft-07: a reference under such an anyOf is never compiled", document: { $schema: D07, $async: true, definitions: { d: { anyOf: [{ $async: true }, { $ref: "#" }] }, f: { $async: true, $ref: "#/definitions/d" } }, $ref: "#/definitions/f" } },
  { what: "cycle: a dynamic reference to the root", document: { $dynamicAnchor: "r", properties: { k: { $dynamicRef: "#r" } }, anyOf: [{ $dynamicRef: "#r" }, true] }, values: [{}, { k: 1 }] },
  { what: "cycle: a recursion over the data that ends", document: { $defs: { list: { type: "array", items: { $ref: "#/$defs/list" } } }, $ref: "#/$defs/list" }, values: [[[[]]], [[1]]] },
  { what: "a reference cycle", document: { $defs: { a: { $ref: "#/$defs/b" }, b: { $ref: "#/$defs/a" } }, $ref: "#/$defs/a" } },
  // `$id` and anchors, registered as `getSchemaRefs` registers them and resolved as `resolveRef`
  // resolves them against the base each schema is compiled with.
  { what: "$id: the root's own", document: { $id: X, type: "string" }, values: [1] },
  { what: "$id: a $ref to the root by its id", document: { $id: X, type: "object", properties: { self: { $ref: X } } }, values: [{ self: { self: 1 } }] },
  { what: "$id: a $ref of # beside the root's id", document: { $id: X, type: "object", properties: { self: { $ref: "#" } } }, values: [{ self: 1 }] },
  { what: "$id: a nested document by a relative $ref", document: { $id: X, $defs: { b: { $id: "b.json", type: "string" } }, $ref: "b.json" }, values: [1, "a"] },
  { what: "$id: a nested document by its absolute URI", document: { $id: X, $defs: { b: { $id: "b.json", type: "string" } }, $ref: "https://x.org/a/b.json" }, values: [1] },
  { what: "$id: a nested document's trailing #", document: { $id: X, $defs: { b: { $id: "b.json#", type: "string" } }, $ref: "b.json" }, values: [1] },
  { what: "$id: a relative $ref that names nothing", document: { $id: X, $defs: { b: { $id: "b.json", type: "string" } }, $ref: "c.json" } },
  { what: "$id: a root id ending in # and a $ref elsewhere", document: { $id: `${X}#`, $ref: "nope.json" } },
  { what: "$id: an absolute $ref the document does not hold", document: { $id: X, $ref: "https://example.com/other" } },
  { what: "$id: an absolute-path $ref", document: { $id: X, $defs: { c: { $id: "/c.json", type: "null" } }, properties: { c: { $ref: "/c.json" } } }, values: [{ c: 1 }] },
  { what: "$id: a nested id with no id at the root", document: { $defs: { b: { $id: "https://y.org/b.json", type: "string" } }, $ref: "https://y.org/b.json" }, values: [1] },
  { what: "$id: an unregistered URI with no id at the root", document: { $defs: { b: { $id: "https://y.org/b.json", type: "string" } }, $ref: "https://y.org/c.json" } },
  { what: "$id: a pointer resolved against a nested document", document: { $id: X, $defs: { b: { $id: "b.json", $defs: { n: { type: "integer" } }, type: "object", properties: { v: { $ref: "#/$defs/n" } } } }, $ref: "b.json" }, values: [{ v: "x" }, { v: 1 }] },
  { what: "$id: a sibling resolved against a nested document's directory", document: { $id: X, $defs: { a: { $id: "sub/a.json", type: "object", properties: { p: { $ref: "c.json" } } }, c: { $id: "sub/c.json", type: "integer" } }, $ref: "sub/a.json" }, values: [{ p: "x" }] },
  { what: "$id: a pointer from the root into a nested document", document: { $id: X, $defs: { b: { $id: "b.json", $defs: { n: { type: "integer", minimum: 2 } } } }, properties: { v: { $ref: "b.json#/$defs/n" } } }, values: [{ v: 1 }] },
  { what: "$id: a pointer through properties keeps its base", document: { $id: X, properties: { a: { $id: "a.json", type: "string" }, b: { $ref: "#/properties/a" } } }, values: [{ a: 1, b: 2 }] },
  { what: "$id: a property named $id", document: { $id: X, type: "object", properties: { $id: { type: "string" }, b: { $ref: "#/properties/$id" } } }, values: [{ $id: 1, b: 2 }] },
  { what: "$id: an empty nested $id", document: { $defs: { a: { $id: "", type: "string" } }, $ref: "#/$defs/a" }, values: [1] },
  { what: "$id: a nested $id with a fragment (2020-12 refuses it)", document: { $id: X, $defs: { b: { $id: "b.json#frag" } } } },
  { what: "$id: the same id twice", document: { $defs: { b: { $id: "https://y.org/b.json" }, c: { $id: "https://y.org/b.json" } } } },
  { what: "$id: a nested id that is the root's", document: { $id: X, $defs: { b: { $id: X } } } },
  { what: "$id: an id inside prefixItems is not registered", document: { prefixItems: [{ $id: "https://y.org/p.json", type: "string" }], $ref: "https://y.org/p.json" } },
  { what: "$id: an id under an unknown keyword is registered", document: { $id: X, "x-parts": { $id: "part.json", type: "integer" }, properties: { p: { $ref: "part.json" } } }, values: [{ p: "x" }] },
  { what: "$id: nested documents three deep", document: { $id: X, $defs: { b: { $id: "b/", $defs: { c: { $id: "c.json", $defs: { d: { $id: "d.json", type: "boolean" } } } } } }, properties: { d: { $ref: "b/d.json" }, c: { $ref: "https://x.org/a/b/c.json" } } }, values: [{ d: 1, c: 1 }] },
  { what: "$id: required and errors inside a nested document", document: { $id: X, $defs: { item: { $id: "item.json", type: "object", properties: { n: { type: "integer" } }, required: ["n"] } }, type: "array", items: { $ref: "item.json" } }, values: [[{}, { n: "x" }, { n: 1 }]] },
  { what: "$anchor: with an id at the root", document: { $id: X, $defs: { b: { $anchor: "foo", type: "integer" } }, $ref: "#foo" }, values: ["s"] },
  { what: "$anchor: in a nested document", document: { $id: X, $defs: { b: { $id: "b.json", $anchor: "foo", type: "integer" } }, $ref: "b.json#foo" }, values: ["s"] },
  { what: "$anchor: one that names nothing", document: { $id: X, $defs: { b: { $anchor: "foo" } }, $ref: "#bar" } },
  { what: "$anchor: one with no id anywhere that names nothing", document: { $defs: { b: { $anchor: "foo" } }, $ref: "#bar" } },
  { what: "$anchor: an invalid one", document: { $defs: { b: { $anchor: "1foo", type: "integer" } } } },
  { what: "$anchor: the same anchor twice", document: { $defs: { a: { $anchor: "foo", type: "string" }, b: { $anchor: "foo", type: "integer" } } } },
  { what: "$anchor: the same anchor twice under an id", document: { $id: X, $defs: { a: { $anchor: "foo", type: "string" }, b: { $anchor: "foo", type: "integer" } } } },
  { what: "$anchor: in draft-07, registered all the same", document: { $schema: D07, $id: X, definitions: { b: { $anchor: "foo", type: "integer" } }, $ref: "#foo" }, values: ["s"] },
  { what: "$id: draft-07, an anchor spelled as an $id", document: { $schema: D07, $id: X, definitions: { b: { $id: "#foo", type: "integer" } }, $ref: "#foo" }, values: ["s"] },
  { what: "$id: draft-07, definitions and a relative $ref", document: { $schema: D07, $id: X, definitions: { s: { $id: "s.json", type: "string", minLength: 2 } }, properties: { a: { $ref: "s.json" } } }, values: [{ a: "x" }] },
  { what: "$id: 2019-09 with an anchor", document: { $schema: D19, $id: X, $defs: { b: { $anchor: "foo", type: "integer" } }, properties: { a: { $ref: "#foo" } } }, values: [{ a: "s" }] },
  { what: "$id: a nested document whose root is only a $ref", document: { $id: X, $defs: { b: { $id: "b.json", $defs: { c: { type: "integer" } }, $ref: "#/$defs/c" } }, $ref: "b.json" }, node: true },
  { what: "$id: a $defs entry named $id", document: { $id: X, $defs: { $id: { type: "string" } }, properties: { a: { $ref: "#/$defs/$id" } } }, node: true },
  { what: "$id: an upper-case host", document: { $id: "https://X.org/a/r.json", type: "string" }, values: [1] },
  { what: "$id: an upper-case host named by a reference", document: { $id: "HTTPS://X.ORG/a/r.json", $defs: { c: { $id: "c.json", type: "null" } }, properties: { a: { $ref: "https://x.org/a/c.json" } } }, values: [{ a: 1 }] },
  { what: "$id: a reference with dot segments", document: { $id: X, $defs: { c: { $id: "c.json", type: "null" } }, $ref: "../a/c.json" }, values: [1] },
  { what: "$id: a nested id with dot segments", document: { $id: X, $defs: { c: { $id: "./x/../c.json", type: "null" } }, $ref: "c.json" }, values: [1] },
  { what: "$id: a reference with a query", document: { $id: X, $ref: "c.json?x=1" } },
  { what: "$id: a nested id with a query", document: { $id: X, $defs: { c: { $id: "c.json?v=1", type: "null" } }, $ref: "c.json?v=1" }, values: [1] },
  { what: "$id: a default port", document: { $id: "https://x.org:443/a/r.json", $defs: { c: { $id: "c.json", type: "null" } }, $ref: "https://x.org/a/c.json" }, values: [1] },
  { what: "$id: another port", document: { $id: "https://x.org:8443/a/r.json", $defs: { c: { $id: "c.json", type: "null" } }, $ref: "c.json" }, values: [1] },
  { what: "$id: a percent-encoded path", document: { $id: "https://x.org/%7euser/r.json", $defs: { c: { $id: "c%2ejson", type: "null" } }, $ref: "https://x.org/~user/c%2Ejson" }, values: [1] },
  { what: "$id: a host not in ASCII", document: { $id: "https://bücher.example/r.json", $defs: { c: { $id: "c.json", type: "null" } }, $ref: "https://xn--bcher-kva.example/c.json" }, values: [1] },
  { what: "$id: a urn", document: { $id: "urn:eo:check", $defs: { s: { type: "string" } }, properties: { a: { $ref: "#/$defs/s" }, b: { $ref: "urn:eo:check#/$defs/s" } } }, values: [{ a: 1, b: 2 }] },
  { what: "$id: a urn nested", document: { $id: "urn:eo:outer", $defs: { s: { $id: "urn:eo:inner", type: "string" } }, properties: { a: { $ref: "urn:eo:inner" } } }, values: [{ a: 1 }] },
  { what: "$id: a urn in capitals", document: { $id: "URN:EO:Check", $defs: { s: { type: "string" } }, $ref: "urn:eo:Check#/$defs/s" }, values: [1] },
  { what: "$id: a urn:uuid", document: { $id: "urn:uuid:F81D4FAE-7DEC-11D0-A765-00A0C91E6BF6", $defs: { s: { type: "string" } }, $ref: "#/$defs/s" }, values: [1] },
  { what: "$id: a relative id at the root", document: { $id: "schemas/r.json", $defs: { c: { $id: "c.json", type: "null" } }, $ref: "schemas/c.json" }, values: [1] },
  { what: "$id: a relative id at the root climbing out", document: { $id: "r.json", $defs: { c: { $id: "../c.json", type: "null" } }, $ref: "../c.json" }, values: [1] },
  { what: "$id: a scheme fast-uri refuses", document: { $id: "1a:b", type: "string" } },
  { what: "$id: a urn with no name", document: { $id: "urn:", type: "string" } },
  { what: "$id: a nested id with a host fast-uri refuses", document: { $id: X, $defs: { c: { $id: "//exa mple/c.json" } } } },
  { what: "$id: a nested id with malformed percent-encoding", document: { $id: X, $defs: { c: { $id: "c%zz.json" } } } },
  { what: "$ref: a reference with malformed percent-encoding", document: { $id: X, $ref: "c%zz.json" } },
  { what: "$ref: a reference with a host fast-uri refuses", document: { $id: X, $ref: "//exa mple/c.json" } },
  { what: "$ref: a pointer with a space", document: { $id: X, $defs: { "a b": { type: "string" } }, $ref: "#/$defs/a b" }, values: [1] },
  { what: "$ref: no id, a pointer with a space", document: { $defs: { "a b": { type: "string" } }, $ref: "#/$defs/a b" }, values: [1] },
  { what: "$ref: no id, a pointer escaped", document: { $defs: { a: { type: "string" } }, properties: { p: { $ref: "#/%24defs/%61" } } }, values: [{ p: 1 }] },
  { what: "$ref: no id, a relative reference", document: { $defs: { a: { type: "string" } }, $ref: "a.json" } },
  { what: "$ref: no id, an upper-case absolute reference", document: { $ref: "HTTPS://Example.com/x" } },
  { what: "$ref: no id, a urn", document: { $ref: "urn:eo:nothing" } },
  { what: "$ref: no id, an empty fragment", document: { $defs: { a: { type: "string" } }, properties: { p: { $ref: "#" } }, type: "object" }, values: [{ p: 1 }, { p: { p: "x" } }] },
  { what: "$ref: no id, a malformed reference", document: { $ref: "c%zz" } },
  { what: "$ref: a pointer escaped past UTF-8", document: { $id: X, $defs: { a: { type: "string" } }, $ref: "#/$defs/%FF" } },
  { what: "$ref: a pointer escaped", document: { $id: X, $defs: { a: { type: "string" } }, $ref: "#/%24defs/a" }, values: [1] },
  { what: "$ref: a pointer with an unreserved escape", document: { $id: X, $defs: { a: { type: "string" } }, $ref: "#/$defs/%61" }, values: [1] },
  // The meta-schema's refusals.
  { what: "an unknown type", document: { type: "strin" } },
  { what: "a negative minLength", document: { minLength: -1 } },
  { what: "a fractional maxItems", document: { maxItems: 1.5 } },
  { what: "properties not an object", document: { properties: [] } },
  { what: "a property not a schema", document: { properties: { a: 3 } } },
  { what: "anyOf empty", document: { anyOf: [] } },
  { what: "a non-positive multipleOf", document: { multipleOf: 0 } },
  { what: "a pattern not a string", document: { pattern: 3 } },
  { what: "$schema not a string", document: { $schema: 3 } },
  { what: "the retired id", document: { id: "x" } },
  { what: "several refusals", document: { type: 3, minimum: "a", items: [true], required: [1] } },
  // Unknown keywords and dialects.
  { what: "unknown keywords are ignored", document: { type: "string", widget: "textarea", examples: [1], default: 3, title: "T", description: "D" }, values: ["a"] },
  { what: "the 2020-12 dialect", document: { $schema: DIALECT, type: "string" }, values: ["a", 1] },
  { what: "the 2020-12 dialect with a fragment", document: { $schema: `${DIALECT}#`, type: "string" }, values: [1] },
  // Draft-07, read by ajv's `Ajv`: its meta-schema, a tuple as `items` with `additionalItems`
  // past it, `contains` without counts, and none of 2019-09's or 2020-12's newer keywords.
  { what: "draft-07", document: { $schema: D07, type: "string" }, values: [1] },
  { what: "draft-07 without the fragment", document: { $schema: D07.slice(0, -1), type: "string", minLength: 2 }, values: ["a"] },
  { what: "draft-07 tuple, nothing past it", document: { $schema: D07, type: "array", items: [{ type: "string" }, { type: "number" }], additionalItems: false }, values: [["a", 1, 2], [1, "a"], ["a"]] },
  { what: "draft-07 tuple, a schema past it", document: { $schema: D07, items: [{ type: "string" }, true], additionalItems: { type: "number" } }, values: [["a", "b", 3, "c"], ["a"]] },
  { what: "draft-07 tuple, items past it allowed", document: { $schema: D07, items: [{ type: "string" }], additionalItems: true }, values: [[1, 2]] },
  { what: "draft-07 additionalItems without a tuple", document: { $schema: D07, items: { type: "string" }, additionalItems: false }, values: [["a", 1]] },
  { what: "draft-07 items false", document: { $schema: D07, items: false }, values: [["a"]] },
  { what: "draft-07 contains ignores its counts", document: { $schema: D07, contains: { type: "string" }, minContains: 2, maxContains: 3 }, values: [["a", 1], [1], ["a", "b", "c", "d"]] },
  { what: "draft-07 ignores the newer keywords", document: { $schema: D07, prefixItems: [{ type: "string" }], dependentRequired: { a: ["b"] }, dependentSchemas: { a: { required: ["c"] } } }, values: [[1], { a: 1 }] },
  { what: "draft-07 dependencies and definitions", document: { $schema: D07, definitions: { s: { type: "string" } }, properties: { a: { $ref: "#/definitions/s" } }, dependencies: { a: ["b"], c: { required: ["d"] } } }, values: [{ a: 1, c: 2 }, { a: "x", b: 1 }] },
  { what: "draft-07 $ref beside other keywords", document: { $schema: D07, definitions: { s: { type: "string" } }, $ref: "#/definitions/s", minLength: 3 }, values: ["a"] },
  { what: "draft-07 uniqueItems over a tuple", document: { $schema: D07, items: [{ type: "string" }, { type: "string" }], uniqueItems: true }, values: [["a", "a"]] },
  { what: "draft-07 nested tuples and a reference", document: { $schema: D07, definitions: { pair: { type: "array", items: [{ type: "string" }, { type: "integer" }], additionalItems: false } }, type: "object", properties: { pairs: { type: "array", items: { $ref: "#/definitions/pair" } } }, required: ["pairs"] }, values: [{ pairs: [["a", 1], ["b", "c"], ["d", 2, 3]] }, {}] },
  { what: "draft-07 a tuple's missing reference", document: { $schema: D07, items: [{ $ref: "#/definitions/none" }] } },
  { what: "draft-07 a tuple's empty enum", document: { $schema: D07, items: [{ enum: [] }] } },
  { what: "draft-07 nullable", document: { $schema: D07, type: "string", nullable: true }, values: [null, 1] },
  { what: "draft-07 an unknown type", document: { $schema: D07, type: "strin" } },
  { what: "draft-07 items not a schema", document: { $schema: D07, items: 5 } },
  { what: "draft-07 an empty tuple schema list", document: { $schema: D07, items: [3] } },
  { what: "draft-07 exclusiveMaximum as a flag", document: { $schema: D07, maximum: 3, exclusiveMaximum: true } },
  { what: "draft-07 a negative minItems", document: { $schema: D07, minItems: -1, required: ["a", "a"] } },
  { what: "draft-07 several refusals", document: { $schema: D07, type: 3, minimum: "a", items: [true, 4], required: [1], dependencies: { a: 3 } } },
  { what: "draft-07 the retired id", document: { $schema: D07, id: "x" } },
  { what: "draft-07 $id", document: { $schema: D07, $id: "http://example.com/s", type: "string" }, values: [1] },
  // 2019-09, read by `Ajv2019`: a tuple as draft-07 spells it, with 2020-12's counts and
  // dependents and the unevaluated vocabulary.
  { what: "2019-09", document: { $schema: D19, type: "string" }, values: [1] },
  { what: "2019-09 tuple", document: { $schema: D19, items: [{ type: "string" }], additionalItems: { type: "integer" } }, values: [["a", 1.5, 2], [3]] },
  { what: "2019-09 tuple, nothing past it", document: { $schema: D19, items: [{ type: "string" }, { type: "number" }], additionalItems: false }, values: [["a", 1, 2]] },
  { what: "2019-09 contains with counts", document: { $schema: D19, contains: { type: "string" }, minContains: 2, maxContains: 3 }, values: [["a", 1], ["a", "b"], ["a", "b", "c", "d"]] },
  { what: "2019-09 dependents", document: { $schema: D19, dependentRequired: { a: ["b", "c"] }, dependentSchemas: { d: { required: ["e"] } } }, values: [{ a: 1, d: 2 }] },
  { what: "2019-09 ignores prefixItems", document: { $schema: D19, prefixItems: [{ type: "string" }] }, values: [[1]] },
  { what: "2019-09 $defs and a reference", document: { $schema: D19, $defs: { n: { type: "integer", minimum: 1 } }, type: "object", properties: { n: { $ref: "#/$defs/n" } } }, values: [{ n: 0 }, { n: "x" }] },
  { what: "2019-09 an unknown type", document: { $schema: D19, type: "strin" } },
  { what: "2019-09 items not a schema", document: { $schema: D19, items: 5 } },
  { what: "2019-09 additionalProperties not a schema", document: { $schema: D19, additionalProperties: 3, contains: [] } },
  { what: "2019-09 several refusals", document: { $schema: D19, type: 3, minimum: "a", items: [true, 4], required: [1], dependentRequired: { a: 3 } } },
  { what: "2019-09 a recursive reference", document: { $schema: D19, $recursiveAnchor: true, items: { $recursiveRef: "#" } }, values: [[[1]], [[[]]]] },
  { what: "2019-09 a recursive object", document: { $schema: D19, $recursiveAnchor: true, type: "object", properties: { kids: { type: "array", items: { $recursiveRef: "#" } } }, additionalProperties: false }, values: [{ kids: [{ kids: [] }, { x: 1 }, 2] }] },
  { what: "2019-09 a $recursiveRef that is not a fragment", document: { $schema: D19, $recursiveRef: "x" } },
  { what: "2019-09 a $dynamicAnchor that is not a string", document: { $schema: D19, $dynamicAnchor: 3 } },
  { what: "2019-09 a $dynamicRef that is not a string", document: { $schema: D19, items: { $dynamicRef: [] } } },
  { what: "2019-09 a root $recursiveRef beside its anchor", document: { $schema: D19, $recursiveAnchor: true, $recursiveRef: "#" }, values: [1] },
  { what: "draft-07 ignores dynamic keywords", document: { $schema: D07, $dynamicAnchor: 3, $recursiveRef: "x", items: { $dynamicRef: "#a" } }, values: [[1]] },
  { what: "2019-09 unevaluatedProperties", document: { $schema: D19, properties: { a: true }, unevaluatedProperties: false }, values: [{ a: 1, b: 2 }, JSON.parse('{"constructor":1}')] },
  { what: "2019-09 unevaluatedItems past a tuple", document: { $schema: D19, items: [{ type: "string" }], unevaluatedItems: false }, values: [["a", 1], ["a"]] },
  { what: "2019-09 unevaluatedItems past additionalItems", document: { $schema: D19, items: [{}], additionalItems: { type: "number" }, unevaluatedItems: false }, values: [["a", 1, "b"]] },
  { what: "2019-09 unevaluatedItems after a schema in items", document: { $schema: D19, items: { type: "number" }, unevaluatedItems: false }, values: [[1, 2]] },
  { what: "2019-09 unevaluated in anyOf", document: { $schema: D19, anyOf: [{ properties: { a: {} }, required: ["a"] }, { items: [{}, {}] }], unevaluatedProperties: false, unevaluatedItems: false }, values: [{ a: 1, b: 2 }, { b: 2 }, [1, 2, 3]] },
  { what: "draft-07 ignores the unevaluated keywords", document: { $schema: D07, properties: { a: {} }, unevaluatedProperties: false, unevaluatedItems: false }, values: [{ a: 1, b: 2 }, [1]] },
  { what: "draft-04", document: { $schema: "http://json-schema.org/draft-04/schema#", type: "string" } },
  // A reference to a schema that holds one is compiled into a function of its own, and what it
  // evaluated reaches the caller through `callRef` only where the call passed.
  { what: "unevaluatedProperties past a function compiled apart", document: { $schema: DIALECT, $defs: { t: { properties: { a: {} }, $ref: "#/$defs/u" }, u: { properties: { b: {} } } }, $ref: "#/$defs/t", properties: { c: {} }, unevaluatedProperties: false }, values: [{ a: 1, b: 2, c: 3 }, { a: 1, d: 4 }] },
  { what: "unevaluatedProperties past a function whose evaluated names are a variable", document: { $schema: DIALECT, $defs: { t: { anyOf: [{ properties: { a: {} }, required: ["a"] }, { properties: { b: {} }, required: ["b"] }], $ref: "#/$defs/u" }, u: {} }, $ref: "#/$defs/t", unevaluatedProperties: false }, values: [{ a: 1 }, { a: 1, b: 2 }, { b: 1, c: 2 }, { c: 1 }] },
  { what: "unevaluatedProperties past a call that failed", document: { $schema: DIALECT, $defs: { t: { properties: { a: { type: "string" } }, required: ["a"], $ref: "#/$defs/u" }, u: {} }, anyOf: [{ $ref: "#/$defs/t" }, { properties: { x: {} } }], unevaluatedProperties: false }, values: [{ a: "s" }, { a: 1 }, { a: 1, x: 2 }, { x: 1 }] },
  { what: "unevaluatedProperties past the root's function, called while it is compiled", document: { $schema: DIALECT, anyOf: [{ properties: { a: {} }, required: ["a"] }, { properties: { b: {} } }], properties: { n: { $ref: "#", properties: { c: {} }, unevaluatedProperties: false } } }, values: [{ n: { a: 1, c: 2 } }, { n: { a: 1, d: 2 } }, { n: { b: 1, c: 2, d: 3 } }, { a: 1, n: { n: { a: 1, e: 1 } } }] },
  { what: "unevaluatedItems past a function compiled apart", document: { $schema: DIALECT, $defs: { t: { prefixItems: [{}, {}], $ref: "#/$defs/u" }, u: {} }, $ref: "#/$defs/t", unevaluatedItems: false }, values: [[1, 2], [1, 2, 3]] },
  { what: "unevaluatedItems past a function whose evaluated items are a variable", document: { $schema: DIALECT, $defs: { t: { anyOf: [{ prefixItems: [{ type: "string" }] }, { prefixItems: [{}, {}, {}] }], $ref: "#/$defs/u" }, u: {} }, $ref: "#/$defs/t", unevaluatedItems: false }, values: [["a"], ["a", 2], [1, 2, 3], [1, 2, 3, 4]] },
  { what: "patternProperties after a call that failed and set nothing", document: { $schema: DIALECT, $defs: { t: { anyOf: [{ properties: { a: {} } }, { required: ["z"] }], required: ["q"], $ref: "#/$defs/u" }, u: {} }, $ref: "#/$defs/t", patternProperties: { "^a": {} } }, values: [{ a: 1 }, { a: 1, q: 2 }, { b: 1 }] },
  // A function compiled apart is called for each item, and its variables start afresh.
  { what: "unevaluatedProperties in a function each item calls", document: { $schema: DIALECT, $defs: { item: { anyOf: [{ properties: { a: { type: "string" } }, required: ["a"] }, true], unevaluatedProperties: false, $ref: "#/$defs/leaf" }, leaf: {} }, items: { $ref: "#/$defs/item" } }, values: [[{ a: "s" }, { a: 1 }], [{ a: 1 }, { a: "s" }]] },
  // ajv declares what a branch evaluated with `var` in the loop over the items: a declaration
  // an item skips leaves what an earlier item put there.
  { what: "unevaluatedProperties on an item, past a branch an earlier item passed", document: { $schema: DIALECT, items: { anyOf: [{ properties: { a: { type: "string" } }, required: ["a"] }, true], unevaluatedProperties: false } }, values: [[{ a: "s" }, { a: 1 }], [{ a: 1 }, { a: "s" }], [{ a: "s" }, { b: 1 }, { a: 1 }]] },
  { what: "unevaluatedProperties on items of a discriminated union", document: { $schema: DIALECT, items: { oneOf: [{ properties: { kind: { const: "a" }, x: {} }, required: ["kind"] }, { properties: { kind: { const: "b" }, y: {} }, required: ["kind"] }], unevaluatedProperties: false } }, values: [[{ kind: "a", x: 1 }, { kind: "b", x: 1 }], [{ kind: "b", y: 1 }, { kind: "a", y: 1 }], [{ kind: "a", x: 1 }, { kind: "c", x: 1 }]] },
  { what: "patternProperties on a variable an earlier item set", document: { $schema: DIALECT, items: { anyOf: [{ properties: { a: {} }, required: ["a"] }, { required: ["z"] }], patternProperties: { "^c": {} } } }, values: [[{ c: 1 }], [{ a: 1, c: 1 }, { c: 1 }]] },
  { what: "unevaluatedItems on an item, past a branch an earlier item passed", document: { $schema: DIALECT, items: { anyOf: [{ prefixItems: [{ type: "string" }, {}] }, true], unevaluatedItems: false } }, values: [[["s", 1], [1, 2]], [[1, 2], ["s", 1]]] },
  { what: "a reference through a pointer to one that holds only a reference", document: { $schema: DIALECT, $defs: { p: { $ref: "#/$defs/q" }, q: { properties: { a: {} } } }, $ref: "#/$defs/p", unevaluatedProperties: false }, values: [{ a: 1 }, { a: 1, b: 2 }] },
];

/** Every `schemasByAction` document under `dir`, depth first, in name order. */
function galleryDocuments(dir: string, prefix = ""): Made[] {
  const found: Made[] = [];
  for (const name of readdirSync(dir).sort()) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) {
      found.push(...galleryDocuments(path, `${prefix}${name}/`));
      continue;
    }
    const walk = (value: unknown, at: string): void => {
      if (Array.isArray(value)) value.forEach((member, index) => walk(member, `${at}/${index}`));
      else if (value !== null && typeof value === "object") {
        for (const [key, member] of Object.entries(value)) {
          if (key === "schemasByAction" && member !== null && typeof member === "object") {
            for (const [action, document] of Object.entries(member)) found.push({ what: `${prefix}${name}${at} ${action}`, document });
          } else walk(member, `${at}/${key}`);
        }
      }
    };
    walk(JSON.parse(readFileSync(path, "utf8")), "");
  }
  return found;
}

/** The developer pack's declared documents, as `ported.outputSchemas.test.ts` wrote them. */
function packDocuments(): Made[] {
  const file = JSON.parse(readFileSync(PACK_SCHEMAS, "utf8")) as { schemas: Record<string, { document: unknown }> };
  return Object.entries(file.schemas).map(([action, entry]) => ({ what: `developer ${action}`, document: entry.document }));
}

/** A few action definitions' answer documents. */
function answerDocuments(): Made[] {
  const results = [
    { key: "done", label: "Done", meaning: "It is done." },
    { key: "blocked", label: "Blocked", meaning: "It cannot be done." },
  ];
  const definitions: { what: string; fields: Record<string, unknown>; values: unknown[] }[] = [
    { what: "no fields", fields: {}, values: [{ result: "done" }, { result: "other" }, { result: "done", note: "x" }] },
    {
      what: "fields",
      fields: { type: "object", properties: { summary: { type: "string", minLength: 1 }, count: { type: "integer", minimum: 0 } }, required: ["summary"] },
      values: [{ result: "done", summary: "s", count: 1 }, { result: "blocked", summary: "" }, { result: "done", count: -1 }],
    },
  ];
  return definitions.map(({ what, fields, values }) => ({
    what: `answer document, ${what}`,
    document: actionAnswerDocument({ results, fields }),
    values,
  }));
}

/**
 * Documents made at random from the keywords ajv tracks evaluated properties and items through
 * (applicators, `if`, dependents, tuples, `contains`, an inlined `$ref`, the unevaluated
 * keywords), each held to values made the same way: the same seed makes the same cases.
 */
function generated(count: number): Case[] {
  let seed = 0x5eed;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const leaf = (): unknown => pick([{}, { type: "string" }, { type: "number" }, { const: 1 }, true, false, { required: ["a"] }]);
  const names = ["a", "b", "c"];
  const schema = (depth: number, top: boolean): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(0.35)) made.properties = Object.fromEntries(some(names).map((name) => [name, leaf()]));
    if (chance(0.2)) made.patternProperties = { [pick(["^a", "^[bc]", "o"])]: leaf() };
    if (chance(0.08)) made.additionalProperties = leaf();
    if (chance(0.25)) made.required = some(names);
    if (depth > 0) {
      for (const keyword of ["anyOf", "oneOf", "allOf"]) {
        if (chance(0.22)) made[keyword] = Array.from({ length: 1 + Math.floor(random() * 3) }, () => schema(depth - 1, false));
      }
      if (chance(0.2)) {
        made.if = schema(depth - 1, false);
        if (chance(0.8)) made.then = schema(depth - 1, false);
        if (chance(0.6)) made.else = schema(depth - 1, false);
      }
      if (chance(0.1)) made.dependentSchemas = { [pick(names)]: schema(depth - 1, false) };
    }
    if (chance(0.2)) made.prefixItems = Array.from({ length: 1 + Math.floor(random() * 2) }, leaf);
    if (chance(0.12)) made.items = leaf();
    if (chance(0.1)) {
      made.contains = leaf();
      if (chance(0.3)) made.minContains = 0;
    }
    if (chance(0.1)) made.$ref = "#/$defs/d";
    if (chance(top ? 0.6 : 0.15)) made.unevaluatedProperties = pick([false, false, { type: "number" }, true]);
    if (chance(top ? 0.4 : 0.1)) made.unevaluatedItems = pick([false, false, { type: "string" }]);
    return made;
  };
  const value = (): unknown => {
    const scalar = (): unknown => pick([1, "s", null, [1], {}]);
    if (chance(0.3)) return Array.from({ length: Math.floor(random() * 5) }, () => pick([1, "s"]));
    return Object.fromEntries(some([...names, "o", "constructor"]).map((name) => [name, scalar()]));
  };
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const document = { $defs: { d: { properties: { c: {} }, prefixItems: [{}] } }, ...schema(3, true) };
    const recorded: Case = { what: `generated ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 6; at++) {
      const held = value();
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Documents made at random around dynamic and recursive references, in 2020-12 and 2019-09: a
 * root that sets an anchor or not, references beside and inside applicators and `$ref` targets,
 * an anchor set elsewhere now and then, each held to nested values. The same seed makes the same
 * cases.
 */
function generatedDynamic(count: number): Case[] {
  let seed = 0xd1a;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "b"];
  const leaf = (): unknown => pick([{}, { type: "string" }, { type: "number" }, { required: ["a"] }, { $dynamicRef: "#n" }, { $recursiveRef: "#" }, true]);
  // 2020-12's meta-schema holds `$recursiveAnchor` to a string, which ajv then refuses.
  let recursive = false;
  const schema = (depth: number): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(0.3)) made.type = pick(["object", "array", "number", "string"]);
    if (chance(0.35)) made.properties = Object.fromEntries(some(names).map((name) => [name, depth > 0 ? schema(depth - 1) : leaf()]));
    if (chance(0.25)) made.items = depth > 0 ? schema(depth - 1) : leaf();
    if (chance(0.2)) made.required = some(names);
    if (chance(0.2)) made.$dynamicRef = pick(["#n", "#n", "#m", "#"]);
    if (chance(0.12)) made.$recursiveRef = "#";
    if (chance(0.05)) made.$dynamicAnchor = pick(["n", "m"]);
    if (recursive && chance(0.04)) made.$recursiveAnchor = true;
    if (depth > 0 && chance(0.15)) made.anyOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.1)) made.not = schema(depth - 1);
    if (chance(0.1)) made.$ref = "#/$defs/d";
    if (chance(0.05)) made.unevaluatedProperties = false;
    return made;
  };
  const value = (depth: number): unknown => {
    if (depth === 0 || chance(0.3)) return pick([1, "s", null, true]);
    if (chance(0.4)) return Array.from({ length: Math.floor(random() * 3) }, () => value(depth - 1));
    return Object.fromEntries(some([...names, "c"]).map((name) => [name, value(depth - 1)]));
  };
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const root: Record<string, unknown> = { $schema: pick([DIALECT, D19]) };
    recursive = root.$schema === D19;
    if (chance(0.6)) root.$dynamicAnchor = "n";
    if (recursive && chance(0.5)) root.$recursiveAnchor = true;
    const document = { ...root, $defs: { d: { properties: { a: { $dynamicRef: "#n" } }, required: pick([[], ["b"]]) } }, ...schema(3) };
    const recorded: Case = { what: `generated dynamic ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 6; at++) {
      const held = value(3);
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Documents made at random around anchors set below the root, in 2020-12 and 2019-09: anchors on
 * properties, items, `anyOf` branches and `$defs` entries reached through `$ref`, compiled before
 * and after the references that use their names, each held to nested values. The same seed
 * makes the same cases.
 */
function generatedAnchored(count: number): Case[] {
  let seed = 0xa4c;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "b", "c"];
  let recursive = false;
  // ajv registers a `$dynamicAnchor` as an anchor, so a name is set once in a document; one
  // used twice now and then throws.
  let free: string[] = [];
  const anchor = (): string | undefined => (chance(0.05) ? pick(["n", "m", "k"]) : free.shift());
  const leaf = (): unknown => pick([{}, { type: "string" }, { type: "number" }, { $dynamicRef: "#n" }, { $dynamicRef: "#m" }, recursive ? { $recursiveRef: "#" } : { minLength: 1 }, true]);
  const schema = (depth: number): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(0.3)) {
      const name = anchor();
      if (name !== undefined) made.$dynamicAnchor = name;
    }
    if (recursive && chance(0.15)) made.$recursiveAnchor = true;
    if (chance(0.3)) made.type = pick(["object", "array", "number", "string"]);
    if (chance(0.45)) made.properties = Object.fromEntries(some(names).map((name) => [name, depth > 0 ? schema(depth - 1) : leaf()]));
    if (chance(0.3)) made.items = depth > 0 ? schema(depth - 1) : leaf();
    if (chance(0.15)) made.required = some(names);
    if (chance(0.25)) made.$dynamicRef = pick(["#n", "#n", "#m", "#k"]);
    if (recursive && chance(0.12)) made.$recursiveRef = "#";
    if (depth > 0 && chance(0.15)) made.anyOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.08)) made.not = schema(depth - 1);
    if (chance(0.15)) made.$ref = pick(["#/$defs/d", "#/$defs/e"]);
    return made;
  };
  const value = (depth: number): unknown => {
    if (depth === 0 || chance(0.3)) return pick([1, "s", null, true]);
    if (chance(0.4)) return Array.from({ length: Math.floor(random() * 3) }, () => value(depth - 1));
    return Object.fromEntries(some(names).map((name) => [name, value(depth - 1)]));
  };
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const root: Record<string, unknown> = { $schema: pick([DIALECT, DIALECT, D19]) };
    recursive = root.$schema === D19;
    free = chance(0.5) ? ["n", "m", "k"] : ["m", "n", "k"];
    if (chance(0.25)) root.$dynamicAnchor = free.shift();
    const defs = { d: { $dynamicAnchor: free.shift(), ...schema(1) }, e: schema(1) };
    const document = { ...root, $defs: defs, ...schema(3) };
    const recorded: Case = { what: `generated anchored ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 6; at++) {
      const held = value(4);
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        // Mostly ajv's stack, which is slow to fill: one is enough.
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
        break;
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Documents made at random with `$async` here and there — at the root, on subschemas, on
 * `$defs` entries reached through references inlined and compiled apart, beside an `$id` — each
 * held to values made the same way. An async document is held only to the values the same
 * document without any `$async` accepts (`Made.async`). The same seed makes the same cases.
 */
function generatedAsync(count: number): Case[] {
  let seed = 0xa5c;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "b"];
  const reference = (): string => pick(["#/$defs/d", "#/$defs/e", "#/$defs/f", "#"]);
  const schema = (depth: number): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(0.25)) made.$async = pick([true, true, false, 1, "yes"]);
    if (chance(0.3)) made.type = pick(["object", "string", "number"]);
    if (chance(0.15)) made.title = "t";
    if (depth > 0 && chance(0.35)) made.properties = Object.fromEntries(some(names).map((name) => [name, schema(depth - 1)]));
    if (chance(0.25)) made.$ref = reference();
    if (depth > 0 && chance(0.15)) made.anyOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.1)) made.not = schema(depth - 1);
    if (chance(0.15)) made.required = some(names);
    return made;
  };
  const value = (depth: number): unknown => {
    if (depth === 0 || chance(0.3)) return pick([1, "s", null, true]);
    return Object.fromEntries(some([...names, "c"]).map((name) => [name, value(depth - 1)]));
  };
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const document: Record<string, unknown> = { $schema: pick([DIALECT, DIALECT, D19, D07]) };
    if (chance(0.2)) document.$id = X;
    if (chance(0.5)) document.$async = true;
    const defs = { d: schema(1), e: schema(1), f: { $async: pick([true, false]), $ref: "#/$defs/d" } };
    Object.assign(document, document.$schema === D07 ? { definitions: defs } : { $defs: defs }, schema(2));
    const text = JSON.stringify(document).replaceAll("#/$defs/", document.$schema === D07 ? "#/definitions/" : "#/$defs/");
    const made = JSON.parse(text) as Record<string, unknown>;
    const recorded: Case = { what: `generated async ${index}`, document: made, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(made as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    let twin: ReturnType<typeof jsonSchemaOutputSchema> | undefined;
    if (made.$async) {
      try {
        twin = jsonSchemaOutputSchema(withoutAsync(made) as JsonSchemaDocument);
      } catch {
        twin = undefined;
      }
    }
    const results: Result[] = [];
    for (let at = 0; at < 6; at++) {
      const held = value(3);
      if (made.$async) {
        // A reference cycle overflows ajv's stack: the twin cannot say the value passes.
        let passes: boolean;
        try {
          passes = twin?.parse(held).ok === true;
        } catch {
          passes = false;
        }
        if (!passes) continue;
      }
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Patterns made at random over what the `regex` crate cannot mean — lookarounds, back-references
 * by number and by name, `\\B` — beside classes, repeats (lazy too) and alternatives; each one V8
 * compiles under `u`, held as `pattern`, as a `patternProperties` name or under `propertyNames`.
 */
function generatedPatterns(count: number): Case[] {
  let seed = 0xa5d;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  let groups = 0;
  let names: string[] = [];
  const atom = (depth: number): string => {
    const roll = random();
    if (depth > 0 && roll < 0.25) {
      const body = alternatives(depth - 1);
      const kind = pick(["(", "(", "(?:", "(?<"]);
      if (kind === "(?<") {
        const name = `n${names.length}`;
        names.push(name);
        groups++;
        return `(?<${name}>${body})`;
      }
      if (kind === "(") groups++;
      return `${kind}${body})`;
    }
    if (roll < 0.35 && (groups > 0 || names.length > 0)) {
      if (names.length > 0 && chance(0.4)) return `\\k<${pick(names)}>`;
      return groups > 0 ? `\\${1 + Math.floor(random() * groups)}` : "a";
    }
    if (roll < 0.5) return pick(["[ab]", "[^a]", "[a-c1]", "[\\d_]", "[^\\s]", "."]);
    if (roll < 0.6) return pick(["\\d", "\\w", "\\s", "\\W", "\\D"]);
    return pick(["a", "a", "b", "b", "c", "1", "_", " ", "-"]);
  };
  const term = (depth: number): string => {
    const roll = random();
    if (roll < 0.06) return pick(["^", "$"]);
    if (roll < 0.14) return pick(["\\b", "\\B", "\\B"]);
    if (depth > 0 && roll < 0.3) return `${pick(["(?=", "(?!", "(?<=", "(?<!"])}${alternatives(depth - 1)})`;
    const made = atom(depth);
    if (!chance(0.35)) return made;
    return made + pick(["*", "+", "?", "{1,2}", "{2}", "{0,}"]) + (chance(0.3) ? "?" : "");
  };
  const sequence = (depth: number): string => Array.from({ length: 1 + Math.floor(random() * 3) }, () => term(depth)).join("");
  const alternatives = (depth: number): string => (chance(0.2) ? `${sequence(depth)}|${sequence(depth)}` : sequence(depth));
  const pattern = (): string => {
    for (;;) {
      groups = 0;
      names = [];
      const made = alternatives(2);
      try {
        new RegExp(made, "u");
      } catch {
        continue;
      }
      if (/\(\?<?[=!]|\\[1-9]|\\k<|\\B/.test(made)) return made;
    }
  };
  const text = (): string => Array.from({ length: Math.floor(random() * 7) }, () => pick(["a", "a", "b", "b", "c", "1", "_", " ", "-", "\n"])).join("");
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const source = pattern();
    const shape = random();
    const document =
      shape < 0.6
        ? { type: "string", pattern: source }
        : shape < 0.85
          ? { patternProperties: { [source]: { type: "number" } }, additionalProperties: false }
          : { propertyNames: { pattern: source } };
    const recorded: Case = { what: `generated pattern ${index}`, document, generated: true };
    const schema = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    const results: Result[] = [];
    for (let at = 0; at < 8; at++) {
      const held = shape < 0.6 ? text() : Object.fromEntries(Array.from({ length: 1 + Math.floor(random() * 3) }, () => [text(), pick([1, "s"])]));
      const parsed = schema.parse(held);
      results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Documents made at random whose `properties` name what a plain object inherits: ajv reads
 * `data[name] !== undefined` and validates the method it finds there.
 */
function generatedInherited(count: number): Case[] {
  let seed = 0xa5e;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "constructor", "toString", "valueOf", "hasOwnProperty"];
  const leaf = (): unknown =>
    pick([
      true,
      false,
      {},
      { type: pick(["string", "null", "object", "number", "integer", "boolean", "array"]) },
      { type: ["null", "string"] },
      { const: pick([null, 1, "a"]) },
      { enum: [null, "a"] },
      { not: { type: "null" } },
      { type: "string", minLength: 1 },
      { minimum: 1 },
      { required: ["a"] },
      { $ref: "#/$defs/d" },
    ]);
  const schema = (depth: number): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(0.7)) made.properties = Object.fromEntries(some(names).map((name) => [name, depth > 0 && chance(0.3) ? schema(depth - 1) : leaf()]));
    if (chance(0.2)) made.required = some(names);
    if (depth > 0 && chance(0.2)) made.anyOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.15)) made.oneOf = [schema(depth - 1), leaf()];
    if (depth > 0 && chance(0.1)) made.not = schema(depth - 1);
    if (depth > 0 && chance(0.1)) made.dependentSchemas = { [pick(names)]: schema(depth - 1) };
    if (chance(0.1)) made.unevaluatedProperties = pick([false, { type: "number" }]);
    if (chance(0.1)) made.additionalProperties = false;
    return made;
  };
  const value = (depth: number): unknown => {
    if (depth === 0 || chance(0.3)) return pick([1, "s", null, true]);
    return Object.fromEntries(some([...names, "b"]).map((name) => [name, value(depth - 1)]));
  };
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const document = { $schema: pick([DIALECT, DIALECT, D19]), $defs: { d: leaf() }, ...schema(2) };
    const recorded: Case = { what: `generated inherited ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 6; at++) {
      const held = at === 0 ? {} : value(3);
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Documents made at random where `patternProperties` may meet the `props` variable a failed
 * branch left unset (`Cannot set properties of undefined`), or one a passing branch set.
 */
function generatedPatternThrows(count: number): Case[] {
  let seed = 0xa5f;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "b", "c1", "c2"];
  const leaf = (): unknown => pick([true, {}, { type: "number" }, { type: "string" }, false]);
  const patterns = (): Record<string, unknown> => Object.fromEntries(some(["^a", "^c", "2$", "^[bc]"]).map((source) => [source, leaf()]));
  const schema = (depth: number): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(0.4)) made.properties = Object.fromEntries(some(names).map((name) => [name, leaf()]));
    if (chance(0.4)) made.required = some(names);
    if (chance(0.35)) made.patternProperties = patterns();
    if (chance(0.1)) made.additionalProperties = pick([false, { type: "number" }, true]);
    if (depth > 0 && chance(0.4)) made.anyOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.25)) made.oneOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.2)) Object.assign(made, { if: schema(depth - 1), then: schema(depth - 1), ...(chance(0.5) ? { else: schema(depth - 1) } : {}) });
    if (depth > 0 && chance(0.15)) made.dependentSchemas = { [pick(names)]: schema(depth - 1) };
    if (depth > 0 && chance(0.15)) made.allOf = [schema(depth - 1)];
    if (chance(0.1)) made.unevaluatedProperties = pick([false, { type: "number" }]);
    return made;
  };
  const value = (): unknown => Object.fromEntries(some([...names, "d"]).map((name) => [name, pick([1, "s", null])]));
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const document = { $schema: pick([DIALECT, DIALECT, D19]), ...schema(2), patternProperties: patterns() };
    const recorded: Case = { what: `generated pattern throws ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 8; at++) {
      const held = value();
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Documents whose `$defs` reference each other and the root, so that ajv compiles them into
 * functions of their own, some while they are still being compiled, held to nested values.
 */
function generatedApart(count: number): Case[] {
  let seed = 0xa60;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "b", "c"];
  const targets = ["#", "#/$defs/A", "#/$defs/B", "#/$defs/C", "#/$defs/L"];
  const leaf = (): unknown => pick([true, {}, { type: "number" }, { type: "string" }, { type: "object" }]);
  // `here`: a reference applied to the same value, which may come back to itself.
  const schema = (depth: number, here: boolean): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(here ? 0.35 : 0.5)) made.$ref = pick(here ? targets.slice(1) : targets);
    if (chance(0.45)) made.properties = Object.fromEntries(some(names).map((name) => [name, depth > 0 && chance(0.4) ? schema(depth - 1, false) : leaf()]));
    if (chance(0.25)) made.required = some(names);
    if (chance(0.2)) made.patternProperties = { [pick(["^a", "^b", "c$"])]: leaf() };
    if (chance(0.25)) made.prefixItems = some([leaf(), leaf(), leaf()]);
    if (depth > 0 && chance(0.15)) made.items = schema(depth - 1, false);
    if (depth > 0 && chance(0.35)) made.anyOf = [schema(depth - 1, here), schema(depth - 1, here)];
    if (depth > 0 && chance(0.15)) made.oneOf = [schema(depth - 1, here), schema(depth - 1, here)];
    if (depth > 0 && chance(0.15)) Object.assign(made, { if: schema(depth - 1, here), then: schema(depth - 1, here) });
    if (chance(0.25)) made.unevaluatedProperties = pick([false, { type: "number" }]);
    if (chance(0.15)) made.unevaluatedItems = pick([false, { type: "string" }]);
    return made;
  };
  const value = (depth: number): unknown => {
    if (depth > 0 && chance(0.3)) return Array.from({ length: Math.floor(random() * 4) }, () => value(depth - 1));
    if (depth > 0 && chance(0.6)) return Object.fromEntries(some([...names, "d"]).map((name) => [name, value(depth - 1)]));
    return pick([1, "s", null]);
  };
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const $defs = { A: schema(2, true), B: schema(2, true), C: schema(1, true), L: { properties: { [pick(names)]: leaf() } } };
    const document = { $schema: pick([DIALECT, DIALECT, D19]), $defs, ...schema(2, true) };
    const recorded: Case = { what: `generated apart ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 8; at++) {
      const held = value(3);
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

// Documents with `$id`s: a root id, `$defs` with ids of their own, and references by absolute URI
// into each, beside `unevaluated*`.
function generatedIds(count: number): Case[] {
  let seed = 0xa63;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "b", "c"];
  const targets = ["#", "https://x.org/a.json", "https://x.org/root.json#/$defs/B", "https://x.org/c/c.json", "https://x.org/root.json#/$defs/L", "https://x.org/root.json"];
  const leaf = (): unknown => pick([true, {}, { type: "number" }, { type: "string" }, { type: "object" }]);
  // `here`: a reference applied to the same value, which may come back to itself.
  const schema = (depth: number, here: boolean): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(here ? 0.35 : 0.5)) made.$ref = pick(here ? targets.slice(1) : targets);
    if (chance(0.45)) made.properties = Object.fromEntries(some(names).map((name) => [name, depth > 0 && chance(0.4) ? schema(depth - 1, false) : leaf()]));
    if (chance(0.25)) made.required = some(names);
    if (chance(0.2)) made.patternProperties = { [pick(["^a", "^b", "c$"])]: leaf() };
    if (chance(0.25)) made.prefixItems = some([leaf(), leaf(), leaf()]);
    if (depth > 0 && chance(0.15)) made.items = schema(depth - 1, false);
    if (depth > 0 && chance(0.35)) made.anyOf = [schema(depth - 1, here), schema(depth - 1, here)];
    if (depth > 0 && chance(0.15)) made.oneOf = [schema(depth - 1, here), schema(depth - 1, here)];
    if (depth > 0 && chance(0.15)) Object.assign(made, { if: schema(depth - 1, here), then: schema(depth - 1, here) });
    if (chance(0.25)) made.unevaluatedProperties = pick([false, { type: "number" }]);
    if (chance(0.15)) made.unevaluatedItems = pick([false, { type: "string" }]);
    return made;
  };
  const value = (depth: number): unknown => {
    if (depth > 0 && chance(0.3)) return Array.from({ length: Math.floor(random() * 4) }, () => value(depth - 1));
    if (depth > 0 && chance(0.6)) return Object.fromEntries(some([...names, "d"]).map((name) => [name, value(depth - 1)]));
    return pick([1, "s", null]);
  };
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    const $defs = { A: { $id: "a.json", ...schema(2, true) }, B: schema(2, true), C: { $id: "https://x.org/c/c.json", ...schema(1, true) }, L: { properties: { [pick(names)]: leaf() } } };
    const document = { $schema: pick([DIALECT, DIALECT, D19]), $id: "https://x.org/root.json", $defs, ...schema(2, true) };
    const recorded: Case = { what: `generated ids ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 8; at++) {
      const held = value(3);
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

/**
 * Arrays of objects held to an item schema of branches, patterns and the unevaluated keywords:
 * ajv's variables for what a branch evaluated are declared in the loop over the items, and a
 * block that does not run leaves what an earlier item put in them.
 */
function generatedLoops(count: number, nested = false): Case[] {
  let seed = nested ? 0xa62 : 0xa61;
  const random = (): number => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const chance = (p: number): boolean => random() < p;
  const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)] as T;
  const some = <T>(list: readonly T[]): T[] => list.filter(() => chance(0.5));
  const names = ["a", "b", "c"];
  const leaf = (): unknown => pick([true, {}, { type: "number" }, { type: "string" }]);
  const schema = (depth: number): Record<string, unknown> => {
    const made: Record<string, unknown> = {};
    if (chance(0.5)) made.properties = Object.fromEntries(some(names).map((name) => [name, leaf()]));
    if (chance(0.3)) made.required = some(names);
    if (chance(0.25)) made.patternProperties = { [pick(["^a", "^b", "c$"])]: leaf() };
    if (chance(0.2)) made.prefixItems = some([leaf(), leaf()]);
    if (depth > 0 && chance(0.45)) made.anyOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.3)) made.oneOf = [schema(depth - 1), schema(depth - 1)];
    if (depth > 0 && chance(0.15)) Object.assign(made, { if: schema(depth - 1), then: schema(depth - 1) });
    if (depth > 0 && chance(0.15)) made.dependentSchemas = { [pick(names)]: schema(depth - 1) };
    if (chance(0.1)) made.$ref = "#/$defs/apart";
    return made;
  };
  const item = (): Record<string, unknown> => ({ ...schema(2), unevaluatedProperties: pick([false, { type: "number" }]), ...(chance(0.2) ? { unevaluatedItems: false } : {}) });
  const value = (): unknown => (chance(0.2) ? [pick([1, "s"]), pick([1, "s"])] : Object.fromEntries(some([...names, "d"]).map((name) => [name, pick([1, "s", null])])));
  const cases: Case[] = [];
  for (let index = 0; index < count; index++) {
    // Nested: arrays of arrays, and objects whose property is held to the union.
    const shape = !nested ? (chance(0.25) ? "list" : "items") : pick(["grid", "inner", "list"] as const);
    const items =
      shape === "list" ? { properties: { list: { items: item() } } } : shape === "items" ? { items: item() } : shape === "grid" ? { items: { items: item() } } : { items: { properties: { inner: item() } } };
    const document = { $schema: pick([DIALECT, DIALECT, D19]), $defs: { apart: { properties: { [pick(names)]: leaf() }, $ref: "#/$defs/leaf" }, leaf: {} }, ...items };
    const recorded: Case = { what: `generated ${nested ? "nested loops" : "loops"} ${index}`, document, generated: true };
    let schemaFor;
    try {
      schemaFor = jsonSchemaOutputSchema(document as JsonSchemaDocument);
    } catch (error) {
      recorded.thrown = error instanceof Error ? error.message : String(error);
      cases.push(recorded);
      continue;
    }
    const results: Result[] = [];
    for (let at = 0; at < 8; at++) {
      const list = Array.from({ length: 1 + Math.floor(random() * 4) }, value);
      const held =
        shape === "list" ? { list } : shape === "items" ? list : shape === "grid" ? Array.from({ length: 1 + Math.floor(random() * 3) }, () => Array.from({ length: 1 + Math.floor(random() * 3) }, value)) : list.map((inner) => ({ inner }));
      try {
        const parsed = schemaFor.parse(held);
        results.push({ value: held, issues: parsed.ok ? [] : parsed.issues });
      } catch (error) {
        results.push({ value: held, throws: error instanceof Error ? error.message : String(error) });
      }
    }
    recorded.results = results;
    cases.push(recorded);
  }
  return cases;
}

function record(made: Made): Case {
  const recorded: Case = { what: made.what, document: made.document };
  // The core does not read it: only that it is handed on is held.
  if (made.node) return { ...recorded, node: true };
  let schema;
  try {
    schema = jsonSchemaOutputSchema(made.document as JsonSchemaDocument);
  } catch (error) {
    recorded.thrown = error instanceof Error ? error.message : String(error);
    return recorded;
  }
  const held = [...(made.values ?? []), ...PROBES];
  const twin = made.async ? jsonSchemaOutputSchema(withoutAsync(made.document) as JsonSchemaDocument) : undefined;
  recorded.results = held.filter((value) => twin === undefined || twin.parse(value).ok).map((value): Result => {
    try {
      const parsed = schema.parse(value);
      return { value, issues: parsed.ok ? [] : parsed.issues };
    } catch (error) {
      // A reference that comes back to the same value: ajv's stack, filled.
      return { value, throws: error instanceof Error ? error.message : String(error) };
    }
  });
  return recorded;
}

/** The document with every `$async` taken out: the same checks, made synchronously. */
function withoutAsync(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(withoutAsync);
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(Object.entries(value).filter(([key]) => key !== "$async").map(([key, child]) => [key, withoutAsync(child)]));
}

describe("the core's JSON Schema judge", () => {
  it("compiles and validates as jsonSchemaOutputSchema does", () => {
    // A document the gallery's history carries unchanged is held once, under its first name.
    const seen = new Set<string>();
    const gallery = galleryDocuments(GALLERY).filter(({ document }) => !seen.has(JSON.stringify(document)) && seen.add(JSON.stringify(document)));
    const cases = [...[...MADE, ...gallery, ...packDocuments(), ...answerDocuments()].map(record), ...generated(300), ...generatedDynamic(300), ...generatedAnchored(300), ...generatedAsync(300), ...generatedPatterns(400), ...generatedInherited(300), ...generatedPatternThrows(400), ...generatedApart(400), ...generatedLoops(400), ...generatedLoops(300, true), ...generatedIds(400)];
    holdTo(FIXTURE, cases);
    // Some 1,200 documents, a few hundred of them filling ajv's stack: longer than the default.
  }, 120_000);
});
