//! The writes of items:*, comments:*, attachments:*, mentions:*, messages:* and inbox:*
//! (src/ported/items_writes.rs): none is made in Rust. `tests/fixtures/ported-items-writes.json`
//! holds the candidates as the contract has them, recorded by
//! `apps/desktop/src/main/shell/ported.itemsWrites.test.ts`, so a write added to one of these
//! groups fails here until the module says what becomes of it.

use std::sync::Arc;

use super::common;

use eo_shell::ported;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Pusher, SystemClock, Writer};
use eo_shell::router::Router;
use serde_json::Value;

/// The module's own source, whose doc comment gives each candidate's reason.
const MODULE: &str = include_str!("../../src/ported/items_writes.rs");

struct Nowhere;

impl Pusher for Nowhere {
    fn push(&self, channel: &str, _: Value) {
        panic!("{channel} was pushed")
    }

    fn effect(&self, effect: Value) {
        panic!("{effect} was announced")
    }

    fn ask(&self, question: &str, _: serde_json::Value) -> eo_shell::ported::write::Asked {
        panic!("{question} was asked")
    }
}

fn channels(recorded: &Value, key: &str) -> Vec<String> {
    recorded[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key}"))
        .iter()
        .map(|channel| channel.as_str().expect("a channel").to_owned())
        .collect()
}

#[test]
fn every_item_write_stays_with_the_backend_and_says_why() {
    let recorded = common::fixture("ported-items-writes.json");
    let left = channels(&recorded, "left");
    let reads = channels(&recorded, "reads");
    assert!(!left.is_empty(), "the contract has no item writes");
    assert!(ported::items_writes::CHANNELS.is_empty());

    let router = ported::items_writes::register(
        Router::default(),
        Arc::new(Store::new("/nonexistent/eo.db".into())),
        Arc::new(Writer::new(
            "/nonexistent/eo.db".into(),
            Arc::new(SystemClock),
            Arc::new(Nowhere),
        )),
    );
    assert!(router.is_empty(), "items_writes registers a channel");

    let doc: String = MODULE
        .lines()
        .take_while(|line| line.starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    for channel in left.iter().chain(&reads) {
        assert!(
            doc.contains(&format!("`{channel}`")),
            "src/ported/items_writes.rs does not say what becomes of {channel}"
        );
    }
}
