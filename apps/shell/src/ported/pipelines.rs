//! The pure reads of one route group, answered in Rust from the backend's database
//! (`src/ported/PORTING.md`). The candidates: Pipelines and modules: `pipelines:list`, `pipelineSteps:list`, `pipeline:versions`, `modules:list`, `modules:readiness`, `moduleVersions:list`, `moduleVersions:get`, `moduleTests:list`, `moduleSecrets:list`, `environmentVariables:list`.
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
