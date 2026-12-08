//! The router a launch answers windows with, composed in one place for the Tauri shell and
//! `eo-core-host` alike (rust/W8.md, L1): the ported channels, then each subsystem's where the
//! core owns it, the core's own channels, the assistant's view and list where no backend is
//! spawned, the agents' backends, and the door in front of them all. `apps/shell/tests/router.rs`
//! holds what this composes, for a launch that spawns no Node, to the contract's channels.

use std::path::PathBuf;
use std::sync::Arc;

use super::actor::CoreHandle;
use super::owns::RustOwns;
use crate::ported;
use crate::router::Router;

/// What the router is composed from.
pub struct Routes {
    /// What the ported platform channels ask of the windows.
    pub platform: Arc<dyn ported::platform::Platform>,
    /// The database the ported reads read.
    pub store: Arc<ported::store::Store>,
    /// The writer every ported write goes through, which the door's lock reads too.
    pub writer: Arc<ported::write::Writer>,
    pub secrets: Arc<ported::secrets::Secrets>,
    /// The role prompts this build ships.
    pub prompts: PathBuf,
    /// What the core owns this launch.
    pub owns: RustOwns,
    pub core: CoreHandle,
    /// What the updater answers while the core owns `view`.
    pub updates: super::view::Updates,
    /// Whether a Node backend is spawned beside the core. Where none is, the assistant's view
    /// (W8 C8a) and its list (LD-1) are the core's, never handed back where nothing could take
    /// them.
    pub backend: bool,
}

/// The router for `routes`, in the order the shell has always composed it.
pub fn router(routes: Routes) -> Router {
    let Routes {
        platform,
        store,
        writer,
        secrets,
        prompts,
        owns,
        core,
        updates,
        backend,
    } = routes;
    let door = Arc::new(super::door::Locks(Arc::clone(&writer)));
    let listing = Arc::clone(&store);
    let board = Arc::clone(&store);
    let messages = Arc::clone(&store);
    let mut router = ported::router(
        platform,
        store,
        Arc::clone(&writer),
        secrets,
        prompts.clone(),
    );
    if owns.has(super::view::NAME) {
        router = super::view::register(router, &core, updates);
    }
    if owns.has(super::runtimes::NAME) {
        router = super::runtimes::register(router, &core);
    }
    if owns.has(super::mcp::NAME) {
        router = super::mcp::register(router, &core);
    }
    router = super::channels::register(router, &owns, &core);
    if !backend {
        router = super::channels::assist_view::register(router, &owns, &core);
        router = ported::knowledge::register_without_backend(router, listing);
        // W8 LF-1: the board and the item page, never handed back where nothing could take them.
        router = ported::items::register_without_backend(router, board, Arc::clone(&writer));
        // W8 LF-1: a press on a message copied from the organisation's record, sent there by the
        // core's device record.
        router =
            ported::items_writes::register_without_backend(router, messages, Arc::clone(&writer));
        // W8 LF-2: `items:update` whole, every field, answered on the core's actor.
        router = super::channels::item_update::register_without_backend(router, &owns, &core);
        // `items:assign` with `knowAssignee`: a colleague off the organisation's list written down
        // before a replica's assignment is asked of the record.
        router = super::channels::register_assign_without_backend(router, &owns, &core);
    }
    // W8 C4b's channels read the role prompts and write through the same writer.
    router = super::channels::backends::register(router, &owns, &core, writer, prompts);
    // `handleIpcRequest`'s section lock, before every lockable channel's handler (M1a).
    router.with_door(door)
}
