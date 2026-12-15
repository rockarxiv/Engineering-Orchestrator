//! The module catalog's writes (W8 C5): `modulesRepo.ts`'s `saveModule` and `approveModule`,
//! `moduleTestsRepo.ts`'s `saveModuleTest`, `addModuleTests`, `putModuleTests`,
//! `moduleTestsWouldChange`, `deleteModuleTest` and the stored test results,
//! `moduleVersionsRepo.ts`'s `restoreModuleVersion` and `withdrawCurrentVersionApproval`, and
//! `moduleTrialGrantsRepo.ts`'s `withdrawTrialGrantsBeyond`.
//!
//! Each is a function of an open connection, so that a command that makes several of them in one
//! `db.transaction` (`saveModuleCommand`'s save and its cases, `approveModuleCommand`'s approval
//! and the pipelines that follow it) makes them in one [`Store::write`]. The ids are minted in
//! the order the TypeScript mints them, and the versions are filed by
//! [`replica_catalogues`](crate::core::record::replica_catalogues)'s `recordModuleVersion`, the one
//! a replica's upsert files with.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::record::replica_catalogues::{
    live_tests, module_versions_to_keep, prune_module_versions, record_module_version, same_json,
    version_rows,
};
use crate::core::roles::module_reads::{MODULE_COLUMNS, case_of, module_of, paired_with_existing};
use crate::core::store::sql::{all, bind, bound, first, js, json_column, json_text};
use crate::core::store::{Outcome, Store};
use crate::core::supervisor::module_answers::needs_beyond_grant;

use super::{arg, text};

/// The `module_tests` columns `toCase` reads, in its order.
const CASE_COLUMNS: &str = "id, module_id, description, source, created_at, updated_at";

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    let now = |index: usize| arg(args, index).as_i64().unwrap_or_else(|| store.now());
    Some(match function {
        "saveModule" => {
            let at = now(1);
            store.write(|c| save_module(store, c, arg(args, 0), at))
        }
        "addModuleTests" => {
            let options = arg(args, 2);
            let skip_existing = options.get("skipExisting") != Some(&Value::Bool(false));
            let at = options
                .get("now")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| store.now());
            store.write(|c| {
                add_module_tests(
                    store,
                    c,
                    text(args, 0),
                    cases_of(arg(args, 1)),
                    skip_existing,
                    at,
                )
                .map(Value::Array)
            })
        }
        "putModuleTests" => {
            let at = now(2);
            store.write(|c| {
                put_module_tests(store, c, text(args, 0), cases_of(arg(args, 1)), at)
                    .map(Value::Array)
            })
        }
        "moduleTestsWouldChange" => store.read(|c| {
            module_tests_would_change(c, text(args, 0), cases_of(arg(args, 1))).map(Value::Bool)
        }),
        "deleteModuleTest" => {
            let at = now(1);
            store.write(|c| delete_module_test(c, text(args, 0), at))
        }
        _ => return None,
    })
}

/// The cases a batch was given, as a list.
fn cases_of(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// A field of a JavaScript object, `undefined` (`None`) where it has none.
fn given<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value
        .as_object()
        .and_then(|object| object.get(key))
        .filter(|found| !is_undefined(found))
}

fn is_undefined(value: &Value) -> bool {
    *value == eo_js::undefined_value()
}

/// A string field, `""` where it is none.
fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    given(value, key)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// `${value}` of a field.
fn shown(value: Option<&Value>) -> String {
    crate::core::roles::template(value)
}

/// `getModule(db, id)`, on an open connection.
pub(crate) fn module_row(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {MODULE_COLUMNS} FROM modules WHERE modules.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| module_of(&row))
    .transpose()
}

/// `listModules(db, includeArchived)`: by slug.
pub(crate) fn list_modules(
    connection: &Connection,
    include_archived: bool,
) -> rusqlite::Result<Vec<Value>> {
    let mut modules = Vec::new();
    for row in all(
        connection,
        &format!("SELECT {MODULE_COLUMNS} FROM modules ORDER BY modules.slug ASC"),
        &[],
    )? {
        let module = module_of(&row)?;
        if include_archived || module["archivedAt"].is_null() {
            modules.push(module);
        }
    }
    Ok(modules)
}

/// `listModuleTests(db, moduleId)`, on an open connection.
pub(crate) fn module_tests(
    connection: &Connection,
    module_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        &format!(
            "SELECT {CASE_COLUMNS} FROM module_tests WHERE module_tests.module_id = ?1 \
             ORDER BY module_tests.created_at ASC, module_tests.id ASC"
        ),
        &[bound(module_id)],
    )?
    .iter()
    .map(|row| case_of(row))
    .collect())
}

fn module_test(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        &format!("SELECT {CASE_COLUMNS} FROM module_tests WHERE module_tests.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| case_of(&row)))
}

fn refused(reason: String) -> Value {
    json!({ "ok": false, "reason": reason })
}

// ── Modules ──────────────────────────────────────────────────────────

/// `saveModule(db, input, now)`: creates or edits a module; editing its code or manifest clears
/// its approval and files a version, and a manifest that now needs more than a trial grant covers
/// withdraws the grant, all in one write (EO-353, EO-360, EO-583).
pub(crate) fn save_module(
    db: &Store,
    connection: &Connection,
    input: &Value,
    now: i64,
) -> rusqlite::Result<Value> {
    let slug = given(input, "slug").cloned().unwrap_or(Value::Null);
    let id = given(input, "id");
    if let Some(holder) = first(
        connection,
        "SELECT id FROM modules WHERE modules.slug = ?1",
        &[bind(&slug)],
    )? {
        let holder = js(&holder[0]);
        if id.is_none_or(|id| *id != holder) {
            return Ok(refused(format!(
                "Another module already uses the slug \"{}\".",
                shown(Some(&slug))
            )));
        }
    }
    let existing = match id {
        None => None,
        Some(id) => match module_row(connection, id.as_str().unwrap_or_default())? {
            Some(found) => Some(found),
            None => return Ok(refused(format!("No module {}.", shown(Some(id))))),
        },
    };
    let manifest = given(input, "manifest").cloned().unwrap_or(Value::Null);
    let code = given(input, "code").cloned().unwrap_or(Value::Null);
    let code_changed = existing.as_ref().is_some_and(|existing| {
        existing["code"] != code || !same_json(&existing["manifest"], &manifest)
    });
    let pick = |key: &str, fallback: Value| {
        given(input, key)
            .filter(|value| !value.is_null())
            .cloned()
            .or_else(|| {
                existing
                    .as_ref()
                    .map(|existing| existing[key].clone())
                    .filter(|value| !value.is_null())
            })
            .unwrap_or(fallback)
    };
    let original_script = pick("originalScript", Value::Null);
    let source = pick("source", json!("user"));
    let approved_at = if given(input, "approve").is_some_and(crate::ported::js::truthy) {
        json!(now)
    } else if code_changed {
        Value::Null
    } else {
        existing
            .as_ref()
            .map_or(Value::Null, |existing| existing["approvedAt"].clone())
    };
    let values = [
        bind(&slug),
        bind(given(input, "name").unwrap_or(&Value::Null)),
        bind(given(input, "description").unwrap_or(&Value::Null)),
        bind(&code),
        json_text(&manifest),
        bind(&original_script),
        bind(&source),
        bind(&approved_at),
        Sql::Integer(now),
    ];

    if let Some(existing) = existing {
        let id = existing["id"].as_str().unwrap_or_default().to_owned();
        let mut parameters = vec![bound(&id)];
        parameters.extend(values);
        connection.execute(
            "UPDATE modules SET slug = ?2, name = ?3, description = ?4, code = ?5, manifest = ?6, \
             original_script = ?7, source = ?8, approved_at = ?9, updated_at = ?10 WHERE modules.id = ?1",
            rusqlite::params_from_iter(parameters),
        )?;
        record_module_version(db, connection, &id, &json!(now))?;
        let withdrawn = withdraw_trial_grants_beyond(connection, &id, &manifest, now)?;
        let mut saved = Map::new();
        saved.insert("ok".into(), Value::Bool(true));
        saved.insert(
            "module".into(),
            module_row(connection, &id)?.unwrap_or(Value::Null),
        );
        if !withdrawn.is_empty() {
            saved.insert("withdrawnTrialGrants".into(), Value::Array(withdrawn));
        }
        return Ok(Value::Object(saved));
    }

    let id = db.new_id();
    let mut parameters = vec![bound(&id), Sql::Integer(now)];
    parameters.extend(values);
    connection.execute(
        "INSERT INTO modules (id, created_at, archived_at, slug, name, description, code, manifest, \
         original_script, source, approved_at, updated_at) \
         VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params_from_iter(parameters),
    )?;
    let module = module_row(connection, &id)?.unwrap_or(Value::Null);
    record_module_version(db, connection, &id, &json!(now))?;
    Ok(json!({ "ok": true, "module": module }))
}

/// `forkModuleForTrial(db, originalId, at, { contentsOf })` (EO-583, EO-587): a draft copy of
/// the named module for a trial to run and the loop to edit, carrying `contents_of`'s code,
/// manifest and cases and linked to the named one, with its first version filed. `Err` is the
/// TypeScript's throw for a module that is not there.
pub(crate) fn fork_module_for_trial(
    db: &Store,
    connection: &Connection,
    original_id: &str,
    at: i64,
    contents_of: &str,
) -> rusqlite::Result<Result<String, String>> {
    let Some(named) = first(
        connection,
        "SELECT id, slug, name FROM modules WHERE modules.id = ?1",
        &[bound(original_id)],
    )?
    else {
        return Ok(Err(format!("No module {original_id} to copy.")));
    };
    let Some(original) = first(
        connection,
        "SELECT id, description, code, manifest, original_script, source FROM modules WHERE modules.id = ?1",
        &[bound(contents_of)],
    )?
    else {
        return Ok(Err(format!("No module {contents_of} to copy.")));
    };
    let id = db.new_id();
    let tail: String = id
        .chars()
        .rev()
        .take(8)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let slug = format!("{}-trial-{tail}", shown(Some(&js(&named[1]))));
    let name = format!("{} (trial)", shown(Some(&js(&named[2]))));
    connection.execute(
        "INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, \
         created_at, updated_at, archived_at, forked_from_module_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?9, NULL, ?10)",
        rusqlite::params_from_iter([
            bound(&id),
            bound(&slug),
            bound(&name),
            original[1].clone(),
            original[2].clone(),
            original[3].clone(),
            original[4].clone(),
            original[5].clone(),
            Sql::Integer(at),
            named[0].clone(),
        ]),
    )?;
    let cases = all(
        connection,
        "SELECT description, source, created_at, updated_at FROM module_tests WHERE module_tests.module_id = ?1 \
         ORDER BY module_tests.created_at ASC, module_tests.id ASC",
        &[original[0].clone()],
    )?;
    for case in cases {
        connection.execute(
            "INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params_from_iter([
                bound(&db.new_id()),
                bound(&id),
                case[0].clone(),
                case[1].clone(),
                case[2].clone(),
                case[3].clone(),
            ]),
        )?;
    }
    record_module_version(db, connection, &id, &json!(at))?;
    Ok(Ok(id))
}

/// `approveModule(db, id, at)`: the module approved as it stands, its current version with it.
pub(crate) fn approve_module(
    db: &Store,
    connection: &Connection,
    id: &str,
    at: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE modules SET approved_at = ?2, updated_at = ?2 WHERE modules.id = ?1",
        rusqlite::params_from_iter([bound(id), Sql::Integer(at)]),
    )?;
    record_module_version(db, connection, id, &json!(at))
}

/// `withdrawTrialGrantsBeyond(db, moduleId, manifest, at)`: every held grant the manifest now
/// needs more than, withdrawn and answered (EO-583).
pub(crate) fn withdraw_trial_grants_beyond(
    connection: &Connection,
    module_id: &str,
    manifest: &Value,
    at: i64,
) -> rusqlite::Result<Vec<Value>> {
    let mut withdrawn = Vec::new();
    for row in all(
        connection,
        "SELECT id, module_id, trial_pipeline_id, granted_by, granted_at, needs, withdrawn_at \
         FROM module_trial_grants WHERE module_trial_grants.module_id = ?1 \
         ORDER BY module_trial_grants.granted_at ASC, module_trial_grants.id ASC",
        &[bound(module_id)],
    )? {
        if row[6] != Sql::Null {
            continue;
        }
        let needs = json_column(&row[5], "module_trial_grants.needs")?;
        if needs_beyond_grant(manifest, &needs).is_empty() {
            continue;
        }
        withdrawn.push(json!({
            "id": js(&row[0]),
            "moduleId": js(&row[1]),
            "trialPipelineId": js(&row[2]),
            "grantedBy": js(&row[3]),
            "grantedAt": js(&row[4]),
            "needs": needs,
            "withdrawnAt": at,
        }));
    }
    for grant in &withdrawn {
        connection.execute(
            "UPDATE module_trial_grants SET withdrawn_at = ?2 WHERE module_trial_grants.id = ?1",
            rusqlite::params_from_iter([bind(&grant["id"]), Sql::Integer(at)]),
        )?;
    }
    Ok(withdrawn)
}

// ── Test cases ───────────────────────────────────────────────────────

/// `withdrawCurrentVersionApproval(db, moduleId)`.
fn withdraw_current_version_approval(
    connection: &Connection,
    module_id: &str,
) -> rusqlite::Result<()> {
    if let Some(current) = version_rows(connection, module_id)?.last()
        && current[4] != Sql::Null
    {
        connection.execute(
            "UPDATE module_versions SET approved_at = NULL WHERE module_versions.id = ?1",
            rusqlite::params_from_iter([current[0].clone()]),
        )?;
    }
    Ok(())
}

/// `withdrawApprovalForTestChange(db, moduleId, now)`: whether there was an approval to withdraw
/// (EO-498).
fn withdraw_approval_for_test_change(
    connection: &Connection,
    module_id: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    let Some(row) = first(
        connection,
        "SELECT approved_at FROM modules WHERE modules.id = ?1",
        &[bound(module_id)],
    )?
    else {
        return Ok(false);
    };
    if row[0] == Sql::Null {
        return Ok(false);
    }
    connection.execute(
        "UPDATE modules SET approved_at = NULL, updated_at = ?2 WHERE modules.id = ?1",
        rusqlite::params_from_iter([bound(module_id), Sql::Integer(now)]),
    )?;
    withdraw_current_version_approval(connection, module_id)?;
    Ok(true)
}

/// `saveModuleTest(db, input, now)`: creates or edits one case.
pub(crate) fn save_module_test(
    db: &Store,
    connection: &Connection,
    input: &Value,
    now: i64,
) -> rusqlite::Result<Value> {
    let module_id = string(input, "moduleId");
    let Some(module) = first(
        connection,
        "SELECT id, archived_at FROM modules WHERE modules.id = ?1",
        &[bound(module_id)],
    )?
    else {
        return Ok(refused("That module no longer exists.".into()));
    };
    if module[1] != Sql::Null {
        return Ok(refused("That module has been deleted.".into()));
    }
    let description = given(input, "description").cloned().unwrap_or(Value::Null);
    let source = given(input, "source").cloned().unwrap_or(Value::Null);

    if let Some(id) = given(input, "id") {
        let id = id.as_str().unwrap_or_default();
        let Some(existing) = module_test(connection, id)? else {
            return Ok(refused(format!("No test case {id}.")));
        };
        if existing["moduleId"].as_str() != Some(module_id) {
            return Ok(refused(
                "That test case belongs to a different module.".into(),
            ));
        }
        if existing["description"] == description && existing["source"] == source {
            return Ok(json!({ "ok": true, "test": existing, "approvalWithdrawn": false }));
        }
        connection.execute(
            "UPDATE module_tests SET description = ?2, source = ?3, updated_at = ?4 WHERE module_tests.id = ?1",
            rusqlite::params_from_iter([
                bound(id),
                bind(&description),
                bind(&source),
                Sql::Integer(now),
            ]),
        )?;
        let approval_withdrawn = withdraw_approval_for_test_change(connection, module_id, now)?;
        let test = module_test(connection, id)?.unwrap_or(Value::Null);
        return Ok(json!({ "ok": true, "test": test, "approvalWithdrawn": approval_withdrawn }));
    }

    let id = db.new_id();
    connection.execute(
        "INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        rusqlite::params_from_iter([
            bound(&id),
            bound(module_id),
            bind(&description),
            bind(&source),
            Sql::Integer(now),
        ]),
    )?;
    let test = module_test(connection, &id)?.unwrap_or(Value::Null);
    let approval_withdrawn = withdraw_approval_for_test_change(connection, module_id, now)?;
    Ok(json!({ "ok": true, "test": test, "approvalWithdrawn": approval_withdrawn }))
}

/// `JSON.stringify([description, source])`.
fn case_key(case: &Value) -> String {
    crate::ported::agents_writes::js_stringify(&json!([
        given(case, "description").cloned().unwrap_or(Value::Null),
        given(case, "source").cloned().unwrap_or(Value::Null),
    ]))
}

/// `addModuleTests(db, moduleId, cases, { skipExisting, now })`: each case added in order, one
/// millisecond apart, a case the module already had skipped where `skip_existing` (EO-355).
pub(crate) fn add_module_tests(
    db: &Store,
    connection: &Connection,
    module_id: &str,
    cases: &[Value],
    skip_existing: bool,
    now: i64,
) -> rusqlite::Result<Vec<Value>> {
    let had: Vec<String> = if skip_existing {
        module_tests(connection, module_id)?
            .iter()
            .map(case_key)
            .collect()
    } else {
        Vec::new()
    };
    let mut results = Vec::new();
    let mut at = now;
    for each in cases {
        if had.contains(&case_key(each)) {
            continue;
        }
        results.push(save_module_test(
            db,
            connection,
            &json!({
                "moduleId": module_id,
                "description": given(each, "description").cloned().unwrap_or(Value::Null),
                "source": given(each, "source").cloned().unwrap_or(Value::Null),
            }),
            at,
        )?);
        at += 1;
    }
    Ok(results)
}

/// `putModuleTests(db, moduleId, cases, now)`: each case written over the module's case of its
/// description, or added (EO-401).
pub(crate) fn put_module_tests(
    db: &Store,
    connection: &Connection,
    module_id: &str,
    cases: &[Value],
    now: i64,
) -> rusqlite::Result<Vec<Value>> {
    let mut results = Vec::new();
    let mut at = now;
    for (given_case, replaces) in paired_with_existing(&module_tests(connection, module_id)?, cases)
    {
        let description = given(&given_case, "description")
            .cloned()
            .unwrap_or(Value::Null);
        let source = given(&given_case, "source").cloned().unwrap_or(Value::Null);
        match replaces {
            None => {
                results.push(save_module_test(
                    db,
                    connection,
                    &json!({ "moduleId": module_id, "description": description, "source": source }),
                    at,
                )?);
                at += 1;
            }
            Some(replaces) if replaces["source"] == source => {
                results.push(json!({ "ok": true, "test": replaces, "approvalWithdrawn": false }));
            }
            Some(replaces) => {
                results.push(save_module_test(
                    db,
                    connection,
                    &json!({
                        "id": replaces["id"],
                        "moduleId": module_id,
                        "description": description,
                        "source": source,
                    }),
                    at,
                )?);
            }
        }
    }
    Ok(results)
}

/// `moduleTestsWouldChange(db, moduleId, cases)` (EO-401).
pub(crate) fn module_tests_would_change(
    connection: &Connection,
    module_id: &str,
    cases: &[Value],
) -> rusqlite::Result<bool> {
    Ok(
        paired_with_existing(&module_tests(connection, module_id)?, cases)
            .iter()
            .any(|(given_case, replaces)| {
                replaces.as_ref().is_none_or(|replaces| {
                    replaces["source"]
                        != given(given_case, "source").cloned().unwrap_or(Value::Null)
                })
            }),
    )
}

/// `deleteModuleTest(db, id, now)`: `{ moduleId, approvalWithdrawn }`, or `null` where there was
/// no such case.
pub(crate) fn delete_module_test(
    connection: &Connection,
    id: &str,
    now: i64,
) -> rusqlite::Result<Value> {
    let Some(existing) = module_test(connection, id)? else {
        return Ok(Value::Null);
    };
    connection.execute(
        "DELETE FROM module_tests WHERE module_tests.id = ?1",
        rusqlite::params_from_iter([bound(id)]),
    )?;
    let module_id = existing["moduleId"].as_str().unwrap_or_default();
    Ok(json!({
        "moduleId": module_id,
        "approvalWithdrawn": withdraw_approval_for_test_change(connection, module_id, now)?,
    }))
}

/// `listModuleTestResults(db)`: every stored result, by module.
pub(crate) fn module_test_results(connection: &Connection) -> rusqlite::Result<Map<String, Value>> {
    let mut results = Map::new();
    for row in all(
        connection,
        "SELECT module_id, fingerprint, result FROM module_test_results",
        &[],
    )? {
        results.insert(
            js(&row[0]).as_str().unwrap_or_default().to_owned(),
            json!({
                "fingerprint": js(&row[1]),
                "run": json_column(&row[2], "module_test_results.result")?,
            }),
        );
    }
    Ok(results)
}

/// `storeModuleTestResult(db, moduleId, fingerprint, run)`.
pub(crate) fn store_module_test_result(
    connection: &Connection,
    module_id: &str,
    fingerprint: &str,
    run: &Value,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO module_test_results (module_id, fingerprint, ran_at, result) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (module_id) DO UPDATE SET fingerprint = ?2, ran_at = ?3, result = ?4",
        rusqlite::params_from_iter([
            bound(module_id),
            bound(fingerprint),
            bind(&run["ranAt"]),
            json_text(run),
        ]),
    )?;
    Ok(())
}

// ── Versions ─────────────────────────────────────────────────────────

/// The cases as an approval sees them (`sameTests`): what each says and does, in order.
fn same_tests(a: &Value, b: &Value) -> bool {
    let (a, b) = (cases_of(a), cases_of(b));
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a["description"] == b["description"] && a["source"] == b["source"])
}

/// `restoreModuleVersion(db, moduleId, number, now)`: `{ ok: true, number }`, the version the
/// restore filed, or `{ ok: false, reason }` (EO-360).
pub(crate) fn restore_module_version(
    db: &Store,
    connection: &Connection,
    module_id: &str,
    number: f64,
    now: i64,
) -> rusqlite::Result<Value> {
    let Some(module) = module_row(connection, module_id)? else {
        return Ok(refused("That module no longer exists.".into()));
    };
    if !module["archivedAt"].is_null() {
        return Ok(refused("That module has been deleted.".into()));
    }
    let name = shown(module.get("name"));
    let shown_number = crate::core::roles::number(number);
    let rows = all(
        connection,
        "SELECT id, number, code, manifest, approved_at, tests FROM module_versions \
         WHERE module_versions.module_id = ?1 ORDER BY module_versions.number ASC",
        &[bound(module_id)],
    )?;
    let Some(target) = rows.iter().find(|row| js(&row[1]).as_f64() == Some(number)) else {
        return Ok(refused(format!(
            "\"{name}\" has no v{shown_number} — it was never filed, or has since been deleted."
        )));
    };
    let newest_id = rows.last().map(|row| row[0].clone());
    if Some(&target[0]) == newest_id.as_ref() {
        return Ok(refused(format!(
            "v{shown_number} is already the version \"{name}\" is on."
        )));
    }

    let tests = json_column(&target[5], "module_versions.tests")?;
    let target_manifest = json_column(&target[3], "module_versions.manifest")?;
    let mut approvals = Vec::new();
    for row in &rows {
        if row[4] == Sql::Null || row[2] != target[2] {
            continue;
        }
        if !same_json(
            &json_column(&row[3], "module_versions.manifest")?,
            &target_manifest,
        ) {
            continue;
        }
        let held = if Some(&row[0]) == newest_id.as_ref() {
            live_tests(connection, module_id)?
        } else {
            json_column(&row[5], "module_versions.tests")?
        };
        if same_tests(&held, &tests) {
            approvals.push(js(&row[4]).as_f64().unwrap_or(f64::NAN));
        }
    }
    let approved_at = approvals
        .into_iter()
        .reduce(f64::max)
        .map_or(Value::Null, crate::ported::js::number);

    // `refreshCurrentSnapshot`: the outgoing version keeps the cases that went with its code.
    if let Some(newest) = &newest_id {
        connection.execute(
            "UPDATE module_versions SET tests = ?2 WHERE module_versions.id = ?1",
            rusqlite::params_from_iter([
                newest.clone(),
                json_text(&live_tests(connection, module_id)?),
            ]),
        )?;
    }
    connection.execute(
        "UPDATE modules SET code = ?2, manifest = ?3, approved_at = ?4, updated_at = ?5 WHERE modules.id = ?1",
        rusqlite::params_from_iter([
            bound(module_id),
            target[2].clone(),
            json_text(&target_manifest),
            bind(&approved_at),
            Sql::Integer(now),
        ]),
    )?;
    withdraw_trial_grants_beyond(connection, module_id, &target_manifest, now)?;

    let mut kept = Vec::new();
    for test in cases_of(&tests) {
        let owner = first(
            connection,
            "SELECT module_id FROM module_tests WHERE module_tests.id = ?1",
            &[bind(&test["id"])],
        )?;
        let ours = owner.is_none_or(|owner| js(&owner[0]).as_str() == Some(module_id));
        if ours {
            kept.push(test.clone());
        } else {
            let mut moved = test.clone();
            moved["id"] = Value::String(db.new_id());
            kept.push(moved);
        }
    }
    let keep: Vec<Sql> = kept.iter().map(|test| bind(&test["id"])).collect();
    if keep.is_empty() {
        connection.execute(
            "DELETE FROM module_tests WHERE module_tests.module_id = ?1",
            rusqlite::params_from_iter([bound(module_id)]),
        )?;
    } else {
        let mut parameters = vec![bound(module_id)];
        parameters.extend(keep);
        connection.execute(
            &format!(
                "DELETE FROM module_tests WHERE (module_tests.module_id = ?1 AND module_tests.id NOT IN {})",
                crate::core::store::sql::marks(2, parameters.len() - 1)
            ),
            rusqlite::params_from_iter(parameters),
        )?;
    }
    for test in &kept {
        connection.execute(
            "INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (id) DO UPDATE SET description = ?3, source = ?4, \
             created_at = ?5, updated_at = ?6",
            rusqlite::params_from_iter([
                bind(&test["id"]),
                bound(module_id),
                bind(&test["description"]),
                bind(&test["source"]),
                bind(&test["createdAt"]),
                bind(&test["updatedAt"]),
            ]),
        )?;
    }

    // `insertVersion`: numbered above the newest kept version, which pruning never deletes.
    let Some(module) = first(
        connection,
        "SELECT name, description, code, manifest FROM modules WHERE modules.id = ?1",
        &[bound(module_id)],
    )?
    else {
        return Ok(refused("That module no longer exists.".into()));
    };
    let filed = version_rows(connection, module_id)?
        .last()
        .map_or(0.0, |current| js(&current[1]).as_f64().unwrap_or(0.0))
        + 1.0;
    connection.execute(
        "INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params_from_iter([
            bound(&db.new_id()),
            bound(module_id),
            bind(&crate::ported::js::number(filed)),
            module[0].clone(),
            module[1].clone(),
            module[2].clone(),
            json_text(&json_column(&module[3], "modules.manifest")?),
            json_text(&Value::Array(kept)),
            bind(&approved_at),
            Sql::Integer(now),
        ]),
    )?;
    let keep = module_versions_to_keep(connection)?;
    prune_module_versions(connection, module_id, keep)?;
    Ok(json!({ "ok": true, "number": crate::ported::js::number(filed) }))
}
