//! The knowledge writes (rust/eo-core/src/ported/knowledge_writes.rs) against what the TypeScript backend
//! answers, writes and pushes, recorded by
//! `apps/desktop/src/main/shell/ported.knowledgeWrites.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_knowledge_writes_write_answer_and_push_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-knowledge-writes.json",
        &ported::knowledge_writes::CHANNELS,
        ported::knowledge_writes::register,
    )
    .await;
}
