//! `settings:get` and `settings:set` (rust/W8.md C3): `readSettings` and `writeSettings`
//! (`ipc/domainCommands.ts`), answered on the core's actor. The core's own fields are read here (Do Not Disturb, the archive delay, how many
//! versions of each pipeline and of each module are kept); the fields a pack keeps are asked of
//! each installed pack through [`Pack::settings`] (the developer pack's branch prefix, derived
//! from git and saved on its first read, EO-15, and its Jira pull's interval), so the core names
//! neither. A write is the same split: the core checks and writes its own fields, and each pack
//! checks and writes its own through [`Pack::settings_write`], in the order the contract states
//! the fields, so a refusal's issues come in zod's order. Registered only where the Rust packs
//! answer (`pack-developer`): elsewhere Node's pack holds those fields, and both channels stay
//! Node's.
//!
//! Parity: `apps/desktop/src/main/shell/ported.settingsGet.test.ts` records
//! `ported-settings-get.json`, replayed by `apps/shell/tests/ported/settings_get.rs`;
//! `ported.settingsSet.test.ts` records `ported-settings-set.json`, replayed by
//! `apps/shell/tests/ported/settings_set.rs`.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::core::repo::settings::{get_setting, set_setting};
use crate::core::store::{Outcome, Store};
use crate::core::supervisor::seams::LocalFuture;
use crate::pack::{Pack, SettingsWrite};
use crate::ported::knowledge_writes::{Rule, held};
use crate::ported::object;

/// The channels answered here, beside the pack's own, under `pack-developer`.
pub const CHANNELS: [&str; 2] = ["settings:get", "settings:set"];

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

/// `z.number().int().nonnegative().nullable()`: the archive delay, `null` for off.
const ARCHIVE_DAYS: Rule = Rule::Int {
    min: 0.0,
    above: false,
    max: None,
    nullable: true,
};

/// `PipelineVersionsToKeepSchema` and `ModuleVersionsToKeepSchema`: `z.number().int().min(1)`.
const VERSIONS_TO_KEEP: Rule = Rule::Int {
    min: 1.0,
    above: false,
    max: None,
    nullable: false,
};

/// `settings:set`'s payload as zod passes it on: the core's fields that were sent, and what each
/// pack writes of its own.
pub struct Write {
    do_not_disturb: Option<Value>,
    archive_after_days: Option<Value>,
    packs: Vec<SettingsWrite>,
    pipeline_versions_to_keep: Option<Value>,
    module_versions_to_keep: Option<Value>,
}

/// `settings:set`'s request schema, in its fields' order: the core's first two, each pack's own
/// (`jiraPullMinutes` and `branchPrefix`, the developer pack's), then the core's last two. A key
/// left out is not the screen's to change, so it is not written.
pub fn check_write(payload: Option<&Value>, packs: &[&dyn Pack]) -> Result<Write, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let field = |key: &str, rule: &Rule, issues: &mut Vec<String>| {
        fields
            .get(key)
            .and_then(|value| held(rule, Some(value), issues))
    };
    let do_not_disturb = field("doNotDisturb", &Rule::Bool, &mut issues);
    let archive_after_days = field("archiveAfterDays", &ARCHIVE_DAYS, &mut issues);
    let written = packs
        .iter()
        .filter_map(|pack| pack.settings_write(fields, &mut issues))
        .collect();
    let pipeline_versions_to_keep = field("pipelineVersionsToKeep", &VERSIONS_TO_KEEP, &mut issues);
    let module_versions_to_keep = field("moduleVersionsToKeep", &VERSIONS_TO_KEEP, &mut issues);
    if !issues.is_empty() {
        return Err(issues);
    }
    Ok(Write {
        do_not_disturb,
        archive_after_days,
        packs: written,
        pipeline_versions_to_keep,
        module_versions_to_keep,
    })
}

/// `writeSettings(db, input)`: only what was sent, in the TypeScript's order, then
/// `readSettings`.
pub fn write(store: Rc<Store>, input: Write, packs: &[&dyn Pack]) -> LocalFuture<Outcome<Value>> {
    let written = (|| {
        if let Some(on) = &input.do_not_disturb {
            set_setting(&store, DND_KEY, on)?;
        }
        if let Some(days) = input.archive_after_days {
            set_setting(&store, ARCHIVE_AFTER_DAYS_KEY, &json!({ "days": days }))?;
        }
        for write in input.packs {
            write(&store)?;
        }
        if let Some(count) = input.pipeline_versions_to_keep {
            set_setting(
                &store,
                PIPELINE_VERSIONS_TO_KEEP_KEY,
                &json!({ "count": count }),
            )?;
        }
        if let Some(count) = input.module_versions_to_keep {
            set_setting(
                &store,
                MODULE_VERSIONS_TO_KEEP_KEY,
                &json!({ "count": count }),
            )?;
        }
        Ok(())
    })();
    match written {
        Ok(()) => read(store, packs),
        Err(thrown) => Box::pin(std::future::ready(Err(thrown))),
    }
}
