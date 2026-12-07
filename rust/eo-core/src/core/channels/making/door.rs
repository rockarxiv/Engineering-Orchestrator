//! The creation door (EO-736, ARCHITECTURE.md, "Entry rules"): `withModuleEntryChecks(db,
//! "creation", body)` for work filed by hand, by an agent or by a module — `work:submitItem`,
//! `work:submitPlan` and a module's `ctx.create`.
//!
//! As at the doors that move an item that exists ([`super::super::entry`]), the body writes in
//! one synchronous pass and a module is a subprocess, so the body is run again rather than split:
//! run with the verdicts reached so far, an item meeting a module rule with none is refused before
//! anything is written (`createItem`'s `creationRefusal`, [`run_with_entry_verdicts`]) and noted;
//! the noted checks are run, and the body runs again with their verdicts. Here the check is the
//! core's own ([`EntryChecker::refusal`]), on the module host module steps run on, since the item
//! does not exist yet and its view is the one the core builds for a job's arrival.

use crate::core::jobs::entry::{EntryChecker, Verdicts, refusal_without_host};
use crate::core::roles::item_create::run_with_entry_verdicts;
use crate::core::store::Outcome;

/// `MAX_ROUNDS`: more rounds than a door has items to file.
const MAX_ROUNDS: usize = 64;

/// The creation door's name (`EntryDoor`).
const DOOR: &str = "creation";

/// `withModuleEntryChecks(db, "creation", body)`: `body` run until every module rule it met has a
/// verdict, each pending check run once, in the order met; answered with what its last run
/// returned. With no checker, every check says it cannot run here (`configured === null`).
pub async fn with_creation_checks<T>(
    checker: Option<&EntryChecker>,
    mut body: impl FnMut() -> Outcome<T>,
) -> Outcome<T> {
    let mut verdicts = Verdicts::new();
    for _ in 0..MAX_ROUNDS {
        let (result, pending) = run_with_entry_verdicts(DOOR, &verdicts, false, &mut body);
        // A throw leaves the door as it leaves the TypeScript's loop, whatever it met.
        let answer = result?;
        let fresh: Vec<_> = pending
            .into_iter()
            .filter(|arrival| !verdicts.contains_key(&arrival.fingerprint))
            .collect();
        if fresh.is_empty() {
            return Ok(answer);
        }
        for arrival in fresh {
            let verdict = match checker {
                Some(checker) => checker.refusal(&arrival).await,
                None => refusal_without_host(&arrival),
            };
            verdicts.insert(arrival.fingerprint.clone(), verdict);
        }
    }
    run_with_entry_verdicts(DOOR, &verdicts, true, body).0
}
