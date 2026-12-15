//! S8's pure parts (rust/W7D.md) against what the TypeScript answered (`ported-builtins.json`,
//! recorded by apps/desktop/src/main/shell/ported.builtins.test.ts): the out-of-memory stop's
//! sentence (`outOfMemory.ts`), a builtin's preview (`previewBuiltinRunner`), and a module step's
//! environment on a step and on a trial's redirected step with the refusal it is not ready with
//! (`resolveModuleRun` over `environmentFor`, `moduleReadinessRefusal`).

use eo_shell::core::jobs::readiness::{
    EnvStatus, SecretFiles, StepScope, readiness_refusal, resolve_module_run_on_step,
};
use eo_shell::core::supervisor::builtin_steps::preview_builtin;
use eo_shell::core::supervisor::out_of_memory::{is_out_of_memory_stop, out_of_memory_stop};
use eo_shell::link::Keychain;
use eo_shell::ported::secrets::OsCrypt;
use serde_json::{Value, json};

use super::common;

#[test]
fn the_out_of_memory_stop_is_worded_as_the_typescript_words_it() {
    let recorded = common::fixture("ported-builtins.json");
    let cases = recorded["outOfMemory"].as_array().expect("outOfMemory");
    assert!(cases.len() > 50, "{} cases", cases.len());
    for case in cases {
        let said = out_of_memory_stop(
            &case["report"],
            case["who"].as_str().expect("who"),
            &case["limit"],
        );
        assert_eq!(json!(said), case["said"], "{case}");
    }
    for case in recorded["stops"].as_array().expect("stops") {
        assert_eq!(
            json!(is_out_of_memory_stop(case["error"].as_str())),
            case["stop"],
            "{case}"
        );
    }
}

#[test]
fn a_preview_of_a_builtin_reports_and_answers_as_the_typescript() {
    let recorded = common::fixture("ported-builtins.json");
    for case in recorded["previews"].as_array().expect("previews") {
        let results: Option<Vec<String>> = case["results"].as_array().map(|results| {
            results
                .iter()
                .map(|result| result.as_str().expect("a result").to_owned())
                .collect()
        });
        let (line, outcome) =
            preview_builtin(case["action"].as_str().expect("action"), results.as_deref());
        assert_eq!(json!([line]), case["reported"], "{case}");
        assert_eq!(outcome, case["outcome"], "{case}");
    }
}

fn status_json(name: &str, status: &EnvStatus) -> Value {
    match status {
        EnvStatus::Set => json!({ "name": name, "status": "set" }),
        EnvStatus::Unset => json!({ "name": name, "status": "unset" }),
        EnvStatus::Unreadable => json!({ "name": name, "status": "unreadable" }),
        EnvStatus::Withheld => json!({ "name": name, "status": "withheld" }),
        EnvStatus::Dangling(variable) => {
            json!({ "name": name, "status": "dangling", "variable": variable })
        }
    }
}

#[test]
fn a_module_step_reads_its_environment_as_the_typescript_does() {
    let recorded = common::fixture("ported-builtins.json");
    let root = std::env::temp_dir().join(format!("eo-ported-builtins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for file in recorded["files"].as_array().expect("files") {
        let path = root.join(file["path"].as_str().expect("path"));
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("made");
        std::fs::write(&path, file["text"].as_str().expect("text")).expect("written");
    }
    let files = SecretFiles {
        user_data: root.clone(),
        crypt: OsCrypt::from_keychain(&Keychain {
            scheme: "none",
            v10: None,
            v11: None,
            backend: String::new(),
            available: false,
        }),
    };
    let cases = recorded["environments"].as_array().expect("environments");
    assert!(cases.len() >= 20);
    for case in cases {
        let step = &case["step"];
        let scope = StepScope {
            step_id: step["stepId"].as_str().map(str::to_owned),
            trial_scope: step["trialScope"].as_str().map(str::to_owned),
        };
        let manifest = json!({ "needs": { "bin": [], "env": case["needs"] } });
        let resolved =
            resolve_module_run_on_step(&manifest, Some(&files), &root, &scope).expect("resolved");
        let theirs = &case["resolved"];
        assert_eq!(Value::Object(resolved.env.clone()), theirs["env"], "{case}");
        assert_eq!(json!(resolved.variables), theirs["variables"], "{case}");
        let statuses: Vec<Value> = resolved
            .readiness
            .env
            .iter()
            .map(|(name, status)| status_json(name, status))
            .collect();
        assert_eq!(json!(statuses), theirs["readiness"]["env"], "{case}");
        assert_eq!(
            json!(readiness_refusal("Deploy", &resolved.readiness)),
            case["refusal"],
            "{case}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
