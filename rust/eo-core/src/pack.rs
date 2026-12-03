//! What a pack contributes to the core (rust/W8.md, "What shapes it"): the Rust `Pack` trait,
//! which mirrors `CodePack` (`apps/desktop/src/main/packs/pack.ts`).
//!
//! The core never names a pack. The composition root (the shell's `main` and `eo-core-host`)
//! is the one place that does, and `tests/pack_boundary.rs` holds the core's dependencies on
//! pack crates to a checked-in allowlist. The trait is empty until R1 gives it the registry and
//! the rest of `CodePack`'s contributions.

/// An installed pack.
pub trait Pack {}
