//! The ported channels against what the TypeScript backend answers (rust/eo-core/src/ported/mod.rs).
//!
//! `tests/fixtures/ported-*.json` are recorded from the real backend by
//! `apps/desktop/src/main/shell/portedChannels.test.ts`, which fails when they are not what it
//! answers today. Here every recorded request is replayed through the Rust handlers, in the
//! same window state, and must be answered identically.

use std::sync::{Arc, Mutex};

mod common;

// Each group's replay, in this one test binary: a binary per group links the whole shell again.
#[path = "ported/agents.rs"]
mod agents;
#[path = "ported/agents_writes.rs"]
mod agents_writes;
#[path = "ported/ajv_judge.rs"]
mod ajv_judge;
#[path = "ported/assist_answers.rs"]
mod assist_answers;
#[path = "ported/assist_approve.rs"]
mod assist_approve;
#[path = "ported/assist_cards.rs"]
mod assist_cards;
#[path = "ported/assist_channels.rs"]
mod assist_channels;
#[path = "ported/assist_presses.rs"]
mod assist_presses;
#[path = "ported/assist_publish.rs"]
mod assist_publish;
#[path = "ported/assist_view.rs"]
mod assist_view;
#[path = "ported/assistant.rs"]
mod assistant;
#[path = "ported/backends.rs"]
mod backends;
#[path = "ported/builtins.rs"]
mod builtins;
#[path = "ported/comments_post.rs"]
mod comments_post;
#[path = "ported/composition.rs"]
mod composition;
#[path = "ported/connectors.rs"]
mod connectors;
#[path = "ported/core_channels.rs"]
mod core_channels;
#[path = "ported/device_record.rs"]
mod device_record;
#[path = "ported/dispatch_prep.rs"]
mod dispatch_prep;
#[path = "ported/door.rs"]
mod door;
#[path = "ported/entry_refusal.rs"]
mod entry_refusal;
#[path = "ported/fast_uri.rs"]
mod fast_uri;
#[path = "ported/fence.rs"]
mod fence;
#[path = "ported/forge.rs"]
mod forge;
#[path = "ported/forge_watch.rs"]
mod forge_watch;
#[path = "ported/gallery.rs"]
mod gallery;
#[path = "ported/gallery_first_item_chat.rs"]
mod gallery_first_item_chat;
#[path = "ported/git_kind.rs"]
mod git_kind;
#[path = "ported/git_verify.rs"]
mod git_verify;
#[path = "ported/held_updates.rs"]
mod held_updates;
#[path = "ported/identity.rs"]
mod identity;
#[path = "ported/index_for_agents.rs"]
mod index_for_agents;
#[path = "ported/item_brief.rs"]
mod item_brief;
#[path = "ported/items.rs"]
mod items;
#[path = "ported/items_update.rs"]
mod items_update;
#[path = "ported/items_update_jira.rs"]
mod items_update_jira;
#[path = "ported/items_writes.rs"]
mod items_writes;
#[path = "ported/jira.rs"]
mod jira;
#[path = "ported/job_placement.rs"]
mod job_placement;
#[path = "ported/jobs.rs"]
mod jobs;
#[path = "ported/jobs_beyond.rs"]
mod jobs_beyond;
#[path = "ported/jobs_run_now.rs"]
mod jobs_run_now;
#[path = "ported/jobs_test_event.rs"]
mod jobs_test_event;
#[path = "ported/knowledge.rs"]
mod knowledge;
#[path = "ported/knowledge_writes.rs"]
mod knowledge_writes;
#[path = "ported/making.rs"]
mod making;
#[path = "ported/mcp.rs"]
mod mcp;
#[path = "ported/mcp_clients.rs"]
mod mcp_clients;
#[path = "ported/mcp_tools.rs"]
mod mcp_tools;
#[path = "ported/memory.rs"]
mod memory;
#[path = "ported/memory_consolidation.rs"]
mod memory_consolidation;
#[path = "ported/memory_consolidations_repo.rs"]
mod memory_consolidations_repo;
#[path = "ported/memory_duplicates.rs"]
mod memory_duplicates;
#[path = "ported/migrations.rs"]
mod migrations;
#[path = "ported/module_answers.rs"]
mod module_answers;
#[path = "ported/modules.rs"]
mod modules;
#[path = "ported/operations_writes.rs"]
mod operations_writes;
#[path = "ported/output_schemas.rs"]
mod output_schemas;
#[path = "ported/pack_contributions.rs"]
mod pack_contributions;
#[path = "ported/pipeline_save.rs"]
mod pipeline_save;
#[path = "ported/pipeline_sections.rs"]
mod pipeline_sections;
#[path = "ported/pipeline_transfer.rs"]
mod pipeline_transfer;
#[path = "ported/pipelines.rs"]
mod pipelines;
#[path = "ported/pipelines_writes.rs"]
mod pipelines_writes;
#[path = "ported/project_moves.rs"]
mod project_moves;
#[path = "ported/projects.rs"]
mod projects;
#[path = "ported/projects_writes.rs"]
mod projects_writes;
#[path = "ported/provider_client.rs"]
mod provider_client;
#[path = "ported/record.rs"]
mod record;
#[path = "ported/records.rs"]
mod records;
#[path = "ported/registry.rs"]
mod registry;
#[path = "ported/registry_fold.rs"]
mod registry_fold;
#[path = "ported/remote_record.rs"]
mod remote_record;
#[path = "ported/repo.rs"]
mod repo;
#[path = "ported/repo_parity.rs"]
mod repo_parity;
#[path = "ported/repository_index.rs"]
mod repository_index;
#[path = "ported/reviews.rs"]
mod reviews;
#[path = "ported/roles.rs"]
mod roles;
#[path = "ported/roles_apply.rs"]
mod roles_apply;
#[path = "ported/roles_architect.rs"]
mod roles_architect;
#[path = "ported/roles_assist.rs"]
mod roles_assist;
#[path = "ported/roles_assist_reply.rs"]
mod roles_assist_reply;
#[path = "ported/roles_build.rs"]
mod roles_build;
#[path = "ported/roles_discussion.rs"]
mod roles_discussion;
#[path = "ported/route_limit_notes.rs"]
mod route_limit_notes;
#[path = "ported/run_result_key.rs"]
mod run_result_key;
#[path = "ported/runs.rs"]
mod runs;
#[path = "ported/runtimes.rs"]
mod runtimes;
#[path = "ported/scenario_output.rs"]
mod scenario_output;
#[path = "ported/secrets.rs"]
mod secrets;
#[path = "ported/section_document.rs"]
mod section_document;
#[path = "ported/settings_get.rs"]
mod settings_get;
#[path = "ported/settings_set.rs"]
mod settings_set;
#[path = "ported/shutdown_coordinator.rs"]
mod shutdown_coordinator;
#[path = "ported/side_calls.rs"]
mod side_calls;
#[path = "ported/skills_repo.rs"]
mod skills_repo;
#[path = "ported/store.rs"]
mod store;
#[path = "ported/suggesting.rs"]
mod suggesting;
#[path = "ported/supervisor_parts.rs"]
mod supervisor_parts;
#[path = "ported/supervisor_state.rs"]
mod supervisor_state;
#[path = "ported/sweeps.rs"]
mod sweeps;
#[path = "ported/templates.rs"]
mod templates;
#[path = "ported/trial_loop.rs"]
mod trial_loop;
#[path = "ported/trials.rs"]
mod trials;
#[path = "ported/url_parses.rs"]
mod url_parses;
#[path = "ported/workspaces.rs"]
mod workspaces;
#[path = "ported/write_bridge.rs"]
mod write_bridge;

use common::{Unreachable, fixture};
use eo_shell::ported::store::Store;
use eo_shell::ported::{self, platform::Platform};
use eo_shell::router::Request;

struct Recorded {
    version: String,
    main_window: bool,
    full_screen: bool,
    macos: bool,
    coloured: Mutex<Vec<(String, String)>>,
}

impl Platform for Recorded {
    fn version(&self) -> String {
        self.version.clone()
    }
    fn is_full_screen(&self) -> bool {
        self.main_window && self.full_screen
    }
    fn set_title_bar_colours(&self, color: &str, symbol_color: &str) -> bool {
        if self.macos || !self.main_window {
            return false;
        }
        if let Ok(mut coloured) = self.coloured.lock() {
            coloured.push((color.to_owned(), symbol_color.to_owned()));
        }
        true
    }
}

#[tokio::test]
async fn the_platform_channels_answer_as_the_typescript_backend_does() {
    let recorded = fixture("ported-platform.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 100, "a recording of {} cases", cases.len());
    let mut channels = std::collections::BTreeSet::new();
    for case in cases {
        let state = &case["state"];
        let platform = Arc::new(Recorded {
            version: recorded["version"].as_str().expect("version").to_owned(),
            main_window: state["mainWindow"].as_bool().expect("mainWindow"),
            full_screen: state["fullScreen"].as_bool().expect("fullScreen"),
            macos: recorded["platform"] == "darwin",
            coloured: Mutex::new(Vec::new()),
        });
        let router = ported::router(
            Arc::clone(&platform) as Arc<dyn Platform>,
            no_store(),
            no_writer(),
            no_secrets(),
            std::path::PathBuf::new(),
        );
        let channel = case["channel"].as_str().expect("channel").to_owned();
        channels.insert(channel.clone());
        let answer = router
            .dispatch(
                Request {
                    window: "main".into(),
                    channel,
                    payload: case.get("payload").cloned(),
                },
                &Unreachable,
            )
            .await;
        assert_eq!(answer, case["result"], "{case}");
        // A colour is applied exactly when the answer says so.
        let applied = case["result"]["data"]["applied"] == true;
        assert_eq!(
            platform.coloured.lock().expect("lock").len(),
            usize::from(applied),
            "{case}"
        );
    }
    // Every channel the group ports was recorded.
    assert_eq!(channels.into_iter().collect::<Vec<_>>(), {
        let mut ported = ported::platform::CHANNELS.to_vec();
        ported.sort_unstable();
        ported
    });
}

#[tokio::test]
async fn on_macos_the_title_bar_is_never_coloured() {
    let platform = Arc::new(Recorded {
        version: "1.0.0".into(),
        main_window: true,
        full_screen: false,
        macos: true,
        coloured: Mutex::new(Vec::new()),
    });
    let answer = ported::router(
        Arc::clone(&platform) as Arc<dyn Platform>,
        no_store(),
        no_writer(),
        no_secrets(),
        std::path::PathBuf::new(),
    )
    .dispatch(
        Request {
            window: "main".into(),
            channel: "window:titleBar".into(),
            payload: Some(serde_json::json!({ "color": "#000000", "symbolColor": "#ffffff" })),
        },
        &Unreachable,
    )
    .await;
    assert_eq!(
        answer,
        serde_json::json!({ "ok": true, "data": { "applied": false } })
    );
    assert!(platform.coloured.lock().expect("lock").is_empty());
}

/// For the platform channels, which hold no secrets.
fn no_secrets() -> Arc<eo_shell::ported::secrets::Secrets> {
    Arc::new(eo_shell::ported::secrets::Secrets {
        keychain: eo_shell::link::Keychain {
            scheme: "linux",
            v10: None,
            v11: None,
            backend: "basic_text".into(),
            available: false,
        },
        user_data: "/nonexistent".into(),
    })
}

/// For the platform channels, which never write.
fn no_writer() -> Arc<eo_shell::ported::write::Writer> {
    struct Nowhere;
    impl eo_shell::ported::write::Pusher for Nowhere {
        fn push(&self, channel: &str, _: serde_json::Value) {
            panic!("{channel} was pushed")
        }
        fn effect(&self, effect: serde_json::Value) {
            panic!("{effect} was announced")
        }

        fn ask(&self, question: &str, _: serde_json::Value) -> eo_shell::ported::write::Asked {
            panic!("{question} was asked")
        }

        fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
            panic!("{} was handed back", request.channel)
        }
    }
    Arc::new(eo_shell::ported::write::Writer::new(
        "/nonexistent/eo.db".into(),
        Arc::new(eo_shell::ported::write::SystemClock),
        Arc::new(Nowhere),
    ))
}

/// For the platform channels, which never read the database.
fn no_store() -> Arc<Store> {
    Arc::new(Store::new("/nonexistent/eo.db".into()))
}

#[tokio::test]
async fn the_settings_reads_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-settings.json",
        &ported::settings::CHANNELS,
        ported::settings::register,
    )
    .await;
}

#[tokio::test]
async fn the_settings_writes_write_answer_and_push_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-settings-writes.json",
        &ported::settings::WRITES,
        ported::settings::register_writes,
    )
    .await;
}
