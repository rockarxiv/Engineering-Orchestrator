#!/usr/bin/env node
// Builds `@eo/rust`: every gated Rust port in `rust/*-rs` compiled into ONE WebAssembly module,
// and wires each port into the TypeScript module it replaces.
//
//   node scripts/rust-wasm.mjs           build rust/eo-wasm and regenerate packages/rust/src/generated
//   node scripts/rust-wasm.mjs --wire    also (re)write the marked block in each unit's source file
//   node scripts/rust-wasm.mjs --unwire  remove those blocks, leaving the TypeScript as it was
//   node scripts/rust-wasm.mjs --check   fail if the generated files are out of date (CI)
//   node scripts/rust-wasm.mjs --pack    compress each crate's cases.jsonl to the committed cases.jsonl.br
//   node scripts/rust-wasm.mjs --unpack  restore each cases.jsonl from its .br, for rust-anything
//
// Recordings are committed Brotli-compressed: context-rs's is 84 MB of JSON and 0.2 MB packed.
//
// Why one module and not rust-anything's per-crate `pkg/` (see rust/README.md): each bridged crate
// links its own copy of serde_json and exports the same three wire helpers, so 30 crates would be
// 30 modules of ~340 KB that cannot be linked together. The aggregate crate `rust/eo-wasm`
// includes each unit's generated `lib.rs` as a module of its own (the `port.rs` and `wire.rs`
// it names are included by path, never copied), with every export renamed `<unit>__<name>`,
// and the JS bindings `rust-anything` generated (`index.cjs`) are reused as they are, handed
// that unit's slice of the module.
//
// The module is embedded as base64 and instantiated synchronously from bytes: no file is read,
// no path resolved and no `node:*` module touched, so it runs the same in the Electron main
// process, a renderer, a bundle and a test, and `packages/engine` stays pure (invariant 2).
//
// Needs cargo with the wasm32-unknown-unknown target and wasm-bindgen-cli at the version in
// rust/eo-wasm/Cargo.lock. The generated files are committed, so building EO does not.

import { execFileSync } from "node:child_process";
import { brotliCompressSync, brotliDecompressSync, constants as zlib } from "node:zlib";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const rustDir = join(root, "rust");
const aggDir = join(rustDir, "eo-wasm");
const pkgDir = join(root, "packages", "rust");
const genDir = join(pkgDir, "src", "generated");
const args = new Set(process.argv.slice(2));

const BEGIN = (crate) => `// >>> rust: ${crate}`;
const END = (crate) => `// <<< rust: ${crate}`;

const NOT_OBJECTS = new Set(["Uuid", "Record", "Readonly", "ReadonlyArray", "Array", "Promise", "Pick", "Omit", "Partial", "Exclude", "NonNullable"]);

/** The object-shaped pieces of a TS type as `bridge` recorded it: named types, and each `{ ... }`. */
function objectAtoms(type) {
  const atoms = new Set((type.match(/[A-Za-z_$][\w$]*/g) ?? []).filter((w) => /^[A-Z]/.test(w) && !NOT_OBJECTS.has(w)));
  for (let i = 0; i < type.length; i++) {
    if (type[i] !== "{") continue;
    for (let j = i, depth = 0; j < type.length; j++) {
      if (type[j] === "{") depth++;
      else if (type[j] === "}" && --depth === 0) {
        const literal = type.slice(i, j + 1).replace(/\s+/g, " ");
        if (!literal.includes("__brand")) atoms.add(literal);
        break;
      }
    }
  }
  return atoms;
}

/**
 * Whether an export may hand back one of the objects it was given: its return type shares an
 * object type with a parameter (`stepAgentOf(agents) -> agent`, `orderInbox(items) -> items`).
 * The bindings cross as data, so the Rust can only return a copy, and a caller that compares the
 * result with `===`, keys a Map by it or mutates it would see the difference. The recordings
 * compare values and cannot; `packages/core/src/domain.test.ts` caught it with `toBe`. Such an
 * export stays TypeScript.
 */
function mayReturnInput(entry) {
  const out = objectAtoms(entry.returns ?? "");
  const ins = new Set(entry.params.flatMap((p) => [...objectAtoms(p.ts_type)]));
  if ([...out].some((atom) => ins.has(atom))) return true;
  // An `unknown` that goes in and an `unknown` that comes out may be the same value: whatever the
  // caller passed, a Date or a class instance included, handed back as it was (`toLegacyShape`,
  // `splitArguments`). The Rust can only hand back data.
  const unknownIn = entry.params.some((p) => /\bunknown\b/.test(p.ts_type));
  return unknownIn && /\bunknown\b/.test(entry.returns ?? "");
}

/** The units to ship: `rust/units.json`, each a crate whose `rust-anything gate` passes. */
function units() {
  const list = JSON.parse(readFileSync(join(rustDir, "units.json"), "utf8")).units;
  // `keep` names exports that stay TypeScript although the crate ports them: a rest parameter
  // the bindings pass only the first of (`grantsTool(config, ...names)`), for one.
  return list.map(({ crate, keep = [] }) => {
    const dir = join(rustDir, crate);
    const meta = JSON.parse(readFileSync(join(dir, "rust-anything.json"), "utf8"));
    const mod = crate.replace(/-/g, "_");
    const unknown = keep.filter((name) => !meta.exports.some((e) => e.name === name));
    if (unknown.length) throw new Error(`${crate}: keep names exports it does not have: ${unknown.join(", ")}`);
    // Only a function declaration can be rebound: an `export const f = () => ...` is a constant,
    // and assigning to it throws at module load. Those stay TypeScript, and the block says so.
    // A unit is one file or a directory; each export says which file declares it.
    const texts = new Map();
    const textOf = (file) => texts.get(file) ?? texts.set(file, readFileSync(join(root, file), "utf8")).get(file);
    const declared = (e) => new RegExp(`^export (async )?function\\*? ?${e.name}\\b`, "m").test(textOf(e.file ?? meta.unit));
    const stays = (e) => keep.includes(e.name) || !declared(e) || mayReturnInput(e);
    const exports = meta.exports.filter((e) => !stays(e)).map((e) => e.name);
    const kept = meta.exports.filter(stays).map((e) => e.name);
    const files = new Map();
    for (const e of meta.exports) {
      const file = e.file ?? meta.unit;
      if (!files.has(file)) files.set(file, { rebound: [], kept: [] });
      files.get(file)[stays(e) ? "kept" : "rebound"].push(e.name);
    }
    return { crate, dir, mod, meta, source: meta.unit, exports, kept, files };
  });
}

/** One unit's `lib.rs` as a module of the aggregate crate. */
function unitModule(u) {
  const lib = readFileSync(join(u.dir, "src", "lib.rs"), "utf8");
  const rel = (file) => relative(join(aggDir, "src", "units"), join(u.dir, "src", file)).split("\\").join("/");
  const unknown = [...lib.matchAll(/^pub mod (\w+);$/gm)].map((m) => m[1]).filter((m) => !["js", "utf16", "port", "wire"].includes(m));
  if (unknown.length) throw new Error(`${u.crate}/src/lib.rs declares modules this script does not include: ${unknown.join(", ")}`);
  let out = lib
    .replace(/^pub mod js;$/m, "pub use crate::js;")
    .replace(/^pub mod utf16;$/m, "pub use crate::utf16;")
    .replace(/^pub mod port;$/m, `#[path = "${rel("port.rs")}"]\npub mod port;`)
    .replace(/^pub mod wire;$/m, `#[path = "${u.mod}_wire.rs"]\npub mod wire;`)
    .replace(/js_name = "([^"]+)"/g, (_, name) => `js_name = "${u.mod}__${name}"`)
    .replace(/^\/\/!.*\n/gm, "");
  return `//! \`${u.source}\`: the bindings of rust/${u.crate}, generated from its lib.rs by scripts/rust-wasm.mjs.\n\n${out}`;
}

/**
 * A unit's generated `wire.rs`, with one fix: the binary wire must never write a marker
 * (`{"$undefined": true}`, `{"$num": "NaN"}`, `{"$utf16": [..]}`) as an object where its schema
 * expects one, or JS receives the marker object instead of the value it stands for (an
 * `undefined` element of a sorted list, for one). Such a value is a mismatch: the call falls back
 * to the JSON path, which decodes markers. Only the schemas that cannot read a marker refuse it.
 */
function patchedWire(u) {
  const wire = readFileSync(join(u.dir, "src", "wire.rs"), "utf8");
  const head = "pub fn write_value(w: &mut Writer, v: &Value, schema: &Schema) -> Result<(), String> {\n";
  if (!wire.includes(head)) throw new Error(`${u.crate}/src/wire.rs: write_value not found`);
  const guard = `${head}    if ["$undefined", "$num", "$utf16"].iter().any(|key| marker(v, key).is_some())
        && !matches!(schema, Schema::Dyn | Schema::OptJs(_) | Schema::Num | Schema::F64 | Schema::Str16)
    {
        return Err(mismatch("a plain value", v));
    }
`;
  return `// rust/${u.crate}/src/wire.rs with the marker guard in write_value (scripts/rust-wasm.mjs, patchedWire).\n${wire.replace(head, guard)}`;
}

/** The aggregate's dependencies: the union of the units'. */
function dependencies(list) {
  const deps = new Map();
  for (const u of list) {
    const toml = readFileSync(join(u.dir, "Cargo.toml"), "utf8");
    const section = toml.split(/^\[dependencies\]$/m)[1]?.split(/^\[/m)[0] ?? "";
    for (const line of section.split("\n")) {
      const m = /^([A-Za-z0-9_-]+)\s*=\s*(.+)$/.exec(line.trim());
      if (!m) continue;
      const [, name, spec] = m;
      if (/path\s*=/.test(spec) && !/"\.\.\/eo-js"/.test(spec)) {
        throw new Error(`${u.crate} depends on ${name} by path: include its port with #[path] instead (rust/RULES.md)`);
      }
      const seen = deps.get(name);
      if (seen && seen !== spec) throw new Error(`${name}: ${u.crate} asks for ${spec}, another unit for ${seen}`);
      deps.set(name, spec);
    }
  }
  return [...deps].map(([name, spec]) => `${name} = ${spec}`).join("\n");
}

function generateCrate(list) {
  const withHelper = (file) => list.find((u) => existsSync(join(u.dir, "src", file)));
  const js = withHelper("js.rs");
  const utf16 = withHelper("utf16.rs");
  rmSync(join(aggDir, "src"), { recursive: true, force: true });
  mkdirSync(join(aggDir, "src", "units"), { recursive: true });
  writeFileSync(
    join(aggDir, "Cargo.toml"),
    `# Generated by scripts/rust-wasm.mjs from rust/units.json: do not edit.
[package]
name = "eo-wasm"
version = "0.1.0"
edition = "2024"
rust-version = "1.97"
publish = false
description = "EO's Rust ports in one WebAssembly module"

[lib]
crate-type = ["cdylib"]

[dependencies]
${dependencies(list)}

[profile.release]
lto = true
codegen-units = 1
opt-level = 3
`,
  );
  const lib = [
    "//! EO's Rust ports in one WebAssembly module. Generated by scripts/rust-wasm.mjs: do not edit.",
    "//!",
    "//! Each unit's bindings are a module of `units`; the helpers every unit shares are one copy here.",
    "",
    "#![allow(clippy::all, dead_code, unused_imports)]",
    "",
    js ? `#[path = "${relative(join(aggDir, "src"), join(js.dir, "src", "js.rs"))}"]\npub mod js;` : "",
    utf16 ? `#[path = "${relative(join(aggDir, "src"), join(utf16.dir, "src", "utf16.rs"))}"]\npub mod utf16;` : "",
    "",
    "pub mod units {",
    ...list.map((u) => `    pub mod ${u.mod};`),
    "}",
    "",
  ].join("\n");
  writeFileSync(join(aggDir, "src", "lib.rs"), lib);
  for (const u of list) {
    writeFileSync(join(aggDir, "src", "units", `${u.mod}.rs`), unitModule(u));
    if (existsSync(join(u.dir, "src", "wire.rs"))) writeFileSync(join(aggDir, "src", "units", `${u.mod}_wire.rs`), patchedWire(u));
  }
  writeFileSync(join(aggDir, ".gitignore"), "target/\npkg/\n");
}

function build() {
  execFileSync("cargo", ["build", "--release", "--target", "wasm32-unknown-unknown"], { cwd: aggDir, stdio: "inherit" });
  const out = join(aggDir, "pkg");
  rmSync(out, { recursive: true, force: true });
  execFileSync("wasm-bindgen", ["--target", "web", "--out-dir", out, join(aggDir, "target", "wasm32-unknown-unknown", "release", "eo_wasm.wasm")], { stdio: "inherit" });
  return { glue: readFileSync(join(out, "eo_wasm.js"), "utf8"), wasm: readFileSync(join(out, "eo_wasm_bg.wasm")) };
}

/** rust-anything's JS bindings for one unit, as a function of that unit's slice of the module. */
function unitBindings(u) {
  const cjs = readFileSync(join(u.dir, "index.cjs"), "utf8");
  const requireLine = /^const native = require\('\.\/pkg\/[^']+'\)\n/m;
  if (!requireLine.test(cjs)) throw new Error(`${u.crate}/index.cjs: no native require line to replace`);
  // rust-anything's decoders build objects with `o[k] = v`, which for the key `"__proto__"` sets
  // the object's prototype instead of adding the property, so an environment variable or a
  // field of that name vanished on its way back from Rust. Every such assignment goes through
  // `__own`, which defines the key as JSON.parse and Object.fromEntries do.
  const body = cjs
    .replace(requireLine, "")
    .replace(/\b(o\d*)\[(k\d*)\] = ([^\n;}]+)/g, (_, o, k, v) => `__own(${o}, ${k}, ${v.trim()})`);
  if (/\brequire\(/.test(body)) throw new Error(`${u.crate}/index.cjs requires a module this script does not provide`);
  return `// @ts-nocheck
// rust-anything's bindings for rust/${u.crate} (its index.cjs), handed that unit's slice of the module.
// Generated by scripts/rust-wasm.mjs: do not edit.
export function bind(native) {
  const module = { exports: {} };
  const __own = (o, k, v) => {
    if (k === "__proto__") Object.defineProperty(o, k, { value: v, enumerable: true, writable: true, configurable: true });
    else o[k] = v;
  };
${body}
  return module.exports;
}
`;
}

function generatePackage(list, { glue, wasm }) {
  rmSync(genDir, { recursive: true, force: true });
  mkdirSync(join(genDir, "units"), { recursive: true });
  // The web target's default loader fetches a file next to the glue: EO only ever passes bytes.
  const pure = glue.replace(/new URL\('eo_wasm_bg\.wasm', import\.meta\.url\)/g, "undefined");
  if (/import\.meta/.test(pure)) throw new Error("the wasm-bindgen glue still reads import.meta");
  writeFileSync(join(genDir, "glue.ts"), `// @ts-nocheck\n// wasm-bindgen's glue for rust/eo-wasm. Generated by scripts/rust-wasm.mjs: do not edit.\n${pure}`);
  writeFileSync(join(genDir, "wasm.ts"), `// rust/eo-wasm, compiled. Generated by scripts/rust-wasm.mjs: do not edit.\nexport const WASM_BASE64 = "${wasm.toString("base64")}";\n`);
  for (const u of list) writeFileSync(join(genDir, "units", `${u.mod}.ts`), unitBindings(u));
  const lines = [
    "// Which unit each export of the module belongs to. Generated by scripts/rust-wasm.mjs: do not edit.",
    ...list.map((u) => `import { bind as ${u.mod} } from "./units/${u.mod}.js";`),
    "",
    "export interface UnitSpec {",
    "  readonly prefix: string;",
    "  readonly source: string;",
    "  readonly exports: readonly string[];",
    "  readonly bind: (native: Record<string, unknown>) => Record<string, unknown>;",
    "}",
    "",
    "export const UNITS: Readonly<Record<string, UnitSpec>> = {",
    ...list.map((u) => `  "${u.crate}": { prefix: "${u.mod}__", source: ${JSON.stringify(u.source)}, exports: ${JSON.stringify(u.exports)}, bind: ${u.mod} },`),
    "};",
    "",
  ];
  writeFileSync(join(genDir, "units.ts"), lines.join("\n"));
}

/** The marked block that rebinds one source file's functions to its unit's Rust port. */
function block(u, { rebound: names, kept }) {
  return [
    BEGIN(u.crate) + ` — ${names.length === 1 ? "this function runs" : "these functions run"} as the Rust port in rust/${u.crate}.`,
    "// EO_RUST=off (or EO_RUST_OFF=" + u.crate + ") runs the TypeScript above instead. Written by scripts/rust-wasm.mjs --wire.",
    ...(kept.length ? [`// Kept in TypeScript (why: scripts/rust-wasm.mjs, units()): ${kept.join(", ")}.`] : []),
    'import { rustUnit as __rustUnit } from "@eo/rust";',
    // Pure: a bundle that never calls this module's functions drops the block, and the module.
    `const __rust = /* @__PURE__ */ __rustUnit("${u.crate}");`,
    "if (__rust) {",
    ...names.map((n) => `  // @ts-expect-error -- TS2630: the declaration above is rebound to the Rust port\n  ${n} = __rust.${n};`),
    "}",
    END(u.crate),
    "",
  ].join("\n");
}

function stripBlock(text, crate) {
  const start = text.indexOf(BEGIN(crate));
  if (start < 0) return text;
  const end = text.indexOf(END(crate), start);
  if (end < 0) throw new Error(`unterminated rust block for ${crate}`);
  let before = text.slice(0, start);
  if (before.endsWith("\n\n")) before = before.slice(0, -1);
  return before + text.slice(end + END(crate).length + 1);
}

function wire(list, on) {
  for (const u of list) {
    for (const [source, names] of u.files) {
      const file = join(root, source);
      const text = stripBlock(readFileSync(file, "utf8"), u.crate);
      // A file whose every export stays TypeScript is built and replayed, but wired nowhere.
      writeFileSync(file, on && names.rebound.length > 0 ? `${text.replace(/\n*$/, "\n")}\n${block(u, names)}` : text);
    }
  }
}

/** Every crate's recording, plain and packed. */
function recordings() {
  return readdirSync(rustDir)
    .filter((d) => d.endsWith("-rs"))
    .map((d) => ({ plain: join(rustDir, d, "cases.jsonl"), packed: join(rustDir, d, "cases.jsonl.br") }));
}

function pack() {
  for (const { plain, packed } of recordings()) {
    if (!existsSync(plain)) continue;
    const bytes = readFileSync(plain);
    if (existsSync(packed) && brotliDecompressSync(readFileSync(packed)).equals(bytes)) continue;
    const params = { [zlib.BROTLI_PARAM_QUALITY]: 11, [zlib.BROTLI_PARAM_LGWIN]: 24, [zlib.BROTLI_PARAM_SIZE_HINT]: bytes.length };
    writeFileSync(packed, brotliCompressSync(bytes, { params }));
    console.log(`packed ${relative(root, plain)}`);
  }
}

function unpack() {
  for (const { plain, packed } of recordings()) {
    if (existsSync(packed)) writeFileSync(plain, brotliDecompressSync(readFileSync(packed)));
  }
}

const list = units();
if (args.has("--pack")) {
  pack();
} else if (args.has("--unpack")) {
  unpack();
} else if (args.has("--unwire")) {
  wire(list, false);
} else {
  generateCrate(list);
  if (args.has("--check")) {
    const before = readdirSync(genDir, { recursive: true, withFileTypes: true })
      .filter((e) => e.isFile())
      .map((e) => { const f = relative(genDir, join(e.parentPath, e.name)); return [f, readFileSync(join(genDir, f))]; });
    generatePackage(list, build());
    const stale = before.filter(([f, bytes]) => bytes && Buffer.isBuffer(bytes) && !bytes.equals(readFileSync(join(genDir, String(f)))));
    if (stale.length) {
      console.error(`packages/rust/src/generated is out of date: ${stale.map(([f]) => f).join(", ")}`);
      process.exit(1);
    }
  } else {
    generatePackage(list, build());
  }
  if (args.has("--wire")) wire(list, true);
}
