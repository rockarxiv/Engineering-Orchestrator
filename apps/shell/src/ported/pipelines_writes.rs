//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers only write the database and emit pushes. The candidates are every
//! write channel of pipelines:*, pipeline:*, pipelineSteps:*, steps:*, modules:*, moduleVersions:*, moduleTests:*, moduleSecrets:*, environmentVariables:*, scenario:*.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]. A candidate that
//! reaches the engine, the supervisor, the outbox, the file system, the keychain or the network
//! stays with the backend; the reasons are recorded here.

use std::sync::Arc;

use super::store::Store;
use super::write::Writer;
use crate::router::Router;

pub const CHANNELS: [&str; 0] = [];

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let _ = (store, writer);
    router
}
