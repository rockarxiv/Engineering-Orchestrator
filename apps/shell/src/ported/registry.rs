//! The registry the backend builds at start from its installed packs (`registry.ts`,
//! `installedGate.ts`, `packs/developer/**`), built in Rust from the same contributions
//! (`src/ported/PORTING.md`): roles, item types, entry rule kinds, builtins, and the dispatch
//! gate and capacity bucket the scheduler asks of each item.
//!
//! What the channels that wait on it read (`items:list`, `items:get`, `pipelineSteps:list`,
//! `registry:get`, …) is registered by their own groups; this module is the registry they share.
