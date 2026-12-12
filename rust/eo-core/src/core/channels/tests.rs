use super::*;
use crate::core::actor;

#[test]
fn nothing_is_registered_unless_the_core_owns_the_loop() {
    let (core, _inbox) = actor::channel();
    for owns in [
        RustOwns::none(),
        RustOwns::of([
            "jobs",
            "mcp",
            "notifier",
            "outbound",
            "provider-claude",
            "provider-codex",
            "runtimes",
            "view",
        ]),
    ] {
        let router = register(Router::default(), &owns, &core);
        assert!(router.is_empty(), "{owns:?} registered {}", router.len());
    }
}

#[test]
fn under_core_every_channel_of_this_part_is_held() {
    let (core, _inbox) = actor::channel();
    let router = register(Router::default(), &RustOwns::of([OWNER]), &core);
    // The core's own channels and W8's: C1's identity, C2's records, C9's record, C4a's pipelines,
    // LA-2's held updates and LD-2's suggesting, C5's modules, C6's gallery, C7's transfer,
    // LA-1's making, LB-1's projects and LE-2's item brief. A part added to `register` is added here.
    let parts: [&[&str]; 13] = [
        &CHANNELS,
        &identity::CHANNELS,
        &records::CHANNELS,
        &record::CHANNELS,
        &pipelines::CHANNELS,
        &pipelines::HELD_CHANNELS,
        &pipelines::suggesting::CHANNELS,
        &modules::CHANNELS,
        &gallery::CHANNELS,
        &transfer::CHANNELS,
        &making::CHANNELS,
        &projects::CHANNELS,
        &item_brief::CHANNELS,
    ];
    assert_eq!(
        router.len(),
        parts.iter().map(|part| part.len()).sum::<usize>()
    );
    for channel in parts.into_iter().flatten() {
        assert!(router.holds(channel), "{channel}");
    }
}

#[test]
fn an_unwired_supervisor_names_what_reached_it() {
    let reached = std::panic::catch_unwind(|| live::Unwired.cancel_run("r", None));
    let message = reached
        .err()
        .and_then(|panic| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    assert!(
        message.starts_with("cancelRun reached the live supervisor"),
        "{message}"
    );
}

#[test]
fn the_consolidators_answer_is_held_to_its_schema() {
    assert_eq!(
        consolidate_now_result(
            json!({ "outcome": "queued", "behind": "consolidation", "message": "m", "x": 1 })
        ),
        Ok(json!({ "outcome": "queued", "behind": "consolidation", "message": "m" }))
    );
    assert!(consolidate_now_result(json!({ "outcome": "already", "message": "m" })).is_err());
    assert!(consolidate_now_result(json!({ "outcome": "started", "message": 3 })).is_err());
    assert!(consolidate_now_result(json!(null)).is_err());
}

#[test]
fn the_engines_status_is_held_to_its_schema() {
    let status = |active: Value| {
        engine_status(json!({ "paused": false, "activeRunCount": active, "finishingRunCount": 0 }))
    };
    assert!(status(json!(2)).is_ok());
    assert!(status(json!(-1)).is_err());
    assert!(status(json!(1.5)).is_err());
    assert!(status(json!("2")).is_err());
}

/// Invariant 1: these handlers never write an item's step; a hold and a resume change `held_at`
/// alone, and an archive one column of the project.
#[test]
fn no_handler_here_writes_an_items_step() {
    for source in [
        include_str!("mod.rs"),
        include_str!("commands.rs"),
        include_str!("checks.rs"),
        include_str!("live.rs"),
        include_str!("decide.rs"),
        include_str!("conversations.rs"),
    ] {
        let flat: String = source.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            !flat.contains("SET step_id"),
            "a handler writes items.step_id"
        );
        assert!(!flat.contains("run_events"), "a handler touches run_events");
    }
}

/// Invariant 3's one exception (KAN-30): deleting an item takes its runs' events with it, and
/// the delete writes no step either.
#[test]
fn only_an_items_removal_deletes_its_run_events() {
    let flat: String = include_str!("removals.rs")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !flat.contains("SET step_id"),
        "a removal writes items.step_id"
    );
    assert!(
        !flat.contains("UPDATE run_events"),
        "a removal rewrites run_events"
    );
    assert_eq!(
        flat.matches("FROM run_events").count(),
        1,
        "deleteItem's one statement, and nothing else"
    );
}
