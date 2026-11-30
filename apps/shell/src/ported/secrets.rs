//! The secrets the backend keeps encrypted (`secrets/`, `osCrypt.ts`), read and written in
//! Rust with the same keys (`src/keychain`), and the channels that depend on them
//! (`src/ported/PORTING.md`): module secrets, environment variables, MCP-server secrets.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; the reasons for
//! any left with the backend are recorded here.

use std::path::PathBuf;
use std::sync::Arc;

use super::store::Store;
use super::write::Writer;
use crate::link::Keychain;
use crate::router::Router;

/// What the backend's secret store is built from: the os_crypt keys the shell found in the
/// keychain (the same ones `hello` hands the backend) and the data directory its files live in.
pub struct Secrets {
    pub keychain: Keychain,
    pub user_data: PathBuf,
}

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
