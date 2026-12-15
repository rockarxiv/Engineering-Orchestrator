//! `db/repos/repositoryIndexesRepo.ts`: EO's notes about its indexes, one row per workspace and
//! item (`repository_indexes`), as `RepositoryIndex` reads them.

use eo_core::core::store::{Outcome, Store};
use rusqlite::{Connection, OptionalExtension, Row, types::Value as Sql};
use serde_json::{Value, json};

/// The columns, in `RepositoryIndexSchema`'s order.
const COLUMNS: &str = "id, workspace_id, item_id, provider, index_path, status, indexed_commit_sha, \
     indexed_at, updated_at, provider_version, error_message, last_sync_duration_ms, \
     last_sync_changed_files, last_index_duration_ms, index_size_bytes";

/// A column as JSON: text, a number, or null.
fn cell(row: &Row<'_>, at: usize) -> rusqlite::Result<Value> {
    Ok(match row.get::<_, Sql>(at)? {
        Sql::Null => Value::Null,
        Sql::Integer(number) => json!(number),
        Sql::Real(number) => json!(number),
        Sql::Text(text) => json!(text),
        Sql::Blob(_) => Value::Null,
    })
}

/// `toDomain(row)`.
fn to_domain(row: &Row<'_>) -> rusqlite::Result<Value> {
    let names = [
        "id",
        "workspaceId",
        "itemId",
        "provider",
        "indexPath",
        "status",
        "indexedCommitSha",
        "indexedAt",
        "updatedAt",
        "providerVersion",
        "errorMessage",
        "lastSyncDurationMs",
        "lastSyncChangedFiles",
        "lastIndexDurationMs",
        "indexSizeBytes",
    ];
    let mut index = serde_json::Map::new();
    for (at, name) in names.into_iter().enumerate() {
        index.insert(name.to_owned(), cell(row, at)?);
    }
    Ok(Value::Object(index))
}

/// `getRepositoryIndex(db, { workspaceId, itemId })`.
pub fn get(
    connection: &Connection,
    workspace_id: &str,
    item_id: Option<&str>,
) -> rusqlite::Result<Option<Value>> {
    match item_id {
        Some(item_id) => connection
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM repository_indexes WHERE workspace_id = ?1 AND item_id = ?2"
                ),
                [workspace_id, item_id],
                to_domain,
            )
            .optional(),
        None => connection
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM repository_indexes WHERE workspace_id = ?1 AND item_id IS NULL"
                ),
                [workspace_id],
                to_domain,
            )
            .optional(),
    }
}

/// `getRepositoryIndexById(db, id)`.
pub fn get_by_id(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    connection
        .query_row(
            &format!("SELECT {COLUMNS} FROM repository_indexes WHERE id = ?1"),
            [id],
            to_domain,
        )
        .optional()
}

/// `listRepositoryIndexes(db, workspaceId)`: by id.
pub fn list(connection: &Connection, workspace_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM repository_indexes WHERE workspace_id = ?1 ORDER BY id ASC"
    ))?;
    statement
        .query_map([workspace_id], to_domain)?
        .collect::<rusqlite::Result<Vec<_>>>()
}

/// `recordRepositoryIndex(db, input, now)`: the row for the key, created or overwritten.
pub fn record(
    store: &Store,
    workspace_id: &str,
    item_id: Option<&str>,
    provider: &str,
    index_path: &str,
    status: &str,
) -> Outcome<Value> {
    let now = store.now();
    let existing = store.read(|connection| get(connection, workspace_id, item_id))?;
    let id = match &existing {
        Some(row) => row["id"].as_str().unwrap_or_default().to_owned(),
        None => store.new_id(),
    };
    store.write(|connection| {
        if existing.is_some() {
            connection.execute(
                "UPDATE repository_indexes SET provider = ?1, index_path = ?2, status = ?3, \
                 provider_version = NULL, updated_at = ?4 WHERE id = ?5",
                rusqlite::params![provider, index_path, status, now, id],
            )?;
        } else {
            connection.execute(
                "INSERT INTO repository_indexes (id, workspace_id, item_id, provider, index_path, \
                 status, indexed_commit_sha, indexed_at, updated_at, provider_version, \
                 error_message, last_sync_duration_ms, last_sync_changed_files, \
                 last_index_duration_ms, index_size_bytes) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, ?7, NULL, NULL, NULL, NULL, NULL, NULL)",
                rusqlite::params![id, workspace_id, item_id, provider, index_path, status, now],
            )?;
        }
        Ok(())
    })?;
    Ok(store
        .read(|connection| get_by_id(connection, &id))?
        .unwrap_or(Value::Null))
}

/// `RepositoryIndexPatch`'s fields besides `status`, in the order `setRepositoryIndexStatus`
/// writes them: each `Some` written, `None` left as it was.
#[derive(Debug, Default, Clone)]
pub struct Patch {
    pub provider: Option<Value>,
    pub index_path: Option<Value>,
    pub indexed_commit_sha: Option<Value>,
    pub indexed_at: Option<Value>,
    pub provider_version: Option<Value>,
    pub error_message: Option<Value>,
    pub last_sync_duration_ms: Option<Value>,
    pub last_sync_changed_files: Option<Value>,
    pub last_index_duration_ms: Option<Value>,
    pub index_size_bytes: Option<Value>,
}

/// A JSON value bound as SQLite binds what drizzle hands it.
fn bound(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
        Value::Number(number) => number
            .as_i64()
            .map(Sql::Integer)
            .unwrap_or_else(|| Sql::Real(number.as_f64().unwrap_or_default())),
        Value::String(text) => Sql::Text(text.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// `setRepositoryIndexStatus(db, id, patch, now)`: the row as it now stands, or none where there
/// is no row by that id.
pub fn set_status(store: &Store, id: &str, status: &str, patch: &Patch) -> Outcome<Option<Value>> {
    let now = store.now();
    if store
        .read(|connection| get_by_id(connection, id))?
        .is_none()
    {
        return Ok(None);
    }
    let fields = [
        ("provider", &patch.provider),
        ("index_path", &patch.index_path),
        ("indexed_commit_sha", &patch.indexed_commit_sha),
        ("indexed_at", &patch.indexed_at),
        ("provider_version", &patch.provider_version),
        ("error_message", &patch.error_message),
        ("last_sync_duration_ms", &patch.last_sync_duration_ms),
        ("last_sync_changed_files", &patch.last_sync_changed_files),
        ("last_index_duration_ms", &patch.last_index_duration_ms),
        ("index_size_bytes", &patch.index_size_bytes),
    ];
    let mut sets = vec!["status = ?1".to_owned()];
    let mut values = vec![Sql::Text(status.to_owned())];
    for (column, value) in fields {
        if let Some(value) = value {
            values.push(bound(value));
            sets.push(format!("{column} = ?{}", values.len()));
        }
    }
    values.push(Sql::Integer(now));
    sets.push(format!("updated_at = ?{}", values.len()));
    values.push(Sql::Text(id.to_owned()));
    let statement = format!(
        "UPDATE repository_indexes SET {} WHERE id = ?{}",
        sets.join(", "),
        values.len()
    );
    store.write(|connection| {
        connection.execute(&statement, rusqlite::params_from_iter(values))?;
        Ok(())
    })?;
    store.read(|connection| get_by_id(connection, id))
}
