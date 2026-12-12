//! `workspace/workName.ts`: what names an item's work (EO-638), for its branch: its own
//! Reference, its Jira key, its parent's Reference, or its own key.

use eo_core::core::store::{Outcome, Store};
use serde_json::Value;

use super::state::{get_item, git_state_of, git_text, jira_state_of};

/// `WorkName`'s kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkNameKind {
    Reference,
    Jira,
    Key,
}

/// `WorkName`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkName {
    pub kind: WorkNameKind,
    pub value: String,
}

/// `workNameOf(item, parent)`.
pub fn work_name_of(item: &Value, parent: Option<&Value>) -> WorkName {
    if let Some(own) = git_text(&git_state_of(item), "reference") {
        return WorkName {
            kind: WorkNameKind::Reference,
            value: own,
        };
    }
    if let (Some(jira), _) = jira_state_of(item) {
        return WorkName {
            kind: WorkNameKind::Jira,
            value: jira,
        };
    }
    if let Some(inherited) = parent.and_then(|parent| git_text(&git_state_of(parent), "reference"))
    {
        return WorkName {
            kind: WorkNameKind::Reference,
            value: inherited,
        };
    }
    WorkName {
        kind: WorkNameKind::Key,
        value: item["key"].as_str().unwrap_or_default().to_owned(),
    }
}

/// `workNameFor(db, item)`.
pub fn work_name_for(store: &Store, item: &Value) -> Outcome<WorkName> {
    let parent = match item["parentId"].as_str() {
        Some(id) => get_item(store, id)?,
        None => None,
    };
    Ok(work_name_of(item, parent.as_ref()))
}

/// `itemBranchName(db, item)`: the branch stored on the item, or the one dispatch would cut for it
/// now from what names its work and the configured prefix (EO-638). A stored branch always wins.
pub async fn item_branch_name(store: &Store, item: &Value) -> Outcome<String> {
    if let Some(branch) = git_text(&git_state_of(item), "branch") {
        return Ok(branch);
    }
    let name = work_name_for(store, item)?;
    let prefix = super::branch_prefix::branch_prefix(store).await?;
    Ok(super::worktrees::branch_name_for(
        item["key"].as_str().unwrap_or_default(),
        Some(&name),
        &prefix,
    ))
}
