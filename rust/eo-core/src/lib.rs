//! EO's Rust core (rust/CORE.md, rust/W8.md K1): the state the TypeScript backend keeps in
//! memory, moved into Rust one subsystem at a time, and the channels answered in Rust.
//!
//! A library with no window and no pack in it. The Tauri shell (`apps/shell`, `eo-shell`) and
//! `eo-core-host` compose it with the installed packs; the core builds without any pack
//! installed (invariant 13), which `tests/pack_boundary.rs` holds it to.
//!
//! - [`core`]: the actor, its subsystems and the channels it answers.
//! - [`ported`]: the channels answered in Rust from the database (`ported/PORTING.md`).
//! - [`router`]: where a window's contract call goes.
//! - [`link`]: what crosses between the shell and the TypeScript backend (apps/shell/LINK.md).
//! - [`pack`]: what a pack contributes ([`pack::Pack`]).
//! - [`resources`]: where the files EO reads at runtime are, packaged or not (rust/W8.md N1).

pub mod backend;
pub mod core;
pub mod keychain;
pub mod link;
pub mod node_path;
pub mod pack;
pub mod ported;
pub mod resources;
pub mod router;
