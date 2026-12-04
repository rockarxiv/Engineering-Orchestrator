//! `packages/core/src/itemTypeAuthoring.ts`: the bindings of rust/core-itemtypeauthoring-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../core-itemtypeauthoring-rs/src/port.rs"]
pub mod port;
#[path = "core_itemtypeauthoring_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `isPackShipped`.
fn is_pack_shipped_inner(r#type: String) -> Result<bool, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let out = port::is_pack_shipped(r#type)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__isPackShipped")]
pub fn is_pack_shipped(r#type: String) -> Result<bool, JsError> {
    is_pack_shipped_inner(r#type).map_err(|e| JsError::new(&e))
}

/// `toSlug`.
fn to_slug_inner(raw: String) -> Result<String, String> {
    let out = port::to_slug(raw)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__toSlug")]
pub fn to_slug(raw: String) -> Result<String, JsError> {
    to_slug_inner(raw).map_err(|e| JsError::new(&e))
}

/// `fieldNameFor`.
fn field_name_for_inner(raw: String, pack_field_names: String) -> Result<String, String> {
    let pack_field_names = crate::js::from_json(&pack_field_names)?;
    let out = port::field_name_for(raw, pack_field_names)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__fieldNameFor")]
pub fn field_name_for(raw: String, pack_field_names: String) -> Result<String, JsError> {
    field_name_for_inner(raw, pack_field_names).map_err(|e| JsError::new(&e))
}

/// `specShapeFromFields`.
fn spec_shape_from_fields_inner(fields: String) -> Result<String, String> {
    let fields = crate::js::from_json(&fields)?;
    let out = port::spec_shape_from_fields(fields)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__specShapeFromFields")]
pub fn spec_shape_from_fields(fields: String) -> Result<String, JsError> {
    spec_shape_from_fields_inner(fields).map_err(|e| JsError::new(&e))
}

/// `specFieldDrafts`.
fn spec_field_drafts_inner(shape: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let out = port::spec_field_drafts(shape)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__specFieldDrafts")]
pub fn spec_field_drafts(shape: String) -> Result<String, JsError> {
    spec_field_drafts_inner(shape).map_err(|e| JsError::new(&e))
}

/// `itemTypeDraftProblem`.
fn item_type_draft_problem_inner(
    draft: String,
    pack_field_names: String,
) -> Result<String, String> {
    let draft = crate::js::from_json(&draft)?;
    let pack_field_names = crate::js::from_json(&pack_field_names)?;
    let out = port::item_type_draft_problem(draft, pack_field_names)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeDraftProblem")]
pub fn item_type_draft_problem(draft: String, pack_field_names: String) -> Result<String, JsError> {
    item_type_draft_problem_inner(draft, pack_field_names).map_err(|e| JsError::new(&e))
}

/// `itemTypeHoldsItemsMessage`.
fn item_type_holds_items_message_inner(
    r#type: String,
    count: f64,
) -> Result<Option<String>, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let out = port::item_type_holds_items_message(r#type, count)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeHoldsItemsMessage")]
pub fn item_type_holds_items_message(
    r#type: String,
    count: f64,
) -> Result<Option<String>, JsError> {
    item_type_holds_items_message_inner(r#type, count).map_err(|e| JsError::new(&e))
}

/// `packItemTypeRefusal`.
fn pack_item_type_refusal_inner(r#type: String) -> Result<String, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let out = port::pack_item_type_refusal(r#type)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__packItemTypeRefusal")]
pub fn pack_item_type_refusal(r#type: String) -> Result<String, JsError> {
    pack_item_type_refusal_inner(r#type).map_err(|e| JsError::new(&e))
}

/// `packItemTypeEditRefusal`.
fn pack_item_type_edit_refusal_inner(r#type: String) -> Result<String, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let out = port::pack_item_type_edit_refusal(r#type)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__packItemTypeEditRefusal")]
pub fn pack_item_type_edit_refusal(r#type: String) -> Result<String, JsError> {
    pack_item_type_edit_refusal_inner(r#type).map_err(|e| JsError::new(&e))
}

/// `itemTypeActionOverridesRefusal`.
fn item_type_action_overrides_refusal_inner(r#type: String) -> Result<String, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let out = port::item_type_action_overrides_refusal(r#type)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeActionOverridesRefusal")]
pub fn item_type_action_overrides_refusal(r#type: String) -> Result<String, JsError> {
    item_type_action_overrides_refusal_inner(r#type).map_err(|e| JsError::new(&e))
}

/// `addedFieldDrafts`.
fn added_field_drafts_inner(shape: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let out = port::added_field_drafts(shape)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__addedFieldDrafts")]
pub fn added_field_drafts(shape: String) -> Result<String, JsError> {
    added_field_drafts_inner(shape).map_err(|e| JsError::new(&e))
}

/// `withAddedFields`.
fn with_added_fields_inner(shape: String, added: String) -> Result<String, String> {
    let shape = crate::js::from_json(&shape)?;
    let added = crate::js::from_json(&added)?;
    let out = port::with_added_fields(shape, added)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__withAddedFields")]
pub fn with_added_fields(shape: String, added: String) -> Result<String, JsError> {
    with_added_fields_inner(shape, added).map_err(|e| JsError::new(&e))
}

/// `packItemTypeFieldsProblem`.
fn pack_item_type_fields_problem_inner(
    r#type: String,
    fields: String,
) -> Result<Option<String>, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let fields = crate::js::from_json(&fields)?;
    let out = port::pack_item_type_fields_problem(r#type, fields)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__packItemTypeFieldsProblem")]
pub fn pack_item_type_fields_problem(
    r#type: String,
    fields: String,
) -> Result<Option<String>, JsError> {
    pack_item_type_fields_problem_inner(r#type, fields).map_err(|e| JsError::new(&e))
}

/// `fieldHoldsValuesMessage`.
fn field_holds_values_message_inner(
    r#type: String,
    field: String,
    count: f64,
) -> Result<Option<String>, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let out = port::field_holds_values_message(r#type, field, count)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__fieldHoldsValuesMessage")]
pub fn field_holds_values_message(
    r#type: String,
    field: String,
    count: f64,
) -> Result<Option<String>, JsError> {
    field_holds_values_message_inner(r#type, field, count).map_err(|e| JsError::new(&e))
}

/// `addedFieldCollisions`.
fn added_field_collisions_inner(row: String, shipped: String) -> Result<Vec<String>, String> {
    let row = crate::js::from_json(&row)?;
    let shipped = crate::js::from_json(&shipped)?;
    let out = port::added_field_collisions(row, shipped)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__addedFieldCollisions")]
pub fn added_field_collisions(row: String, shipped: String) -> Result<Vec<String>, JsError> {
    added_field_collisions_inner(row, shipped).map_err(|e| JsError::new(&e))
}

/// `addedFieldCollisionMessage`.
fn added_field_collision_message_inner(
    r#type: String,
    field: String,
    r#where: String,
) -> Result<String, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let r#where = crate::js::from_json(&r#where)?;
    let out = port::added_field_collision_message(r#type, field, r#where)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__addedFieldCollisionMessage")]
pub fn added_field_collision_message(
    r#type: String,
    field: String,
    r#where: String,
) -> Result<String, JsError> {
    added_field_collision_message_inner(r#type, field, r#where).map_err(|e| JsError::new(&e))
}

/// `itemTypeOptionLabel`.
fn item_type_option_label_inner(r#type: String, among: String) -> Result<String, String> {
    let r#type = crate::js::from_json(&r#type)?;
    let among = crate::js::from_json(&among)?;
    let out = port::item_type_option_label(r#type, among)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeOptionLabel")]
pub fn item_type_option_label(r#type: String, among: String) -> Result<String, JsError> {
    item_type_option_label_inner(r#type, among).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__rustAnythingWireOut")]
pub fn rust_anything_wire_out() -> u32 {
    WIRE_OUT.with(|b| b.borrow().as_ptr() as usize as u32)
}

/// Reads `len` argument bytes, runs `f`, and keeps its result for `rustAnythingWireOut`.
fn wire_io(
    len: u32,
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> Result<u32, JsError> {
    let input = WIRE_IN.with(|b| std::mem::take(&mut *b.borrow_mut()));
    let mut w = wire::Writer::default();
    let result = f(
        &mut wire::Reader::new(&input[..(len as usize).min(input.len())]),
        &mut w,
    );
    WIRE_IN.with(|b| *b.borrow_mut() = input);
    match result {
        // A result of another shape than the TS type: JS runs the call through JSON.
        Err(e) if e.starts_with(wire::MISMATCH) => return Ok(u32::MAX),
        other => other.map_err(|e| JsError::new(&e))?,
    }
    let n = w.0.len();
    WIRE_OUT.with(|b| *b.borrow_mut() = w.0);
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

static S_IS_PACK_SHIPPED_0: wire::Schema = wire::Schema::Dyn;

/// `isPackShipped` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__isPackShippedWire")]
pub fn is_pack_shipped_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_IS_PACK_SHIPPED_0)?;
        let out = &port::is_pack_shipped(r#type)?;
        w.bool(*out);
        Ok(())
    })
}

static S_FIELD_NAME_FOR_1: wire::Schema = wire::Schema::Dyn;

/// `fieldNameFor` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__fieldNameForWire")]
pub fn field_name_for_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let raw: String = r.string16()?;
        let pack_field_names: Value = wire::read_value(r, &S_FIELD_NAME_FOR_1)?;
        let out = &port::field_name_for(raw, pack_field_names)?;
        w.string16(out);
        Ok(())
    })
}

static S_SPEC_SHAPE_FROM_FIELDS_0: wire::Schema = wire::Schema::Dyn;
static S_SPEC_SHAPE_FROM_FIELDS_OUT: wire::Schema = wire::Schema::Dyn;

/// `specShapeFromFields` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__specShapeFromFieldsWire")]
pub fn spec_shape_from_fields_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let fields: Value = wire::read_value(r, &S_SPEC_SHAPE_FROM_FIELDS_0)?;
        let out = &port::spec_shape_from_fields(fields)?;
        wire::write_value(w, out, &S_SPEC_SHAPE_FROM_FIELDS_OUT)?;
        Ok(())
    })
}

static S_SPEC_FIELD_DRAFTS_0: wire::Schema = wire::Schema::Dyn;
static S_SPEC_FIELD_DRAFTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `specFieldDrafts` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__specFieldDraftsWire")]
pub fn spec_field_drafts_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: Value = wire::read_value(r, &S_SPEC_FIELD_DRAFTS_0)?;
        let out = &port::spec_field_drafts(shape)?;
        wire::write_value(w, out, &S_SPEC_FIELD_DRAFTS_OUT)?;
        Ok(())
    })
}

static S_ITEM_TYPE_DRAFT_PROBLEM_0: wire::Schema = wire::Schema::Dyn;
static S_ITEM_TYPE_DRAFT_PROBLEM_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `itemTypeDraftProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeDraftProblemWire")]
pub fn item_type_draft_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let draft: Value = wire::read_value(r, &S_ITEM_TYPE_DRAFT_PROBLEM_0)?;
        let pack_field_names: Option<Value> = wire::read_dyn_opt(r)?;
        let out = &port::item_type_draft_problem(draft, pack_field_names)?;
        wire::write_value(w, out, &S_ITEM_TYPE_DRAFT_PROBLEM_OUT)?;
        Ok(())
    })
}

static S_ITEM_TYPE_HOLDS_ITEMS_MESSAGE_0: wire::Schema = wire::Schema::Dyn;

/// `itemTypeHoldsItemsMessage` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeHoldsItemsMessageWire")]
pub fn item_type_holds_items_message_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_ITEM_TYPE_HOLDS_ITEMS_MESSAGE_0)?;
        let count: f64 = r.f64()?;
        let out = &port::item_type_holds_items_message(r#type, count)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_PACK_ITEM_TYPE_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `packItemTypeRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__packItemTypeRefusalWire")]
pub fn pack_item_type_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_PACK_ITEM_TYPE_REFUSAL_0)?;
        let out = &port::pack_item_type_refusal(r#type)?;
        w.string16(out);
        Ok(())
    })
}

static S_PACK_ITEM_TYPE_EDIT_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `packItemTypeEditRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__packItemTypeEditRefusalWire")]
pub fn pack_item_type_edit_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_PACK_ITEM_TYPE_EDIT_REFUSAL_0)?;
        let out = &port::pack_item_type_edit_refusal(r#type)?;
        w.string16(out);
        Ok(())
    })
}

static S_ITEM_TYPE_ACTION_OVERRIDES_REFUSAL_0: wire::Schema = wire::Schema::Dyn;

/// `itemTypeActionOverridesRefusal` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeActionOverridesRefusalWire")]
pub fn item_type_action_overrides_refusal_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_ITEM_TYPE_ACTION_OVERRIDES_REFUSAL_0)?;
        let out = &port::item_type_action_overrides_refusal(r#type)?;
        w.string16(out);
        Ok(())
    })
}

static S_ADDED_FIELD_DRAFTS_0: wire::Schema = wire::Schema::Dyn;
static S_ADDED_FIELD_DRAFTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `addedFieldDrafts` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__addedFieldDraftsWire")]
pub fn added_field_drafts_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: Value = wire::read_value(r, &S_ADDED_FIELD_DRAFTS_0)?;
        let out = &port::added_field_drafts(shape)?;
        wire::write_value(w, out, &S_ADDED_FIELD_DRAFTS_OUT)?;
        Ok(())
    })
}

static S_WITH_ADDED_FIELDS_0: wire::Schema = wire::Schema::Dyn;
static S_WITH_ADDED_FIELDS_1: wire::Schema = wire::Schema::Dyn;
static S_WITH_ADDED_FIELDS_OUT: wire::Schema = wire::Schema::Dyn;

/// `withAddedFields` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__withAddedFieldsWire")]
pub fn with_added_fields_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let shape: Value = wire::read_value(r, &S_WITH_ADDED_FIELDS_0)?;
        let added: Value = wire::read_value(r, &S_WITH_ADDED_FIELDS_1)?;
        let out = &port::with_added_fields(shape, added)?;
        wire::write_value(w, out, &S_WITH_ADDED_FIELDS_OUT)?;
        Ok(())
    })
}

static S_PACK_ITEM_TYPE_FIELDS_PROBLEM_0: wire::Schema = wire::Schema::Dyn;
static S_PACK_ITEM_TYPE_FIELDS_PROBLEM_1: wire::Schema = wire::Schema::Dyn;

/// `packItemTypeFieldsProblem` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__packItemTypeFieldsProblemWire")]
pub fn pack_item_type_fields_problem_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_PACK_ITEM_TYPE_FIELDS_PROBLEM_0)?;
        let fields: Value = wire::read_value(r, &S_PACK_ITEM_TYPE_FIELDS_PROBLEM_1)?;
        let out = &port::pack_item_type_fields_problem(r#type, fields)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_FIELD_HOLDS_VALUES_MESSAGE_0: wire::Schema = wire::Schema::Dyn;

/// `fieldHoldsValuesMessage` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__fieldHoldsValuesMessageWire")]
pub fn field_holds_values_message_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_FIELD_HOLDS_VALUES_MESSAGE_0)?;
        let field: String = r.string16()?;
        let count: f64 = r.f64()?;
        let out = &port::field_holds_values_message(r#type, field, count)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_ADDED_FIELD_COLLISIONS_0: wire::Schema = wire::Schema::Dyn;
static S_ADDED_FIELD_COLLISIONS_1: wire::Schema = wire::Schema::Dyn;

/// `addedFieldCollisions` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__addedFieldCollisionsWire")]
pub fn added_field_collisions_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let row: Value = wire::read_value(r, &S_ADDED_FIELD_COLLISIONS_0)?;
        let shipped: Value = wire::read_value(r, &S_ADDED_FIELD_COLLISIONS_1)?;
        let out = &port::added_field_collisions(row, shipped)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

static S_ADDED_FIELD_COLLISION_MESSAGE_0: wire::Schema = wire::Schema::Dyn;
static S_ADDED_FIELD_COLLISION_MESSAGE_2: wire::Schema = wire::Schema::Dyn;

/// `addedFieldCollisionMessage` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__addedFieldCollisionMessageWire")]
pub fn added_field_collision_message_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_ADDED_FIELD_COLLISION_MESSAGE_0)?;
        let field: String = r.string16()?;
        let r#where: Value = wire::read_value(r, &S_ADDED_FIELD_COLLISION_MESSAGE_2)?;
        let out = &port::added_field_collision_message(r#type, field, r#where)?;
        w.string16(out);
        Ok(())
    })
}

static S_ITEM_TYPE_OPTION_LABEL_0: wire::Schema = wire::Schema::Dyn;
static S_ITEM_TYPE_OPTION_LABEL_1: wire::Schema = wire::Schema::Dyn;
static S_ITEM_TYPE_OPTION_LABEL_OUT: wire::Schema = wire::Schema::Str16;

/// `itemTypeOptionLabel` over the binary wire.
#[wasm_bindgen(js_name = "core_itemtypeauthoring_rs__itemTypeOptionLabelWire")]
pub fn item_type_option_label_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let r#type: Value = wire::read_value(r, &S_ITEM_TYPE_OPTION_LABEL_0)?;
        let among: Value = wire::read_value(r, &S_ITEM_TYPE_OPTION_LABEL_1)?;
        let out = &port::item_type_option_label(r#type, among)?;
        wire::write_value(w, out, &S_ITEM_TYPE_OPTION_LABEL_OUT)?;
        Ok(())
    })
}
