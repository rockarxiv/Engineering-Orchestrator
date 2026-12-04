//! The record (`record/record.ts`, EO-322, ARCHITECTURE.md "The record"): what a device asks of
//! whoever owns item state and runs the only scheduler.
//!
//! W7d S5 ports the record that is this process, [`local_record::LocalRecord`]
//! (`record/localRecord.ts`): the sweep of claims nobody renewed, the pick, the lease granted with
//! the offer, and the writes a device reports through it (the transition, the run event, the
//! comment). S12a ports the record that is somewhere else — [`remote_record::RemoteRecord`]
//! (`remoteRecord.ts`) over [`remote_record::ServerClient`] (`managed/serverClient.ts`, on
//! reqwest) — and [`drain`] (`drain.ts`). S12b's [`device_record::CoreDeviceRecord`]
//! (`deviceRecord.ts`) is the one the supervisor holds (`supervisor::seams::DeviceRecord`):
//! this process's record signed out, the organisation's signed in ([`session`], read per call),
//! per item ([`record_role`]); the queue's listeners on the core's bus ([`outbound`] into
//! [`queue`]); the sync, with the organisation's policy after it ([`policy`]); and the names the
//! remote record and the drain ask, answered by [`answers::RecordAnswers`] from [`replica`],
//! [`queue`], [`step_agents_here`] and [`sync_status`].

pub mod local_record;

pub mod answers;
pub mod configuration;
pub mod device_record;
pub mod drain;
pub mod gated;
pub mod outbound;
pub mod policy;
pub mod queue;
pub mod record_role;
pub mod remote_record;
pub mod replica;
pub mod replica_catalogues;
pub mod session;
pub mod step_agents_here;
pub mod sync_status;
