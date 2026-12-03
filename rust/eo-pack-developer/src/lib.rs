//! EO's developer pack in Rust (rust/W8.md, "What shapes it"): its own crate beside `eo-core`,
//! which does not depend on it (invariant 13, `rust/eo-core/tests/pack_boundary.rs`).
//!
//! Empty for now. The pack is `apps/desktop/src/main/packs/developer`'s TypeScript, reached over
//! the pack link (`NodePack`); R1 gives [`Pack`] its contributions, and the P slices port the
//! pack's parts here, one subdirectory each.

use eo_core::pack::Pack;

/// The developer pack, as the composition root installs it.
#[derive(Debug, Default, Clone, Copy)]
pub struct DeveloperPack;

impl Pack for DeveloperPack {}
