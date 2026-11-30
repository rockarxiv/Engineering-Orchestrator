//! Jobs and the schedule, answered in Rust (`src/ported/PORTING.md`): the candidates are
//! `jobs:list`, `jobs:get`, `jobs:pause`, `jobs:regenerateSecret`, and the time-zone and
//! collation reads the first wave left (`runs:summary`, `costs:getDaily`), on the phase-1 ports
//! `desktop-schedule-rs` (cron, IANA zones at Electron's tzdata) and `core-schemas-jobs-rs`.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; the reasons for
//! any left with the backend are recorded here.

use std::sync::Arc;

use super::store::Store;
use super::write::Writer;
use crate::router::Router;

pub const CHANNELS: [&str; 0] = [];

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let _ = (store, writer);
    router
}
