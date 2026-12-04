//! `settings:get` (rust/W8.md C3): `readSettings` (`ipc/domainCommands.ts`), answered on the
//! core's actor. The core's own fields are read here (Do Not Disturb, the archive delay, how many
//! versions of each pipeline and of each module are kept); the fields a pack keeps are asked of
//! each installed pack through [`Pack::settings`] (the developer pack's branch prefix, derived
//! from git and saved on its first read, EO-15, and its Jira pull's interval), so the core names
//! neither. Registered only where the Rust packs answer (`pack-developer`): elsewhere Node's
//! pack holds those fields, and the channel stays Node's.
//!
//! Parity: `apps/desktop/src/main/shell/ported.settingsGet.test.ts` records
//! `ported-settings-get.json`, replayed by `apps/shell/tests/ported/settings_get.rs`.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::core::repo::settings::get_setting;
use crate::core::store::{Outcome, Store};
use crate::core::supervisor::seams::LocalFuture;
use crate::pack::Pack;

/// The channels answered here, beside the pack's own, under `pack-developer`.
pub const CHANNELS: [&str; 1] = ["settings:get"];

/// `DND_KEY`.
const DND_KEY: &str = "notifications.doNotDisturb";
/// `ARCHIVE_AFTER_DAYS_KEY` and `DEFAULT_ARCHIVE_AFTER_DAYS`.
const ARCHIVE_AFTER_DAYS_KEY: &str = "project.archiveAfterDays";
const DEFAULT_ARCHIVE_AFTER_DAYS: i64 = 14;
/// `PIPELINE_VERSIONS_TO_KEEP_KEY`, `MODULE_VERSIONS_TO_KEEP_KEY`, and the default of both.
const PIPELINE_VERSIONS_TO_KEEP_KEY: &str = "pipelines.versionsToKeep";
const MODULE_VERSIONS_TO_KEEP_KEY: &str = "modules.versionsToKeep";
const DEFAULT_VERSIONS_TO_KEEP: i64 = 20;

/// `pipelineVersionsToKeep(db)` / `moduleVersionsToKeep(db)`: the stored count where
/// `z.number().int().min(1)` takes it, else twenty.
fn versions_to_keep(stored: &Value) -> Value {
    match stored.get("count") {
        Some(Value::Number(count))
            if count.as_f64().is_some_and(|count| {
                count.fract() == 0.0 && (1.0..=9_007_199_254_740_991.0).contains(&count)
            }) =>
        {
            Value::Number(count.clone())
        }
        _ => json!(DEFAULT_VERSIONS_TO_KEEP),
    }
}

/// `readSettings(db)`: the core's fields, and each installed pack's.
pub fn read(store: Rc<Store>, packs: &[&dyn Pack]) -> LocalFuture<Outcome<Value>> {
    let asked: Vec<_> = packs
        .iter()
        .filter_map(|pack| pack.settings(&store))
        .collect();
    Box::pin(async move {
        let read = |key: &str, fallback: Value| {
            store.read(|connection| get_setting(connection, key, &fallback))
        };
        let mut fields = Map::new();
        fields.insert("doNotDisturb".into(), read(DND_KEY, json!(false))?);
        // The stored object's field as it stands, absent where it has none.
        let archive = read(
            ARCHIVE_AFTER_DAYS_KEY,
            json!({ "days": DEFAULT_ARCHIVE_AFTER_DAYS }),
        )?;
        if let Some(days) = archive.get("days") {
            fields.insert("archiveAfterDays".into(), days.clone());
        }
        for asking in asked {
            fields.extend(asking.await?);
        }
        let pipelines = read(
            PIPELINE_VERSIONS_TO_KEEP_KEY,
            json!({ "count": DEFAULT_VERSIONS_TO_KEEP }),
        )?;
        fields.insert(
            "pipelineVersionsToKeep".into(),
            versions_to_keep(&pipelines),
        );
        let modules = read(
            MODULE_VERSIONS_TO_KEEP_KEY,
            json!({ "count": DEFAULT_VERSIONS_TO_KEEP }),
        )?;
        fields.insert("moduleVersionsToKeep".into(), versions_to_keep(&modules));
        Ok(Value::Object(fields))
    })
}
