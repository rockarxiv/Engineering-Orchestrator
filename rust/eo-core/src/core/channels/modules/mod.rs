//! W8 C5 (rust/W8.md): the module catalogue's channels, answered on the core's actor once it owns
//! `core` (`ipc/moduleCommands.ts`, `ipc/moduleTestCommands.ts`, `ipc/moduleReadinessCommands.ts`):
//!
//! - `modules:list` — every module as the catalogue shows it: how many steps run it, its
//!   portability and machine-specific warnings, and its stored test run with whether that run is
//!   still about what is saved (`listModuleViews`).
//! - `modules:save` — `saveModuleCommand`: the module and the cases it arrives with in one
//!   transaction ([`crate::core::repo::module_writes`]); its tests scheduled; `config:changed`.
//! - `modules:approve` — `approveModuleCommand`: the tests run at that moment in the runner's
//!   queue ([`runner`]), every refusal in the TypeScript's words, then in one transaction the
//!   approval and the pipelines that follow it ([`follow`]); `config:changed`.
//! - `moduleVersions:restore` — `restoreModuleVersionCommand`: the version filed again, the
//!   pipelines following an approved one, the tests forced to run again; `config:changed`.
//! - `moduleTests:save`, `moduleTests:delete` — one case written or removed, the tests scheduled;
//!   `config:changed`. `moduleTests:run` — the tests run in the queue, and their answer.
//! - `modules:readiness` — `moduleReadinessCommand`: whether this machine could run the module
//!   now, in the shared scope or one published step's, for what is saved or what a chat's
//!   change proposes, over the core's secret files and search directories ([`readiness`]).
//!
//! The tests run on the core's module host (`jobs::run_module_tests`), the one module steps run
//! on, in a host of their own per case with no run scope. `isTheRecord` is false: the core is a
//! desktop's.
//!
//! Parity: `apps/desktop/src/main/shell/ported.modules.test.ts` records
//! `apps/shell/tests/fixtures/ported-modules.json` through the real handlers and the real module
//! host, and `apps/shell/tests/ported/modules.rs` replays it.

pub mod coverage;
pub mod follow;
pub mod portability;
pub mod readiness;
pub mod runner;

use std::cell::RefCell;
use std::rc::Rc;

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::checks::{Checked, done};
use crate::core::jobs::module_host::ModuleHost;
use crate::core::repo::module_writes::{
    add_module_tests, approve_module, delete_module_test, list_modules, module_row,
    module_test_results, module_tests, restore_module_version, save_module, save_module_test,
};
use crate::core::roles::module_reads::module_test_fingerprint;
use crate::core::roles::{number, template};
use crate::core::store::{Outcome, Store, Thrown, refuse};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::{expected, js_trim, object, ok, refused};
use runner::ModuleTests;

/// The channels answered here.
pub const CHANNELS: [&str; 8] = [
    "modules:list",
    "modules:save",
    "modules:approve",
    "modules:readiness",
    "moduleVersions:restore",
    "moduleTests:run",
    "moduleTests:save",
    "moduleTests:delete",
];

/// `MODULE_COVERAGE_BAR`.
pub const MODULE_COVERAGE_BAR: f64 = 80.0;

/// What the channels here reach: the store, the test runner, and the module host whose secret
/// files a readiness check reads.
pub struct Modules {
    pub store: Rc<Store>,
    pub tests: Rc<ModuleTests>,
    pub host: Option<ModuleHost>,
}

// ── Payloads ─────────────────────────────────────────────────────────

const TEST_DESCRIPTION_MESSAGE: &str =
    "A test case needs a description — it is what the module page lists it by.";
const TEST_SOURCE_MESSAGE: &str = "A test case needs source: an ES module whose default export is an async function taking the harness.";
const TOO_SHORT: &str = "Too small: expected string to have >=1 characters";

fn string(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.string().min(1, message)`, with `.trim()` first where `trim`.
fn filled(
    fields: &Map<String, Value>,
    key: &str,
    trim: bool,
    message: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    let text = string(fields, key, issues)?;
    let text = if trim {
        js_trim(&text).to_owned()
    } else {
        text
    };
    if text.is_empty() {
        issues.push(message.to_owned());
        return None;
    }
    Some(text)
}

/// `z.string().optional()`.
fn optional_string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get(key) {
        None => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `ModuleTestCaseInputSchema`: `{ description, source }`, the description trimmed.
fn test_case(value: &Value, issues: &mut Vec<String>) -> Option<Value> {
    let Value::Object(fields) = value else {
        issues.push(expected("object", Some(value)));
        return None;
    };
    let description = filled(
        fields,
        "description",
        true,
        TEST_DESCRIPTION_MESSAGE,
        issues,
    );
    let source = filled(fields, "source", false, TEST_SOURCE_MESSAGE, issues);
    Some(json!({ "description": description?, "source": source? }))
}

/// `modules:save`: `ModuleSaveInputSchema`, as `saveModule` is handed it, and the cases.
fn save_input(payload: Option<&Value>) -> Checked<(Value, Option<Vec<Value>>)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = optional_string(fields, "id", &mut issues);
    let slug = string(fields, "slug", &mut issues).and_then(|slug| {
        let mut fine = true;
        if slug.is_empty() {
            issues.push(TOO_SHORT.to_owned());
            fine = false;
        }
        if !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
            || slug.is_empty()
        {
            issues.push("Use lowercase letters, digits, hyphens and underscores.".to_owned());
            fine = false;
        }
        fine.then_some(slug)
    });
    let name = filled(fields, "name", false, TOO_SHORT, &mut issues);
    let description = filled(
        fields,
        "description",
        false,
        "A module needs a description — it is how anyone finds it again.",
        &mut issues,
    );
    let code = filled(fields, "code", false, TOO_SHORT, &mut issues);
    let manifest = match crate::core::roles::module_manifest::parse_given(fields.get("manifest")) {
        Ok(manifest) => Some(manifest),
        Err(found) => {
            issues.extend(found.into_iter().map(|issue| issue.message));
            None
        }
    };
    let original_script = match fields.get("originalScript") {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::String(text)) => Some(Value::String(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let source = match fields.get("source") {
        None => Some(None),
        Some(Value::String(source))
            if ["user", "architect", "import"].contains(&source.as_str()) =>
        {
            Some(Some(source.clone()))
        }
        Some(_) => {
            issues.push(
                "Invalid option: expected one of \"user\"|\"architect\"|\"import\"".to_owned(),
            );
            None
        }
    };
    let tests = match fields.get("tests") {
        None => Some(None),
        Some(Value::Array(cases)) => {
            let checked: Vec<Option<Value>> = cases
                .iter()
                .map(|case| test_case(case, &mut issues))
                .collect();
            checked
                .into_iter()
                .collect::<Option<Vec<Value>>>()
                .map(Some)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let input = (|| {
        let mut input = Map::new();
        if let Some(id) = id? {
            input.insert("id".into(), Value::String(id));
        }
        input.insert("slug".into(), Value::String(slug?));
        input.insert("name".into(), Value::String(name?));
        input.insert("description".into(), Value::String(description?));
        input.insert("code".into(), Value::String(code?));
        input.insert("manifest".into(), manifest?);
        input.insert("originalScript".into(), original_script?);
        if let Some(source) = source? {
            input.insert("source".into(), Value::String(source));
        }
        Some((Value::Object(input), tests?))
    })();
    done(input, issues)
}

/// `modules:approve`: `{ id, acknowledgeLowCoverage: z.boolean().default(false) }`.
fn approve_input(payload: Option<&Value>) -> Checked<(String, bool)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string(fields, "id", &mut issues);
    let acknowledged = match fields.get("acknowledgeLowCoverage") {
        None => Some(false),
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    };
    done(id.zip(acknowledged), issues)
}

/// `{ <key>: z.string() }`.
fn one_string(payload: Option<&Value>, key: &str) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let value = string(fields, key, &mut issues);
    done(value, issues)
}

/// `modules:list`: `{ includeArchived: z.boolean().optional() }`.
fn list_input(payload: Option<&Value>) -> Checked<bool> {
    let fields = object(payload)?;
    match fields.get("includeArchived") {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        other => Err(vec![expected("boolean", other)]),
    }
}

/// `moduleTests:save`: `ModuleTestSaveInputSchema`.
fn test_save_input(payload: Option<&Value>) -> Checked<Value> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = optional_string(fields, "id", &mut issues);
    let module_id = string(fields, "moduleId", &mut issues);
    let description = filled(
        fields,
        "description",
        true,
        TEST_DESCRIPTION_MESSAGE,
        &mut issues,
    );
    let source = filled(fields, "source", false, TEST_SOURCE_MESSAGE, &mut issues);
    let input = (|| {
        let mut input = Map::new();
        if let Some(id) = id? {
            input.insert("id".into(), Value::String(id));
        }
        input.insert("moduleId".into(), Value::String(module_id?));
        input.insert("description".into(), Value::String(description?));
        input.insert("source".into(), Value::String(source?));
        Some(Value::Object(input))
    })();
    done(input, issues)
}

// ── Views ────────────────────────────────────────────────────────────

/// `usageByModuleId(db)`: how many steps, retired ones included, run each module.
fn usage_by_module_id(connection: &Connection) -> rusqlite::Result<Map<String, Value>> {
    let mut usage = Map::new();
    for step in crate::core::repo::pipelines::list_pipeline_steps(connection)? {
        if step["type"] != "module" {
            continue;
        }
        let Some(module_id) = step["entryAction"].as_str() else {
            continue;
        };
        let count = usage.get(module_id).and_then(Value::as_u64).unwrap_or(0) + 1;
        usage.insert(module_id.to_owned(), json!(count));
    }
    Ok(usage)
}

/// `toView(module, usedByStepCount, testState(db, module, stored))`, held to `ModuleViewSchema`.
fn to_view(
    connection: &Connection,
    module: &Value,
    usage: &Map<String, Value>,
    stored: Option<&Value>,
) -> rusqlite::Result<Value> {
    let module_id = module["id"].as_str().unwrap_or_default();
    let cases = module_tests(connection, module_id)?;
    let (test_run, stale) = match stored {
        None => (Value::Null, false),
        Some(stored) => (
            stored["run"].clone(),
            stored["fingerprint"].as_str() != Some(&module_test_fingerprint(module, &cases)),
        ),
    };
    let code = module["code"].as_str().unwrap_or_default();
    let manifest = crate::core::roles::module_manifest::parse(&module["manifest"])
        .unwrap_or_else(|_| module["manifest"].clone());
    let machine_specific = machine_specific(module, &cases);
    let mut view = Map::new();
    for key in ["id", "slug", "name", "description", "code"] {
        view.insert(key.into(), module[key].clone());
    }
    view.insert("manifest".into(), manifest);
    for key in [
        "originalScript",
        "source",
        "approvedAt",
        "createdAt",
        "updatedAt",
        "archivedAt",
    ] {
        view.insert(key.into(), module[key].clone());
    }
    view.insert(
        "usedByStepCount".into(),
        usage.get(module_id).cloned().unwrap_or(json!(0)),
    );
    view.insert(
        "portability".into(),
        Value::Array(portability::portability_warnings(code)),
    );
    view.insert("machineSpecific".into(), machine_specific);
    view.insert("testRun".into(), test_run);
    view.insert("testsStale".into(), Value::Bool(stale));
    view.insert("testCount".into(), json!(cases.len()));
    Ok(Value::Object(view))
}

/// `moduleMachineSpecificWarnings({ code, manifest, tests })`.
fn machine_specific(module: &Value, tests: &[Value]) -> Value {
    desktop_mcphost_rs::port::machine_specific::module_machine_specific_warnings(json!({
        "code": module["code"],
        "manifest": module["manifest"],
        "tests": tests,
    }))
    .unwrap_or_else(|_| Value::Array(Vec::new()))
}

/// The module as the catalogue shows it now, by id.
fn view_of(connection: &Connection, module_id: &str) -> rusqlite::Result<Value> {
    let Some(module) = module_row(connection, module_id)? else {
        return Ok(Value::Null);
    };
    let usage = usage_by_module_id(connection)?;
    let stored = crate::core::store::sql::first(
        connection,
        "SELECT fingerprint, result FROM module_test_results WHERE module_test_results.module_id = ?1",
        &[crate::core::store::sql::bound(module_id)],
    )?
    .map(|row| -> rusqlite::Result<Value> {
        Ok(json!({
            "fingerprint": crate::core::store::sql::js(&row[0]),
            "run": crate::core::store::sql::json_column(&row[1], "module_test_results.result")?,
        }))
    })
    .transpose()?;
    to_view(connection, &module, &usage, stored.as_ref())
}

/// `listModuleViews(db, { includeArchived })`.
pub fn list_views(store: &Store, include_archived: bool) -> Outcome<Value> {
    store.read(|connection| {
        let usage = usage_by_module_id(connection)?;
        let results = module_test_results(connection)?;
        let mut views = Vec::new();
        for module in list_modules(connection, include_archived)? {
            let stored = module["id"].as_str().and_then(|id| results.get(id));
            views.push(to_view(connection, &module, &usage, stored)?);
        }
        Ok(json!({ "modules": views }))
    })
}

// ── Commands ─────────────────────────────────────────────────────────

/// `saveModuleCommand(db, input)`.
pub fn save_command(store: &Store, input: &Value, tests: Option<&[Value]>) -> Outcome<Value> {
    let id = input.get("id").and_then(Value::as_str);
    let was_approved = match id {
        None => false,
        Some(id) => store
            .read(|connection| module_row(connection, id))?
            .is_some_and(|module| !module["approvedAt"].is_null()),
    };
    let now = store.now();
    let refused_case: RefCell<Option<String>> = RefCell::new(None);
    let written = store.write(|connection| {
        let saved = save_module(store, connection, input, now)?;
        let Some(tests) = tests else {
            return Ok(saved);
        };
        if saved["ok"] != true {
            return Ok(saved);
        }
        let module_id = saved["module"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        for added in add_module_tests(store, connection, &module_id, tests, true, store.now())? {
            if added["ok"] != true {
                *refused_case.borrow_mut() = Some(template(added.get("reason")));
                return Err(refuse("TestCaseRefused"));
            }
        }
        Ok(saved)
    });
    let saved = match (written, refused_case.into_inner()) {
        (_, Some(reason)) => json!({
            "ok": false,
            "reason": format!("A test case could not be saved with the module, so neither was: {reason}"),
        }),
        (Ok(saved), None) => saved,
        (Err(thrown), None) => return Err(thrown),
    };
    if saved["ok"] != true {
        return Ok(json!({
            "saved": false,
            "module": null,
            "problem": saved["reason"],
            "approvalWithdrawn": false,
        }));
    }
    let module_id = saved["module"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    store.read(|connection| {
        let view = view_of(connection, &module_id)?;
        let approval_withdrawn = was_approved && view["approvedAt"].is_null();
        Ok(json!({
            "saved": true,
            "module": view,
            "problem": null,
            "approvalWithdrawn": approval_withdrawn,
        }))
    })
}

/// `refused(problem, lineCoverage)`: an approval refused.
fn not_approved(problem: String, line_coverage: Value) -> Value {
    json!({
        "approved": false,
        "problem": problem,
        "lineCoverage": line_coverage,
        "coverageAcknowledgementNeeded": false,
        "machineSpecific": [],
    })
}

fn no_tests(name: &str) -> Value {
    not_approved(
        format!(
            "\"{name}\" has no tests, so it cannot be approved. Add at least one test case — every case has to pass before it can be approved."
        ),
        Value::Null,
    )
}

fn changed_while_testing(name: &str) -> Value {
    not_approved(
        format!(
            "\"{name}\" changed while its tests were running, so that run is not about what is saved now. Approve it again to test what is saved."
        ),
        Value::Null,
    )
}

/// `entryCheckManifestProblems(manifest)`: what an entry check may not declare.
fn entry_check_manifest_problems(manifest: &Value) -> Vec<String> {
    if manifest["entryCheck"] != true {
        return Vec::new();
    }
    let needs = &manifest["needs"];
    [
        (crate::ported::js::truthy(&needs["create"]), "needs.create"),
        (
            crate::ported::js::truthy(&needs["comment"]),
            "needs.comment",
        ),
        (crate::ported::js::truthy(&needs["attach"]), "needs.attach"),
        (manifest["sideEffects"] == true, "sideEffects"),
    ]
    .into_iter()
    .filter(|(declared, _)| *declared)
    .map(|(_, name)| format!("An entry check only reads, so it may not declare {name}."))
    .collect()
}

/// The module and its cases' fingerprint, as they stand.
fn fingerprint_now(store: &Store, module_id: &str) -> Outcome<Option<(Value, String)>> {
    store.read(|connection| {
        let Some(module) = module_row(connection, module_id)? else {
            return Ok(None);
        };
        let fingerprint = module_test_fingerprint(&module, &module_tests(connection, module_id)?);
        Ok(Some((module, fingerprint)))
    })
}

/// `judgeModuleForApproval(db, runner, id, acknowledgeLowCoverage)`: the module, the fingerprint
/// its passing run was taken against and its line coverage, or the refusal.
async fn judge(
    store: &Store,
    tests: &ModuleTests,
    id: &str,
    acknowledged: bool,
) -> Outcome<Result<(Value, String, Value), Value>> {
    judge_with(store, &|module_id| tests.run(module_id), id, acknowledged).await
}

/// `stillAsJudged(db, judged)`: whether the module is still exactly what its tests ran against —
/// there, not deleted, its code and cases the fingerprint the run was taken against.
pub(crate) fn still_as_judged(store: &Store, module_id: &str, fingerprint: &str) -> Outcome<bool> {
    Ok(
        fingerprint_now(store, module_id)?.is_some_and(|(now, now_fingerprint)| {
            now["archivedAt"].is_null() && now_fingerprint == fingerprint
        }),
    )
}

/// [`judge`] over any runner's `run(moduleId)`: the assistant's Approve and publish and Publish on
/// a trial's card (rust/W8.md LC-1) judge through the core's one runner, asked of its channels.
pub(crate) async fn judge_with(
    store: &Store,
    run: &dyn Fn(&str) -> LocalFuture<Value>,
    id: &str,
    acknowledged: bool,
) -> Outcome<Result<(Value, String, Value), Value>> {
    let Some(module) = store.read(|connection| module_row(connection, id))? else {
        return Ok(Err(not_approved(
            "That module no longer exists.".into(),
            Value::Null,
        )));
    };
    if !module["archivedAt"].is_null() {
        return Ok(Err(not_approved(
            "That module has been deleted.".into(),
            Value::Null,
        )));
    }
    let name = template(module.get("name"));
    let reaching = entry_check_manifest_problems(&module["manifest"]);
    if !reaching.is_empty() {
        let them = if reaching.len() == 1 { "it" } else { "them" };
        return Ok(Err(not_approved(
            format!(
                "\"{name}\" was not approved: {} Remove {them} from its manifest, or stop declaring it an entry check.",
                reaching.join(" ")
            ),
            Value::Null,
        )));
    }
    if store
        .read(|connection| module_tests(connection, id))?
        .is_empty()
    {
        return Ok(Err(no_tests(&name)));
    }

    let answer = run(id).await;
    if answer["run"].is_null() {
        return Ok(Err(not_approved(
            format!(
                "\"{name}\" was not approved: its tests did not run. {}",
                template(answer.get("problem"))
            ),
            Value::Null,
        )));
    }
    let Some((now, fingerprint)) = fingerprint_now(store, id)? else {
        return Ok(Err(not_approved(
            "That module no longer exists.".into(),
            Value::Null,
        )));
    };
    if !now["archivedAt"].is_null() {
        return Ok(Err(not_approved(
            "That module has been deleted.".into(),
            Value::Null,
        )));
    }
    let name = template(now.get("name"));
    if answer["fingerprint"].as_str() != Some(&fingerprint) {
        return Ok(Err(changed_while_testing(&name)));
    }
    let run = &answer["run"];
    let cases = run["cases"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if cases.is_empty() {
        return Ok(Err(no_tests(&name)));
    }
    let line_coverage = run["coverage"]["lines"]["percent"].clone();
    let failing: Vec<&Value> = cases.iter().filter(|each| each["passed"] != true).collect();
    if !failing.is_empty() {
        let named: Vec<String> = failing
            .iter()
            .map(|each| {
                let failure = if each["failure"].is_null() {
                    String::new()
                } else {
                    format!(": {}", template(each.get("failure")))
                };
                format!("- {}{failure}", template(each.get("description")))
            })
            .collect();
        let plural = if cases.len() == 1 { "" } else { "s" };
        return Ok(Err(not_approved(
            format!(
                "\"{name}\" was not approved: {} of {} test case{plural} failed.\n{}",
                failing.len(),
                cases.len(),
                named.join("\n")
            ),
            line_coverage,
        )));
    }
    let percent = line_coverage.as_f64().unwrap_or(f64::NAN);
    if percent < MODULE_COVERAGE_BAR && !acknowledged {
        return Ok(Err(json!({
            "approved": false,
            "problem": format!(
                "Every test case passed, but line coverage of \"{name}\" is {}% — under the {}% bar. Approving it anyway needs that figure confirmed.",
                number(percent),
                number(MODULE_COVERAGE_BAR)
            ),
            "lineCoverage": line_coverage,
            "coverageAcknowledgementNeeded": true,
            "machineSpecific": [],
        })));
    }
    Ok(Ok((now, fingerprint, line_coverage)))
}

/// Work in one transaction that spans store calls ([`Store::begin`]), as `db.transaction(fn)`
/// runs `fn`: committed when it answers, rolled back when it throws.
fn in_transaction<T>(store: &Store, work: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
    store.begin()?;
    match work() {
        Ok(done) => {
            store.end(true)?;
            Ok(done)
        }
        Err(thrown) => {
            let _ = store.end(false);
            Err(thrown)
        }
    }
}

/// `approveModuleCommand(db, runner, input, { isTheRecord: false })`.
pub async fn approve_command(
    store: &Store,
    tests: &ModuleTests,
    id: &str,
    acknowledged: bool,
) -> Outcome<Value> {
    let (module, fingerprint, line_coverage) = match judge(store, tests, id, acknowledged).await? {
        Ok(judged) => judged,
        Err(answer) => return Ok(answer),
    };
    let module_id = module["id"].as_str().unwrap_or_default().to_owned();
    let approved = in_transaction(store, || {
        let still = fingerprint_now(store, &module_id)?.is_some_and(|(now, now_fingerprint)| {
            now["archivedAt"].is_null() && now_fingerprint == fingerprint
        });
        if !still {
            return Ok(false);
        }
        let at = store.now();
        store.write(|connection| approve_module(store, connection, &module_id, at))?;
        follow::follow_approved_module(store, &module_id, false)?;
        Ok(true)
    })?;
    if !approved {
        return Ok(changed_while_testing(&template(module.get("name"))));
    }
    let cases = store.read(|connection| module_tests(connection, &module_id))?;
    Ok(json!({
        "approved": true,
        "problem": null,
        "lineCoverage": line_coverage,
        "coverageAcknowledgementNeeded": false,
        "machineSpecific": machine_specific(&module, &cases),
    }))
}

/// `restoreModuleVersionCommand(db, runner, input, { isTheRecord: false })`.
pub fn restore_command(
    store: &Store,
    tests: &ModuleTests,
    module_id: &str,
    version: f64,
) -> Outcome<Value> {
    let restored = in_transaction(store, || {
        let now = store.now();
        let restored = store.write(|connection| {
            restore_module_version(store, connection, module_id, version, now)
        })?;
        if restored["ok"] == true
            && store
                .read(|connection| module_row(connection, module_id))?
                .is_some_and(|module| !module["approvedAt"].is_null())
        {
            follow::follow_approved_module(store, module_id, false)?;
        }
        Ok(restored)
    })?;
    if restored["ok"] != true {
        return Ok(json!({
            "restored": false,
            "module": null,
            "version": null,
            "problem": restored["reason"],
        }));
    }
    tests.schedule(module_id, true)?;
    let view = store.read(|connection| view_of(connection, module_id))?;
    Ok(json!({
        "restored": true,
        "module": view,
        "version": restored["number"],
        "problem": null,
    }))
}

/// `saveModuleTestCommand(db, runner, input)`.
pub fn save_test_command(store: &Store, tests: &ModuleTests, input: &Value) -> Outcome<Value> {
    let now = store.now();
    let result = store.write(|connection| save_module_test(store, connection, input, now))?;
    if result["ok"] != true {
        return Ok(json!({
            "saved": false,
            "test": null,
            "problem": result["reason"],
            "approvalWithdrawn": false,
        }));
    }
    tests.schedule(input["moduleId"].as_str().unwrap_or_default(), false)?;
    Ok(json!({
        "saved": true,
        "test": result["test"],
        "problem": null,
        "approvalWithdrawn": result["approvalWithdrawn"],
    }))
}

/// `deleteModuleTestCommand(db, runner, input)`.
pub fn delete_test_command(store: &Store, tests: &ModuleTests, id: &str) -> Outcome<Value> {
    let now = store.now();
    let deleted = store.write(|connection| delete_module_test(connection, id, now))?;
    if deleted.is_null() {
        return Ok(json!({
            "deleted": false,
            "problem": "That test case no longer exists.",
            "approvalWithdrawn": false,
            "moduleId": null,
        }));
    }
    tests.schedule(deleted["moduleId"].as_str().unwrap_or_default(), false)?;
    Ok(json!({
        "deleted": true,
        "problem": null,
        "approvalWithdrawn": deleted["approvalWithdrawn"],
        "moduleId": deleted["moduleId"],
    }))
}

/// `runModuleTestsCommand(runner, input)`.
pub async fn run_command(tests: &ModuleTests, module_id: &str) -> Value {
    let answer = tests.run(module_id).await;
    if answer["run"].is_null() {
        return answer;
    }
    json!({ "run": answer["run"], "problem": null })
}

// ── Answering ────────────────────────────────────────────────────────

/// `announcePipeline(result)`: `config:changed`, then the answer.
fn announced(store: &Store, answer: Outcome<Value>) -> Outcome<Value> {
    if answer.is_ok() {
        store.push("config:changed", json!({}));
    }
    answer
}

/// One of [`CHANNELS`], answered in the `IpcResult` envelope.
pub fn answer(
    modules: &Modules,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Value>> {
    let store = Rc::clone(&modules.store);
    let tests = Rc::clone(&modules.tests);
    let later: Result<LocalFuture<Outcome<Value>>, Vec<String>> =
        match channel {
            "modules:list" => list_input(payload)
                .map(|include_archived| ready(list_views(&store, include_archived))),
            "modules:save" => save_input(payload).map(|(input, cases)| {
                let answer = save_command(&store, &input, cases.as_deref()).and_then(|answer| {
                    if let Some(id) = answer["module"]["id"].as_str() {
                        tests.schedule(id, false)?;
                    }
                    Ok(answer)
                });
                ready(announced(&store, answer))
            }),
            "modules:approve" => approve_input(payload).map(|(id, acknowledged)| {
                Box::pin(async move {
                    let answer = approve_command(&store, &tests, &id, acknowledged).await;
                    announced(&store, answer)
                }) as LocalFuture<Outcome<Value>>
            }),
            "moduleVersions:restore" => crate::ported::pipelines::check_module_version(payload)
                .map(|(module_id, version)| {
                    let answer = restore_command(&store, &tests, &module_id, version);
                    ready(announced(&store, answer))
                }),
            "moduleTests:save" => test_save_input(payload).map(|input| {
                let answer = save_test_command(&store, &tests, &input);
                ready(announced(&store, answer))
            }),
            "moduleTests:delete" => one_string(payload, "id").map(|id| {
                let answer = delete_test_command(&store, &tests, &id);
                ready(announced(&store, answer))
            }),
            "moduleTests:run" => one_string(payload, "moduleId").map(|module_id| {
                Box::pin(async move { Ok(run_command(&tests, &module_id).await) })
                    as LocalFuture<Outcome<Value>>
            }),
            "modules:readiness" => readiness::input(payload).map(|input| {
                ready(readiness::readiness_command(
                    &store,
                    modules.host.as_ref(),
                    &input,
                ))
            }),
            _ => return None,
        };
    let channel = channel.to_owned();
    Some(match later {
        Err(issues) => Box::pin(std::future::ready(refused(&channel, issues))),
        Ok(answering) => Box::pin(async move {
            match answering.await {
                Ok(data) => ok(data),
                Err(Thrown(error)) => super::internal_error(&channel, &error),
            }
        }),
    })
}

fn ready(answer: Outcome<Value>) -> LocalFuture<Outcome<Value>> {
    Box::pin(std::future::ready(answer))
}
