//! The agent reads (rust/eo-core/src/ported/agents.rs) against what the TypeScript backend answers, recorded by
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

/// `agents:listDetailed` reads the role prompts from a directory: the recording's own files,
/// written where the replay can hand the directory in, as the recorder handed it to the backend.
fn register_with_recorded_prompts(
    router: eo_shell::router::Router,
    store: std::sync::Arc<eo_shell::ported::store::Store>,
) -> eo_shell::router::Router {
    static PROMPTS: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let dir = PROMPTS.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("eo-ported-prompts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a prompts directory");
        let recorded = common::fixture("ported-agents-detailed.json");
        for (file, text) in recorded["prompts"].as_object().expect("prompts") {
            std::fs::write(dir.join(file), text.as_str().expect("a prompt"))
                .expect("a prompt file");
        }
        dir
    });
    ported::agents::register_detailed(router, store, dir.clone())
}

#[tokio::test]
async fn agents_list_detailed_answers_as_the_typescript_backend_does() {
    common::replay(
        "ported-agents-detailed.json",
        &ported::agents::DETAILED_CHANNELS,
        register_with_recorded_prompts,
    )
    .await;
}
