//! The organisation's dispatch leases (`db/repos/leasesRepo.ts`, ARCHITECTURE.md §17.4): which
//! device may run an item, until when. A lease is taken over only once it has expired.

use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::sql::{all, bind, bound, first, js, marks};
use super::{Outcome, Store};

const COLUMNS: &str = "item_id, device_id, granted_at, expires_at";

/// `toDomain(row)`.
fn lease_of(row: &[Sql]) -> Value {
    json!({
        "itemId": js(&row[0]),
        "deviceId": js(&row[1]),
        "grantedAt": js(&row[2]),
        "expiresAt": js(&row[3]),
    })
}

/// `input.now + input.ttlMs`, as JavaScript adds two numbers.
fn expiry(input: &Value) -> Value {
    let number = |key: &str| crate::ported::js::to_number(input.get(key).unwrap_or(&Value::Null));
    crate::ported::js::number(number("now") + number("ttlMs"))
}

/// `grantLease(db, input)`: the lease, granted or renewed for this device, or taken over from
/// another whose lease has expired; `null` while another device holds it.
pub fn grant_lease(store: &Store, input: &Value) -> Outcome<Value> {
    let get = |key: &str| bind(input.get(key).unwrap_or(&Value::Null));
    store.write(|transaction| {
        Ok(first(
            transaction,
            &format!(
                "INSERT INTO dispatch_leases (item_id, device_id, granted_at, expires_at) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (item_id) DO UPDATE SET device_id = ?2, granted_at = ?3, expires_at = ?4 \
                 WHERE dispatch_leases.device_id = ?2 or dispatch_leases.expires_at <= ?3 RETURNING {COLUMNS}"
            ),
            &[get("itemId"), get("deviceId"), get("now"), bind(&expiry(input))],
        )?
        .map_or(Value::Null, |row| lease_of(&row)))
    })
}

/// `renewLease(db, input)`: this device's unexpired lease, extended; `null` where it holds none.
pub fn renew_lease(store: &Store, input: &Value) -> Outcome<Value> {
    let get = |key: &str| bind(input.get(key).unwrap_or(&Value::Null));
    store.write(|transaction| {
        Ok(first(
            transaction,
            &format!(
                "UPDATE dispatch_leases SET expires_at = ?1 WHERE (dispatch_leases.item_id = ?2 AND dispatch_leases.device_id = ?3 AND dispatch_leases.expires_at > ?4) \
                 RETURNING {COLUMNS}"
            ),
            &[bind(&expiry(input)), get("itemId"), get("deviceId"), get("now")],
        )?
        .map_or(Value::Null, |row| lease_of(&row)))
    })
}

/// `releaseLease(db, itemId, deviceId)`: whether this device held it.
pub fn release_lease(store: &Store, item_id: &str, device_id: &str) -> Outcome<bool> {
    store.write(|transaction| {
        Ok(first(
            transaction,
            &format!(
                "DELETE FROM dispatch_leases WHERE (dispatch_leases.item_id = ?1 AND dispatch_leases.device_id = ?2) RETURNING {COLUMNS}"
            ),
            &[bound(item_id), bound(device_id)],
        )?
        .is_some())
    })
}

/// `releaseDeviceLeases(db, deviceId, stillHeld)`: every lease the device holds but those it is
/// still running, released and answered.
pub fn release_device_leases(
    store: &Store,
    device_id: &str,
    still_held: &[Value],
) -> Outcome<Value> {
    store.write(|transaction| {
        let mut parameters = vec![bound(device_id)];
        let condition = if still_held.is_empty() {
            "dispatch_leases.device_id = ?1".to_owned()
        } else {
            parameters.extend(still_held.iter().map(bind));
            format!(
                "(dispatch_leases.device_id = ?1 AND dispatch_leases.item_id NOT IN {})",
                marks(2, still_held.len())
            )
        };
        Ok(Value::Array(
            all(
                transaction,
                &format!("DELETE FROM dispatch_leases WHERE {condition} RETURNING {COLUMNS}"),
                &parameters,
            )?
            .iter()
            .map(|row| lease_of(row))
            .collect(),
        ))
    })
}

/// `leaseFor(db, itemId)`.
pub fn lease_for(store: &Store, item_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        Ok(first(
            connection,
            &format!("SELECT {COLUMNS} FROM dispatch_leases WHERE dispatch_leases.item_id = ?1"),
            &[bound(item_id)],
        )?
        .map_or(Value::Null, |row| lease_of(&row)))
    })
}

/// `listLeases(db)`.
pub fn list_leases(store: &Store) -> Outcome<Value> {
    store.read(|connection| {
        Ok(Value::Array(
            all(
                connection,
                &format!("SELECT {COLUMNS} FROM dispatch_leases"),
                &[],
            )?
            .iter()
            .map(|row| lease_of(row))
            .collect(),
        ))
    })
}

/// `listExpiredLeases(db, now)`: those expiring at or before `now`.
pub fn list_expired_leases(store: &Store, now: &Value) -> Outcome<Value> {
    store.read(|connection| {
        Ok(Value::Array(
            all(
                connection,
                &format!(
                    "SELECT {COLUMNS} FROM dispatch_leases WHERE dispatch_leases.expires_at <= ?1"
                ),
                &[bind(now)],
            )?
            .iter()
            .map(|row| lease_of(row))
            .collect(),
        ))
    })
}
