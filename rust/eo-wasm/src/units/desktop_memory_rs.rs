//! `apps/desktop/src/main/memory/`: the bindings of rust/desktop-memory-rs, generated from its lib.rs by scripts/rust-wasm.mjs.


use wasm_bindgen::prelude::*;

pub use crate::js;
#[path = "../../../desktop-memory-rs/src/port.rs"]
pub mod port;
#[path = "desktop_memory_rs_wire.rs"]
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub use crate::utf16;

/// `planBatches`.
fn plan_batches_inner(
    entries: String,
    neighbours: String,
    limits: String,
    together: String,
) -> Result<String, String> {
    let entries = crate::js::from_json(&entries)?;
    let neighbours = crate::js::from_json(&neighbours)?;
    let limits = crate::js::from_json(&limits)?;
    let together = crate::js::from_json(&together)?;
    let out = port::plan_batches(entries, neighbours, limits, together)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__planBatches")]
pub fn plan_batches(
    entries: String,
    neighbours: String,
    limits: String,
    together: String,
) -> Result<String, JsError> {
    plan_batches_inner(entries, neighbours, limits, together).map_err(|e| JsError::new(&e))
}

/// `planNewEntryBatches`.
fn plan_new_entry_batches_inner(
    fresh: String,
    entries: String,
    neighbours: String,
    limits: String,
) -> Result<String, String> {
    let fresh = crate::js::from_json(&fresh)?;
    let entries = crate::js::from_json(&entries)?;
    let neighbours = crate::js::from_json(&neighbours)?;
    let limits = crate::js::from_json(&limits)?;
    let out = port::plan_new_entry_batches(fresh, entries, neighbours, limits)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__planNewEntryBatches")]
pub fn plan_new_entry_batches(
    fresh: String,
    entries: String,
    neighbours: String,
    limits: String,
) -> Result<String, JsError> {
    plan_new_entry_batches_inner(fresh, entries, neighbours, limits).map_err(|e| JsError::new(&e))
}

/// `firstLine`.
fn first_line_inner(body: String) -> Result<String, String> {
    let body = crate::js::from_json(&body)?;
    let out = port::first_line(body)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__firstLine")]
pub fn first_line(body: String) -> Result<String, JsError> {
    first_line_inner(body).map_err(|e| JsError::new(&e))
}

/// `mergeCandidatesInput`.
fn merge_candidates_input_inner(input: String) -> Result<String, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::merge_candidates_input(input)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__mergeCandidatesInput")]
pub fn merge_candidates_input(input: String) -> Result<String, JsError> {
    merge_candidates_input_inner(input).map_err(|e| JsError::new(&e))
}

/// `pickCandidateGroups`.
fn pick_candidate_groups_inner(
    groups: String,
    entries: String,
    limits: String,
) -> Result<String, String> {
    let groups = crate::js::from_json(&groups)?;
    let entries = crate::js::from_json(&entries)?;
    let limits = crate::js::from_json(&limits)?;
    let out = port::pick_candidate_groups(groups, entries, limits)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__pickCandidateGroups")]
pub fn pick_candidate_groups(
    groups: String,
    entries: String,
    limits: String,
) -> Result<String, JsError> {
    pick_candidate_groups_inner(groups, entries, limits).map_err(|e| JsError::new(&e))
}

/// `learningReviewFor`.
fn learning_review_for_inner(
    run: String,
    item: String,
    produce: String,
    scopes: String,
    reviewed: String,
) -> Result<String, String> {
    let run = crate::js::from_json(&run)?;
    let item = crate::js::from_json(&item)?;
    let produce = crate::js::from_json(&produce)?;
    let scopes = crate::js::from_json(&scopes)?;
    let reviewed = crate::js::from_json(&reviewed)?;
    let out = port::learning_review_for(run, item, produce, scopes, reviewed)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewFor")]
pub fn learning_review_for(
    run: String,
    item: String,
    produce: String,
    scopes: String,
    reviewed: String,
) -> Result<String, JsError> {
    learning_review_for_inner(run, item, produce, scopes, reviewed).map_err(|e| JsError::new(&e))
}

/// `learningReviewSkippedEvent`.
fn learning_review_skipped_event_inner(
    review: String,
    role: String,
    action: String,
) -> Result<String, String> {
    let review = crate::js::from_json(&review)?;
    let role = crate::js::from_json(&role)?;
    let action = crate::js::from_json(&action)?;
    let out = port::learning_review_skipped_event(review, role, action)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewSkippedEvent")]
pub fn learning_review_skipped_event(
    review: String,
    role: String,
    action: String,
) -> Result<String, JsError> {
    learning_review_skipped_event_inner(review, role, action).map_err(|e| JsError::new(&e))
}

/// `learningReviewPrompt`.
fn learning_review_prompt_inner(scopes: String, skills: String) -> Result<String, String> {
    let scopes = crate::js::from_json(&scopes)?;
    let skills = crate::js::from_json(&skills)?;
    let out = port::learning_review_prompt(scopes, skills)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewPrompt")]
pub fn learning_review_prompt(scopes: String, skills: String) -> Result<String, JsError> {
    learning_review_prompt_inner(scopes, skills).map_err(|e| JsError::new(&e))
}

/// `learningReviewSkillsPrompt`.
fn learning_review_skills_prompt_inner(skills: String) -> Result<String, String> {
    let skills = crate::js::from_json(&skills)?;
    let out = port::learning_review_skills_prompt(skills)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewSkillsPrompt")]
pub fn learning_review_skills_prompt(skills: String) -> Result<String, JsError> {
    learning_review_skills_prompt_inner(skills).map_err(|e| JsError::new(&e))
}

/// `learningReviewEvent`.
fn learning_review_event_inner(outcome: String, review: String) -> Result<String, String> {
    let outcome = crate::js::from_json(&outcome)?;
    let review = crate::js::from_json(&review)?;
    let out = port::learning_review_event(outcome, review)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewEvent")]
pub fn learning_review_event(outcome: String, review: String) -> Result<String, JsError> {
    learning_review_event_inner(outcome, review).map_err(|e| JsError::new(&e))
}

/// `noteScopes`.
fn note_scopes_inner(scopes: String) -> Result<String, String> {
    let scopes = crate::js::from_json(&scopes)?;
    let out = port::note_scopes(scopes)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__noteScopes")]
pub fn note_scopes(scopes: String) -> Result<String, JsError> {
    note_scopes_inner(scopes).map_err(|e| JsError::new(&e))
}

/// `closestEntriesAnswer`.
fn closest_entries_answer_inner(note_id: String, closest: String) -> Result<String, String> {
    let note_id = crate::js::from_json(&note_id)?;
    let closest = crate::js::from_json(&closest)?;
    let out = port::closest_entries_answer(note_id, closest)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__closestEntriesAnswer")]
pub fn closest_entries_answer(note_id: String, closest: String) -> Result<String, JsError> {
    closest_entries_answer_inner(note_id, closest).map_err(|e| JsError::new(&e))
}

/// `checkMemoryNoteArgs`.
fn check_memory_note_args_inner(args: String, scopes: String) -> Result<String, String> {
    let args = crate::js::from_json(&args)?;
    let scopes = crate::js::from_json(&scopes)?;
    let out = port::check_memory_note_args(args, scopes)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__checkMemoryNoteArgs")]
pub fn check_memory_note_args(args: String, scopes: String) -> Result<String, JsError> {
    check_memory_note_args_inner(args, scopes).map_err(|e| JsError::new(&e))
}

/// `heldToDelivered`.
fn held_to_delivered_inner(answer: String, delivered: String) -> Result<String, String> {
    let answer = crate::js::from_json(&answer)?;
    let delivered = crate::js::from_json(&delivered)?;
    let out = port::held_to_delivered(answer, delivered)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__heldToDelivered")]
pub fn held_to_delivered(answer: String, delivered: String) -> Result<String, JsError> {
    held_to_delivered_inner(answer, delivered).map_err(|e| JsError::new(&e))
}

/// `totalChars`.
fn total_chars_inner(entries: String) -> Result<String, String> {
    let entries = crate::js::from_json(&entries)?;
    let out = port::total_chars(entries)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__totalChars")]
pub fn total_chars(entries: String) -> Result<String, JsError> {
    total_chars_inner(entries).map_err(|e| JsError::new(&e))
}

/// `recentlyDeliveredFirst`.
fn recently_delivered_first_inner(
    entries: String,
    last_delivered: String,
) -> Result<String, String> {
    let entries = crate::js::from_json(&entries)?;
    let last_delivered = crate::js::from_json(&last_delivered)?;
    let out = port::recently_delivered_first(entries, last_delivered)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__recentlyDeliveredFirst")]
pub fn recently_delivered_first(
    entries: String,
    last_delivered: String,
) -> Result<String, JsError> {
    recently_delivered_first_inner(entries, last_delivered).map_err(|e| JsError::new(&e))
}

/// `fallbackWithin`.
fn fallback_within_inner(
    entries: String,
    last_delivered: String,
    limit: f64,
) -> Result<String, String> {
    let entries = crate::js::from_json(&entries)?;
    let last_delivered = crate::js::from_json(&last_delivered)?;
    let out = port::fallback_within(entries, last_delivered, limit)?;
    crate::js::to_json(&out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__fallbackWithin")]
pub fn fallback_within(
    entries: String,
    last_delivered: String,
    limit: f64,
) -> Result<String, JsError> {
    fallback_within_inner(entries, last_delivered, limit).map_err(|e| JsError::new(&e))
}

/// `selectionInput`.
fn selection_input_inner(
    task: String,
    candidates: String,
    scopes: String,
) -> Result<String, String> {
    let task = crate::js::from_json(&task)?;
    let candidates = crate::js::from_json(&candidates)?;
    let scopes = crate::js::from_json(&scopes)?;
    let out = port::selection_input(task, candidates, scopes)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__selectionInput")]
pub fn selection_input(
    task: String,
    candidates: String,
    scopes: String,
) -> Result<String, JsError> {
    selection_input_inner(task, candidates, scopes).map_err(|e| JsError::new(&e))
}

/// `describeAge`.
fn describe_age_inner(created_at: f64, now: f64) -> Result<String, String> {
    let out = port::describe_age(created_at, now)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__describeAge")]
pub fn describe_age(created_at: f64, now: f64) -> Result<String, JsError> {
    describe_age_inner(created_at, now).map_err(|e| JsError::new(&e))
}

/// `scopeKindTitle`.
fn scope_kind_title_inner(kind: String) -> Result<String, String> {
    let kind = crate::js::from_json(&kind)?;
    let out = port::scope_kind_title(kind)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__scopeKindTitle")]
pub fn scope_kind_title(kind: String) -> Result<String, JsError> {
    scope_kind_title_inner(kind).map_err(|e| JsError::new(&e))
}

/// `renderMemorySection`.
fn render_memory_section_inner(input: String) -> Result<Option<String>, String> {
    let input = crate::js::from_json(&input)?;
    let out = port::render_memory_section(input)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__renderMemorySection")]
pub fn render_memory_section(input: String) -> Result<Option<String>, JsError> {
    render_memory_section_inner(input).map_err(|e| JsError::new(&e))
}

/// `scopeLines`.
fn scope_lines_inner(scopes: String) -> Result<Vec<String>, String> {
    let scopes = crate::js::from_json(&scopes)?;
    let out = port::scope_lines(scopes)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__scopeLines")]
pub fn scope_lines(scopes: String) -> Result<Vec<String>, JsError> {
    scope_lines_inner(scopes).map_err(|e| JsError::new(&e))
}

/// `renderMemoryWritingSection`.
fn render_memory_writing_section_inner(scopes: String) -> Result<Option<String>, String> {
    let scopes = crate::js::from_json(&scopes)?;
    let out = port::render_memory_writing_section(scopes)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "desktop_memory_rs__renderMemoryWritingSection")]
pub fn render_memory_writing_section(scopes: String) -> Result<Option<String>, JsError> {
    render_memory_writing_section_inner(scopes).map_err(|e| JsError::new(&e))
}

// ---- the binary wire ------------------------------------------------------------------------

thread_local! {
    static WIRE_IN: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static WIRE_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This module's memory, where `index.cjs` reads and writes the wire buffers.
#[wasm_bindgen(js_name = "desktop_memory_rs__rustAnythingWireMemory")]
pub fn rust_anything_wire_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The address of an argument buffer of `len` bytes.
#[wasm_bindgen(js_name = "desktop_memory_rs__rustAnythingWireIn")]
pub fn rust_anything_wire_in(len: u32) -> u32 {
    WIRE_IN.with(|b| {
        let mut b = b.borrow_mut();
        b.resize(len as usize, 0);
        b.as_mut_ptr() as usize as u32
    })
}

/// The address of the last result.
#[wasm_bindgen(js_name = "desktop_memory_rs__rustAnythingWireOut")]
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

static S_PLAN_BATCHES_0: wire::Schema = wire::Schema::Dyn;
static S_PLAN_BATCHES_1: wire::Schema = wire::Schema::Dyn;
static S_PLAN_BATCHES_2: wire::Schema = wire::Schema::Dyn;
static S_PLAN_BATCHES_3: wire::Schema = wire::Schema::Dyn;
static S_PLAN_BATCHES_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::List(&wire::Schema::Obj(&[
        ("id", wire::Schema::Str16),
        ("body", wire::Schema::Str16),
        ("createdAt", wire::Schema::Num),
    ])));

/// `planBatches` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__planBatchesWire")]
pub fn plan_batches_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entries: Value = wire::read_value(r, &S_PLAN_BATCHES_0)?;
        let neighbours: Value = wire::read_value(r, &S_PLAN_BATCHES_1)?;
        let limits: Value = wire::read_value(r, &S_PLAN_BATCHES_2)?;
        let together: Value = wire::read_value(r, &S_PLAN_BATCHES_3)?;
        let out = &port::plan_batches(entries, neighbours, limits, together)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.tag(1);
            w.count(x0.len());
            for x1 in x0.iter() {
                wire::write_value(w, x1, S_PLAN_BATCHES_OUT.inner().inner())?;
            }
        }
        Ok(())
    })
}

static S_PLAN_NEW_ENTRY_BATCHES_0: wire::Schema = wire::Schema::Dyn;
static S_PLAN_NEW_ENTRY_BATCHES_1: wire::Schema = wire::Schema::Dyn;
static S_PLAN_NEW_ENTRY_BATCHES_2: wire::Schema = wire::Schema::Dyn;
static S_PLAN_NEW_ENTRY_BATCHES_3: wire::Schema = wire::Schema::Dyn;
static S_PLAN_NEW_ENTRY_BATCHES_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::List(&wire::Schema::Obj(&[
        ("id", wire::Schema::Str16),
        ("body", wire::Schema::Str16),
        ("createdAt", wire::Schema::Num),
    ])));

/// `planNewEntryBatches` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__planNewEntryBatchesWire")]
pub fn plan_new_entry_batches_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let fresh: Value = wire::read_value(r, &S_PLAN_NEW_ENTRY_BATCHES_0)?;
        let entries: Value = wire::read_value(r, &S_PLAN_NEW_ENTRY_BATCHES_1)?;
        let neighbours: Value = wire::read_value(r, &S_PLAN_NEW_ENTRY_BATCHES_2)?;
        let limits: Value = wire::read_value(r, &S_PLAN_NEW_ENTRY_BATCHES_3)?;
        let out = &port::plan_new_entry_batches(fresh, entries, neighbours, limits)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.tag(1);
            w.count(x0.len());
            for x1 in x0.iter() {
                wire::write_value(w, x1, S_PLAN_NEW_ENTRY_BATCHES_OUT.inner().inner())?;
            }
        }
        Ok(())
    })
}

static S_FIRST_LINE_0: wire::Schema = wire::Schema::Dyn;
static S_FIRST_LINE_OUT: wire::Schema = wire::Schema::Str16;

/// `firstLine` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__firstLineWire")]
pub fn first_line_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let body: Value = wire::read_value(r, &S_FIRST_LINE_0)?;
        let out = &port::first_line(body)?;
        wire::write_value(w, out, &S_FIRST_LINE_OUT)?;
        Ok(())
    })
}

static S_MERGE_CANDIDATES_INPUT_0: wire::Schema = wire::Schema::Dyn;
static S_MERGE_CANDIDATES_INPUT_OUT: wire::Schema = wire::Schema::Str16;

/// `mergeCandidatesInput` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__mergeCandidatesInputWire")]
pub fn merge_candidates_input_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_MERGE_CANDIDATES_INPUT_0)?;
        let out = &port::merge_candidates_input(input)?;
        wire::write_value(w, out, &S_MERGE_CANDIDATES_INPUT_OUT)?;
        Ok(())
    })
}

static S_PICK_CANDIDATE_GROUPS_0: wire::Schema = wire::Schema::Dyn;
static S_PICK_CANDIDATE_GROUPS_1: wire::Schema = wire::Schema::Dyn;
static S_PICK_CANDIDATE_GROUPS_2: wire::Schema = wire::Schema::Dyn;
static S_PICK_CANDIDATE_GROUPS_OUT: wire::Schema =
    wire::Schema::List(&wire::Schema::List(&wire::Schema::Obj(&[
        ("id", wire::Schema::Str16),
        ("body", wire::Schema::Str16),
        ("createdAt", wire::Schema::Num),
    ])));

/// `pickCandidateGroups` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__pickCandidateGroupsWire")]
pub fn pick_candidate_groups_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let groups: Value = wire::read_value(r, &S_PICK_CANDIDATE_GROUPS_0)?;
        let entries: Value = wire::read_value(r, &S_PICK_CANDIDATE_GROUPS_1)?;
        let limits: Value = wire::read_value(r, &S_PICK_CANDIDATE_GROUPS_2)?;
        let out = &port::pick_candidate_groups(groups, entries, limits)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.tag(1);
            w.count(x0.len());
            for x1 in x0.iter() {
                wire::write_value(w, x1, S_PICK_CANDIDATE_GROUPS_OUT.inner().inner())?;
            }
        }
        Ok(())
    })
}

static S_LEARNING_REVIEW_FOR_0: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_FOR_1: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_FOR_2: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_FOR_3: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_FOR_4: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_FOR_OUT: wire::Schema = wire::Schema::Dyn;

/// `learningReviewFor` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewForWire")]
pub fn learning_review_for_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let run: Value = wire::read_value(r, &S_LEARNING_REVIEW_FOR_0)?;
        let item: Value = wire::read_value(r, &S_LEARNING_REVIEW_FOR_1)?;
        let produce: Value = wire::read_value(r, &S_LEARNING_REVIEW_FOR_2)?;
        let scopes: Value = wire::read_value(r, &S_LEARNING_REVIEW_FOR_3)?;
        let reviewed: Value = wire::read_value(r, &S_LEARNING_REVIEW_FOR_4)?;
        let out = &port::learning_review_for(run, item, produce, scopes, reviewed)?;
        wire::write_value(w, out, &S_LEARNING_REVIEW_FOR_OUT)?;
        Ok(())
    })
}

static S_LEARNING_REVIEW_SKIPPED_EVENT_0: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_SKIPPED_EVENT_1: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_SKIPPED_EVENT_2: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_SKIPPED_EVENT_OUT: wire::Schema = wire::Schema::Dyn;

/// `learningReviewSkippedEvent` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewSkippedEventWire")]
pub fn learning_review_skipped_event_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let review: Value = wire::read_value(r, &S_LEARNING_REVIEW_SKIPPED_EVENT_0)?;
        let role: Value = wire::read_value(r, &S_LEARNING_REVIEW_SKIPPED_EVENT_1)?;
        let action: Value = wire::read_value(r, &S_LEARNING_REVIEW_SKIPPED_EVENT_2)?;
        let out = &port::learning_review_skipped_event(review, role, action)?;
        wire::write_value(w, out, &S_LEARNING_REVIEW_SKIPPED_EVENT_OUT)?;
        Ok(())
    })
}

static S_LEARNING_REVIEW_PROMPT_0: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_PROMPT_1: wire::Schema = wire::Schema::Dyn;

/// `learningReviewPrompt` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewPromptWire")]
pub fn learning_review_prompt_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let scopes: Value = wire::read_value(r, &S_LEARNING_REVIEW_PROMPT_0)?;
        let skills: Value = wire::read_value(r, &S_LEARNING_REVIEW_PROMPT_1)?;
        let out = &port::learning_review_prompt(scopes, skills)?;
        w.string16(out);
        Ok(())
    })
}

static S_LEARNING_REVIEW_SKILLS_PROMPT_0: wire::Schema = wire::Schema::Dyn;

/// `learningReviewSkillsPrompt` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewSkillsPromptWire")]
pub fn learning_review_skills_prompt_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let skills: Value = wire::read_value(r, &S_LEARNING_REVIEW_SKILLS_PROMPT_0)?;
        let out = &port::learning_review_skills_prompt(skills)?;
        w.string16(out);
        Ok(())
    })
}

static S_LEARNING_REVIEW_EVENT_0: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_EVENT_1: wire::Schema = wire::Schema::Dyn;
static S_LEARNING_REVIEW_EVENT_OUT: wire::Schema = wire::Schema::Dyn;

/// `learningReviewEvent` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__learningReviewEventWire")]
pub fn learning_review_event_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let outcome: Value = wire::read_value(r, &S_LEARNING_REVIEW_EVENT_0)?;
        let review: Value = wire::read_value(r, &S_LEARNING_REVIEW_EVENT_1)?;
        let out = &port::learning_review_event(outcome, review)?;
        wire::write_value(w, out, &S_LEARNING_REVIEW_EVENT_OUT)?;
        Ok(())
    })
}

static S_NOTE_SCOPES_0: wire::Schema = wire::Schema::Dyn;
static S_NOTE_SCOPES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("kind", wire::Schema::Dyn),
    ("id", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
]));

/// `noteScopes` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__noteScopesWire")]
pub fn note_scopes_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let scopes: Value = wire::read_value(r, &S_NOTE_SCOPES_0)?;
        let out = &port::note_scopes(scopes)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_NOTE_SCOPES_OUT.inner())?;
        }
        Ok(())
    })
}

static S_CLOSEST_ENTRIES_ANSWER_0: wire::Schema = wire::Schema::Dyn;
static S_CLOSEST_ENTRIES_ANSWER_1: wire::Schema = wire::Schema::Dyn;

/// `closestEntriesAnswer` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__closestEntriesAnswerWire")]
pub fn closest_entries_answer_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let note_id: Value = wire::read_value(r, &S_CLOSEST_ENTRIES_ANSWER_0)?;
        let closest: Value = wire::read_value(r, &S_CLOSEST_ENTRIES_ANSWER_1)?;
        let out = &port::closest_entries_answer(note_id, closest)?;
        w.string16(out);
        Ok(())
    })
}

static S_CHECK_MEMORY_NOTE_ARGS_0: wire::Schema = wire::Schema::Dyn;
static S_CHECK_MEMORY_NOTE_ARGS_1: wire::Schema = wire::Schema::Dyn;
static S_CHECK_MEMORY_NOTE_ARGS_OUT: wire::Schema = wire::Schema::Dyn;

/// `checkMemoryNoteArgs` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__checkMemoryNoteArgsWire")]
pub fn check_memory_note_args_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let args: Value = wire::read_value(r, &S_CHECK_MEMORY_NOTE_ARGS_0)?;
        let scopes: Value = wire::read_value(r, &S_CHECK_MEMORY_NOTE_ARGS_1)?;
        let out = &port::check_memory_note_args(args, scopes)?;
        wire::write_value(w, out, &S_CHECK_MEMORY_NOTE_ARGS_OUT)?;
        Ok(())
    })
}

static S_HELD_TO_DELIVERED_0: wire::Schema = wire::Schema::Dyn;
static S_HELD_TO_DELIVERED_1: wire::Schema = wire::Schema::Dyn;
static S_HELD_TO_DELIVERED_OUT: wire::Schema =
    wire::Schema::Obj(&[("answer", wire::Schema::Dyn), ("event", wire::Schema::Dyn)]);

/// `heldToDelivered` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__heldToDeliveredWire")]
pub fn held_to_delivered_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let answer: Value = wire::read_value(r, &S_HELD_TO_DELIVERED_0)?;
        let delivered: Value = wire::read_value(r, &S_HELD_TO_DELIVERED_1)?;
        let out = &port::held_to_delivered(answer, delivered)?;
        wire::write_value(w, out, &S_HELD_TO_DELIVERED_OUT)?;
        Ok(())
    })
}

static S_TOTAL_CHARS_0: wire::Schema = wire::Schema::Dyn;
static S_TOTAL_CHARS_OUT: wire::Schema = wire::Schema::Num;

/// `totalChars` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__totalCharsWire")]
pub fn total_chars_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entries: Value = wire::read_value(r, &S_TOTAL_CHARS_0)?;
        let out = &port::total_chars(entries)?;
        wire::write_value(w, out, &S_TOTAL_CHARS_OUT)?;
        Ok(())
    })
}

static S_RECENTLY_DELIVERED_FIRST_0: wire::Schema = wire::Schema::Dyn;
static S_RECENTLY_DELIVERED_FIRST_1: wire::Schema = wire::Schema::Dyn;
static S_RECENTLY_DELIVERED_FIRST_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `recentlyDeliveredFirst` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__recentlyDeliveredFirstWire")]
pub fn recently_delivered_first_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entries: Value = wire::read_value(r, &S_RECENTLY_DELIVERED_FIRST_0)?;
        let last_delivered: Value = wire::read_value(r, &S_RECENTLY_DELIVERED_FIRST_1)?;
        let out = &port::recently_delivered_first(entries, last_delivered)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_RECENTLY_DELIVERED_FIRST_OUT.inner())?;
        }
        Ok(())
    })
}

static S_FALLBACK_WITHIN_0: wire::Schema = wire::Schema::Dyn;
static S_FALLBACK_WITHIN_1: wire::Schema = wire::Schema::Dyn;
static S_FALLBACK_WITHIN_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `fallbackWithin` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__fallbackWithinWire")]
pub fn fallback_within_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let entries: Value = wire::read_value(r, &S_FALLBACK_WITHIN_0)?;
        let last_delivered: Value = wire::read_value(r, &S_FALLBACK_WITHIN_1)?;
        let limit: f64 = r.f64()?;
        let out = &port::fallback_within(entries, last_delivered, limit)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_FALLBACK_WITHIN_OUT.inner())?;
        }
        Ok(())
    })
}

static S_SELECTION_INPUT_0: wire::Schema = wire::Schema::Dyn;
static S_SELECTION_INPUT_1: wire::Schema = wire::Schema::Dyn;
static S_SELECTION_INPUT_2: wire::Schema = wire::Schema::Dyn;

/// `selectionInput` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__selectionInputWire")]
pub fn selection_input_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let task: Value = wire::read_value(r, &S_SELECTION_INPUT_0)?;
        let candidates: Value = wire::read_value(r, &S_SELECTION_INPUT_1)?;
        let scopes: Value = wire::read_value(r, &S_SELECTION_INPUT_2)?;
        let out = &port::selection_input(task, candidates, scopes)?;
        w.string16(out);
        Ok(())
    })
}

static S_SCOPE_KIND_TITLE_0: wire::Schema = wire::Schema::Dyn;

/// `scopeKindTitle` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__scopeKindTitleWire")]
pub fn scope_kind_title_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let kind: Value = wire::read_value(r, &S_SCOPE_KIND_TITLE_0)?;
        let out = &port::scope_kind_title(kind)?;
        w.string16(out);
        Ok(())
    })
}

static S_RENDER_MEMORY_SECTION_0: wire::Schema = wire::Schema::Dyn;

/// `renderMemorySection` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__renderMemorySectionWire")]
pub fn render_memory_section_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let input: Value = wire::read_value(r, &S_RENDER_MEMORY_SECTION_0)?;
        let out = &port::render_memory_section(input)?;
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

static S_SCOPE_LINES_0: wire::Schema = wire::Schema::Dyn;

/// `scopeLines` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__scopeLinesWire")]
pub fn scope_lines_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let scopes: Value = wire::read_value(r, &S_SCOPE_LINES_0)?;
        let out = &port::scope_lines(scopes)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

static S_RENDER_MEMORY_WRITING_SECTION_0: wire::Schema = wire::Schema::Dyn;

/// `renderMemoryWritingSection` over the binary wire.
#[wasm_bindgen(js_name = "desktop_memory_rs__renderMemoryWritingSectionWire")]
pub fn render_memory_writing_section_wire(len: u32) -> Result<u32, JsError> {
    wire_io(len, |r, w| {
        let scopes: Value = wire::read_value(r, &S_RENDER_MEMORY_WRITING_SECTION_0)?;
        let out = &port::render_memory_writing_section(scopes)?;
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
