//! The judgements behind `itemTypes:create`, `update` and `delete` (`ipc/itemTypeCommands.ts`,
//! KAN-164, EO-523, EO-735) that the assistant's item-type cards ask before there is a button:
//! `createItemTypeProblem`, `updateItemTypeProblem`, `deleteItemTypeProblem`, and the field names
//! a press would write (`fieldsAsWritten`). One definition of a type that may be made, changed or
//! removed, so a card cannot offer what the press would refuse.
//!
//! The rules themselves are `@eo/core`'s `itemTypeAuthoring.ts`, used through its gated port
//! (`core-itemtypeauthoring-rs`, CORE.md rule 6); what is here is the reading of the rows they are
//! asked about (`itemTypesRepo.ts`'s `getItemType`, `listItemTypes`, `countItemsOfType`,
//! `countItemsHoldingField`). `src/ported/projects_writes.rs` makes the create and delete presses;
//! the update press is [`update_item_type_command`] (W8 LB-1), made by whichever record holds the
//! type's project (`itemTypes:update` in `core::channels::projects`, `record:updateItemType` in
//! `core::channels::record::items`).

use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, boolean, bound, first, js, json_column};
use crate::core::store::{Outcome, Store};

use super::{field, template, text, thrown};

const ITEM_TYPE_COLUMNS: &str = "id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at";

/// `toDomain`: a row as `getItemType` hands it back, its shape read leniently (`specShapeOf`) and
/// its overrides as stored.
fn item_type_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let shape = json_column(&row[7], "item_types.spec_shape")?;
    let overrides = json_column(&row[8], "item_types.action_overrides")?;
    Ok(json!({
        "id": js(&row[0]),
        "projectId": js(&row[1]),
        "packSlug": js(&row[2]),
        "slug": js(&row[3]),
        "label": js(&row[4]),
        "plural": js(&row[5]),
        "container": boolean(&row[6]),
        "specShape": crate::ported::projects_writes::parse_spec_shape(&shape)
            .unwrap_or_else(crate::ported::projects_writes::empty_spec_shape),
        "actionOverrides": if overrides.is_object() { overrides } else { json!({}) },
        "createdAt": js(&row[9]),
        "updatedAt": js(&row[10]),
    }))
}

/// `getItemType(db, id)`.
pub fn get_item_type(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        first(
            connection,
            &format!("SELECT {ITEM_TYPE_COLUMNS} FROM item_types WHERE item_types.id = ?1"),
            &[bound(id)],
        )?
        .map(|row| item_type_of(&row))
        .transpose()
    })
}

/// `listItemTypes(db, projectId)`: one scope's types, oldest first, then by word.
pub fn list_item_types(store: &Store, scope: &Value) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        let rows = match scope.as_str() {
            Some(project) => all(
                connection,
                &format!("SELECT {ITEM_TYPE_COLUMNS} FROM item_types WHERE item_types.project_id = ?1 ORDER BY item_types.created_at ASC, item_types.slug ASC"),
                &[bound(project)],
            )?,
            None => all(
                connection,
                &format!("SELECT {ITEM_TYPE_COLUMNS} FROM item_types WHERE item_types.project_id IS NULL ORDER BY item_types.created_at ASC, item_types.slug ASC"),
                &[],
            )?,
        };
        rows.iter().map(|row| item_type_of(row)).collect()
    })
}

/// `countItemsOfType(db, typeId)`: the Archive included.
pub fn count_items_of_type(store: &Store, type_id: &str) -> Outcome<f64> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT count(*) FROM items WHERE items.type_id = ?1",
            &[bound(type_id)],
        )?
        .and_then(|row| js(&row[0]).as_f64())
        .unwrap_or(0.0))
    })
}

/// `countItemsHoldingField(db, typeId, field)`: items of the type whose spec holds a value for
/// the field — not absent, null, empty text or an empty list.
fn count_items_holding_field(store: &Store, type_id: &str, name: &str) -> Outcome<f64> {
    let path = format!("$.\"{}\"", name.replace(['"', '\\'], ""));
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT count(*) FROM items WHERE (items.type_id = ?1 AND coalesce(json_type(items.spec, ?2), 'null') != 'null' \
             AND not (json_type(items.spec, ?2) = 'text' and json_extract(items.spec, ?2) = '') \
             AND not (json_type(items.spec, ?2) = 'array' and json_array_length(items.spec, ?2) = 0))",
            &[bound(type_id), bound(&path)],
        )?
        .and_then(|row| js(&row[0]).as_f64())
        .unwrap_or(0.0))
    })
}

/// `isPackShipped(type)`.
pub(crate) fn is_pack_shipped(item_type: &Value) -> Outcome<bool> {
    core_itemtypeauthoring_rs::port::is_pack_shipped(item_type.clone()).map_err(thrown)
}

/// `packFieldNamesOf(type)`: a pack's type's own field names as the pack wrote them, as a `Set`;
/// empty on a type made here.
fn pack_field_names_of(item_type: &Value) -> Outcome<Value> {
    if !is_pack_shipped(item_type)? {
        return Ok(json!({ "$set": [] }));
    }
    let names: Vec<Value> = core_schemas_specshape_rs::port::spec_fields(
        field(item_type, "specShape")
            .cloned()
            .unwrap_or(Value::Null),
    )
    .map_err(thrown)?
    .into_iter()
    .filter(|spec_field| field(spec_field, "added") != Some(&Value::Bool(true)))
    .filter_map(|spec_field| field(&spec_field, "name").cloned())
    .collect();
    Ok(json!({ "$set": names }))
}

/// `normalised(fields, packFieldNames)`: each field named as the row will hold it
/// (`fieldNameFor`).
fn normalised(fields: &Value, pack_field_names: &Value) -> Outcome<Vec<Value>> {
    let mut out = Vec::new();
    for draft in fields.as_array().into_iter().flatten() {
        let name = core_itemtypeauthoring_rs::port::field_name_for(
            template(field(draft, "name")),
            pack_field_names.clone(),
        )
        .map_err(thrown)?;
        let mut written = draft.clone();
        if let Value::Object(fields) = &mut written {
            fields.insert("name".into(), Value::String(name));
        }
        out.push(written);
    }
    Ok(out)
}

/// `fieldsAsWritten(existing, fields)`: a field list's names as `itemTypes:create` (no type yet)
/// or `update` (this type) would write them.
pub fn fields_as_written(existing: Option<&Value>, fields: &Value) -> Outcome<Vec<Value>> {
    let names = match existing {
        None => json!({ "$set": [] }),
        Some(existing) => pack_field_names_of(existing)?,
    };
    normalised(fields, &names)
}

/// `itemTypeDraftProblem(draft, packFieldNames?)`.
fn draft_problem(draft: Value, pack_field_names: Option<Value>) -> Outcome<Option<String>> {
    Ok(
        core_itemtypeauthoring_rs::port::item_type_draft_problem(draft, pack_field_names)
            .map_err(thrown)?
            .as_str()
            .map(str::to_owned),
    )
}

/// `createItemTypeProblem(db, scope, draft)`: why `itemTypes:create` would refuse this type in
/// this scope — the draft's own sense, then a word the scope already files under — or `None`.
pub fn create_item_type_problem(
    store: &Store,
    scope: &Value,
    draft: &Value,
) -> Outcome<Option<String>> {
    let label = crate::ported::js_trim(text(draft, "label").unwrap_or_default()).to_owned();
    let plural = crate::ported::js_trim(text(draft, "plural").unwrap_or_default()).to_owned();
    if let Some(problem) = draft_problem(
        json!({
            "label": label,
            "plural": plural,
            "fields": field(draft, "fields").cloned().unwrap_or(Value::Null),
        }),
        None,
    )? {
        return Ok(Some(problem));
    }
    let slug = core_itemtypeauthoring_rs::port::to_slug(label).map_err(thrown)?;
    let taken = list_item_types(store, scope)?
        .into_iter()
        .find(|existing| text(existing, "slug") == Some(slug.as_str()));
    Ok(taken.map(|taken| {
        format!(
            "This project already has a “{}” filed under the word “{slug}”. Pick another name.",
            template(field(&taken, "label"))
        )
    }))
}

/// `input.label?.trim() ?? existing.label`.
fn trimmed_or(input: &Value, key: &str, existing: &Value) -> Value {
    match field(input, key) {
        None | Some(Value::Null) => field(existing, key).cloned().unwrap_or(Value::Null),
        Some(given) => json!(crate::ported::js_trim(&template(Some(given)))),
    }
}

/// `updateItemTypeProblem(db, existing, input)`: why `itemTypes:update` would refuse this change
/// to a type that is here — what is the pack's, the draft's own sense, then a field items hold
/// values for that the list would take away — or `None`.
pub fn update_item_type_problem(
    store: &Store,
    existing: &Value,
    input: &Value,
) -> Outcome<Option<String>> {
    let label = trimmed_or(input, "label", existing);
    let plural = trimmed_or(input, "plural", existing);
    let shipped = is_pack_shipped(existing)?;
    if field(input, "container").is_some() && shipped {
        return Ok(Some(
            core_itemtypeauthoring_rs::port::pack_item_type_edit_refusal(existing.clone())
                .map_err(thrown)?,
        ));
    }
    if field(input, "actionOverrides").is_some() {
        return Ok(Some(
            core_itemtypeauthoring_rs::port::item_type_action_overrides_refusal(existing.clone())
                .map_err(thrown)?,
        ));
    }
    let pack_field_names = pack_field_names_of(existing)?;
    let fields = match field(input, "fields") {
        None => None,
        Some(given) => Some(normalised(given, &pack_field_names)?),
    };
    if let Some(fields) = &fields
        && shipped
        && let Some(problem) = core_itemtypeauthoring_rs::port::pack_item_type_fields_problem(
            existing.clone(),
            Value::Array(fields.clone()),
        )
        .map_err(thrown)?
    {
        return Ok(Some(problem));
    }
    if let Some(problem) = draft_problem(
        json!({
            "label": label,
            "plural": plural,
            "fields": field(input, "fields").cloned().unwrap_or_else(|| json!([])),
        }),
        Some(pack_field_names),
    )? {
        return Ok(Some(problem));
    }
    let Some(fields) = fields else {
        return Ok(None);
    };
    let type_id = template(field(existing, "id"));
    for spec_field in core_schemas_specshape_rs::port::spec_fields(
        field(existing, "specShape").cloned().unwrap_or(Value::Null),
    )
    .map_err(thrown)?
    {
        if shipped && field(&spec_field, "added") != Some(&Value::Bool(true)) {
            continue;
        }
        let name = template(field(&spec_field, "name"));
        // `new Map(fields.map(...))`: the last field of a name is the one asked for.
        let asked = fields
            .iter()
            .rev()
            .find(|asked| text(asked, "name") == Some(name.as_str()));
        if asked.is_some_and(|asked| field(asked, "kind") == field(&spec_field, "kind")) {
            continue;
        }
        let held = count_items_holding_field(store, &type_id, &name)?;
        if let Some(message) = core_itemtypeauthoring_rs::port::field_holds_values_message(
            existing.clone(),
            name,
            held,
        )
        .map_err(thrown)?
        {
            return Ok(Some(message));
        }
    }
    Ok(None)
}

/// `updateItemTypeCommand(db, input)` (W8 LB-1): the change judged by
/// [`update_item_type_problem`] and written, the type answered as `itemTypes:*` answer it
/// (`itemTypeViewOf`); `{ type: null, problem }` where it is refused. A pack's type keeps the
/// pack's document with the project's own fields beside it (`shapeFor`).
pub fn update_item_type_command(store: &Store, input: &Value) -> Outcome<Value> {
    let refused = |problem: String| json!({ "type": null, "problem": problem });
    let gone = || refused("That item type is not here any more.".to_owned());
    let id = template(field(input, "id"));
    let Some(existing) = get_item_type(store, &id)? else {
        return Ok(gone());
    };
    if let Some(problem) = update_item_type_problem(store, &existing, input)? {
        return Ok(refused(problem));
    }
    let mut sets = vec![
        ("label", trimmed_or(input, "label", &existing)),
        ("plural", trimmed_or(input, "plural", &existing)),
    ];
    if let Some(container) = field(input, "container") {
        sets.push(("container", container.clone()));
    }
    if let Some(given) = field(input, "fields") {
        let pack_field_names = pack_field_names_of(&existing)?;
        let fields = normalised(given, &pack_field_names)?;
        let shape = if is_pack_shipped(&existing)? {
            let pack_fields: Vec<&Value> = field(&pack_field_names, "$set")
                .and_then(Value::as_array)
                .map(|names| names.iter().collect())
                .unwrap_or_default();
            let added: Vec<Value> = fields
                .into_iter()
                .filter(|draft| {
                    !field(draft, "name").is_some_and(|name| pack_fields.contains(&name))
                })
                .collect();
            core_itemtypeauthoring_rs::port::with_added_fields(
                field(&existing, "specShape")
                    .cloned()
                    .unwrap_or(Value::Null),
                Value::Array(added),
            )
            .map_err(thrown)?
        } else {
            core_itemtypeauthoring_rs::port::spec_shape_from_fields(Value::Array(fields))
                .map_err(thrown)?
        };
        sets.push(("specShape", shape));
    }
    let now = store.now();
    store.write(|connection| {
        let mut columns = Vec::new();
        let mut values = Vec::new();
        for (key, value) in &sets {
            let (column, bound_value) = match *key {
                "specShape" => ("spec_shape", crate::core::store::sql::json_text(value)),
                "container" => ("container", crate::core::store::sql::bind(value)),
                other => (other, crate::core::store::sql::bind(value)),
            };
            values.push(bound_value);
            columns.push(format!("{column} = ?{}", values.len()));
        }
        values.push(crate::core::store::sql::bind(&json!(now)));
        columns.push(format!("updated_at = ?{}", values.len()));
        values.push(bound(&id));
        connection.execute(
            &format!(
                "UPDATE item_types SET {} WHERE item_types.id = ?{}",
                columns.join(", "),
                values.len()
            ),
            rusqlite::params_from_iter(values),
        )?;
        Ok(())
    })?;
    let view = store.read(|connection| {
        crate::ported::projects::item_type_view_of(connection, &id)
            .map_err(crate::core::jobs::rows::broken)
    })?;
    if view.is_null() {
        return Ok(gone());
    }
    Ok(json!({ "type": view, "problem": null }))
}

/// `deleteItemTypeProblem(db, existing)`: `{ itemCount, problem }` — the items filed under it,
/// then a pack's type, which would come back at the next start.
pub fn delete_item_type_problem(store: &Store, existing: &Value) -> Outcome<Value> {
    let count = count_items_of_type(store, &template(field(existing, "id")))?;
    let count_value = eo_js::number_value(count);
    if let Some(held) =
        core_itemtypeauthoring_rs::port::item_type_holds_items_message(existing.clone(), count)
            .map_err(thrown)?
    {
        return Ok(json!({ "itemCount": count_value, "problem": held }));
    }
    if is_pack_shipped(existing)? {
        let refused = core_itemtypeauthoring_rs::port::pack_item_type_refusal(existing.clone())
            .map_err(thrown)?;
        return Ok(json!({ "itemCount": count_value, "problem": refused }));
    }
    Ok(json!({ "itemCount": count_value, "problem": null }))
}
