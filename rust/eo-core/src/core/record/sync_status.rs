//! `record/syncStatus.ts`'s writers: when this machine fell out of touch with its record, and
//! why (EO-324). The line the screens draw from these (`sync:status`) is the backend's channel.

use serde_json::{Value, json};

use crate::core::repo::settings::{clear_setting, get_setting, set_setting};
use crate::core::store::{Outcome, Store};

/// `OFFLINE_SINCE_KEY`.
pub const OFFLINE_SINCE_KEY: &str = "record.offlineSince";

/// `OFFLINE_PROBLEM_KEY`.
pub const OFFLINE_PROBLEM_KEY: &str = "record.offlineProblem";

fn offline_since(db: &Store) -> Outcome<Value> {
    db.read(|connection| get_setting(connection, OFFLINE_SINCE_KEY, &json!(0)))
}

/// `markOnline(db)`: whether this was the moment the link came back.
pub fn mark_online(db: &Store) -> Outcome<bool> {
    if offline_since(db)? == json!(0) {
        return Ok(false);
    }
    clear_setting(db, OFFLINE_SINCE_KEY)?;
    clear_setting(db, OFFLINE_PROBLEM_KEY)?;
    Ok(true)
}

/// `markOffline(db, now, problem)`: the problem kept every time, the moment only the first; whether
/// this was that moment.
pub fn mark_offline(db: &Store, now: &Value, problem: &Value) -> Outcome<bool> {
    set_setting(db, OFFLINE_PROBLEM_KEY, problem)?;
    if offline_since(db)? != json!(0) {
        return Ok(false);
    }
    set_setting(db, OFFLINE_SINCE_KEY, now)?;
    Ok(true)
}

/// `forgetSyncState(db)`: a line about a record this machine no longer has, forgotten.
pub fn forget_sync_state(db: &Store) -> Outcome<()> {
    clear_setting(db, OFFLINE_SINCE_KEY)?;
    clear_setting(db, OFFLINE_PROBLEM_KEY)
}
