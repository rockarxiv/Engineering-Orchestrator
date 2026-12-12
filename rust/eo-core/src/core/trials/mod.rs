//! W7c, the trials (rust/CORE.md, "W7 is developed in four dark sub-steps"): the synchronous
//! functions of `apps/desktop/src/main/trials/` the core calls, on W7a's store, with what they ask
//! of functions not yet ported answered through [`Unported`](super::unported::Unported).
//!
//! Each is held to the TypeScript by `apps/shell/tests/ported/trials.rs`, replaying
//! `apps/shell/tests/fixtures/ported-trials.json` (recorded by
//! `apps/desktop/src/main/shell/ported.trials.test.ts`): what it returns or throws, the comments it
//! posts and what they announce, every question it asks and in what order, and the comment rows it
//! leaves.
//!
//! - [`step_modes`]: how one step runs for one trial item, real, redirected or mocked (EO-584),
//!   and whose secrets a run on it reads.
//! - [`on_behalf`]: the note on what the assistant did in the person's place on a trial (EO-585),
//!   the acting agent a stand-in's write names, and the roles' readers of it (`standInAgentIds`,
//!   `isStandInReply`, `withoutOnYourBehalfNote`).
//! - [`modules`]: which module a trial runs for a step's module (EO-588), and its code's digest.
//! - [`trial_loop`]: the draft's test-fix loop (EO-586): what a trial item does wakes the
//!   assistant in the conversation the trial came from, and the guardrails stop the loop with a
//!   comment asking the person (invariant 8). The engine's nudge is asked as
//!   `engine.notifyStateChange`.
//!
//! - [`design`], [`making`] and [`save`] (W8 C8b): Approve design — the trial made from a design
//!   card through a trial's save, its first round filed and planned in one transaction — and the
//!   same work done and taken back, which is the supervisor's `proposedTrialProblem`.
//!
//! Left for W7d and after: discarding a trial (`discard.ts`: files, worktrees and the record, all
//! asynchronous), and the design and publish cards (`design.ts`, `designCard.ts`,
//! `publishCard.ts`, `trials.ts`): they make trials through `savePipeline` and the assistant's
//! drafts (`roles/assist.ts`) inside a what-if transaction, which move with the configuration
//! handlers and the roles; `saveTrialPlan`, which only they call, goes with them, and
//! `outsideReachForSteps` with the query handler that is its one caller.
//!
//! Dark: nothing in production calls this yet.

pub mod design;
pub mod making;
pub mod modules;
pub mod on_behalf;
pub mod publish_card;
pub mod save;
pub mod step_modes;
pub mod trial_loop;
