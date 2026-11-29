//! JS bindings for `packages/core/src/viewFilters.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

/// `runStatusKeyOf`.
fn run_status_key_of_inner(latest_run_status: Option<String>) -> Result<String, String> {
    let out = port::run_status_key_of(latest_run_status)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runStatusKeyOf")]
pub fn run_status_key_of(latest_run_status: Option<String>) -> Result<String, JsError> {
    run_status_key_of_inner(latest_run_status).map_err(|e| JsError::new(&e))
}

/// `matchesItemFilter`.
fn matches_item_filter_inner(item: String, filter: String) -> Result<bool, String> {
    let item = crate::js::from_json(&item)?;
    let filter = crate::js::from_json(&filter)?;
    let out = port::matches_item_filter(item, filter)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "matchesItemFilter")]
pub fn matches_item_filter(item: String, filter: String) -> Result<bool, JsError> {
    matches_item_filter_inner(item, filter).map_err(|e| JsError::new(&e))
}

/// `isEmptyItemFilter`.
fn is_empty_item_filter_inner(filter: String) -> Result<bool, String> {
    let filter = crate::js::from_json(&filter)?;
    let out = port::is_empty_item_filter(filter)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "isEmptyItemFilter")]
pub fn is_empty_item_filter(filter: String) -> Result<bool, JsError> {
    is_empty_item_filter_inner(filter).map_err(|e| JsError::new(&e))
}

/// `compareKeys`.
fn compare_keys_inner(a: String, b: String) -> Result<f64, String> {
    let out = port::compare_keys(a, b)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "compareKeys")]
pub fn compare_keys(a: String, b: String) -> Result<f64, JsError> {
    compare_keys_inner(a, b).map_err(|e| JsError::new(&e))
}

/// `parseItemSort`.
fn parse_item_sort_inner(sort: Option<String>) -> Result<String, String> {
    let out = port::parse_item_sort(sort)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "parseItemSort")]
pub fn parse_item_sort(sort: Option<String>) -> Result<String, JsError> {
    parse_item_sort_inner(sort).map_err(|e| JsError::new(&e))
}

/// `matchesArchiveFilter`.
fn matches_archive_filter_inner(item: String, filter: String) -> Result<bool, String> {
    let item = crate::js::from_json(&item)?;
    let filter = crate::js::from_json(&filter)?;
    let out = port::matches_archive_filter(item, filter)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "matchesArchiveFilter")]
pub fn matches_archive_filter(item: String, filter: String) -> Result<bool, JsError> {
    matches_archive_filter_inner(item, filter).map_err(|e| JsError::new(&e))
}

/// `matchesBoardQuery`.
fn matches_board_query_inner(card: String, filter: String) -> Result<bool, String> {
    let card = crate::js::from_json(&card)?;
    let filter = crate::js::from_json(&filter)?;
    let out = port::matches_board_query(card, filter)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "matchesBoardQuery")]
pub fn matches_board_query(card: String, filter: String) -> Result<bool, JsError> {
    matches_board_query_inner(card, filter).map_err(|e| JsError::new(&e))
}

/// `showsAgentList`.
fn shows_agent_list_inner(filter: String) -> Result<bool, String> {
    let filter = crate::js::from_json(&filter)?;
    let out = port::shows_agent_list(filter)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "showsAgentList")]
pub fn shows_agent_list(filter: String) -> Result<bool, JsError> {
    shows_agent_list_inner(filter).map_err(|e| JsError::new(&e))
}

/// `matchesAgentFilter`.
fn matches_agent_filter_inner(agent: String, filter: String) -> Result<bool, String> {
    let agent = crate::js::from_json(&agent)?;
    let filter = crate::js::from_json(&filter)?;
    let out = port::matches_agent_filter(agent, filter)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "matchesAgentFilter")]
pub fn matches_agent_filter(agent: String, filter: String) -> Result<bool, JsError> {
    matches_agent_filter_inner(agent, filter).map_err(|e| JsError::new(&e))
}

/// `orderAgents`.
fn order_agents_inner(agents: String) -> Result<String, String> {
    let agents = crate::js::from_json(&agents)?;
    let out = port::order_agents(agents)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "orderAgents")]
pub fn order_agents(agents: String) -> Result<String, JsError> {
    order_agents_inner(agents).map_err(|e| JsError::new(&e))
}

/// `matchesInboxFilter`.
fn matches_inbox_filter_inner(item: String, filter: String) -> Result<bool, String> {
    let item = crate::js::from_json(&item)?;
    let filter = crate::js::from_json(&filter)?;
    let out = port::matches_inbox_filter(item, filter)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "matchesInboxFilter")]
pub fn matches_inbox_filter(item: String, filter: String) -> Result<bool, JsError> {
    matches_inbox_filter_inner(item, filter).map_err(|e| JsError::new(&e))
}

/// `orderInbox`.
fn order_inbox_inner(items: String) -> Result<String, String> {
    let items = crate::js::from_json(&items)?;
    let out = port::order_inbox(items)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "orderInbox")]
pub fn order_inbox(items: String) -> Result<String, JsError> {
    order_inbox_inner(items).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "rustAnythingWireOut")]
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

static S_MATCHES_ITEM_FILTER_0: wire::Schema = wire::Schema::Dyn;
static S_MATCHES_ITEM_FILTER_1: wire::Schema = wire::Schema::Dyn;

/// `matchesItemFilter` over the binary wire.
#[wasm_bindgen(js_name = "matchesItemFilterWire")]
pub fn matches_item_filter_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: serde_json::Value = wire::read_value(r, &S_MATCHES_ITEM_FILTER_0)?;
        let filter: serde_json::Value = wire::read_value(r, &S_MATCHES_ITEM_FILTER_1)?;
        let out = &port::matches_item_filter(item, filter)?;
        w.bool(*out);
        Ok(())
    })
}

static S_IS_EMPTY_ITEM_FILTER_0: wire::Schema = wire::Schema::Dyn;

/// `isEmptyItemFilter` over the binary wire.
#[wasm_bindgen(js_name = "isEmptyItemFilterWire")]
pub fn is_empty_item_filter_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let filter: serde_json::Value = wire::read_value(r, &S_IS_EMPTY_ITEM_FILTER_0)?;
        let out = &port::is_empty_item_filter(filter)?;
        w.bool(*out);
        Ok(())
    })
}

static S_PARSE_ITEM_SORT_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("key", wire::Schema::Str16),
    ("direction", wire::Schema::Str16),
]));

/// `parseItemSort` over the binary wire.
#[wasm_bindgen(js_name = "parseItemSortWire")]
pub fn parse_item_sort_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let sort: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::parse_item_sort(sort)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_PARSE_ITEM_SORT_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_MATCHES_ARCHIVE_FILTER_0: wire::Schema = wire::Schema::Dyn;
static S_MATCHES_ARCHIVE_FILTER_1: wire::Schema = wire::Schema::Dyn;

/// `matchesArchiveFilter` over the binary wire.
#[wasm_bindgen(js_name = "matchesArchiveFilterWire")]
pub fn matches_archive_filter_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: serde_json::Value = wire::read_value(r, &S_MATCHES_ARCHIVE_FILTER_0)?;
        let filter: serde_json::Value = wire::read_value(r, &S_MATCHES_ARCHIVE_FILTER_1)?;
        let out = &port::matches_archive_filter(item, filter)?;
        w.bool(*out);
        Ok(())
    })
}

static S_MATCHES_BOARD_QUERY_0: wire::Schema = wire::Schema::Dyn;
static S_MATCHES_BOARD_QUERY_1: wire::Schema = wire::Schema::Dyn;

/// `matchesBoardQuery` over the binary wire.
#[wasm_bindgen(js_name = "matchesBoardQueryWire")]
pub fn matches_board_query_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let card: serde_json::Value = wire::read_value(r, &S_MATCHES_BOARD_QUERY_0)?;
        let filter: serde_json::Value = wire::read_value(r, &S_MATCHES_BOARD_QUERY_1)?;
        let out = &port::matches_board_query(card, filter)?;
        w.bool(*out);
        Ok(())
    })
}

static S_SHOWS_AGENT_LIST_0: wire::Schema = wire::Schema::Dyn;

/// `showsAgentList` over the binary wire.
#[wasm_bindgen(js_name = "showsAgentListWire")]
pub fn shows_agent_list_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let filter: serde_json::Value = wire::read_value(r, &S_SHOWS_AGENT_LIST_0)?;
        let out = &port::shows_agent_list(filter)?;
        w.bool(*out);
        Ok(())
    })
}

static S_MATCHES_AGENT_FILTER_0: wire::Schema = wire::Schema::Dyn;
static S_MATCHES_AGENT_FILTER_1: wire::Schema = wire::Schema::Dyn;

/// `matchesAgentFilter` over the binary wire.
#[wasm_bindgen(js_name = "matchesAgentFilterWire")]
pub fn matches_agent_filter_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agent: serde_json::Value = wire::read_value(r, &S_MATCHES_AGENT_FILTER_0)?;
        let filter: serde_json::Value = wire::read_value(r, &S_MATCHES_AGENT_FILTER_1)?;
        let out = &port::matches_agent_filter(agent, filter)?;
        w.bool(*out);
        Ok(())
    })
}

static S_ORDER_AGENTS_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("role", wire::Schema::Str16),
    ("provider", wire::Schema::Str16),
    ("enabled", wire::Schema::Bool),
    ("archivedAt", wire::Schema::OptJs(&wire::Schema::Num)),
]));
static S_ORDER_AGENTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("name", wire::Schema::Str16),
    ("role", wire::Schema::Str16),
    ("provider", wire::Schema::Str16),
    ("enabled", wire::Schema::Bool),
    ("archivedAt", wire::Schema::OptJs(&wire::Schema::Num)),
]));

/// `orderAgents` over the binary wire.
#[wasm_bindgen(js_name = "orderAgentsWire")]
pub fn order_agents_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let agents: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_ORDER_AGENTS_0.inner()))?;
        let out = &port::order_agents(agents)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_ORDER_AGENTS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_MATCHES_INBOX_FILTER_0: wire::Schema = wire::Schema::Dyn;
static S_MATCHES_INBOX_FILTER_1: wire::Schema = wire::Schema::Dyn;

/// `matchesInboxFilter` over the binary wire.
#[wasm_bindgen(js_name = "matchesInboxFilterWire")]
pub fn matches_inbox_filter_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let item: serde_json::Value = wire::read_value(r, &S_MATCHES_INBOX_FILTER_0)?;
        let filter: serde_json::Value = wire::read_value(r, &S_MATCHES_INBOX_FILTER_1)?;
        let out = &port::matches_inbox_filter(item, filter)?;
        w.bool(*out);
        Ok(())
    })
}

static S_ORDER_INBOX_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("itemKey", wire::Schema::Str16),
    ("itemTitle", wire::Schema::Str16),
    ("body", wire::Schema::Str16),
    ("kind", wire::Schema::Str16),
    ("blocking", wire::Schema::Bool),
    ("createdAt", wire::Schema::Num),
    ("waitingOn", wire::Schema::Dyn),
]));
static S_ORDER_INBOX_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("itemKey", wire::Schema::Str16),
    ("itemTitle", wire::Schema::Str16),
    ("body", wire::Schema::Str16),
    ("kind", wire::Schema::Str16),
    ("blocking", wire::Schema::Bool),
    ("createdAt", wire::Schema::Num),
    ("waitingOn", wire::Schema::Dyn),
]));

/// `orderInbox` over the binary wire.
#[wasm_bindgen(js_name = "orderInboxWire")]
pub fn order_inbox_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let items: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_ORDER_INBOX_0.inner()))?;
        let out = &port::order_inbox(items)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_ORDER_INBOX_OUT.inner())?;
        }
        Ok(())
    })
}
