//! The engine as native code (rust/CORE.md, W7b): `packages/engine`'s `tick` and its dispatch
//! checks (`scheduler`), `assembleContext` and its two siblings (`context`), and
//! `validatePipeline` with what it reaches (`pipeline_validation`, `entry_rules`,
//! `step_brief`).
//!
//! These were never ported to WebAssembly because their inputs carry callbacks, and the
//! bindings cross as data (rust/README.md). Natively a callback is a closure: `capacityKeyOf`
//! and `dispatchGate` on the tick's input, each `SectionRenderer`'s `render`, and the lookups
//! `touchesHolds` and `webhookReach` are handed. The recordings under `recordings/` are the
//! TypeScript's calls with each callback's answers as tables, and `tests/replay.rs` holds this
//! crate to them.
//!
//! Pure, as `packages/engine` is (invariant 2): data in, data out, no clock, no I/O. The
//! engine's domain neutrality holds here too: `packages/engine/src/domainNeutrality.test.ts`
//! scans these sources with the engine's own.
//!
//! Dark: nothing in production calls this crate yet. W7d's supervisor will.

pub mod context;
pub mod entry_rules;
pub mod js;
pub mod pipeline_validation;
pub mod scheduler;
pub mod step_brief;

pub use js::{JsMap, JsResult, JsSet};
