//! A pipeline's `module` entry rules at a door that moves an item which exists (EO-736,
//! ARCHITECTURE.md, "Entry rules"): `items:move`'s `move`, `items:decide`'s and a run's hand-off's
//! `route` — `modules/entryChecks.ts`'s `withModuleEntryChecks` and the verdict half of
//! `db/repos/entryRulesRepo.ts` (`runWithEntryVerdicts`, `moduleVerdict`).
//!
//! A door writes in one synchronous pass and a module is a subprocess, so the door is run twice
//! or more rather than split in half: run with the verdicts reached so far, a module rule it meets
//! with none refuses (before anything is written, as every entry refusal does) and is noted as
//! pending; the pending checks are run, and the door runs again with their verdicts. A verdict is
//! keyed by the arrival and by the rules and module revisions it was reached under, so one whose
//! rules or module changed while it ran is not found on the next try. After the last round, a
//! check still without a verdict refuses, saying it cannot run here.
//!
//! The check itself — the module run on the item as it would enter, `ctx.item()` and the rest —
//! is `moduleEntryRefusal`, run on the core's own module host where a supervisor is installed
//! (`module_answers::entry_refusal`, W8 LC-2: the item's view as the store holds it, on the
//! destination, its pull request's target asked of the pack, `ctx.run` as a module step's).
//! Where none is (a door replayed alone) it is asked of the pack the door was given
//! (`call pack.modules.entryRefusal`), which nothing in a running core reaches any more.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::future::Future;
use std::rc::Rc;

use serde_json::{Value, json};

use super::commands::{field, text};
use super::live::Doors;
use crate::core::jobs::entry::{
    CHANGED_WHILE_RUNNING, EntryModule, NOWHERE_WAITS, basis_of, entry_check_module, refusing_of,
    unfit_module_clause,
};
use crate::core::repo;
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::Pack;

/// `PENDING`: the placeholder a check yet to run refuses with; never shown, since the door runs it
/// and tries again.
const PENDING: &str = "An entry check is still to run.";

/// `MAX_ROUNDS`: more rounds than a door has items to move.
const MAX_ROUNDS: usize = 64;

/// One arrival a module rule has to judge, as the door met it (`PendingEntryCheck`).
struct Pending {
    fingerprint: String,
    door: String,
    item: Value,
    from_step_id: Value,
    checks: Value,
}

/// The door being run (`DoorVerdicts`): the verdicts reached so far, what it met without one, and
/// whether these are all there will be. Everything else is `base`'s.
pub struct EntryDoors {
    store: Rc<Store>,
    base: Rc<dyn Doors>,
    verdicts: RefCell<BTreeMap<String, Option<String>>>,
    pending: RefCell<Vec<Pending>>,
    last: Cell<bool>,
}

impl EntryDoors {
    pub fn new(store: Rc<Store>, base: Rc<dyn Doors>) -> Self {
        Self {
            store,
            base,
            verdicts: RefCell::new(BTreeMap::new()),
            pending: RefCell::new(Vec::new()),
            last: Cell::new(false),
        }
    }

    /// `moduleVerdict(db, item, false, fromStepId)` with `checks` as the door met them.
    fn verdict(
        &self,
        door: &str,
        item: &Value,
        from_step_id: &Value,
        checks: &Value,
    ) -> Outcome<Option<String>> {
        let Value::String(pipeline_id) = field(item, "pipelineId") else {
            return Ok(None);
        };
        let checks = checks.as_array().cloned().unwrap_or_default();
        if checks.is_empty() {
            return Ok(None);
        }
        let mut modules: Vec<Option<EntryModule>> = Vec::with_capacity(checks.len());
        for check in &checks {
            modules.push(
                self.store
                    .read(|connection| entry_check_module(connection, check))?,
            );
        }
        let pipeline_name = self
            .store
            .read(|connection| repo::pipelines::get_pipeline(connection, pipeline_id))?
            .map_or_else(
                || "This pipeline".to_owned(),
                |pipeline| text(field(&pipeline, "name")),
            );
        let refusing =
            |index: usize, why: &str| refusing_of(&pipeline_name, &checks, &modules, index, why);
        // The modules as they are now, whatever any check found earlier: one deleted, unapproved
        // or edited out of being an entry check keeps the item out, in the listed order.
        let unfit = || -> Outcome<Option<String>> {
            for (index, check) in checks.iter().enumerate() {
                if let Some(why) = unfit_module_clause(check, modules[index].as_ref())
                    .map_err(|error| Thrown(error.to_string()))?
                {
                    return Ok(Some(refusing(index, &why)));
                }
            }
            Ok(None)
        };
        let cannot_run_here =
            |why: &str| -> Outcome<String> { Ok(unfit()?.unwrap_or_else(|| refusing(0, why))) };
        // `arrivalKeyOf(door, item, false, fromStepId)`: the item as it would enter, without its
        // times.
        let mut facts = item.clone();
        if let Value::Object(fields) = &mut facts {
            fields.remove("createdAt");
            fields.remove("updatedAt");
        }
        let arrival_key = json!({
            "door": door,
            "creating": false,
            "fromStepId": from_step_id,
            "facts": facts,
        })
        .to_string();
        let fingerprint = format!("{arrival_key}\n{}", basis_of(&checks, &modules));
        if let Some(verdict) = self.verdicts.borrow().get(&fingerprint) {
            return match verdict {
                Some(refused) => Ok(Some(refused.clone())),
                None => unfit(),
            };
        }
        if self.last.get() {
            let prefix = format!("{arrival_key}\n");
            let changed = self
                .verdicts
                .borrow()
                .keys()
                .any(|key| key.starts_with(&prefix));
            return cannot_run_here(if changed {
                CHANGED_WHILE_RUNNING
            } else {
                NOWHERE_WAITS
            })
            .map(Some);
        }
        let mut pending = self.pending.borrow_mut();
        if !pending.iter().any(|each| each.fingerprint == fingerprint) {
            pending.push(Pending {
                fingerprint,
                door: door.to_owned(),
                item: item.clone(),
                from_step_id: from_step_id.clone(),
                checks: Value::Array(checks.clone()),
            });
        }
        Ok(Some(PENDING.to_owned()))
    }
}

impl Doors for EntryDoors {
    fn module_verdict(
        &self,
        door: &str,
        item: &Value,
        from_step_id: &Value,
        checks: &Value,
    ) -> Outcome<Option<String>> {
        self.verdict(door, item, from_step_id, checks)
    }
    fn version_move_asked(&self, item_id: &str, version: &Value, comment_id: &str, note: &str) {
        self.base
            .version_move_asked(item_id, version, comment_id, note);
    }
    fn record_memory_consolidations(
        &self,
        scope: &Value,
    ) -> crate::core::supervisor::seams::LocalFuture<Outcome<Value>> {
        self.base.record_memory_consolidations(scope)
    }
}

/// `withModuleEntryChecks(db, door, body)`: `body` run until every module rule it met has a
/// verdict, each pending check run once, in the order met, by the backend's
/// `moduleEntryRefusal`; answered with what its last run returned.
pub async fn with_module_entry_checks<T, F, Fut>(
    store: Rc<Store>,
    base: Rc<dyn Doors>,
    pack: Rc<dyn Pack>,
    body: F,
) -> Outcome<T>
where
    F: Fn(Rc<EntryDoors>) -> Fut,
    Fut: Future<Output = Outcome<T>>,
{
    let doors = Rc::new(EntryDoors::new(store, base));
    for _ in 0..MAX_ROUNDS {
        doors.pending.borrow_mut().clear();
        let result = body(Rc::clone(&doors)).await?;
        let fresh: Vec<Pending> = std::mem::take(&mut *doors.pending.borrow_mut())
            .into_iter()
            .filter(|check| !doors.verdicts.borrow().contains_key(&check.fingerprint))
            .collect();
        if fresh.is_empty() {
            return Ok(result);
        }
        for check in fresh {
            let verdict = match crate::core::supervisor::install::installed() {
                // The core's own module host, as a module step's run has it (W8 LC-2).
                Some(supervisor) => {
                    let checks = check.checks.as_array().cloned().unwrap_or_default();
                    let arrival = crate::core::jobs::entry::ExistingArrival {
                        door: &check.door,
                        item: &check.item,
                        from_step_id: &check.from_step_id,
                        checks: &checks,
                    };
                    crate::core::supervisor::module_answers::entry_refusal(&supervisor, &arrival)
                        .await
                        .map_err(Thrown)?
                }
                // No supervisor on this thread (a replay of a door alone): the pack's answer.
                None => pack
                    .call(
                        "modules",
                        "entryRefusal",
                        json!({
                            "door": check.door,
                            "item": check.item,
                            "fromStepId": check.from_step_id,
                            "checks": check.checks,
                        }),
                        None,
                    )
                    .await
                    .map_err(Thrown)?
                    .as_str()
                    .map(str::to_owned),
            };
            doors
                .verdicts
                .borrow_mut()
                .insert(check.fingerprint, verdict);
        }
    }
    // A body that keeps meeting arrivals it has not met before is not settling: run once more
    // with what it has, a check still without a verdict refusing.
    doors.last.set(true);
    body(doors).await
}

/// No module rule judged: `itemEntryRefusal(…, judgeModules = false)`, for a caller that runs the
/// module rules itself once the data rules pass (a run's hand-off).
pub struct DataRulesOnly;

impl Doors for DataRulesOnly {
    fn module_verdict(&self, _: &str, _: &Value, _: &Value, _: &Value) -> Outcome<Option<String>> {
        Ok(None)
    }
    fn version_move_asked(&self, _: &str, _: &Value, _: &str, _: &str) {}
    fn record_memory_consolidations(
        &self,
        _: &Value,
    ) -> crate::core::supervisor::seams::LocalFuture<Outcome<Value>> {
        Box::pin(std::future::ready(Ok(Value::Array(Vec::new()))))
    }
}

/// The doors of the core's own channels (F1b): a version move on a record's copy told on the
/// core's bus (`notifyVersionMoveAsked`), where the device record's outbound queue hears it; a
/// moved project's consolidations asked of the organisation's record through the device record
/// (`remote.memoryConsolidations`). A module entry rule is [`EntryDoors`]'.
pub struct CoreDoors(pub std::rc::Weak<crate::core::actor::Core>);

impl Doors for CoreDoors {
    fn module_verdict(&self, _: &str, _: &Value, _: &Value, _: &Value) -> Outcome<Option<String>> {
        Err(Thrown(
            "a module entry rule was met outside withModuleEntryChecks".into(),
        ))
    }
    fn version_move_asked(&self, item_id: &str, version: &Value, comment_id: &str, note: &str) {
        if let Some(core) = self.0.upgrade() {
            core.bus
                .announce(&crate::core::bus::Announcement::VersionMoveAsked {
                    item_id: item_id.to_owned(),
                    version: version.as_i64().unwrap_or_default(),
                    comment_id: comment_id.to_owned(),
                    note: note.to_owned(),
                });
        }
    }
    fn record_memory_consolidations(
        &self,
        scope: &Value,
    ) -> crate::core::supervisor::seams::LocalFuture<Outcome<Value>> {
        let scope = scope.clone();
        Box::pin(async move {
            match crate::core::record::device_record::installed() {
                Some(record) => record.memory_consolidations(&scope).await,
                None => Err(Thrown(
                    "this project's consolidations are its organisation's record's, and this core has no device record".into(),
                )),
            }
        })
    }
}
