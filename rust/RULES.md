# Port rules

Behavior the port must keep exactly, learned from corrections. Every agent prompt rust-anything writes includes these rules. Edit them by hand, or add one with `rust-anything rules --add`.

- Read every input value with the shared eo-js crate (rust/eo-js, path dependency eo-js = { path = "../eo-js" }): Js::get for property reads, strict_eq for ===, to_number/gt/lt for arithmetic and comparisons, eo_js::sort for Array.prototype.sort, Js::filter/find/some/every for array methods, so malformed inputs throw exactly where the TypeScript throws.
- Exported port functions take and return serde_json::Value (not String or typed structs) unless the TypeScript parameter is a primitive the recorded cases only ever pass as that primitive; run rust-anything refresh after changing a signature.
- Constants imported from @eo/core are written as Rust consts marked // recorded-literal: the constant NAME from @eo/core; helper functions imported from @eo/core are ported into the unit (or into eo-js when two units need them), never called back into TypeScript.
- Keep the original's structure and comments' intent; do not fix bugs during the port; never edit cases.jsonl or the TypeScript sources.
- Never add another bridged crate (rust/*-rs) as a Cargo path dependency: their generated wire exports collide at wasm-bindgen. Reuse another unit's port by including its source: #[path = "../../<crate>/src/port.rs"] mod <name>; (see rust/refinegraph-rs/src/port.rs).
- Before writing a JS-semantics helper, look for one in rust/eo-js and in the finished ports (archive-rs, templatemerge-rs, dag-rs, watch-rs have private Key/SameValueZero, iterate, spread, prop, JSON.stringify, js_add helpers) and copy rather than reinvent.
- Before finishing, grep the repo for real callers of each ported function (apps/desktop/src, packages/*/src): where a caller passes a Set, a Map, or another non-JSON value, handle its marker ({"$set": [..]}, {"$map": [[k, v]..]}) as the JS would iterate or read it, and add such inputs to a unit test even if the recording has none (the desktop app passed a Set to allocateSkillSlugs that no recorded case covered).
