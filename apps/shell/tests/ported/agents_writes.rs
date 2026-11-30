//! The agents writes (src/ported/agents_writes.rs) against what the TypeScript backend writes,
//! answers and pushes, recorded by `apps/desktop/src/main/shell/ported.agentsWrites.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_agents_writes_write_answer_and_push_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-agents-writes.json",
        &ported::agents_writes::CHANNELS,
        ported::agents_writes::register,
    )
    .await;
}
