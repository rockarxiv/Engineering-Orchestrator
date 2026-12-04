//! The operations writes (rust/eo-core/src/ported/operations_writes.rs) against what the TypeScript backend
//! answers, writes and pushes, recorded by
//! `apps/desktop/src/main/shell/ported.operationsWrites.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_operations_writes_write_answer_and_push_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-operations-writes.json",
        &ported::operations_writes::CHANNELS,
        ported::operations_writes::register,
    )
    .await;
}
