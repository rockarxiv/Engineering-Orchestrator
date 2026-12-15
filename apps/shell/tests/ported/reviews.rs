//! S10b's pure parts (rust/W7D.md) against what the TypeScript answered (`ported-reviews.json`
//! and `ported-reviews-files.json`, recorded by apps/desktop/src/main/shell/ported.reviews.test.ts):
//! a quiet chat's review holding its notes call by call (`holdNoteIn`, EO-788), with what it asks
//! `supersedeProblem` and what it holds after each; the `learning_review` event a quiet chat's
//! review appends with the notes it commits, and a skip's (EO-911); and the files a run on a
//! folder or scratch workspace produced (`filesUnder`), on the same tree made again here.

use std::time::{Duration, UNIX_EPOCH};

use eo_shell::core::supervisor::folder_kind::files_under;
use eo_shell::core::supervisor::reviews::{HeldNotes, hold_note_in, quiet_review_event};
use serde_json::{Value, json};

use super::common;

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("an array")
        .iter()
        .map(|id| id.as_str().expect("a string").to_owned())
        .collect()
}

fn held_json(held: &HeldNotes) -> Value {
    json!({
        "notes": held.notes.iter().map(|note| json!({
            "entryId": note.entry_id,
            "scope": note.scope,
            "text": note.text,
            "replaces": note.replaces,
        })).collect::<Vec<_>>(),
        "issued": held.issued,
    })
}

#[test]
fn a_quiet_chats_review_holds_its_notes_as_the_typescript_does() {
    let recorded = common::fixture("ported-reviews.json");
    let scripts = recorded["holds"].as_array().expect("holds");
    assert!(scripts.len() >= 4, "{} scripts", scripts.len());
    for script in scripts {
        let refuses = &script["refuses"];
        let mut held = HeldNotes::default();
        let mut minted = 0;
        for step in script["steps"].as_array().expect("steps") {
            let call = &step["call"];
            let mut asked: Vec<Value> = Vec::new();
            let answer = hold_note_in(
                &mut held,
                call["scope"].as_str().expect("scope"),
                call["body"].as_str().expect("body"),
                &strings(&call["replaces"]),
                |external| {
                    asked.push(json!(external));
                    external
                        .iter()
                        .find_map(|id| refuses[id.as_str()].as_str().map(str::to_owned))
                },
                || {
                    minted += 1;
                    format!("held-{minted}")
                },
            );
            let answer = match answer {
                Ok(entry_id) => json!({ "ok": true, "entryId": entry_id }),
                Err(problem) => json!({ "ok": false, "problem": problem }),
            };
            let what = &script["what"];
            assert_eq!(answer, step["answer"], "{what}: {call}");
            assert_eq!(json!(asked), step["asked"], "{what}: {call}");
            assert_eq!(held_json(&held), step["held"], "{what}: {call}");
        }
    }
}

#[test]
fn a_reviews_event_carries_what_it_commits_as_the_typescript_words_it() {
    let recorded = common::fixture("ported-reviews.json");
    let events = recorded["events"].as_array().expect("events");
    assert!(events.len() >= 20, "{} events", events.len());
    for case in events {
        let notes = case["notes"].as_array().expect("notes");
        let event = quiet_review_event(
            &case["outcome"],
            case["review"].as_str().expect("review"),
            notes,
        )
        .expect("an event");
        assert_eq!(event, case["event"], "{case}");
    }
    for case in recorded["skipped"].as_array().expect("skipped") {
        let event = desktop_memory_rs::port::learning_review_skipped_event(
            case["review"].clone(),
            case["role"].clone(),
            case["action"].clone(),
        )
        .expect("a skip");
        assert_eq!(event, case["event"], "{case}");
    }
}

#[test]
fn a_workspaces_files_are_listed_as_the_typescript_lists_them() {
    let recorded = common::fixture("ported-reviews-files.json");
    let scratch = std::env::temp_dir().join(format!("eo-ported-reviews-{}", std::process::id()));
    let root = scratch.join("workspace");
    let _ = std::fs::remove_dir_all(&scratch);
    for file in recorded["files"].as_array().expect("files") {
        let path = root.join(file["path"].as_str().expect("path"));
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        std::fs::write(&path, file["text"].as_str().expect("text")).expect("written");
        let at = UNIX_EPOCH + Duration::from_secs(file["mtime"].as_u64().expect("mtime"));
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|opened| opened.set_modified(at))
            .expect("its time set");
    }
    for link in recorded["links"].as_array().expect("links") {
        std::os::unix::fs::symlink(
            link["target"].as_str().expect("target"),
            root.join(link["path"].as_str().expect("path")),
        )
        .expect("a link");
    }
    let root_text = root.to_string_lossy().into_owned();
    for case in recorded["listed"].as_array().expect("listed") {
        let mut found = files_under(&root_text, case["since"].as_f64());
        for file in found.as_array_mut().expect("files") {
            let absolute = file["absolutePath"].as_str().expect("absolutePath");
            file["absolutePath"] = json!(format!("<root>/{}", &absolute[root_text.len() + 1..]));
        }
        assert_eq!(found, case["files"], "since {}", case["since"]);
    }
    assert_eq!(
        files_under(&root.join("not-there").to_string_lossy(), None),
        recorded["missing"]
    );
    let _ = std::fs::remove_dir_all(&scratch);
}
