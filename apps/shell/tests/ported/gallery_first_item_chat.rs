//! `gallery:openFirstItemChat` answered in the core (rust/eo-core/src/core/channels/gallery/mod.rs'
//! `open_first_item_chat` over `assist_publish::open_briefed_assist`, rust/W8.md LC-1), against
//! what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.galleryFirstItemChat.test.ts`.
//!
//! Each case's rows are loaded into a migrated database; each call is answered through
//! [`Channels`] with the assistant's room installed, the clock where the recording stopped it, the
//! bundled templates this tree ships and an index that never answers. The answer, the engine's
//! nudges, the pushes and every table after must be the recording's, with the ids each side
//! minted named by order of first appearance.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::assist_view::{self, AssistView};
use eo_shell::core::channels::gallery::Seams;
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::roles::conversation_view::NoDrafts;
use eo_shell::core::store::{Announce, Outcome, Recorder, Store};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table, minted, strings};

/// The recording's machine: signed in to Claude, the tree's bundled set, no index.
struct Bundled;

impl Seams for Bundled {
    fn signed_in(&self) -> LocalFuture<Outcome<Vec<String>>> {
        Box::pin(std::future::ready(Ok(vec!["claude".to_owned()])))
    }
    fn directory(&self) -> Outcome<PathBuf> {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../desktop/resources/gallery"))
    }
    fn fetch_index(&self, _: String) -> LocalFuture<Option<Value>> {
        Box::pin(std::future::ready(None))
    }
}

#[test]
fn the_first_items_chat_opens_as_the_typescript_opens_it() {
    let recording = common::fixture("ported-gallery-first-item-chat.json");
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let mut opened = 0;
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .expect("foreign keys");
        let clock = Arc::new(ManualClock::new(0));
        let pushed = Arc::new(Pushed::default());
        let writer = Arc::new(
            Writer::from_connection(
                connection,
                Arc::clone(&clock) as _,
                Arc::clone(&pushed) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let store = || {
            Store::new(
                Arc::clone(&writer),
                Rc::new(Recorder::default()) as Rc<dyn Announce>,
            )
        };
        let table = Rc::new(Table::default());
        let view = Rc::new(AssistView::new(
            std::rc::Weak::new(),
            Arc::new(|| true),
            Rc::new(store()),
            Rc::clone(&table) as Rc<dyn LiveSupervisor>,
            Rc::new(NoDrafts),
        ));
        assist_view::set_installed(Some(Rc::clone(&view)));
        let handlers = Channels::new(store(), Rc::clone(&table) as Rc<dyn LiveSupervisor>)
            .with_gallery(Rc::new(Bundled));
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            let payload = call.get("payload");
            if let Some(payload) = payload {
                strings(payload, &mut known);
            }
            clock.set(call["now"].as_i64().expect("now"));
            table.load(&call["engine"]);
            let result = runtime.block_on(
                handlers
                    .answer_later("gallery:openFirstItemChat", payload)
                    .expect("the gallery's channel"),
            );
            if !result["data"]["conversation"].is_null() {
                opened += 1;
            }
            ours.push(json!({
                "result": result,
                "engine": table.asked.borrow().clone(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
            }));
            theirs.push(json!({
                "result": call["result"],
                "engine": call["engine"],
                "pushes": call["pushes"],
            }));
        }
        assist_view::set_installed(None);
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": case["after"] }),
            &known,
            &mut their_names,
        );
        for (index, (mine, recorded)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(mine, recorded, "{what}, call {index}");
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert!(opened >= 5, "a recording of {opened} chats opened");
}
