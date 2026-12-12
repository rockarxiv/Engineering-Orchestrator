//! The assistant's cards for a project's item types (`roles/itemTypeCards.ts`, EO-523, EO-735):
//! adding one, changing one, removing one.
//!
//! What a card shows is EO's read of the row, never the agent's word: the type as it is, as
//! pressing the card would leave it, and what the press would be refused with now, asked through
//! the very checks the commands run ([`super::item_type_commands`]). A card about nothing — a
//! project or type that is not here, a change that changes nothing — is refused before it is
//! posted, in a sentence the agent is handed back (invariant 8); a card the press would refuse is
//! posted with that refusal in place of its button. Nothing here writes.

use serde_json::{Map, Value, json};

use crate::core::store::sql::{bound, first, js};
use crate::core::store::{Outcome, Store};

use super::item_type_commands::{
    create_item_type_problem, delete_item_type_problem, fields_as_written, get_item_type,
    is_pack_shipped, update_item_type_problem,
};
use super::{field, template, text, thrown};

/// `isItemTypeCard(card)`.
pub fn is_item_type_card(card: &Value) -> bool {
    matches!(
        text(card, "kind"),
        Some("itemTypeCreate" | "itemTypeUpdate" | "itemTypeDelete")
    )
}

/// `getProject(db, id)`'s name and whether it is archived.
fn project(store: &Store, id: &Value) -> Outcome<Option<(Value, bool)>> {
    let Some(id) = id.as_str() else {
        return Ok(None);
    };
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT name, archived_at FROM projects WHERE projects.id = ?1",
            &[bound(id)],
        )?
        .map(|row| (js(&row[0]), !js(&row[1]).is_null())))
    })
}

/// `normalisedFields(existing, fields)`: `{ name, kind, required }` as the row would hold them.
fn normalised_fields(existing: Option<&Value>, fields: &Value) -> Outcome<Value> {
    Ok(Value::Array(
        fields_as_written(existing, fields)?
            .iter()
            .map(|written| {
                json!({
                    "name": field(written, "name").cloned().unwrap_or(Value::Null),
                    "kind": field(written, "kind").cloned().unwrap_or(Value::Null),
                    "required": field(written, "required").cloned().unwrap_or(Value::Null),
                })
            })
            .collect(),
    ))
}

/// `specFieldDrafts(shape)`.
fn field_drafts(shape: Option<&Value>) -> Outcome<Value> {
    core_itemtypeauthoring_rs::port::spec_field_drafts(shape.cloned().unwrap_or(Value::Null))
        .map_err(thrown)
}

/// `itemTypeShape(type)`: a type as it is, in the card's terms.
pub fn item_type_shape(item_type: &Value) -> Outcome<Value> {
    Ok(json!({
        "label": field(item_type, "label").cloned().unwrap_or(Value::Null),
        "plural": field(item_type, "plural").cloned().unwrap_or(Value::Null),
        "slug": field(item_type, "slug").cloned().unwrap_or(Value::Null),
        "container": field(item_type, "container").cloned().unwrap_or(Value::Null),
        "fields": field_drafts(field(item_type, "specShape"))?,
    }))
}

/// `sameFields(a, b)`: the same names, kinds and required flags, in the same order.
fn same_fields(a: &Value, b: &Value) -> bool {
    let (Some(a), Some(b)) = (a.as_array(), b.as_array()) else {
        return false;
    };
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            ["name", "kind", "required"]
                .iter()
                .all(|key| super::same(field(a, key), field(b, key)))
        })
}

/// A label or plural the card repeats: `card.x === null || card.x.trim() === existing.x`.
fn repeated(card: &Value, existing: &Value, key: &str) -> bool {
    match field(card, key) {
        None | Some(Value::Null) => true,
        Some(given) => Some(crate::ported::js_trim(&template(Some(given)))) == text(existing, key),
    }
}

/// `itemTypeUpdatePayload(existing, card)`: what an update card asks `itemTypes:update` for —
/// only what it would actually change.
pub fn item_type_update_payload(existing: &Value, card: &Value) -> Outcome<Value> {
    let mut payload = Map::new();
    payload.insert(
        "id".into(),
        field(existing, "id").cloned().unwrap_or(Value::Null),
    );
    for key in ["label", "plural"] {
        if !repeated(card, existing, key) {
            payload.insert(key.into(), field(card, key).cloned().unwrap_or(Value::Null));
        }
    }
    match field(card, "container") {
        None | Some(Value::Null) => {}
        Some(container) if Some(container) == field(existing, "container") => {}
        Some(container) => {
            payload.insert("container".into(), container.clone());
        }
    }
    if let Some(fields) = field(card, "fields").filter(|fields| !fields.is_null())
        && !same_fields(
            &normalised_fields(Some(existing), fields)?,
            &field_drafts(field(existing, "specShape"))?,
        )
    {
        payload.insert("fields".into(), fields.clone());
    }
    Ok(Value::Object(payload))
}

/// `changesSomething(payload)`.
fn changes_something(payload: &Value) -> bool {
    ["label", "plural", "container", "fields"]
        .iter()
        .any(|key| field(payload, key).is_some())
}

/// `shapeAfter(existing, payload)`: the type as an update would leave it.
fn shape_after(existing: &Value, payload: &Value) -> Outcome<Value> {
    let trimmed = |key: &str| match field(payload, key) {
        None => field(existing, key).cloned().unwrap_or(Value::Null),
        Some(given) => json!(crate::ported::js_trim(&template(Some(given)))),
    };
    Ok(json!({
        "label": trimmed("label"),
        "plural": trimmed("plural"),
        "slug": field(existing, "slug").cloned().unwrap_or(Value::Null),
        "container": field(payload, "container").or(field(existing, "container")).cloned().unwrap_or(Value::Null),
        "fields": match field(payload, "fields") {
            None => field_drafts(field(existing, "specShape"))?,
            Some(fields) => normalised_fields(Some(existing), fields)?,
        },
    }))
}

/// `NO_CHANGE`-style sentence for an item type: the card says what the type already is.
fn already(existing: &Value) -> String {
    format!(
        "“{}” already is what the card says, so there is nothing to change.",
        template(field(existing, "label"))
    )
}

/// `itemTypeCardRefusal(db, card)`: why an item-type card cannot be offered at all — a project
/// or a type that is not here, or a change that changes nothing — or `None`.
pub fn item_type_card_refusal(store: &Store, card: &Value) -> Outcome<Option<String>> {
    if text(card, "kind") == Some("itemTypeCreate") {
        let project_id = field(card, "projectId").cloned().unwrap_or(Value::Null);
        return Ok(match project(store, &project_id)? {
            Some((_, false)) => None,
            found => Some(format!(
                "No card was offered: there is no project with the ID \"{}\"{}. Read the projects with `projects_list` and name one by the ID it gives.",
                template(Some(&project_id)),
                if found.is_none() {
                    ""
                } else {
                    " that has not been archived"
                }
            )),
        });
    }
    let type_id = template(field(card, "itemTypeId"));
    let Some(existing) = get_item_type(store, &type_id)? else {
        return Ok(Some(format!(
            "No card was offered: there is no item type with the ID \"{type_id}\". Read a project's types with `item_types_list` and name one by the ID it gives."
        )));
    };
    if text(card, "kind") == Some("itemTypeUpdate")
        && !changes_something(&item_type_update_payload(&existing, card)?)
    {
        return Ok(Some(format!("No card was offered: {}", already(&existing))));
    }
    Ok(None)
}

/// `itemTypeCardDetail(db, card)`: what an item-type card shows, read now, as `{ detail }`, or
/// `{ problem }` for a card whose project or type has gone since.
pub fn item_type_card_detail(store: &Store, card: &Value) -> Outcome<Value> {
    let kind = field(card, "kind").cloned().unwrap_or(Value::Null);
    if text(card, "kind") == Some("itemTypeCreate") {
        let project_id = field(card, "projectId").cloned().unwrap_or(Value::Null);
        let Some((name, _)) = project(store, &project_id)? else {
            return Ok(json!({ "problem": "The project this card was about no longer exists." }));
        };
        let label = crate::ported::js_trim(text(card, "label").unwrap_or_default()).to_owned();
        let slug = core_itemtypeauthoring_rs::port::to_slug(label.clone()).map_err(thrown)?;
        return Ok(json!({
            "detail": {
                "kind": kind,
                "projectId": project_id,
                "projectName": name,
                "type": {
                    "label": label,
                    "plural": crate::ported::js_trim(text(card, "plural").unwrap_or_default()),
                    "slug": slug,
                    "container": field(card, "container").cloned().unwrap_or(Value::Null),
                    "fields": normalised_fields(None, field(card, "fields").unwrap_or(&Value::Null))?,
                },
                "problem": create_item_type_problem(store, &project_id, card)?,
            },
        }));
    }
    let Some(existing) = get_item_type(store, &template(field(card, "itemTypeId")))? else {
        return Ok(json!({ "problem": "The item type this card was about is not here any more." }));
    };
    let project_name = match field(&existing, "projectId") {
        Some(project_id) if !project_id.is_null() => project(store, project_id)?
            .map(|(name, _)| name)
            .unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let mut detail = Map::new();
    detail.insert("kind".into(), kind);
    detail.insert(
        "itemTypeId".into(),
        field(&existing, "id").cloned().unwrap_or(Value::Null),
    );
    detail.insert("projectName".into(), project_name);
    detail.insert(
        "packSlug".into(),
        field(&existing, "packSlug").cloned().unwrap_or(Value::Null),
    );
    let judged = delete_item_type_problem(store, &existing)?;
    detail.insert(
        "itemCount".into(),
        field(&judged, "itemCount").cloned().unwrap_or(Value::Null),
    );
    if text(card, "kind") == Some("itemTypeDelete") {
        detail.insert(
            "problem".into(),
            field(&judged, "problem").cloned().unwrap_or(Value::Null),
        );
        detail.insert("type".into(), item_type_shape(&existing)?);
        return Ok(json!({ "detail": detail }));
    }
    let payload = item_type_update_payload(&existing, card)?;
    let problem = if changes_something(&payload) {
        update_item_type_problem(store, &existing, &payload)?.map_or(Value::Null, Value::String)
    } else {
        Value::String(already(&existing))
    };
    detail.insert("problem".into(), problem);
    detail.insert("before".into(), item_type_shape(&existing)?);
    detail.insert("after".into(), shape_after(&existing, &payload)?);
    Ok(json!({ "detail": detail }))
}

/// `describe(shape)`: a type in one line.
fn describe(shape: &Value) -> String {
    let fields = field(shape, "fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let fields = if fields.is_empty() {
        "no fields".to_owned()
    } else {
        format!(
            "fields {}",
            fields
                .iter()
                .map(|spec_field| format!(
                    "`{}` ({}{})",
                    template(field(spec_field, "name")),
                    template(field(spec_field, "kind")),
                    if crate::ported::js::truthy(
                        field(spec_field, "required").unwrap_or(&Value::Null)
                    ) {
                        ", required"
                    } else {
                        ""
                    }
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!(
        "“{}” ({}), filed as `{}`, {}, {fields}",
        template(field(shape, "label")),
        template(field(shape, "plural")),
        template(field(shape, "slug")),
        if crate::ported::js::truthy(field(shape, "container").unwrap_or(&Value::Null)) {
            "holds other items"
        } else {
            "is the work"
        }
    )
}

/// `itemTypeCardBody(db, card)`: what an item-type card says in prose — what a later turn reads.
pub fn item_type_card_body(store: &Store, card: &Value) -> Outcome<String> {
    let read = item_type_card_detail(store, card)?;
    let Some(detail) = field(&read, "detail") else {
        return Ok(template(field(&read, "problem")));
    };
    let refused = |problem: Option<&Value>| match problem {
        None | Some(Value::Null) => String::new(),
        Some(problem) => format!(
            " It would be refused as things are: {}",
            template(Some(problem))
        ),
    };
    let empty = Value::Null;
    Ok(match text(detail, "kind") {
        Some("itemTypeCreate") => format!(
            "**Add** the item type {}, to {}. Nothing is added until Add type is pressed on the card.{}",
            describe(field(detail, "type").unwrap_or(&empty)),
            template(field(detail, "projectName")),
            refused(field(detail, "problem"))
        ),
        Some("itemTypeUpdate") => {
            let pack_slug = field(detail, "packSlug").cloned().unwrap_or(Value::Null);
            let pack = if is_pack_shipped(&json!({ "packSlug": pack_slug }))? {
                format!(
                    " The {} pack ships it, so its name and plural can change and optional fields can be added beside the pack's; the pack's own fields and whether it holds other items stay as they are.",
                    template(Some(&pack_slug))
                )
            } else {
                String::new()
            };
            format!(
                "**Change** the item type “{}” to {}.{pack} Nothing changes until Save type is pressed on the card.{}",
                template(field(detail, "before").and_then(|before| field(before, "label"))),
                describe(field(detail, "after").unwrap_or(&empty)),
                refused(field(detail, "problem"))
            )
        }
        Some("itemTypeDelete") => format!(
            "**Delete** the item type {}. Nothing is removed until Delete type is pressed on the card.{}",
            describe(field(detail, "type").unwrap_or(&empty)),
            refused(field(detail, "problem"))
        ),
        _ => String::new(),
    })
}
