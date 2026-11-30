//! The item reads against what the TypeScript backend answers (src/ported/items.rs).
//!
//! `tests/fixtures/ported-items.json` is recorded from the real backend by
//! `apps/desktop/src/main/shell/ported.items.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_item_reads_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-items.json",
        &ported::items::CHANNELS,
        ported::items::register,
    )
    .await;
}
