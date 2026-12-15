import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliDecompressSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import * as browser from "./browser.js";
import { rustUnit, rustUnitDisabled, rustUnits } from "./index.js";

// Every recorded case of every unit, replayed through the one module EO ships. rust-anything's
// `diff` proves each port against its own per-crate build; this proves the aggregate — the
// renamed exports, the shared helpers and the reused bindings — answers exactly the same.

const repo = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");

interface RecordedCase {
  fn: string;
  args: unknown[];
  ok?: unknown;
  error?: string;
}

const single = (v: Record<string, unknown>, key: string) => Object.keys(v).length === 1 && key in v;

/** A recorded value as the JS value it stands for (the markers rust-anything records with). */
function revive(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(revive);
  if (v === null || typeof v !== "object") return v;
  const o = v as Record<string, unknown>;
  if (single(o, "$undefined")) return undefined;
  if (single(o, "$num")) return Number(o.$num);
  if (single(o, "$utf16")) return String.fromCharCode(...(o.$utf16 as number[]));
  if (single(o, "$map")) return new Map((o.$map as [unknown, unknown][]).map(([k, x]) => [revive(k), revive(x)]));
  if (single(o, "$set")) return new Set((o.$set as unknown[]).map(revive));
  return Object.fromEntries(Object.entries(o).map(([k, x]) => [k, revive(x)]));
}

/** A JS value in the recorded form, so it compares with what was recorded. */
function encode(v: unknown): string {
  return JSON.stringify(v, function (this: Record<string, unknown>, key: string, value: unknown) {
    const raw = this[key];
    // A marker object that reached JS as an object (instead of the value it stands for) is a
    // bindings bug: spell it differently, so it can never compare equal to the real value.
    if (raw !== null && typeof raw === "object" && !Array.isArray(raw) && !(raw instanceof Map) && !(raw instanceof Set)) {
      const keys = Object.keys(raw);
      if (keys.length === 1 && ["$undefined", "$num", "$utf16", "$map", "$set"].includes(keys[0]!)) return { $leakedMarker: keys[0] };
    }
    if (raw instanceof Map) return { $map: [...raw] };
    if (raw instanceof Set) return { $set: [...raw] };
    if (value === undefined) return { $undefined: true };
    if (typeof value === "number" && (!Number.isFinite(value) || Object.is(value, -0))) return { $num: Object.is(value, -0) ? "-0" : String(value) };
    return value;
  });
}

/** A unit's recording: `cases.jsonl` while someone is working on the port, else the committed `.br`. */
function cases(crate: string): RecordedCase[] {
  const plain = join(repo, "rust", crate, "cases.jsonl");
  const text = existsSync(plain) ? readFileSync(plain, "utf8") : brotliDecompressSync(readFileSync(`${plain}.br`)).toString("utf8");
  return text
    .split("\n")
    .filter((line) => line.trim() !== "")
    .map((line) => JSON.parse(line) as RecordedCase);
}

describe("@eo/rust", () => {
  it("carries at least one unit, and loads", () => {
    expect(rustUnits().length).toBeGreaterThan(0);
    expect(rustUnit(rustUnits()[0]!.crate)).not.toBeNull();
  });

  it("ports nothing in the preload and renderer build, where WebAssembly may not compile", () => {
    expect(browser.rustUnit(rustUnits()[0]!.crate)).toBeNull();
    expect(browser.rustUnits()).toEqual([]);
    expect(browser.rustUnitDisabled("routing-rs")).toBe(true);
  });

  it("never hands JS a marker object for the value it stands for", () => {
    // JS sorts `undefined` to the end without comparing it, so the result holds one. The binary
    // wire once wrote it as a `{"$undefined": true}` object (scripts/rust-wasm.mjs, patchedWire).
    const viewFilters = rustUnit("core-viewfilters-rs");
    const orderInbox = viewFilters?.orderInbox as ((items: unknown[]) => unknown[]) | undefined;
    expect(orderInbox).toBeTypeOf("function");
    const item = { itemKey: "EO-1", itemTitle: "t", body: "b", kind: "question", blocking: false, createdAt: 1 };
    const sorted = orderInbox!([undefined, item]);
    expect(sorted).toHaveLength(2);
    expect(sorted[0]).toEqual(item);
    expect(sorted[1]).toBeUndefined();
  });

  it("keeps an own `__proto__` key on the way back from Rust", () => {
    // `{ ...JSON.parse('{"__proto__": "1"}') }` has an own `__proto__`. The decoders once set the
    // prototype instead (scripts/rust-wasm.mjs, unitBindings), and the variable was lost.
    const unit = rustUnit("core-schemas-environmentvariables-rs");
    const strip = unit?.withoutReservedEnvironmentVariables as ((v: Record<string, string>) => Record<string, string>) | undefined;
    expect(strip).toBeTypeOf("function");
    const kept = strip!(JSON.parse('{"__proto__": "1", "REGION": "eu-west-1"}') as Record<string, string>);
    expect(Object.keys(kept)).toEqual(["__proto__", "REGION"]);
    expect(Object.getPrototypeOf(kept)).toBe(Object.prototype);
  });

  it("knows no unit it was not built with", () => {
    expect(rustUnit("no-such-rs")).toBeNull();
  });

  it("reads the kill switches", () => {
    const env = process.env;
    try {
      process.env = { ...env, EO_RUST: "off" };
      expect(rustUnitDisabled("routing-rs")).toBe(true);
      process.env = { ...env, EO_RUST_OFF: "dag-rs, routing-rs" };
      expect(rustUnitDisabled("routing-rs")).toBe(true);
      expect(rustUnitDisabled("archive-rs")).toBe(false);
    } finally {
      process.env = env;
    }
  });

  for (const { crate, exports } of rustUnits()) {
    it(`${crate}: every recorded case answers as the TypeScript did`, () => {
      const unit = rustUnit(crate);
      expect(unit, crate).not.toBeNull();
      expect(Object.keys(unit ?? {}).sort()).toEqual(expect.arrayContaining([...exports].sort()));
      const failures: string[] = [];
      for (const c of cases(crate)) {
        const fn = unit?.[c.fn];
        if (typeof fn !== "function") {
          failures.push(`${c.fn}: not exported`);
          continue;
        }
        let outcome: { ok: string } | { threw: true };
        try {
          outcome = { ok: encode((fn as (...a: unknown[]) => unknown)(...(c.args.map(revive) as unknown[]))) };
        } catch {
          outcome = { threw: true };
        }
        if ("error" in c) {
          if (!("threw" in outcome)) failures.push(`${c.fn}(${JSON.stringify(c.args).slice(0, 120)}): returned, the original threw`);
        } else if ("threw" in outcome) {
          failures.push(`${c.fn}(${JSON.stringify(c.args).slice(0, 120)}): threw, the original returned`);
        } else if (outcome.ok !== encode(revive(c.ok))) {
          failures.push(`${c.fn}(${JSON.stringify(c.args).slice(0, 120)}): ${outcome.ok.slice(0, 120)} ≠ ${JSON.stringify(c.ok).slice(0, 120)}`);
        }
      }
      expect(failures.slice(0, 10), `${failures.length} of ${cases(crate).length} cases differ`).toEqual([]);
    });
  }
});
