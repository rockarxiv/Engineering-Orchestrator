/**
 * How the native engine's recordings write a JavaScript value as JSON, and
 * read it back (W7b, rust/CORE.md; `rust/eo-engine`).
 *
 * The markers are the ones every Rust port in `rust/` already reads
 * (`rust/eo-js`, rust/RULES.md): `{"$undefined": true}`, `{"$num": "NaN"}`
 * (and `Infinity`, `-Infinity`, `-0`), `{"$map": [[key, value], …]}` and
 * `{"$set": [value, …]}`. A function becomes `{"$fn": name}`: a callback
 * cannot cross as data, so the recording keeps only that it was there —
 * its answers travel beside the input as a table (`Calls`).
 *
 * An object's property whose value is `undefined` is left out, as
 * `JSON.stringify` leaves it out; nothing the recorded functions read can
 * tell the two apart.
 *
 * No `node:*` here: this is shared by the recorder (`setup.record.ts`), the
 * replay through the TypeScript (`replay.test.ts`) and the edge-case corpus.
 */

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

/** One callback's questions and answers, in the order the function asked them. */
export type CallTable = [question: Json, answer: Json][];

/** Every callback a recorded call asked, by the callback's name. */
export type Calls = Record<string, CallTable>;

/** One recorded call of a native-engine function. */
export interface Recording {
  /** The exported function. */
  fn: string;
  /** The test that made the call, for a person reading a failure. */
  case: string;
  /** Its argument, or arguments, encoded. */
  input: Json;
  /** Each callback's questions and answers. */
  calls: Calls;
  /** What it returned, encoded; absent where it threw. */
  output?: Json;
  /** The message it threw with, where it threw. */
  error?: string;
  /**
   * The method calls made on what it returned, for the two functions that
   * return an object of methods (`touchesHolds`, `touchesHoldsOver`).
   */
  session?: [method: string, argument: Json, result: Json][];
}

/** The parameter names of each recorded function; `""` is the one object argument a function reads by its fields. */
export const PARAMETERS: Record<string, readonly string[]> = {
  tick: [""],
  dispatchBlocker: ["", "itemId"],
  dispatchBlockers: [""],
  hasDispatchableItem: [""],
  touchesHold: ["item", "inFlight", "related"],
  touchesHolds: [""],
  touchesHoldsOver: [""],
  assembleContext: [""],
  assembleFollowUpContext: [""],
  assembleSeedContext: [""],
  validatePipeline: [""],
  webhookReach: ["step", "registry", "moduleOf", "sideEffectingServersByStep"],
  outsideReachByStep: [""],
  entryRuleProblems: ["rules", "itemTypes", "kinds", "modules", "moduleVersions"],
  briefProblems: ["steps", "itemTypes"],
};

export function encode(value: unknown): Json {
  if (value === undefined) return { $undefined: true };
  if (value === null) return null;
  switch (typeof value) {
    case "boolean":
    case "string":
      return value;
    case "number":
      if (Number.isNaN(value)) return { $num: "NaN" };
      if (value === Infinity) return { $num: "Infinity" };
      if (value === -Infinity) return { $num: "-Infinity" };
      if (Object.is(value, -0)) return { $num: "-0" };
      return value;
    case "function":
      return { $fn: (value as { name?: string }).name || "anonymous" };
    case "bigint":
    case "symbol":
      throw new Error(`a ${typeof value} cannot be recorded`);
    default:
      break;
  }
  if (Array.isArray(value)) return value.map((each: unknown) => encode(each));
  if (value instanceof Map) return { $map: [...value.entries()].map(([key, each]: [unknown, unknown]) => [encode(key), encode(each)]) };
  if (value instanceof Set) return { $set: [...value.values()].map((each: unknown) => encode(each)) };
  const out: { [key: string]: Json } = {};
  for (const [key, each] of Object.entries(value as Record<string, unknown>)) {
    if (each === undefined) continue;
    out[key] = encode(each);
  }
  return out;
}

function isMarker(value: { [key: string]: Json }, key: string): boolean {
  const keys = Object.keys(value);
  return keys.length === 1 && keys[0] === key;
}

/**
 * The value back. A `$fn` marker comes back as `fnFor(name, path)`, which
 * is how a replay puts a table-answered callback where the recorded one
 * was; `path` names where it sits (`capacityKeyOf`, `sectionRenderers.0.render`).
 */
export function decode(json: Json, fnFor: (name: string, path: string) => unknown = () => undefined, path = ""): unknown {
  if (json === null || typeof json !== "object") return json;
  if (Array.isArray(json)) return json.map((each, index) => decode(each, fnFor, path === "" ? `${index}` : `${path}.${index}`));
  if (isMarker(json, "$undefined")) return undefined;
  if (isMarker(json, "$num")) {
    const spelled = json.$num;
    return spelled === "-0" ? -0 : Number(spelled);
  }
  if (isMarker(json, "$fn")) return fnFor(String(json.$fn), path);
  if (isMarker(json, "$map")) {
    const entries = json.$map as [Json, Json][];
    return new Map(entries.map(([key, each]) => [decode(key, fnFor, path), decode(each, fnFor, path)]));
  }
  if (isMarker(json, "$set")) return new Set((json.$set as Json[]).map((each) => decode(each, fnFor, path)));
  const out: Record<string, unknown> = {};
  for (const [key, each] of Object.entries(json)) {
    const decoded = decode(each, fnFor, path === "" ? key : `${path}.${key}`);
    if (decoded !== undefined) out[key] = decoded;
  }
  return out;
}

/** Deep equality of two encoded values, object keys in any order. */
export function sameJson(a: Json, b: Json): boolean {
  if (a === b) return true;
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a) || Array.isArray(b)) {
    if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
    return a.every((each, index) => sameJson(each, b[index] as Json));
  }
  const keys = Object.keys(a);
  if (keys.length !== Object.keys(b).length) return false;
  return keys.every((key) => Object.hasOwn(b, key) && sameJson(a[key] as Json, b[key] as Json));
}

/**
 * The callbacks of one recorded call, answered from its tables: each
 * question asked is looked up among the recorded questions, and asking
 * one nobody recorded is a failure rather than a guess. What was asked is
 * kept, in order, so a replay can hold the sequence to the recording too.
 */
export class TableAnswers {
  readonly asked: Calls = {};

  constructor(private readonly calls: Calls) {}

  answer(name: string, question: Json): unknown {
    (this.asked[name] ??= []).push([question, null]);
    const table = this.calls[name] ?? [];
    const found = table.find(([recorded]) => sameJson(recorded, question));
    if (found === undefined) throw new Error(`${name} was asked ${JSON.stringify(question)}, which the recording never answered`);
    const asked = this.asked[name];
    asked[asked.length - 1] = [question, found[1]];
    return decode(found[1]);
  }
}
