//! The Jira half of `items:update` (`applyJiraEdit`), the developer pack's contribution to the
//! core's edit (rust/eo-pack-developer/src/jira/edit.rs through `Pack::item_update`, run by
//! rust/eo-core/src/ported/items_writes.rs's `update_with`, rust/W8.md C3) against what
//! `updateItemText` answers and writes, recorded by
//! `apps/desktop/src/main/shell/ported.itemsUpdateJira.test.ts`.
//!
//! Each case's rows are loaded into a migrated database file and each edit answered with the
//! clock stopped where the recording stopped it, on a writer whose packs' loops are the core's
//! ([`Writer::on_kick`]): the answer, the pushes, EO's notes announced, whether the pull was asked
//! to drain now, and the rows after. What an edit mints (the notes) is renamed on both sides in
//! order of first appearance. And where the packs' loops are not the core's, the edit is the
//! backend's.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use eo_core::pack::Pack;
use eo_pack_developer::DeveloperPack;
use eo_shell::ported::items_writes::update_with;
use eo_shell::ported::store::register_functions;
use eo_shell::ported::write::{Pusher, Writer};
use eo_shell::router::Request;
use serde_json::{Value, json};

use super::common;

fn request(payload: Value) -> Request {
    Request {
        window: "main".into(),
        channel: "items:update".into(),
        payload: Some(payload),
    }
}

#[tokio::test]
async fn the_jira_half_of_an_edit_links_refuses_switches_and_says_so_as_the_typescript_does() {
    let recording = common::fixture("ported-items-update-jira.json");
    let pack = DeveloperPack;
    let packs: Vec<&dyn Pack> = vec![&pack];
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let pushes = Arc::new(common::Pushes::default());
        let writer = Writer::new(
            path.clone(),
            Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
            Arc::clone(&pushes) as Arc<dyn Pusher>,
        );
        let kicked = Arc::new(Mutex::new(Vec::<String>::new()));
        let kicks = Arc::clone(&kicked);
        writer.on_kick(Arc::new(move |name: &str| {
            kicks.lock().expect("kicks").push(name.to_owned());
        }));
        let mut known = HashSet::new();
        common::strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        let mut want = Vec::new();
        let calls = case["calls"].as_array().expect("calls");
        for (call, kicks) in calls.iter().zip(case["kicks"].as_array().expect("kicks")) {
            common::strings(&call["payload"], &mut known);
            let answer = update_with(&writer, request(call["payload"].clone()), &packs).await;
            let pushed: Vec<Value> = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let effects: Vec<Value> = std::mem::take(&mut *pushes.1.lock().expect("effects"));
            let kicked: Vec<String> = std::mem::take(&mut *kicked.lock().expect("kicks"));
            // The backend's stand-in counts its drains asked for; the core's names the loop.
            let kicked = json!(kicked.len());
            assert!(
                kicked == 0 || kicked == json!(1),
                "{what}: one kick at most per edit"
            );
            got.push(
                json!({ "result": answer, "pushes": pushed, "effects": effects, "kicks": kicked }),
            );
            want.push(json!({
                "result": call["result"],
                "pushes": call["pushes"],
                "effects": call["effects"],
                "kicks": kicks,
            }));
        }
        let tables: Vec<String> = case["after"]
            .as_object()
            .expect("after")
            .keys()
            .cloned()
            .collect();
        let after = common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &tables,
        );
        let got = common::minted(
            &json!({ "calls": got, "after": after }),
            &known,
            &mut Vec::new(),
        );
        let want = common::minted(
            &json!({ "calls": want, "after": case["after"] }),
            &known,
            &mut Vec::new(),
        );
        let _ = std::fs::remove_file(&path);
        assert_eq!(got, want, "{what}");
    }
}

#[tokio::test]
async fn where_the_packs_loops_are_not_the_cores_the_edit_is_the_backends() {
    let pushes = Arc::new(common::Pushes::default());
    let writer = Writer::new(
        "/nonexistent/eo.db".into(),
        Arc::new(common::Frozen(0)),
        Arc::clone(&pushes) as Arc<dyn Pusher>,
    );
    let pack = DeveloperPack;
    let packs: Vec<&dyn Pack> = vec![&pack];
    for payload in [
        json!({ "itemId": "x", "jiraKey": "KAN-1" }),
        json!({ "itemId": "x", "jiraSync": false, "title": "T" }),
    ] {
        assert_eq!(
            update_with(&writer, request(payload), &packs).await,
            json!({ "handedBackToTheBackend": "items:update" })
        );
    }
    // A field of the wrong type is the backend's zod's, even where the loops are the core's.
    writer.on_kick(Arc::new(|_: &str| {}));
    assert_eq!(
        update_with(
            &writer,
            request(json!({ "itemId": "x", "jiraSync": "no" })),
            &packs
        )
        .await,
        json!({ "handedBackToTheBackend": "items:update" })
    );
}
