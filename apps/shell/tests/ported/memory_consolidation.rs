//! W7d S10c (rust/W7D.md): the memory consolidator's pure half against the TypeScript's
//! (`memory/consolidation.ts`, `memory/consolidationBatches.ts`), replaying
//! `tests/fixtures/ported-memory-consolidation.json` (recorded by
//! `apps/desktop/src/main/shell/ported.memoryConsolidation.test.ts`): the system prompts word for
//! word, each prompt input, rewrite check and batch plan call by call, and each answer schema as
//! JSON Schema and as what zod 4 kept of an answer, or every issue it found.

use eo_shell::core::memory::answers::AnswerSchema;
use eo_shell::core::memory::{consolidation_answers, consolidation_prompts as prompts};
use serde_json::{Value, json};

use super::common;

fn list(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn call(function: &str, args: &[Value]) -> Value {
    let arg = |index: usize| args.get(index).cloned().unwrap_or(Value::Null);
    let plan = |planned: Result<Vec<Vec<Value>>, String>| {
        json!(planned.unwrap_or_else(|error| panic!("{function}: {error}")))
    };
    match function {
        "consolidationInput" => json!(prompts::consolidation_input(&args[0])),
        "skillProposalsInput" => json!(prompts::skill_proposals_input(&args[0])),
        "crossBatchMergeInput" => json!(prompts::cross_batch_merge_input(&args[0])),
        "containerDoneInput" => json!(prompts::container_done_input(&args[0])),
        "mergeCandidatesInput" => {
            desktop_memory_rs::port::merge_candidates_input(arg(0)).expect("an input")
        }
        "firstLine" => desktop_memory_rs::port::first_line(arg(0)).expect("a line"),
        "replacesRelativeDate" => json!(prompts::replaces_relative_date(
            text(&args[0]),
            text(&args[1])
        )),
        "quotesRepositoryFile" => json!(prompts::quotes_repository_file(
            text(&args[0]),
            &list(&args[1])
        )),
        "namesNewerEntry" => json!(prompts::names_newer_entry(
            &args[0],
            text(&args[1]),
            &list(&args[2])
        )),
        "rewriteReasonProblem" => json!(prompts::rewrite_reason_problem(&args[0], &args[1])),
        "checkRewriteReasons" => prompts::check_rewrite_reasons(&args[0], &args[1]),
        "droppedRewritesNote" => json!(prompts::dropped_rewrites_note(&list(&args[0]))),
        "containerDoneOperations" => prompts::container_done_operations(&list(&args[0]), &args[1]),
        "planBatches" => plan(desktop_memory_rs::port::plan_batches(
            arg(0),
            arg(1),
            arg(2),
            arg(3),
        )),
        "planNewEntryBatches" => plan(desktop_memory_rs::port::plan_new_entry_batches(
            arg(0),
            arg(1),
            arg(2),
            arg(3),
        )),
        "pickCandidateGroups" => plan(desktop_memory_rs::port::pick_candidate_groups(
            arg(0),
            arg(1),
            arg(2),
        )),
        other => panic!("no function {other}"),
    }
}

fn parsed(schema: &AnswerSchema, answer: &Value) -> Value {
    match (schema.parse)(answer) {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(issues) => json!({
            "ok": false,
            "issues": issues.iter().map(|issue| json!({ "path": issue.path, "message": issue.message })).collect::<Vec<_>>(),
        }),
    }
}

fn held(name: &str, schema: &AnswerSchema, recorded: &Value) {
    assert_eq!(schema.json, recorded["json"], "{name}'s JSON Schema");
    for (index, case) in recorded["answers"]
        .as_array()
        .expect("answers")
        .iter()
        .enumerate()
    {
        assert_eq!(
            parsed(schema, &case["answer"]),
            case["parsed"],
            "{name}, answer {index}: {}",
            case["answer"]
        );
    }
}

#[test]
fn the_consolidators_prompts_are_the_typescripts_word_for_word() {
    let recorded = common::fixture("ported-memory-consolidation.json");
    let systems = &recorded["systems"];
    assert_eq!(prompts::consolidate_system(), text(&systems["consolidate"]));
    assert_eq!(
        prompts::propose_skills_system(),
        text(&systems["proposeSkills"])
    );
    assert_eq!(
        prompts::cross_batch_merge_system(),
        text(&systems["crossBatchMerge"])
    );
    assert_eq!(
        prompts::container_done_system(),
        text(&systems["containerDone"])
    );
    assert_eq!(
        prompts::merge_candidates_system(),
        text(&systems["mergeCandidates"])
    );
}

#[test]
fn the_consolidators_inputs_checks_and_batches_do_what_the_typescript_ones_do() {
    let recorded = common::fixture("ported-memory-consolidation.json");
    let calls = recorded["calls"].as_array().expect("calls");
    for (index, recorded_call) in calls.iter().enumerate() {
        let function = text(&recorded_call["fn"]);
        let args = list(&recorded_call["args"]);
        assert_eq!(
            call(function, &args),
            recorded_call["returned"],
            "call {index}: {function}({})",
            recorded_call["args"]
        );
    }
    assert!(calls.len() > 60, "the recording holds its calls");
}

#[test]
fn the_consolidators_answers_are_parsed_as_zod_parses_them() {
    let recorded = common::fixture("ported-memory-consolidation.json");
    let schemas = &recorded["schemas"];
    let sent = list(&schemas["sent"]);
    held(
        "consolidationAnswerSchema",
        &consolidation_answers::consolidation(&sent),
        &schemas["consolidation"],
    );
    held(
        "containerDoneAnswerSchema",
        &consolidation_answers::container_done(&sent),
        &schemas["containerDone"],
    );
    held(
        "mergeCandidatesSchema",
        &consolidation_answers::merge_candidates(&sent),
        &schemas["mergeCandidates"],
    );
    let facts = &schemas["facts"];
    let source_items = list(&facts["sourceItems"]["$map"])
        .iter()
        .map(|pair| {
            (
                text(&pair[0]).to_owned(),
                pair[1].as_str().map(str::to_owned),
            )
        })
        .collect();
    held(
        "skillProposalsAnswerSchema",
        &consolidation_answers::skill_proposals(&sent, &facts["scope"], source_items),
        &schemas["skillProposals"],
    );
}
