//! The pure reads of one route group, answered in Rust from the backend's database
//! (`src/ported/PORTING.md`). The candidates: Configuration and what EO knows: `guards:get`, `memory:list`, `memory:search`, `memory:get`, `assist:list`, `gallery:list`, `suggestions:detail`, `registry:get`, `repositoryIntelligence:getConfig`.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; a candidate that
//! turns out to write, or to need what only the backend holds, stays with the backend.

use std::sync::Arc;

use super::store::Store;
use crate::router::Router;

pub const CHANNELS: [&str; 0] = [];

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let _ = store;
    router
}
