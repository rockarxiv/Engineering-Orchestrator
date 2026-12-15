//! `apps/desktop/src/main/packs/developer/repositoryIntelligence/codewiki/`: the bindings of rust/desktop-packs-developer-repositoryintelligence-codewiki-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-packs-developer-repositoryintelligence-codewiki-rs/src/port.rs"]
pub mod port;
#[path = "desktop_packs_developer_repositoryintelligence_codewiki_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `matchesFilePattern`.
fn matches_file_pattern_inner(path: String, pattern: String) -> Result<bool, String> {
    let out = port::matches_file_pattern(path, pattern)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__matchesFilePattern")]
pub fn matches_file_pattern(path: String, pattern: String) -> Result<bool, JsError> {
    matches_file_pattern_inner(path, pattern).map_err(|e| JsError::new(&e))
}

/// `readIndexReport`.
fn read_index_report_inner(stdout: String) -> Result<String, String> {
    let out = port::read_index_report(stdout)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readIndexReport")]
pub fn read_index_report(stdout: String) -> Result<String, JsError> {
    read_index_report_inner(stdout).map_err(|e| JsError::new(&e))
}

/// `readSyncReport`.
fn read_sync_report_inner(stdout: String) -> Result<String, String> {
    let out = port::read_sync_report(stdout)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readSyncReport")]
pub fn read_sync_report(stdout: String) -> Result<String, JsError> {
    read_sync_report_inner(stdout).map_err(|e| JsError::new(&e))
}

/// `readVersion`.
fn read_version_inner(stdout: String) -> Result<String, String> {
    let out = port::read_version(stdout)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readVersion")]
pub fn read_version(stdout: String) -> Result<String, JsError> {
    read_version_inner(stdout).map_err(|e| JsError::new(&e))
}

/// `readCommitSha`.
fn read_commit_sha_inner(stdout: String) -> Result<String, String> {
    let out = port::read_commit_sha(stdout)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readCommitSha")]
pub fn read_commit_sha(stdout: String) -> Result<String, JsError> {
    read_commit_sha_inner(stdout).map_err(|e| JsError::new(&e))
}

/// `readSymbolListing`.
fn read_symbol_listing_inner(stdout: String) -> Result<String, String> {
    let out = port::read_symbol_listing(stdout)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readSymbolListing")]
pub fn read_symbol_listing(stdout: String) -> Result<String, JsError> {
    read_symbol_listing_inner(stdout).map_err(|e| JsError::new(&e))
}

/// `readFileListing`.
fn read_file_listing_inner(stdout: String) -> Result<String, String> {
    let out = port::read_file_listing(stdout)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readFileListing")]
pub fn read_file_listing(stdout: String) -> Result<String, JsError> {
    read_file_listing_inner(stdout).map_err(|e| JsError::new(&e))
}

/// `explainOutput`.
fn explain_output_inner(stdout: String, stderr: String) -> Result<String, String> {
    let out = port::explain_output(stdout, stderr)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__explainOutput")]
pub fn explain_output(stdout: String, stderr: String) -> Result<String, JsError> {
    explain_output_inner(stdout, stderr).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__rustAnythingWireOut")]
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

static S_READ_INDEX_REPORT_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("files", wire::Schema::Num),
    ("nodes", wire::Schema::Num),
    ("edges", wire::Schema::Num),
]));

/// `readIndexReport` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readIndexReportWire")]
pub fn read_index_report_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stdout: String = r.string16()?;
        let out = &port::read_index_report(stdout)?;
        wire::write_value(w, out, &S_READ_INDEX_REPORT_OUT)?;
        Ok(())
    })
}

static S_READ_SYNC_REPORT_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("added", wire::Schema::Num),
    ("modified", wire::Schema::Num),
    ("removed", wire::Schema::Num),
    ("changedFileCount", wire::Schema::Num),
]));

/// `readSyncReport` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readSyncReportWire")]
pub fn read_sync_report_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stdout: String = r.string16()?;
        let out = &port::read_sync_report(stdout)?;
        wire::write_value(w, out, &S_READ_SYNC_REPORT_OUT)?;
        Ok(())
    })
}

static S_READ_VERSION_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `readVersion` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readVersionWire")]
pub fn read_version_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stdout: String = r.string16()?;
        let out = &port::read_version(stdout)?;
        wire::write_value(w, out, &S_READ_VERSION_OUT)?;
        Ok(())
    })
}

static S_READ_COMMIT_SHA_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Str16);

/// `readCommitSha` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readCommitShaWire")]
pub fn read_commit_sha_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stdout: String = r.string16()?;
        let out = &port::read_commit_sha(stdout)?;
        wire::write_value(w, out, &S_READ_COMMIT_SHA_OUT)?;
        Ok(())
    })
}

static S_READ_SYMBOL_LISTING_OUT: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
        ("name", wire::Schema::Str16),
        ("path", wire::Schema::Str16),
    ])));

/// `readSymbolListing` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readSymbolListingWire")]
pub fn read_symbol_listing_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stdout: String = r.string16()?;
        let out = &port::read_symbol_listing(stdout)?;
        wire::write_value(w, out, &S_READ_SYMBOL_LISTING_OUT)?;
        Ok(())
    })
}

static S_READ_FILE_LISTING_OUT: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
        ("name", wire::Schema::Str16),
        ("path", wire::Schema::Str16),
    ])));

/// `readFileListing` over the binary wire.
#[wasm_bindgen(js_name = "desktop_packs_developer_repositoryintelligence_codewiki_rs__readFileListingWire")]
pub fn read_file_listing_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let stdout: String = r.string16()?;
        let out = &port::read_file_listing(stdout)?;
        wire::write_value(w, out, &S_READ_FILE_LISTING_OUT)?;
        Ok(())
    })
}
