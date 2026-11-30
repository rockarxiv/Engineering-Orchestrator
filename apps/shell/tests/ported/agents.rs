//! The agent reads (src/ported/agents.rs) against what the TypeScript backend answers, recorded by
//! `apps/desktop/src/main/shell/ported.agents.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_agent_reads_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-agents.json",
        &ported::agents::CHANNELS,
        ported::agents::register,
    )
    .await;
}
