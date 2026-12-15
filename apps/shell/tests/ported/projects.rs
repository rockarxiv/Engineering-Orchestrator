//! `projects:list` and `itemTypes:list` against what the TypeScript backend answers
//! (rust/eo-core/src/ported/projects.rs). `tests/fixtures/ported-projects.json` is recorded by
//! `apps/desktop/src/main/shell/ported.projects.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_projects_reads_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-projects.json",
        &ported::projects::CHANNELS,
        ported::projects::register,
    )
    .await;
}
