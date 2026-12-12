//! A feature's progress (`roles/featureLifecycle.ts`): how many of its live children are finished,
//! each on the step its own version defines (EO-327).

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::core::store::sql::{all, bound, js};
use crate::core::store::{Outcome, Store, transitions};

use super::{field, same};

/// `featureProgress(db, featureId)`: `{ done, total }` over the feature's live children.
pub fn feature_progress(store: &Store, feature_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        let stories = all(
            connection,
            "SELECT items.id, items.pipeline_id, items.step_id, items.pipeline_version_id FROM items \
             INNER JOIN item_types ON items.type_id = item_types.id WHERE items.archived_at IS NULL AND items.parent_id = ?1",
            &[bound(feature_id)],
        )?;
        // `finishedItemIds(db, stories)`: the item's own version's answer where it has one
        // (`stepsByItemVersion`, a version's graph read once), the live row's otherwise.
        let live_terminal: Vec<Value> = all(
            connection,
            "SELECT id FROM pipeline_steps WHERE pipeline_steps.is_terminal = 1",
            &[],
        )?
        .iter()
        .map(|row| js(&row[0]))
        .collect();
        let mut graphs: HashMap<String, Option<transitions::Bound>> = HashMap::new();
        let mut done = 0;
        for story in &stories {
            let step = js(&story[2]);
            if step.is_null() {
                continue;
            }
            let mut own: Option<bool> = None;
            if let rusqlite::types::Value::Text(version) = &story[3] {
                if !graphs.contains_key(version) {
                    let graph = transitions::bound_graph(connection, &story[1], &story[3])?;
                    graphs.insert(version.clone(), graph);
                }
                own = graphs
                    .get(version)
                    .and_then(Option::as_ref)
                    .and_then(|(_, steps)| steps.iter().find(|candidate| same(candidate.get("id"), Some(&step))))
                    .map(|found| crate::ported::js::truthy(found.get("isTerminal").unwrap_or(&Value::Null)));
            }
            let finished = own.unwrap_or_else(|| live_terminal.iter().any(|id| same(Some(id), Some(&step))));
            if finished {
                done += 1;
            }
        }
        Ok(json!({ "done": done, "total": stories.len() }))
    })
}

/// `featureIsDone(progress)`: every child finished, and there is at least one.
pub fn feature_is_done(progress: &Value) -> bool {
    let count = |key: &str| {
        field(progress, key)
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN)
    };
    count("total") > 0.0 && count("done") == count("total")
}
