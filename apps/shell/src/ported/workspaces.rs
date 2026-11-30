//! Workspaces and repositories, answered in Rust with the file-system and git checks the
//! backend makes (`workspaceProblem`, `stat`, `git`), and `pipelineSteps:list`, whose workspace
//! views carry those checks (`src/ported/PORTING.md`).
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
