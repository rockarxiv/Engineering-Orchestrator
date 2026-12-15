//! W7c, memory (rust/CORE.md, "W7 is developed in four dark sub-steps"): the synchronous
//! functions of `apps/desktop/src/main/memory/` the core calls, on W7a's store, with what they
//! ask of functions not yet ported answered through [`Unported`](super::unported::Unported).
//!
//! Each is held to the TypeScript by `apps/shell/tests/ported/memory.rs`, replaying
//! `apps/shell/tests/fixtures/ported-memory.json` (recorded by
//! `apps/desktop/src/main/shell/ported.memory.test.ts`): what it returns or throws, what it pushes,
//! every question it asks and in what order, and a learning review's state after each call.
//!
//! - [`container_scope`]: a container's memory scope, when its work finished, and the item a
//!   scope names (EO-596).
//! - [`dispatch`]: the scopes a dispatch draws from, the task a selection is told, and the
//!   memory a dispatch is given — in two halves around the `memory_select` side call, which is
//!   W7d's to make.
//! - [`extraction`]: what a run produced, whether extraction is asked about it, and what the
//!   small model is told; the `memory_extract` side call itself is W7d's.
//! - [`writes`]: `applyMemoryWrite`, a `MemoryWriteRequest` turned into the memories repo's write.
//! - [`review_skills`]: the learning review's skill tools (EO-718): read before write, a
//!   person's lock, the body limit, every write one version through `saveSkill` with the run as
//!   author, and a quiet chat's review holding its writes until it ends (EO-788).
//! - [`skill_proposals`]: consolidation's skill proposals applied, held back (a person's discard
//!   or archive of a skill a consolidation made, EO-512/EO-719) or refused.
//! - [`quiet_chats`]: which of a quiet chat's threads are owed a review.
//! - [`consolidation`]: when a scope is consolidated, backs off and is stuck.
//! - [`consolidation_prompts`], [`consolidation_answers`]: what a consolidation is told, how its
//!   rewrites are checked, and the answers it is held to (W7d S10c; the consolidator itself is
//!   `supervisor::consolidator`).
//!
//! What `memory/` already had ported to WebAssembly (`desktop-memory-rs`: the selection's
//! ordering and section, the learning review's prompts, the note's argument checks, the writing
//! section) is used from that crate. Left for W7d: `extractMemory`, `writeMemoryNote` and the
//! consolidator, which make side calls or write through a record (S10a, S10c); and the duplicate
//! finders (`closestEntries`, `nearDuplicateGroups`), which
//! need the full-text index's fold (`db/textFold`, `db/approximateSearch`).
//!
//! Dark: nothing in production calls this yet.

pub mod answers;
pub mod consolidation;
pub mod consolidation_answers;
pub mod consolidation_prompts;
pub mod container_scope;
pub mod dispatch;
pub mod duplicates;
pub mod extraction;
pub mod js;
pub mod quiet_chats;
pub mod review_skills;
pub mod skill_proposals;
#[cfg(test)]
mod tests;
pub mod writes;
