//! The Jira half of `items:update` (`applyJiraEdit`, `ipc/domainCommands.ts`; `linkJiraKey` and
//! `setJiraSync`, `db/repos/itemsRepo.ts`), the developer pack's contribution to the core's edit
//! through [`eo_core::pack::Pack::item_update`] (rust/W8.md C3, `jira-pull-kick`).
//!
//! Nothing here calls Jira: attaching is a local write (EO-121), and the pull-pending marker
//! written in the same row as the key is what the pull reads the issue in for (EO-127). The
//! refusals (a key that is not one, a key another item holds) come before anything is written, as
//! `linkJiraKey`'s do. What changed is said on the item as EO's own notes (`noteJiraLink`,
//! `noteJiraSync`), which the core posts; and an edit that leaves a marker anywhere asks the pull
//! to tick now ([`super::PULL_LOOP`], `requestJiraPullDrain`).

use eo_core::pack::{ItemEdit, ItemEdited};
use rusqlite::OptionalExtension;
use serde_json::{Map, Value};

use super::client::js_trim;
use super::pull::{JiraState, get_item, has_pull_pending, jira_state, write_jira_state};

/// `items:update`'s fields that are the pack's.
pub const FIELDS: [&str; 2] = ["jiraKey", "jiraSync"];

/// What the contract reads each of [`FIELDS`] as: `jiraKey: z.string().nullable().optional()`,
/// `jiraSync: z.boolean().optional()`.
pub fn field_kind(field: &str) -> eo_core::pack::UpdateFieldKind {
    match field {
        "jiraKey" => eo_core::pack::UpdateFieldKind::NullableString,
        "jiraSync" => eo_core::pack::UpdateFieldKind::Boolean,
        _ => eo_core::pack::UpdateFieldKind::Unknown,
    }
}

/// `ITEM_IS_GONE`.
const ITEM_IS_GONE: &str = "That ticket no longer exists.";

/// `Pack::item_update` for the developer pack: `None` for a field the contract refuses
/// (`jiraKey: z.string().nullable().optional()`, `jiraSync: z.boolean().optional()`), whose
/// words are the backend's.
pub fn item_update(fields: &Map<String, Value>) -> Option<ItemEdit> {
    let key = match fields.get("jiraKey") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(key)) => Some(Some(key.clone())),
        Some(_) => return None,
    };
    let sync = match fields.get("jiraSync") {
        None => None,
        Some(Value::Bool(sync)) => Some(*sync),
        Some(_) => return None,
    };
    Some(Box::new(move |connection, item_id, now| {
        apply(connection, item_id, now, key, sync)
    }))
}

/// `JiraIssueKeySchema`: trimmed, upper-cased, and `/^[A-Z][A-Z0-9_]+-\d+$/`.
fn issue_key(text: &str) -> Option<String> {
    let key = js_trim(text).to_uppercase();
    let (project, number) = key.rsplit_once('-')?;
    let mut letters = project.chars();
    let fine = letters
        .next()
        .is_some_and(|first| first.is_ascii_uppercase())
        && !letters.as_str().is_empty()
        && letters.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit());
    fine.then_some(key)
}

/// `updatedAt` now on the item, as each of the repo's writes stamps it.
fn touch(connection: &rusqlite::Connection, item_id: &str, now: i64) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE items SET updated_at = ?1 WHERE id = ?2",
        rusqlite::params![now, item_id],
    )?;
    Ok(())
}

/// `getItemByJiraKey`: the first item whose `jira` extension names `key`, and its key.
fn holder(
    connection: &rusqlite::Connection,
    key: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    connection
        .query_row(
            "SELECT items.id, items.key FROM items INNER JOIN item_types ON items.type_id = item_types.id \
             INNER JOIN item_extensions ON (item_extensions.item_id = items.id AND item_extensions.extension = 'jira') \
             WHERE json_extract(item_extensions.data, '$.key') = ?1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

/// `setJiraSync`'s write: the switch, the marker where it is on with a key, and `updatedAt`.
fn set_sync(
    connection: &rusqlite::Connection,
    item_id: &str,
    held: &JiraState,
    enabled: bool,
    now: i64,
) -> rusqlite::Result<JiraState> {
    let next = JiraState {
        sync: enabled,
        pull_pending: enabled && held.key.is_some(),
        ..held.clone()
    };
    write_jira_state(connection, item_id, &next, now)?;
    touch(connection, item_id, now)?;
    Ok(next)
}

/// `applyJiraEdit(db, item, input)`, inside the edit's transaction.
fn apply(
    connection: &rusqlite::Connection,
    item_id: &str,
    now: i64,
    key: Option<Option<String>>,
    sync: Option<bool>,
) -> rusqlite::Result<ItemEdited> {
    let Some(item) = get_item(connection, item_id)? else {
        return Ok(ItemEdited::Refused(ITEM_IS_GONE.to_owned()));
    };
    let mut current = item.jira.clone();
    let mut notes = Vec::new();

    if let Some(key) = &key {
        // `linkJiraKey`.
        let linked = match key {
            None => {
                connection.execute(
                    "DELETE FROM outbox WHERE (item_id = ?1 AND channel = 'jira')",
                    [item_id],
                )?;
                let next = JiraState {
                    key: None,
                    id: None,
                    sync: current.sync,
                    pull_pending: false,
                };
                write_jira_state(connection, item_id, &next, now)?;
                touch(connection, item_id, now)?;
                next
            }
            Some(text) => {
                let Some(jira_key) = issue_key(text) else {
                    return Ok(ItemEdited::Refused(format!(
                        "\"{}\" is not a Jira issue key. They look like KAN-123.",
                        js_trim(text)
                    )));
                };
                match holder(connection, &jira_key)? {
                    Some((holder_id, holder_key)) if holder_id != item_id => {
                        return Ok(ItemEdited::Refused(format!(
                            "{holder_key} is already linked to {jira_key}."
                        )));
                    }
                    // Already this item's: a form resubmitted unchanged, and no write.
                    Some(_) => jira_state(connection, item_id)?,
                    None => {
                        let next = JiraState {
                            key: Some(jira_key),
                            id: None,
                            sync: current.sync,
                            pull_pending: current.sync,
                        };
                        write_jira_state(connection, item_id, &next, now)?;
                        touch(connection, item_id, now)?;
                        next
                    }
                }
            }
        };
        if linked.key != current.key {
            let pulling = linked.key.is_some() && sync.unwrap_or(linked.sync);
            notes.push(link_note(
                current.key.as_deref(),
                linked.key.as_deref(),
                pulling,
            ));
        }
        current = linked;
    }

    if let Some(enabled) = sync {
        let switched = current.sync != enabled;
        if switched {
            current = set_sync(connection, item_id, &current, enabled, now)?;
        }
        // `cascadeJiraSync`: the item's direct children, archived ones included.
        let mut statement = connection.prepare(
            "SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id \
             WHERE items.parent_id = ?1",
        )?;
        let children: Vec<String> = statement
            .query_map([item_id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut changed = 0;
        for child in &children {
            let held = jira_state(connection, child)?;
            if held.sync == enabled {
                continue;
            }
            set_sync(connection, child, &held, enabled, now)?;
            changed += 1;
        }
        if switched || changed > 0 {
            let container: bool = connection.query_row(
                "SELECT item_types.container FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1",
                [item_id],
                |row| row.get(0),
            )?;
            notes.push(format!(
                "{}{}",
                sync_state(current.key.as_deref(), enabled),
                cascade_sentence(container, enabled, children.len(), changed)
            ));
        }
    }

    let kick = has_pull_pending(connection)?.then_some(super::PULL_LOOP);
    Ok(ItemEdited::Written { notes, kick })
}

/// `noteJiraLink`'s body.
fn link_note(before: Option<&str>, after: Option<&str>, pulling: bool) -> String {
    let Some(after) = after else {
        return format!(
            "This ticket no longer mirrors {}. Jira pushes still queued for it were dropped, and nothing here reaches Jira — or comes back from it — until a key is attached again.",
            before.unwrap_or("null")
        );
    };
    let backfill = if pulling {
        format!(
            " {after}'s comments and attachments are being brought in now, and its summary, description and acceptance criteria replace what this ticket holds — a note will record whatever they replaced."
        )
    } else {
        format!(
            " Nothing is being brought in from {after}: this ticket's Jira sync is off, so switching it on is what asks for the issue's comments, attachments and text."
        )
    };
    match before {
        None => format!("This ticket now mirrors {after}.{backfill}"),
        Some(before) => {
            format!("This ticket now mirrors {after} and no longer {before}.{backfill}")
        }
    }
}

/// `noteJiraSync`'s first sentence.
fn sync_state(key: Option<&str>, enabled: bool) -> String {
    match (enabled, key) {
        (true, None) => {
            "Jira sync is on. Nothing is mirrored until a Jira key is attached.".to_owned()
        }
        (true, Some(key)) => format!(
            "Jira sync is on, so this ticket talks to {key} again — status, comments and attachments are pushed there, and whatever was written on the issue while it was off is being brought in now."
        ),
        (false, None) => {
            "Jira sync is off, so this ticket will not be pushed to Jira or pulled from it."
                .to_owned()
        }
        (false, Some(key)) => format!(
            "Jira sync is off, so nothing here reaches {key} and nothing comes back from it. The key stays attached: switching sync on resumes against the same issue."
        ),
    }
}

/// `cascadeSentence`: how far the switch reached, said by an item that holds others.
fn cascade_sentence(container: bool, enabled: bool, children: usize, changed: usize) -> String {
    let direction = if enabled { "on" } else { "off" };
    if !container && children == 0 {
        return String::new();
    }
    if children == 0 {
        return format!(" It has no stories under it, so 0 were switched {direction} with it.");
    }
    if changed == 0 {
        return format!(
            " 0 stories under it were switched {direction} with it — every one was already {direction}."
        );
    }
    let counted = if changed == 1 {
        "1 story under it was".to_owned()
    } else {
        format!("{changed} stories under it were")
    };
    format!(" {counted} switched {direction} with it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_read_as_the_schema_reads_it() {
        assert_eq!(issue_key("  kan-7 ").as_deref(), Some("KAN-7"));
        assert_eq!(issue_key("A_1-23").as_deref(), Some("A_1-23"));
        assert_eq!(issue_key("K-1"), None);
        assert_eq!(issue_key("1A-1"), None);
        assert_eq!(issue_key("KAN-"), None);
        assert_eq!(issue_key("KAN-1-2"), None);
        assert_eq!(issue_key("not-a-key"), None);
    }

    #[test]
    fn the_cascade_says_how_far_it_reached() {
        assert_eq!(cascade_sentence(false, true, 0, 0), "");
        assert_eq!(
            cascade_sentence(true, false, 0, 0),
            " It has no stories under it, so 0 were switched off with it."
        );
        assert_eq!(
            cascade_sentence(true, true, 2, 1),
            " 1 story under it was switched on with it."
        );
    }
}
