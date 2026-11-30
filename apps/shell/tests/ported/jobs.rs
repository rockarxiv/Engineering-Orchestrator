//! The jobs group (src/ported/jobs.rs) against what the TypeScript backend answers and writes
//! (`ported-jobs.json`, recorded by apps/desktop/src/main/shell/ported.jobs.test.ts): every call
//! made with the clock stopped where the recording stopped it, since a job's next run is
//! counted from `Date.now()` and a pause stamps it.

use eo_shell::ported;

use super::common;

#[tokio::test]
async fn the_jobs_answer_and_pause_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-jobs.json",
        &ported::jobs::CHANNELS,
        ported::jobs::register,
    )
    .await;
}
