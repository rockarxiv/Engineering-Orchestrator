//! `packages/engine/src/watch.ts`: the bindings of rust/watch-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../watch-rs/src/port.rs"]
pub mod port;
#[path = "../../../watch-rs/src/wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// `watchRetryDelayMs`.
fn watch_retry_delay_ms_inner(consecutive_failures: f64) -> Result<String, String> {
    let out = port::watch_retry_delay_ms(consecutive_failures)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "watch_rs__watchRetryDelayMs")]
pub fn watch_retry_delay_ms(consecutive_failures: f64) -> Result<String, JsError> {
    watch_retry_delay_ms_inner(consecutive_failures).map_err(|e| JsError::new(&e))
}

/// `watchFailuresExhausted`.
fn watch_failures_exhausted_inner(consecutive_failures: f64) -> Result<bool, String> {
    let out = port::watch_failures_exhausted(consecutive_failures)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "watch_rs__watchFailuresExhausted")]
pub fn watch_failures_exhausted(consecutive_failures: f64) -> Result<bool, JsError> {
    watch_failures_exhausted_inner(consecutive_failures).map_err(|e| JsError::new(&e))
}

/// `watchIntervalMs`.
fn watch_interval_ms_inner(watch: String) -> Result<f64, String> {
    let watch = crate::js::from_json(&watch)?;
    let out = port::watch_interval_ms(watch)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "watch_rs__watchIntervalMs")]
pub fn watch_interval_ms(watch: String) -> Result<f64, JsError> {
    watch_interval_ms_inner(watch).map_err(|e| JsError::new(&e))
}

/// `watchGiveUpAt`.
fn watch_give_up_at_inner(watch: String, started_at: f64) -> Result<Option<f64>, String> {
    let watch = crate::js::from_json(&watch)?;
    let out = port::watch_give_up_at(watch, started_at)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "watch_rs__watchGiveUpAt")]
pub fn watch_give_up_at(watch: String, started_at: f64) -> Result<Option<f64>, JsError> {
    watch_give_up_at_inner(watch, started_at).map_err(|e| JsError::new(&e))
}

/// `watchHasGivenUp`.
fn watch_has_given_up_inner(watch: String, started_at: f64, now: f64) -> Result<bool, String> {
    let watch = crate::js::from_json(&watch)?;
    let out = port::watch_has_given_up(watch, started_at, now)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "watch_rs__watchHasGivenUp")]
pub fn watch_has_given_up(watch: String, started_at: f64, now: f64) -> Result<bool, JsError> {
    watch_has_given_up_inner(watch, started_at, now).map_err(|e| JsError::new(&e))
}

/// `unseenNews`.
fn unseen_news_inner(news: String, posted_ids: Vec<String>) -> Result<String, String> {
    let news = crate::js::from_json(&news)?;
    let out = port::unseen_news(news, posted_ids)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "watch_rs__unseenNews")]
pub fn unseen_news(news: String, posted_ids: Vec<String>) -> Result<String, JsError> {
    unseen_news_inner(news, posted_ids).map_err(|e| JsError::new(&e))
}

/// `renderWatchNews`.
fn render_watch_news_inner(
    subject: String,
    entries: String,
    result: Option<String>,
) -> Result<String, String> {
    let entries = crate::js::from_json(&entries)?;
    let out = port::render_watch_news(subject, entries, result)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "watch_rs__renderWatchNews")]
pub fn render_watch_news(
    subject: String,
    entries: String,
    result: Option<String>,
) -> Result<String, JsError> {
    render_watch_news_inner(subject, entries, result).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "watch_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "watch_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "watch_rs__rustAnythingWireOut")]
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

static S_WATCH_RETRY_DELAY_MS_OUT: wire::Schema = wire::Schema::Num;

/// `watchRetryDelayMs` over the binary wire.
#[wasm_bindgen(js_name = "watch_rs__watchRetryDelayMsWire")]
pub fn watch_retry_delay_ms_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let consecutive_failures: f64 = r.f64()?;
        let out = &port::watch_retry_delay_ms(consecutive_failures)?;
        wire::write_value(w, out, &S_WATCH_RETRY_DELAY_MS_OUT)?;
        Ok(())
    })
}

static S_WATCH_INTERVAL_MS_0: wire::Schema = wire::Schema::Dyn;

/// `watchIntervalMs` over the binary wire.
#[wasm_bindgen(js_name = "watch_rs__watchIntervalMsWire")]
pub fn watch_interval_ms_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let watch: Value = wire::read_value(r, &S_WATCH_INTERVAL_MS_0)?;
        let out = &port::watch_interval_ms(watch)?;
        w.f64(*out);
        Ok(())
    })
}

static S_WATCH_GIVE_UP_AT_0: wire::Schema = wire::Schema::Dyn;

/// `watchGiveUpAt` over the binary wire.
#[wasm_bindgen(js_name = "watch_rs__watchGiveUpAtWire")]
pub fn watch_give_up_at_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let watch: Value = wire::read_value(r, &S_WATCH_GIVE_UP_AT_0)?;
        let started_at: f64 = r.f64()?;
        let out = &port::watch_give_up_at(watch, started_at)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.f64(*x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_WATCH_HAS_GIVEN_UP_0: wire::Schema = wire::Schema::Dyn;

/// `watchHasGivenUp` over the binary wire.
#[wasm_bindgen(js_name = "watch_rs__watchHasGivenUpWire")]
pub fn watch_has_given_up_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let watch: Value = wire::read_value(r, &S_WATCH_HAS_GIVEN_UP_0)?;
        let started_at: f64 = r.f64()?;
        let now: f64 = r.f64()?;
        let out = &port::watch_has_given_up(watch, started_at, now)?;
        w.bool(*out);
        Ok(())
    })
}

static S_UNSEEN_NEWS_0: wire::Schema = wire::Schema::Dyn;
static S_UNSEEN_NEWS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `unseenNews` over the binary wire.
#[wasm_bindgen(js_name = "watch_rs__unseenNewsWire")]
pub fn unseen_news_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let news: Value = wire::read_value(r, &S_UNSEEN_NEWS_0)?;
        let posted_ids: Vec<String> = r.list(|r| r.string16())?;
        let out = &port::unseen_news(news, posted_ids)?;
        wire::write_value(w, out, &S_UNSEEN_NEWS_OUT)?;
        Ok(())
    })
}

static S_RENDER_WATCH_NEWS_1: wire::Schema = wire::Schema::Dyn;

/// `renderWatchNews` over the binary wire.
#[wasm_bindgen(js_name = "watch_rs__renderWatchNewsWire")]
pub fn render_watch_news_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let subject: String = r.string16()?;
        let entries: Value = wire::read_value(r, &S_RENDER_WATCH_NEWS_1)?;
        let result: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::render_watch_news(subject, entries, result)?;
        w.string16(out);
        Ok(())
    })
}
