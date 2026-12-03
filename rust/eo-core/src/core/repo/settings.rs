//! `settingsRepo.ts`: the preferences in `app_settings`.

use rusqlite::Connection;
use serde_json::Value;

use crate::core::store::sql::{bound, first, json_column, json_text};
use crate::core::store::{Outcome, Store};

use super::{arg, nothing, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getSetting" => {
            store.read(|connection| get_setting(connection, text(args, 0), arg(args, 1)))
        }
        "setSetting" => nothing(set_setting(store, text(args, 0), arg(args, 1))),
        "clearSetting" => nothing(clear_setting(store, text(args, 0))),
        _ => return None,
    })
}

/// `getSetting(db, key, fallback)`: the preference, or `fallback` where it was never set.
pub fn get_setting(
    connection: &Connection,
    key: &str,
    fallback: &Value,
) -> rusqlite::Result<Value> {
    match first(
        connection,
        "SELECT key, value, updated_at FROM app_settings WHERE app_settings.key = ?1",
        &[bound(key)],
    )? {
        Some(row) => json_column(&row[1], "app_settings.value"),
        None => Ok(fallback.clone()),
    }
}

/// `setSetting(db, key, value)`: the preference written, stamped now.
pub fn set_setting(store: &Store, key: &str, value: &Value) -> Outcome<()> {
    let now = store.now();
    store.write(|connection| {
        connection.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value = ?2, updated_at = ?3",
            rusqlite::params![key, json_text(value), now],
        )?;
        Ok(())
    })
}

/// `clearSetting(db, key)`: the preference forgotten, which is not the same as set to `null`.
pub fn clear_setting(store: &Store, key: &str) -> Outcome<()> {
    store.write(|connection| {
        connection.execute(
            "DELETE FROM app_settings WHERE app_settings.key = ?1",
            [key],
        )?;
        Ok(())
    })
}
