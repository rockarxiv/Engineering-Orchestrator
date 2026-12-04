//! `supervisor/`: the run supervisor (rust/W7D.md). S1 and S2 brought its synchronous helpers and
//! its state and timers; S5 brings the spine — [`run_supervisor::Supervisor`] with its one owner of
//! concurrency ([`slots::Slots`]), the tick ([`tick`]), the dispatch ([`dispatch`]), the stream
//! ([`stream`]), the run's end ([`completion`]), the seams later slices own ([`seams`]) and the
//! subsystem the core installs when it owns `core` ([`install`]).

pub mod agent_comments;
pub mod agent_sandbox;
pub mod agent_writes;
pub mod asked;
pub mod assistant;
pub mod attempt_limit;
pub mod budgets;
pub mod build_dispatch_context;
pub mod build_tick_input;
pub mod builtin_steps;
pub mod builtins;
pub mod change_announcers;
pub mod coalesce;
pub mod completion;
pub mod composition;
pub mod consolidator;
pub mod core_builtins;
pub mod dependency_gates;
pub mod dispatch;
pub mod dispatch_blockers;
pub mod escalation;
pub mod folder_kind;
pub mod guards;
pub mod inactivity;
pub mod install;
pub mod item_lock;
pub mod live_drafts;
pub mod manual_dispatch;
pub mod mentions;
pub mod module_answers;
pub mod module_steps;
pub mod node_context;
pub mod none_kind;
pub mod out_of_memory;
pub mod plan_usage_reads;
pub mod plan_usage_store;
pub mod post_artifacts;
pub mod quota_refusals;
pub mod reconcile;
pub mod record_device;
pub mod registry_answers;
pub mod resume;
pub mod review;
pub mod review_criteria;
pub mod reviews;
pub mod route_limits;
pub mod route_result;
pub mod run_attachments;
pub mod run_supervisor;
pub mod runtime_blocks;
pub mod runtime_holds;
pub mod scratch_kind;
pub mod seams;
pub mod side_call;
pub mod side_call_slots;
pub mod side_calls;
pub mod slots;
pub mod steer;
pub mod step_attribution;
pub mod stopped_by_hand;
pub mod stream;
pub mod suggested_replies;
pub mod test_workspace_kinds;
pub mod thread_reuse;
pub mod tick;
pub mod turn_context;
pub mod usage_tally;
pub mod watches;
pub mod workspace_resolution;

#[cfg(test)]
mod spine_tests;
