//! `settings:set` answered in the core with the developer pack's fields
//! (rust/eo-core/src/core/channels/settings.rs, `Pack::settings_write`, rust/W8.md C3) against
//! what `writeSettings` answers, recorded by
//! `apps/desktop/src/main/shell/ported.settingsSet.test.ts`.
//!
//! Each case's settings are loaded, git's global configuration is the case's (a scratch file,
//! for this thread's git only: `git::set_environment`), and each recorded write must be refused
//! or answered the same, pushing nothing, with the clock stopped where the recording stopped it,
//! leaving the same settings behind.

use std::rc::Rc;
use std::sync::Arc;

use eo_core::pack::Pack;
use eo_pack_developer::DeveloperPack;
use eo_pack_developer::workspace::git;
use eo_shell::core::channels::settings;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

#[test]
fn settings_set_writes_and_answers_with_the_packs_fields_as_the_typescript_does() {
    let recording = common::fixture("ported-settings-set.json");
    let scratch =
        std::env::temp_dir().join(format!("eo-ported-settings-set-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("a scratch directory");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let pack = DeveloperPack;
    let packs: Vec<&dyn Pack> = vec![&pack];
    for (index, case) in recording["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .enumerate()
    {
        let what = case["what"].as_str().unwrap_or_default();
        let connection = common::migrated();
        connection
            .execute("DELETE FROM app_settings", [])
            .expect("no settings");
        for row in case["settings"].as_array().expect("settings") {
            connection
                .execute(
                    "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
                    rusqlite::params![
                        row["key"].as_str().expect("key"),
                        row["value"].as_str().expect("value"),
                        row["updated_at"].as_i64().expect("updated_at"),
                    ],
                )
                .expect("a setting");
        }
        let config = scratch.join(format!("gitconfig-{index}"));
        std::fs::write(
            &config,
            match case["gitEmail"].as_str() {
                Some(email) => format!("[user]\n\temail = {email}\n"),
                None => "[core]\n\tautocrlf = false\n".to_owned(),
            },
        )
        .expect("git's configuration");
        git::set_environment(vec![
            (
                "GIT_CONFIG_GLOBAL".to_owned(),
                config.to_string_lossy().into_owned(),
            ),
            ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
        ]);
        let pushes = Arc::new(common::Pushes::default());
        let writer = Arc::new(
            Writer::from_connection(
                connection,
                Arc::new(common::Frozen(case["now"].as_i64().expect("now"))) as _,
                Arc::clone(&pushes) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let store = Rc::new(Store::new(
            Arc::clone(&writer),
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        ));
        for (number, call) in case["calls"].as_array().expect("calls").iter().enumerate() {
            let answer = match settings::check_write(call.get("payload"), &packs) {
                Err(issues) => eo_shell::ported::refused("settings:set", issues),
                Ok(input) => {
                    match runtime.block_on(settings::write(Rc::clone(&store), input, &packs)) {
                        Ok(data) => json!({ "ok": true, "data": data }),
                        Err(thrown) => json!({ "ok": false, "thrown": thrown.0 }),
                    }
                }
            };
            assert_eq!(answer, call["result"], "{what}, write {number}");
            let pushed = std::mem::take(&mut *pushes.0.lock().expect("the pushes"));
            assert_eq!(
                Value::Array(pushed),
                call["pushes"],
                "{what}, write {number}: the pushes"
            );
        }
        let after: Vec<Value> = writer
            .read(|connection| {
                let mut statement = connection
                    .prepare("SELECT key, value, updated_at FROM app_settings ORDER BY key")?;
                let rows = statement
                    .query_map([], |row| {
                        Ok(json!({
                            "key": row.get::<_, String>(0)?,
                            "value": row.get::<_, String>(1)?,
                            "updated_at": row.get::<_, i64>(2)?,
                        }))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .expect("the settings after");
        assert_eq!(
            Value::Array(after),
            case["after"],
            "{what}: the settings after"
        );
    }
    git::set_environment(Vec::new());
    let _ = std::fs::remove_dir_all(&scratch);
}
