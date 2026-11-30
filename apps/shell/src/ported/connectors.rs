//! MCP servers and connectors, answered in Rust on the ported secret store
//! (`src/ported/secrets.rs`) and the connectors fold the packs install
//! (`src/ported/PORTING.md`).
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; the reasons for
//! any left with the backend are recorded here.

use std::sync::Arc;

use super::secrets::Secrets;
use super::store::Store;
use super::write::Writer;
use crate::router::Router;

pub const CHANNELS: [&str; 0] = [];

pub fn register(
    router: Router,
    store: Arc<Store>,
    writer: Arc<Writer>,
    secrets: Arc<Secrets>,
) -> Router {
    let _ = (store, writer, secrets);
    router
}
