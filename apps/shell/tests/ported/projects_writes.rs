//! The project, item type, repository and workspace writes against what the TypeScript backend
//! makes (rust/eo-core/src/ported/projects_writes.rs). `tests/fixtures/ported-projects-writes.json` is
//! recorded by `apps/desktop/src/main/shell/ported.projectsWrites.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_projects_writes_write_answer_and_push_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-projects-writes.json",
        &ported::projects_writes::CHANNELS,
        ported::projects_writes::register,
    )
    .await;
}
