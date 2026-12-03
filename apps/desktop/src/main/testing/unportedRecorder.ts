import type { Db } from "../db/client.js";

/**
 * W7c's recordings (rust/CORE.md, "W7 is developed in four dark sub-steps"): what a function of
 * `memory/` or `trials/` asks of the functions it calls that are not ported yet, and what they
 * answered — materialised as a table, as W7b's recordings hold a callback's questions and
 * answers, so that apps/shell's replay answers them from the table and holds the questions the
 * Rust asks, in order, to the ones the TypeScript asked.
 *
 * A recorder mocks each module such a function reaches into with `wrapModule`: every function
 * the module exports is wrapped, and while a call is being recorded, each call made directly by
 * the function under record — not one made by a dependency on its way — is written down with its
 * arguments (the database left out) and what it returned or threw. A case may answer a function
 * itself (`answer`), which is how a case reaches a branch the rows would make awkward to arrange;
 * a function it does not answer runs as it is.
 *
 * The functions W7a's `eo-store` ports are not written down: the Rust calls the store for them,
 * on the same rows. A dependency's own writes, pushes and announcements are its own; what the
 * function under record pushes and announces is held apart from them (`inUnported`).
 */

/** One question a function under record asked, and its answer. */
export interface Asked {
  fn: string;
  args: unknown[];
  returned?: unknown;
  /** The function returned `undefined`. */
  undefined?: true;
  threw?: string;
}

/** A case's own answer to an unported function, given its arguments (the database left out). */
export type Answer = (...args: never[]) => unknown;

interface State {
  recording: boolean;
  db: Db | undefined;
  asked: Asked[];
  /** How deep the calls in progress are inside wrapped functions. */
  inside: number;
  /** How deep they are inside unported ones. */
  unportedInside: number;
  answers: Readonly<Record<string, Answer>>;
}

const KEY = Symbol.for("eo.unportedRecorder");

function state(): State {
  const holder = globalThis as unknown as Record<symbol, State | undefined>;
  holder[KEY] ??= { recording: false, db: undefined, asked: [], inside: 0, unportedInside: 0, answers: {} };
  return holder[KEY];
}

/**
 * What W7a's `eo-store` ports (rust/eo-core/src/core/store): the Rust calls the store for these,
 * so they are neither written down nor answered by a case.
 */
export const PORTED: ReadonlySet<string> = new Set([
  "transitionItem",
  "postComment",
  "postOutputComment",
  "getComment",
  "getItem",
  "listMentionsForComment",
  "listOpenAgentMentions",
  "resolveMentions",
  "settleMention",
  "askAgentAbout",
  "dismissOpenMentionsForComment",
  "dismissOpenMentionForAgent",
  "setCommentPinned",
  "createRun",
  "getRun",
  "updateRun",
  "activeRunForItem",
  "listActiveRuns",
  "appendRunEvent",
  "appendRunEventAt",
  "highestRunEventSeq",
  "listRunEvents",
  "readGuards",
]);

/** A value as JSON holds it: a Map and a Set as rust/RULES.md's markers, `undefined` left out of an object. */
export function json(value: unknown): unknown {
  if (value instanceof Map) return { $map: [...value.entries()].map(([key, item]) => [json(key), json(item)]) };
  if (value instanceof Set) return { $set: [...value].map(json) };
  if (Array.isArray(value)) return value.map((item) => (item === undefined ? null : json(item)));
  if (typeof value === "object" && value !== null) {
    return Object.fromEntries(
      Object.entries(value)
        .filter(([, item]) => item !== undefined && typeof item !== "function")
        .map(([key, item]) => [key, json(item)]),
    );
  }
  return value;
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The module with each of its exported functions wrapped (a `vi.mock` factory's answer). */
export function wrapModule<T extends object>(module: T): T {
  const wrapped: Record<string, unknown> = { ...(module as Record<string, unknown>) };
  for (const [name, value] of Object.entries(module as Record<string, unknown>)) {
    if (typeof value !== "function" || /^[A-Z]/.test(name)) continue;
    const original = value as (...args: unknown[]) => unknown;
    wrapped[name] = function (this: unknown, ...args: unknown[]): unknown {
      const now = state();
      if (!now.recording) return original.apply(this, args);
      const ported = PORTED.has(name);
      const asked: Asked | null = now.inside === 0 && !ported ? { fn: name, args: args.filter((arg) => arg !== now.db).map(json) } : null;
      if (asked !== null) now.asked.push(asked);
      now.inside += 1;
      if (!ported) now.unportedInside += 1;
      try {
        const own = asked === null ? undefined : now.answers[name];
        const returned = own === undefined ? original.apply(this, args) : (own as (...rest: unknown[]) => unknown)(...args.filter((arg) => arg !== now.db));
        if (asked !== null) {
          if (returned === undefined) asked.undefined = true;
          else asked.returned = json(returned);
        }
        return returned;
      } catch (error) {
        if (asked !== null) asked.threw = message(error);
        throw error;
      } finally {
        now.inside -= 1;
        if (!ported) now.unportedInside -= 1;
      }
    };
  }
  return wrapped as T;
}

/**
 * `db.transaction` written down as two questions, where the function under record opens one
 * itself: `transaction` as it begins, and `transaction.end` with whether it committed or rolled
 * back. Returns what puts it back.
 */
export function recordTransactions(db: Db): () => void {
  const original = db.transaction.bind(db);
  const replaced = ((work: Parameters<Db["transaction"]>[0], config?: Parameters<Db["transaction"]>[1]) => {
    const now = state();
    if (!now.recording || now.inside > 0) return original(work, config);
    now.asked.push({ fn: "transaction", args: [], undefined: true });
    try {
      const done = original(work, config);
      now.asked.push({ fn: "transaction.end", args: ["committed"], undefined: true });
      return done;
    } catch (error) {
      now.asked.push({ fn: "transaction.end", args: ["rolledBack"], undefined: true });
      throw error;
    }
  }) as Db["transaction"];
  (db as { transaction: Db["transaction"] }).transaction = replaced;
  return () => {
    (db as { transaction: Db["transaction"] }).transaction = original;
  };
}

/** Starts recording the questions a call asks, answering those `answers` names. */
export function beginRecording(db: Db, answers: Readonly<Record<string, Answer>>): void {
  const now = state();
  now.recording = true;
  now.db = db;
  now.asked = [];
  now.inside = 0;
  now.unportedInside = 0;
  now.answers = answers;
}

/** Stops recording; what the call asked. */
export function endRecording(): Asked[] {
  const now = state();
  now.recording = false;
  now.db = undefined;
  now.answers = {};
  const asked = now.asked;
  now.asked = [];
  return asked;
}

/** A question asked of something the function under record was handed (a callback), written down as an unported function's would be. */
export function askedOf<A extends unknown[], R>(name: string, answer: (...args: A) => R): (...args: A) => R {
  return (...args: A): R => {
    const asked: Asked = { fn: name, args: args.map(json) };
    state().asked.push(asked);
    try {
      const returned = answer(...args);
      if (returned === undefined) asked.undefined = true;
      else asked.returned = json(returned);
      return returned;
    } catch (error) {
      asked.threw = message(error);
      throw error;
    }
  };
}

/** Whether what happens now happens inside an unported function: its pushes and announcements are its own. */
export function inUnported(): boolean {
  const now = state();
  return now.recording && now.unportedInside > 0;
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const UUIDS = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;

/**
 * Ids the calls minted renamed, in the order they first appear, to fixed ids of the same shape,
 * inside strings too, so that the recording is the same on every run (as `ported.store.test.ts`
 * does). An id the rows or a call's arguments hold is kept; apps/shell's replay renames both
 * sides alike.
 */
export function steadied<C extends { args: unknown[] }>(calls: C[], tables: unknown, after: unknown): { calls: C[]; after: unknown } {
  const known = new Set<string>();
  const collect = (value: unknown): void => {
    if (typeof value === "string") known.add(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
  };
  collect(tables);
  for (const call of calls) collect(call.args);
  for (const text of [...known]) for (const inside of text.match(UUIDS) ?? []) known.add(inside);
  const names = new Map<string, string>();
  const name = (minted: string): string => {
    const named = names.get(minted) ?? `0000ffff-0000-7000-8000-${String(names.size + 1).padStart(12, "0")}`;
    names.set(minted, named);
    return named;
  };
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") {
      if (known.has(value)) return value;
      if (UUID.test(value)) return name(value);
      return value.replace(UUIDS, (inside) => (known.has(inside) ? inside : name(inside)));
    }
    if (Array.isArray(value)) return value.map(rename);
    if (typeof value === "object" && value !== null) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, rename(item)]));
    return value;
  };
  return {
    calls: calls.map((call) => {
      const { args, ...rest } = call;
      return { args, ...(rename(rest) as object) } as C;
    }),
    after: rename(after),
  };
}
