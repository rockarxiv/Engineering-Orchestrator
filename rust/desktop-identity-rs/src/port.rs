//! The Rust port of the pure parts of `apps/desktop/src/main/identity/`: the author and device
//! a caller's write is filed under (`acting.ts`), and a `Person` as the wire carries it
//! (`directory.ts`).
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::{Map, Value, json};

/// Port of `humanAuthor` (`apps/desktop/src/main/identity/acting.ts:149`).
///
/// The author to post a human comment as: an absent key, not an explicit null, where there is
/// nobody EO can name.
pub fn human_author(caller: Value) -> Result<Value, String> {
    let caller = Js::of(&caller);
    let person = caller.get("person")?;
    Ok(if person.is_null() || !caller.get("served")?.truthy() {
        json!({ "type": "human" })
    } else {
        json!({ "type": "human", "personId": person.get("id")?.to_value() })
    })
}

/// Port of `actingDevice` (`apps/desktop/src/main/identity/acting.ts:159`).
///
/// The device half of a transition, absent where no device asked.
pub fn acting_device(caller: Value) -> Result<Value, String> {
    let caller = Js::of(&caller);
    let device_id = caller.get("deviceId")?;
    Ok(if device_id.is_null() {
        json!({})
    } else {
        json!({ "deviceId": device_id.to_value() })
    })
}

/// Port of `personView` (`apps/desktop/src/main/identity/directory.ts:238`).
///
/// A `Person` as the wire carries it; the hashes are not on `Person` at all.
pub fn person_view(person: Value) -> Result<Value, String> {
    let person = Js::of(&person);
    let mut view = Map::new();
    for key in [
        "id",
        "name",
        "email",
        "isAdmin",
        "invitedAt",
        "acceptedAt",
        "credentialKind",
    ] {
        view.insert(key.to_owned(), person.get(key)?.to_value());
    }
    Ok(Value::Object(view))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_files_no_person_id() {
        let caller = json!({ "person": { "id": "p1" }, "deviceId": null, "served": false });
        assert_eq!(human_author(caller), Ok(json!({ "type": "human" })));
    }

    #[test]
    fn a_served_person_is_named() {
        let caller = json!({ "person": { "id": "p1" }, "deviceId": "d1", "served": true });
        assert_eq!(
            human_author(caller.clone()),
            Ok(json!({ "type": "human", "personId": "p1" }))
        );
        assert_eq!(acting_device(caller), Ok(json!({ "deviceId": "d1" })));
    }

    #[test]
    fn a_served_caller_without_a_person_key_throws() {
        let out = human_author(json!({ "served": true }));
        assert_eq!(
            out,
            Err("TypeError: Cannot read properties of undefined (reading 'id')".into())
        );
    }

    #[test]
    fn no_device_is_an_absent_key() {
        assert_eq!(acting_device(json!({ "deviceId": null })), Ok(json!({})));
        assert_eq!(
            acting_device(json!({})),
            Ok(json!({ "deviceId": { "$undefined": true } }))
        );
        assert!(acting_device(Value::Null).is_err());
    }

    #[test]
    fn person_view_keeps_only_the_wire_fields_in_order() {
        let person = json!({
            "credentialKind": "password", "id": "p1", "name": "A", "email": null,
            "createdAt": 1, "isAdmin": true, "invitedAt": 2, "acceptedAt": 3,
        });
        let view = person_view(person);
        assert_eq!(
            view.map(|v| v.to_string()),
            Ok(json!({
                "id": "p1", "name": "A", "email": null, "isAdmin": true,
                "invitedAt": 2, "acceptedAt": 3, "credentialKind": "password",
            })
            .to_string())
        );
        assert!(person_view(Value::Null).is_err());
    }
}
