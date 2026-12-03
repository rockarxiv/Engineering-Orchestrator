//! Starting from an issue that already exists (`packs/developer/jira/import.ts`, J-02): what a
//! search asks Jira, and the preview the picker shows. The import itself (`importIssue`) is still
//! Node's (rust/CORE.md, "Where W8 stands (P4)"): it creates a container with no pipeline and its
//! children under it, which the core's `createItem` port does not yet write.

use serde_json::{Value, json};

use super::client::{self, Connection, Http, JiraError};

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
    let issue = match client::get_issue(http, connection, key).await {
        Ok(issue) => issue,
        Err(error) => return Ok(Err(error)),
    };
    let children = match client::children(http, connection, key).await {
        Ok(children) => children,
        Err(error) => return Ok(Err(error)),
    };
    let existing = existing()?;
    Ok(Ok(json!({
        "issue": issue.view(),
        "children": children.iter().map(client::Issue::view).collect::<Vec<_>>(),
        "existingItemId": existing,
    })))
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
