//! The runs reads (rust/eo-core/src/ported/runs.rs) against what the TypeScript backend answers, recorded by
//! `apps/desktop/src/main/shell/ported.runs.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_runs_reads_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-runs.json",
        &ported::runs::CHANNELS,
        ported::runs::register,
    )
    .await;
}
