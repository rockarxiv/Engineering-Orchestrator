//! The record (`record/record.ts`, EO-322, ARCHITECTURE.md "The record"): what a device asks of
//! whoever owns item state and runs the only scheduler.
//!
//! W7d S5 ports the record that is this process, [`local_record::LocalRecord`]
//! (`record/localRecord.ts`): the sweep of claims nobody renewed, the pick, the lease granted with
//! the offer, and the writes a device reports through it (the transition, the run event, the
//! comment). The record that is somewhere else (`remoteRecord.ts`) is S12's, and stays behind
//! `supervisor::seams::DeviceRecord` until then.

pub mod local_record;
