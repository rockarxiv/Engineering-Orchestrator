//! `apps/desktop/src/main/packs/developer/forge/`: the bindings of rust/desktop-packs-developer-forge-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-packs-developer-forge-rs/src/port.rs"]
pub mod port;
#[path = "desktop_packs_developer_forge_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `buildPullRequestTitle`.
fn build_pull_request_title_inner(facts: String) -> Result<String, String> {
    let facts = crate::js::from_json(&facts)?;
    let out = port::build_pull_request_title(facts)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__buildPullRequestTitle")]
pub fn build_pull_request_title(facts: String) -> Result<String, JsError> {
    build_pull_request_title_inner(facts).map_err(|e| JsError::new(&e))
}

/// `buildPullRequestBody`.
fn build_pull_request_body_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::build_pull_request_body(input)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__buildPullRequestBody")]
pub fn build_pull_request_body(input: String) -> Result<String, JsError> {
    build_pull_request_body_inner(input).map_err(|e| JsError::new(&e))
}

/// `normaliseForgeState`.
fn normalise_forge_state_inner(raw: String) -> Result<String, String> {
    let out = port::normalise_forge_state(raw)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__normaliseForgeState")]
pub fn normalise_forge_state(raw: String) -> Result<String, JsError> {
    normalise_forge_state_inner(raw).map_err(|e| JsError::new(&e))
}

/// `parseRemoteUrl`.
fn parse_remote_url_inner(url: String) -> Result<String, String> {
    let out = port::parse_remote_url(url)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__parseRemoteUrl")]
pub fn parse_remote_url(url: String) -> Result<String, JsError> {
    parse_remote_url_inner(url).map_err(|e| JsError::new(&e))
}

/// `guessForge`.
fn guess_forge_inner(host: String) -> Result<String, String> {
    let out = port::guess_forge(host)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__guessForge")]
pub fn guess_forge(host: String) -> Result<String, JsError> {
    guess_forge_inner(host).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__rustAnythingWireOut")]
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

static S_BUILD_PULL_REQUEST_TITLE_0: wire::Schema = wire::Schema::Dyn;

/// `buildPullRequestTitle` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__buildPullRequestTitleWire")]
pub fn build_pull_request_title_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let facts: Value = wire::read_value(r, &S_BUILD_PULL_REQUEST_TITLE_0)?;
        let out = &port::build_pull_request_title(facts)?;
        w.string16(out);
        Ok(())
    })
}

static S_BUILD_PULL_REQUEST_BODY_0: wire::Schema = wire::Schema::Dyn;
static S_BUILD_PULL_REQUEST_BODY_OUT: wire::Schema = wire::Schema::Obj(&[
    ("text", wire::Schema::Str16),
    ("fallback", wire::Schema::Bool),
]);

/// `buildPullRequestBody` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__buildPullRequestBodyWire")]
pub fn build_pull_request_body_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_BUILD_PULL_REQUEST_BODY_0)?;
        let out = &port::build_pull_request_body(input)?;
        wire::write_value(w, out, &S_BUILD_PULL_REQUEST_BODY_OUT)?;
        Ok(())
    })
}

static S_NORMALISE_FORGE_STATE_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `normaliseForgeState` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__normaliseForgeStateWire")]
pub fn normalise_forge_state_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let raw: String = r.string16()?;
        let out = &port::normalise_forge_state(raw)?;
        wire::write_value(w, out, &S_NORMALISE_FORGE_STATE_OUT)?;
        Ok(())
    })
}

static S_PARSE_REMOTE_URL_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("host", wire::Schema::Str16),
    ("path", wire::Schema::Str16),
]));

/// `parseRemoteUrl` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__parseRemoteUrlWire")]
pub fn parse_remote_url_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let url: String = r.string16()?;
        let out = &port::parse_remote_url(url)?;
        wire::write_value(w, out, &S_PARSE_REMOTE_URL_OUT)?;
        Ok(())
    })
}

static S_GUESS_FORGE_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `guessForge` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_forge_rs__guessForgeWire")]
pub fn guess_forge_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let host: String = r.string16()?;
        let out = &port::guess_forge(host)?;
        wire::write_value(w, out, &S_GUESS_FORGE_OUT)?;
        Ok(())
    })
}
