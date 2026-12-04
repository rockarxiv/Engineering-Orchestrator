//! What the developer pack keeps among the settings `settings:get` shows (`readSettings` in
//! `ipc/domainCommands.ts`, rust/W8.md C3), answered for the core through `Pack::settings`: the
//! Jira pull's interval (`jiraPullMinutes`) and the branch prefix (`branchPrefix`, EO-15), which
//! on the first read is derived from git's email and kept.

use std::rc::Rc;

use eo_core::core::repo::settings::get_setting;
use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::seams::LocalFuture;
use serde_json::{Map, Value, json};

use crate::workspace::branch_prefix::{BRANCH_PREFIX_KEY, branch_prefix};

/// `JIRA_PULL_MINUTES_KEY`.
const JIRA_PULL_MINUTES_KEY: &str = "jira.pullMinutes";

/// `DEFAULT_JIRA_PULL_MINUTES`.
const DEFAULT_JIRA_PULL_MINUTES: i64 = 5;

/// `jiraPullMinutes(db)` and `await branchPrefix(db)`, each as the TypeScript reads it: the stored
/// value's field as it stands, absent where the stored object has none (JavaScript's
/// `undefined`), and a prefix stored as `null`, or none stored, derived and kept.
pub fn settings(store: Rc<Store>) -> LocalFuture<Outcome<Map<String, Value>>> {
    Box::pin(async move {
        let mut fields = Map::new();
        let minutes = store.read(|connection| {
            get_setting(
                connection,
                JIRA_PULL_MINUTES_KEY,
                &json!({ "minutes": DEFAULT_JIRA_PULL_MINUTES }),
            )
        })?;
        if let Some(minutes) = minutes.get("minutes") {
            fields.insert("jiraPullMinutes".into(), minutes.clone());
        }
        let stored = store.read(|connection| {
            get_setting(connection, BRANCH_PREFIX_KEY, &json!({ "prefix": null }))
        })?;
        match stored.get("prefix") {
            Some(Value::Null) => {
                fields.insert("branchPrefix".into(), json!(branch_prefix(&store).await?));
            }
            Some(prefix) => {
                fields.insert("branchPrefix".into(), prefix.clone());
            }
            None => {}
        }
        Ok(fields)
    })
}
