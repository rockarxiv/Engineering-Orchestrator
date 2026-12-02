//! The supervisor's doors onto its record (`runSupervisor.ts`'s `offerWork`, `device.renewClaims`,
//! `device.release` and `reconcileNow`'s `releaseLeasesOf`), asked of the device record
//! ([`super::seams::DeviceRecord`], S12b) with the supervisor's own [`LocalRecord`] as the local
//! half: whichever record owns an item answers for it, and the record elsewhere is asked first.
//!
//! [`LocalRecord`]: crate::core::record::local_record::LocalRecord

use serde_json::Value;

use super::run_supervisor::Supervisor;
use super::seams::OfferInput;
use super::tick::SchedulingAnswers;
use crate::core::record::local_record::OfferWork;
use crate::core::store::Outcome;

impl Supervisor {
    /// `deviceId()`: which device this machine is on its record, read per use (a sign-in
    /// changes it).
    pub(crate) fn device_id_now(&self) -> String {
        self.seams
            .record
            .device_id()
            .unwrap_or_else(|| self.options.device_id.clone())
    }

    /// `offerWork(deviceId(), capacity, …, runsWhere, blocked)`: the leased dispatches this tick
    /// may start.
    pub(crate) async fn offer_work_now(
        &self,
        answers: &SchedulingAnswers,
        offered: Value,
        capacity: Option<i64>,
    ) -> Outcome<Vec<(Value, Value)>> {
        let device_id = self.device_id_now();
        let local = |capacity: Option<i64>, tick_input: Value| {
            self.with_scheduling(answers, |scheduling| {
                self.record.offer_work(
                    &self.store,
                    &OfferWork {
                        device_id: &device_id,
                        capacity,
                        tick_input,
                        scheduling,
                        runs_on: &self.options.runs_where,
                        at: None,
                    },
                    &|item_id, at| -> Outcome<bool> {
                        self.seams.guards.over_person_budget(item_id, at)
                    },
                )
            })
        };
        let input = OfferInput {
            device_id: device_id.clone(),
            capacity,
            tick_input: offered,
            blocked_runtimes: self.seams.guards.blocked_runtimes(),
        };
        self.seams.record.offer_work(input, &local).await
    }

    /// `offerWork(deviceId, capacity, undefined, DEFAULT_JOB_RUNS_ON, blockedRuntimes)`, as the
    /// record's `record:work` asks it for another device (EO-324, EO-330, EO-796): a fresh tick
    /// input with the asking device's blocked runtimes left out of the pick, offered on the
    /// default placement rather than this supervisor's own, so a desktop is not offered the work a
    /// person put elsewhere. Each offer as `{ dispatch, lease }`.
    pub(crate) async fn offer_work_for(
        &self,
        device_id: &str,
        capacity: i64,
        blocked: &[String],
    ) -> Outcome<Vec<Value>> {
        let answers = self.scheduling_answers().await?;
        let offered = self.with_scheduling(&answers, |scheduling| {
            let (unported, store) = self.deps();
            let built = super::build_tick_input::build_tick_input(
                crate::core::unported::Deps::new(store, &unported),
                scheduling,
                &self.tick_givens()?,
            )?;
            if blocked.is_empty() {
                return Ok(built);
            }
            let held = self.held_by_blocked(&built, scheduling, blocked)?;
            Ok(super::runtime_blocks::without_blocked_runtimes(
                &built, blocked, &held,
            ))
        })?;
        let local = |capacity: Option<i64>, tick_input: Value| {
            self.with_scheduling(&answers, |scheduling| {
                self.record.offer_work(
                    &self.store,
                    &OfferWork {
                        device_id,
                        capacity,
                        tick_input,
                        scheduling,
                        runs_on: crate::core::record::local_record::DEFAULT_JOB_RUNS_ON,
                        at: None,
                    },
                    &|item_id, at| -> Outcome<bool> {
                        self.seams.guards.over_person_budget(item_id, at)
                    },
                )
            })
        };
        let input = OfferInput {
            device_id: device_id.to_owned(),
            capacity: Some(capacity),
            tick_input: offered,
            blocked_runtimes: blocked.to_vec(),
        };
        let offers = self.seams.record.offer_work(input, &local).await?;
        Ok(offers
            .into_iter()
            .map(|(dispatch, lease)| serde_json::json!({ "dispatch": dispatch, "lease": lease }))
            .collect())
    }

    /// `record.renewClaims(deviceId(), [...heldLeases.keys()])`.
    pub(crate) async fn renew_claims_now(&self) -> Outcome<Vec<Value>> {
        let device_id = self.device_id_now();
        let held = self.slots.held_items();
        let local = |device_id: &str, item_ids: &[String]| {
            self.record
                .renew_claims(&self.store, device_id, item_ids)
                .map(Value::Array)
        };
        let renewed = self
            .seams
            .record
            .renew_claims(&device_id, &held, &local)
            .await?;
        Ok(renewed.as_array().cloned().unwrap_or_default())
    }

    /// `record.releaseLease(lease)`.
    pub(crate) async fn release_lease_now(&self, lease: &Value) -> Outcome<()> {
        let local = |lease: &Value| self.record.release_lease(&self.store, lease);
        self.seams.record.release_lease(lease, &local).await
    }

    /// `record.releaseLeasesOf(deviceId(), heldLeases.keys())`.
    pub(crate) async fn release_leases_of_now(&self) -> Outcome<Value> {
        let device_id = self.device_id_now();
        let held = self.slots.held_items();
        let local = |device_id: &str, still_held: &[String]| {
            self.record
                .release_leases_of(&self.store, device_id, still_held)
        };
        self.seams
            .record
            .release_leases_of(&device_id, &held, &local)
            .await
    }
}
