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
 * Each is held to the values it names and to a few of every type.
 *
 * A case the judge leaves to the backend (`Compiled::Unknown`) is marked `node`: an `$id` or
 * a reference `fast-uri` might rewrite (an upper-case host, dot segments, a query) or that
 * overflows ajv's stack, dynamic and recursive references, `unevaluated*`, a pattern
 * JavaScript and Rust's `regex` do not read alike, a property named after `Object.prototype`'s,
 * a reference to a meta-schema.
 * apps/shell's `tests/ported/ajv_judge.rs` replays them.
 */
vi.mock("electron", () => {
  throw new Error("The JSON Schema judge loaded Electron.");
});

const FIXTURE = "ported-ajv-judge.json";
const GALLERY = join(import.meta.dirname, "../../../resources/gallery");
const PACK_SCHEMAS = join(import.meta.dirname, "../../../../../rust/eo-pack-developer/src/output_schemas/schemas.json");

/** Every value is also held to one of each type. */
const PROBES: unknown[] = [null, true, 0, 1.5, -3, "", "text", [], [1, "a"], {}, { a: 1 }];

interface Made {
  what: string;
  document: unknown;
  values?: unknown[];
  node?: true;
}

interface Case {
  what: string;
  document: unknown;
  node?: true;
  thrown?: string;
  results?: { value: unknown; issues: unknown[] }[];
}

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
  { what: "a pattern with a lookahead", document: { pattern: "^(?=a)" }, values: ["ab"], node: true },
  { what: "a pattern with a back reference", document: { pattern: "(a)\\1" }, values: ["aa"], node: true },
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
  { what: "a property named like Object.prototype", document: { properties: { constructor: { type: "string" } } }, values: [{}], node: true },
  { what: "required names an inherited property", document: { required: ["toString"] }, values: [{}, { toString: 1 }] },
  { what: "a $ref to a meta-schema", document: { $ref: "https://json-schema.org/draft/2020-12/schema" }, node: true },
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
  { what: "a $dynamicRef", document: { $dynamicRef: "#meta" }, node: true },
  { what: "unevaluatedProperties", document: { unevaluatedProperties: false }, values: [{ a: 1 }], node: true },
  { what: "a reference cycle", document: { $defs: { a: { $ref: "#/$defs/b" }, b: { $ref: "#/$defs/a" } }, $ref: "#/$defs/a" }, node: true },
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
  { what: "$id: an upper-case host", document: { $id: "https://X.org/a/r.json", type: "string" }, node: true },
  { what: "$id: a reference with dot segments", document: { $id: X, $defs: { c: { $id: "c.json", type: "null" } }, $ref: "../a/c.json" }, node: true },
  { what: "$id: a reference with a query", document: { $id: X, $ref: "c.json?x=1" }, node: true },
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
  // dependents; recursive references and `unevaluated*` left to the backend.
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
  { what: "2019-09 a recursive reference", document: { $schema: D19, $recursiveAnchor: true, items: { $recursiveRef: "#" } }, node: true },
  { what: "2019-09 unevaluatedProperties", document: { $schema: D19, properties: { a: true }, unevaluatedProperties: false }, node: true },
  { what: "draft-04", document: { $schema: "http://json-schema.org/draft-04/schema#", type: "string" } },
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

function record(made: Made): Case {
  const recorded: Case = { what: made.what, document: made.document };
  // The core does not read it: only that it is handed on is held, and a value held to one (a
  // reference cycle) can overflow ajv's stack.
  if (made.node) return { ...recorded, node: true };
  let schema;
  try {
    schema = jsonSchemaOutputSchema(made.document as JsonSchemaDocument);
  } catch (error) {
    recorded.thrown = error instanceof Error ? error.message : String(error);
    return recorded;
  }
  recorded.results = [...(made.values ?? []), ...PROBES].map((value) => {
    const parsed = schema.parse(value);
    return { value, issues: parsed.ok ? [] : parsed.issues };
  });
  return recorded;
}

describe("the core's JSON Schema judge", () => {
  it("compiles and validates as jsonSchemaOutputSchema does", () => {
    // A document the gallery's history carries unchanged is held once, under its first name.
    const seen = new Set<string>();
    const gallery = galleryDocuments(GALLERY).filter(({ document }) => !seen.has(JSON.stringify(document)) && seen.add(JSON.stringify(document)));
    const cases = [...MADE, ...gallery, ...packDocuments(), ...answerDocuments()].map(record);
    holdTo(FIXTURE, cases);
  });
});
