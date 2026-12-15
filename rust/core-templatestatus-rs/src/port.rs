//! The Rust port of `packages/core/src/templateStatus.ts`: the labels the head of a
//! pipeline's board says about its template, and the author a template update is filed under.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised prints as the template literal prints it. The Zod schemas stay in
//! TypeScript.

#![forbid(unsafe_code)]

use crate::{js, utf16};
use eo_js::{Js, Kind, gt};
use serde_json::{Value, json};

const TEMPLATE_UPDATE_AUTHOR_PREFIX: &str = "template:";

/// `templateVersionLabel` over any value, as the other labels pass their input's fields.
fn version_label(version: &Js<'_>) -> String {
    format!("v{}", version.to_js_string())
}

/// Port of `templateVersionLabel` (`packages/core/src/templateStatus.ts:77`).
pub fn template_version_label(version: String) -> Result<String, String> {
    Ok(version_label(&Js::owned(Value::String(version))))
}

/// Port of `templateOriginLabel` (`packages/core/src/templateStatus.ts:82`).
pub fn template_origin_label(origin: Value) -> Result<String, String> {
    let origin = Js::of(&origin);
    let title = origin.get("title")?.to_js_string();
    Ok(format!(
        "From {title} {}",
        version_label(&origin.get("version")?)
    ))
}

/// Port of `templateUpdatedLabel` (`packages/core/src/templateStatus.ts:87`).
pub fn template_updated_label(updated: Value) -> Result<String, String> {
    let updated = Js::of(&updated);
    Ok(format!(
        "Updated to {}",
        version_label(&updated.get("version")?)
    ))
}

/// `Update waiting: N thing(s)`.
fn waiting_count(n: &Js<'_>, one: &str, many: &str) -> String {
    let noun = if n.strict_eq(&Js::owned(json!(1))) {
        one
    } else {
        many
    };
    format!("Update waiting: {} {noun}", n.to_js_string())
}

/// Port of `templateWaitingLabel` (`packages/core/src/templateStatus.ts:92`).
pub fn template_waiting_label(waiting: Value) -> Result<String, String> {
    let waiting = Js::of(&waiting);
    let conflicts = waiting.get("conflicts")?;
    if conflicts.strict_eq(&Js::owned(json!(0)))
        && gt(&waiting.get("problems")?, &Js::owned(json!(0)))
    {
        return Ok(waiting_count(
            &waiting.get("problems")?,
            "problem",
            "problems",
        ));
    }
    Ok(waiting_count(&conflicts, "conflict", "conflicts"))
}

/// Port of `templateUpdateAuthor` (`packages/core/src/templateStatus.ts:108`).
pub fn template_update_author(slug: String, version: String) -> Result<String, String> {
    Ok(format!("{TEMPLATE_UPDATE_AUTHOR_PREFIX}{slug}@{version}"))
}

/// Port of `templateUpdateOfAuthor` (`packages/core/src/templateStatus.ts:117`).
pub fn template_update_of_author(created_by: Value) -> Result<Value, String> {
    let created_by = Js::of(&created_by);
    let units = match created_by.kind() {
        Kind::Null => return Ok(Value::Null),
        Kind::String(u) => u,
        Kind::Undefined => created_by.get("startsWith").map(|_| Vec::new())?,
        _ => return Err("TypeError: createdBy.startsWith is not a function".into()),
    };
    let prefix = utf16::units(TEMPLATE_UPDATE_AUTHOR_PREFIX);
    if !units.starts_with(&prefix) {
        return Ok(Value::Null);
    }
    let named = &units[prefix.len()..];
    let at = utf16::last_index_of(named, &utf16::units("@"));
    Ok(match at {
        Some(at) if at > 0 => json!({
            "slug": js::utf16_string(&named[..at]),
            "version": js::utf16_string(&named[at + 1..]),
        }),
        _ => json!({ "slug": js::utf16_string(named), "version": null }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let origin = json!({ "title": "Feature", "version": "4" });
        assert_eq!(template_origin_label(origin).unwrap(), "From Feature v4");
        assert_eq!(
            template_updated_label(json!({ "version": 5 })).unwrap(),
            "Updated to v5"
        );
        assert_eq!(
            template_waiting_label(json!({ "conflicts": 0, "problems": 1 })).unwrap(),
            "Update waiting: 1 problem"
        );
        assert_eq!(
            template_waiting_label(json!({ "conflicts": 0, "problems": 0 })).unwrap(),
            "Update waiting: 0 conflicts"
        );
        assert!(template_waiting_label(Value::Null).is_err());
    }

    #[test]
    fn author_round_trips() {
        let author = template_update_author("a@b".into(), "1.2".into()).unwrap();
        assert_eq!(
            template_update_of_author(json!(author)).unwrap(),
            json!({ "slug": "a@b", "version": "1.2" })
        );
        assert_eq!(
            template_update_of_author(json!("template:@x")).unwrap(),
            json!({ "slug": "@x", "version": null })
        );
        assert_eq!(
            template_update_of_author(json!("someone")).unwrap(),
            Value::Null
        );
        assert!(template_update_of_author(eo_js::undefined_value()).is_err());
    }
}
