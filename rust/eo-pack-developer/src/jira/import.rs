//! Starting from an issue that already exists (`packs/developer/jira/import.ts`, J-02): what a
//! search asks Jira, the preview the picker shows, and the import itself (`importIssue`, W8 LD-2):
//! a container on no pipeline with its description as the opening turn, or one piece of work on
//! the pipeline's entry step, and in `children` mode the issue's children as stories under it.
//! The items are written through the core's `createItem` port (parent and Jira state included);
//! the Jira issue and its children are left exactly as they were.

use eo_core::core::repo::pipelines::list_pipelines;
use eo_core::core::roles::item_create::{create_item, resolve_type};
use eo_core::core::store::comments::post_comment;
use eo_core::core::store::{Outcome, Store, Thrown};
use serde_json::{Value, json};

use super::client::{self, Connection, Http, Issue, JiraError};

/// `looksLikeKey(query)`: `/^[A-Z][A-Z0-9_]+-\d+$/i` on the trimmed text.
pub fn looks_like_key(query: &str) -> bool {
    let trimmed = eo_core::ported::js_trim(query);
    let Some((project, number)) = trimmed.rsplit_once('-') else {
        return false;
    };
    let mut letters = project.chars();
    let first = letters.next().is_some_and(|c| c.is_ascii_alphabetic());
    let rest: Vec<char> = letters.collect();
    first
        && !rest.is_empty()
        && rest.iter().all(|c| c.is_ascii_alphanumeric() || *c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// Whether `text` holds `word` between JavaScript's `\b`s, ignoring ASCII case.
fn has_word(text: &str, word: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let word = word.to_ascii_lowercase();
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    lower.match_indices(&word).any(|(at, _)| {
        let before = lower[..at].chars().next_back();
        let after = lower[at + word.len()..].chars().next();
        !is_word(before) && !is_word(after)
    })
}

/// `toJql(projectKey, query)`: everything in the project, newest first, narrowed by the words —
/// or by the query itself where it already reads as JQL.
pub fn to_jql(project_key: &str, query: &str) -> String {
    let trimmed = eo_core::ported::js_trim(query);
    let scope = format!("project = \"{project_key}\"");
    if trimmed.is_empty() {
        return format!("{scope} ORDER BY updated DESC");
    }
    if trimmed.contains(['=', '~']) || has_word(trimmed, "AND") || has_word(trimmed, "ORDER BY") {
        return format!("{scope} AND ({trimmed}) ORDER BY updated DESC");
    }
    let replaced = trimmed.replace(['"', '\\'], " ");
    let words = eo_core::ported::js_trim(&replaced);
    format!(
        "{scope} AND (summary ~ \"{words}\" OR description ~ \"{words}\") ORDER BY updated DESC"
    )
}

/// `findByJiraKey(db, key)` (`getItemByJiraKey`): the item mirroring this issue, archived ones
/// included.
pub fn find_by_jira_key(
    connection: &rusqlite::Connection,
    key: &str,
) -> rusqlite::Result<Option<String>> {
    use rusqlite::OptionalExtension;
    connection
        .query_row(
            "SELECT items.id FROM items INNER JOIN item_extensions ON (item_extensions.item_id = items.id \
             AND item_extensions.extension = 'jira') WHERE json_extract(item_extensions.data, '$.key') = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
}

/// `previewIssue(db, client, key)`, as the channel answers it: the issue, its children and the
/// item that already mirrors it, in the contract's order.
pub async fn preview(
    http: &Http,
    connection: &Connection,
    key: &str,
    existing: impl FnOnce() -> Result<Option<String>, String>,
) -> Result<Result<Value, JiraError>, String> {
    let (issue, children) = match read(http, connection, key).await {
        Ok(read) => read,
        Err(error) => return Ok(Err(error)),
    };
    let existing = existing()?;
    Ok(Ok(json!({
        "issue": issue.view(),
        "children": children.iter().map(client::Issue::view).collect::<Vec<_>>(),
        "existingItemId": existing,
    })))
}

/// `previewIssue`'s two reads, as the import makes them again: the issue, then its children.
pub async fn read(
    http: &Http,
    connection: &Connection,
    key: &str,
) -> Result<(Issue, Vec<Issue>), JiraError> {
    let issue = client::get_issue(http, connection, key).await?;
    let children = client::children(http, connection, key).await?;
    Ok((issue, children))
}

/// `ImportMode`: what EO should do with the issue, the question the picker asks (KAN-19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A request: EO's product owner decomposes it into its own stories.
    Plan,
    /// A container whose plan was agreed in Jira: its children become the stories.
    Children,
    /// One piece of work, already written: it goes in as it stands and gets worked.
    AsWritten,
}

impl Mode {
    /// The contract's `z.enum(["plan", "children", "asWritten"])`.
    pub const OPTIONS: [&'static str; 3] = ["plan", "children", "asWritten"];

    pub fn of(text: &str) -> Option<Self> {
        match text {
            "plan" => Some(Self::Plan),
            "children" => Some(Self::Children),
            "asWritten" => Some(Self::AsWritten),
            _ => None,
        }
    }
}

/// `ImportResult`.
pub struct Imported {
    /// The one item the issue itself became.
    pub item_id: String,
    /// Its children, when those were imported too.
    pub story_ids: Vec<String>,
    /// True when this issue was already here and nothing new was created.
    pub already_imported: bool,
}

/// A JavaScript template's `${value}`, for an issue's id or key as Jira sent it.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// `importNote(preview, mode)`: the engine's line in the thread, why this item is where it is.
fn import_note(key: &str, child_count: usize, mode: Mode) -> String {
    let children = format!(
        "{child_count} existing {}",
        if child_count == 1 {
            "child"
        } else {
            "children"
        }
    );
    match mode {
        Mode::Children => format!(
            "Imported from {key}, with {children} as stories. No refinement will run — the plan came from Jira."
        ),
        Mode::AsWritten => format!(
            "Imported from {key} as written. It will not be decomposed: the product owner checks it can be implemented as it stands, and asks here if it cannot.{}",
            if child_count > 0 {
                format!(" Its {children} were left in Jira.")
            } else {
                String::new()
            }
        ),
        Mode::Plan => format!(
            "Imported from {key}. {}",
            if child_count > 0 {
                format!("Its {children} were left in Jira; EO will work out its own plan.")
            } else {
                "EO will refine it into stories.".to_owned()
            }
        ),
    }
}

/// `developerType(slug)`.
fn developer_type(slug: &str) -> Value {
    json!({ "packSlug": "developer", "slug": slug })
}

/// What `createItem` refused or the store threw, as the `Error` `importIssue` throws.
fn created(made: Outcome<Result<Value, String>>) -> Result<String, String> {
    match made {
        Ok(Ok(item)) => Ok(text(&item["id"])),
        Ok(Err(problem)) | Err(Thrown(problem)) => Err(problem),
    }
}

/// `importIssue(db, preview, mode, { workspaceId, projectId })`: the items the issue becomes, or
/// the message it throws (no entry step to land on, a type the project cannot resolve, a refusal
/// halfway, which rolls the whole import back).
pub fn import_issue(
    store: &Store,
    issue: &Issue,
    children: &[Issue],
    mode: Mode,
    workspace_id: &str,
    project_id: &Value,
) -> Result<Imported, String> {
    let thrown = |Thrown(message)| message;
    let key = issue.key_text();
    if let Some(existing) = store
        .read(|connection| find_by_jira_key(connection, &key))
        .map_err(thrown)?
    {
        return Ok(Imported {
            item_id: existing,
            story_ids: Vec::new(),
            already_imported: true,
        });
    }
    let description = eo_core::ported::js_trim(&issue.description).to_owned();

    let placement = store
        .read(|connection| list_pipelines(connection, Some(project_id), false))
        .map_err(thrown)?
        .into_iter()
        .find(|pipeline| !pipeline["entryStepId"].is_null())
        .ok_or("This project has no pipeline with an entry step, so there is nowhere to import work to.")?;
    let (pipeline_id, entry_step_id) = (placement["id"].clone(), placement["entryStepId"].clone());
    for slug in ["feature", "story"] {
        resolve_type(store, project_id, &developer_type(slug)).map_err(thrown)??;
    }

    store.begin().map_err(thrown)?;
    let written = (|| -> Result<Imported, String> {
        let as_written = mode == Mode::AsWritten;
        let (pipeline, step) = if as_written {
            (pipeline_id.clone(), entry_step_id.clone())
        } else {
            (Value::Null, Value::Null)
        };
        let item_id = created(create_item(
            store,
            &json!({
                "type": developer_type(if as_written { "story" } else { "feature" }),
                "workspaceId": workspace_id,
                "projectId": project_id,
                "title": issue.summary,
                "body": if as_written && !description.is_empty() { json!(description) } else { Value::Null },
                "pipelineId": pipeline,
                "stepId": step,
                "jiraKey": issue.key,
                "jiraId": issue.id,
                "createdBy": null,
            }),
        ))?;
        if !description.is_empty() && !as_written {
            post_comment(
                store,
                &json!({
                    "itemId": item_id,
                    "author": { "type": "human" },
                    "body": issue.description,
                    "jiraCommentId": format!("description:{}", text(&issue.id)),
                }),
            )
            .map_err(thrown)?;
        }
        post_comment(
            store,
            &json!({
                "itemId": item_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": import_note(&key, children.len(), mode),
            }),
        )
        .map_err(thrown)?;
        let mut story_ids = Vec::new();
        if mode == Mode::Children {
            for child in children {
                story_ids.push(created(create_item(
                    store,
                    &json!({
                        "type": developer_type("story"),
                        "parentId": item_id,
                        "workspaceId": workspace_id,
                        "projectId": project_id,
                        "title": child.summary,
                        "body": if child.description.is_empty() { Value::Null } else { json!(child.description) },
                        "pipelineId": pipeline_id,
                        "stepId": entry_step_id,
                        "jiraKey": child.key,
                        "jiraId": child.id,
                        "createdBy": null,
                    }),
                ))?);
            }
        }
        Ok(Imported {
            item_id,
            story_ids,
            already_imported: false,
        })
    })();
    store.end(written.is_ok()).map_err(thrown)?;
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_becomes_jql_as_the_typescript_writes_it() {
        assert_eq!(
            to_jql("ACME", "  "),
            "project = \"ACME\" ORDER BY updated DESC"
        );
        assert_eq!(
            to_jql("ACME", "status = Done"),
            "project = \"ACME\" AND (status = Done) ORDER BY updated DESC"
        );
        assert_eq!(
            to_jql("ACME", "a and b"),
            "project = \"ACME\" AND (a and b) ORDER BY updated DESC"
        );
        assert_eq!(
            to_jql("ACME", "brand \"new\" login"),
            "project = \"ACME\" AND (summary ~ \"brand  new  login\" OR description ~ \"brand  new  login\") ORDER BY updated DESC"
        );
        assert_eq!(
            to_jql("ACME", "candy"),
            "project = \"ACME\" AND (summary ~ \"candy\" OR description ~ \"candy\") ORDER BY updated DESC"
        );
        assert!(looks_like_key(" acme-12 "));
        assert!(looks_like_key("A_1-3"));
        assert!(!looks_like_key("A-3"));
        assert!(!looks_like_key("1A-3"));
        assert!(!looks_like_key("ACME-"));
    }
}
