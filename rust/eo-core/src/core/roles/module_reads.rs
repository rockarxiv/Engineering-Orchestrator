//! The module catalog's reads the scenario chat and a module-change card make
//! (`db/repos/modulesRepo.ts`, `db/repos/moduleTestsRepo.ts`), each as its TypeScript reads it: a
//! module, its test cases oldest first, the stored result of their latest run, and the
//! fingerprint that says whether that result is still about what is saved.
//!
//! Reads only. The catalog's writes (`saveModule`, `deleteModuleTest`, `putModuleTests`) file
//! module versions and withdraw trial grants and approvals, and are asked through
//! [`Unported`](crate::core::unported::Unported) by the one function that makes them
//! (`module_change::apply_module_change`).

use std::fmt::Write as _;

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::core::store::sql::{all, bound, first, js, json_column};
use crate::core::store::{Outcome, Store};

use super::{field, text};

/// The `modules` columns `toModule` reads, in its order.
pub(crate) const MODULE_COLUMNS: &str = "id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, updated_at, archived_at";

/// `toModule(row)`: a `modules` row as `CustomModule`.
pub(crate) fn module_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let mut module = Map::new();
    module.insert("id".into(), js(&row[0]));
    module.insert("slug".into(), js(&row[1]));
    module.insert("name".into(), js(&row[2]));
    module.insert("description".into(), js(&row[3]));
    module.insert("code".into(), js(&row[4]));
    module.insert("manifest".into(), json_column(&row[5], "modules.manifest")?);
    module.insert("originalScript".into(), js(&row[6]));
    module.insert("source".into(), js(&row[7]));
    module.insert("approvedAt".into(), js(&row[8]));
    module.insert("createdAt".into(), js(&row[9]));
    module.insert("updatedAt".into(), js(&row[10]));
    module.insert("archivedAt".into(), js(&row[11]));
    Ok(Value::Object(module))
}

/// `toCase(row)`: a `module_tests` row as `ModuleTestCase`.
pub(crate) fn case_of(row: &[Sql]) -> Value {
    json!({
        "id": js(&row[0]),
        "moduleId": js(&row[1]),
        "description": js(&row[2]),
        "source": js(&row[3]),
        "createdAt": js(&row[4]),
        "updatedAt": js(&row[5]),
    })
}

/// `getModule(db, id)`.
pub fn get_module(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        first(
            connection,
            &format!("SELECT {MODULE_COLUMNS} FROM modules WHERE modules.id = ?1"),
            &[bound(id)],
        )?
        .map(|row| module_of(&row))
        .transpose()
    })
}

/// `listModuleTests(db, moduleId)`: oldest first, ties by id.
pub fn list_module_tests(store: &Store, module_id: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        Ok(all(
            connection,
            "SELECT id, module_id, description, source, created_at, updated_at FROM module_tests \
             WHERE module_tests.module_id = ?1 ORDER BY module_tests.created_at ASC, module_tests.id ASC",
            &[bound(module_id)],
        )?
        .iter()
        .map(|row| case_of(row))
        .collect())
    })
}

/// `getModuleTest(db, id)`.
pub fn get_module_test(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT id, module_id, description, source, created_at, updated_at FROM module_tests WHERE module_tests.id = ?1",
            &[bound(id)],
        )?
        .map(|row| case_of(&row)))
    })
}

/// `getModuleTestResult(db, moduleId)`: `{ fingerprint, run }`, the run as stored.
pub fn get_module_test_result(store: &Store, module_id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        first(
            connection,
            "SELECT fingerprint, result FROM module_test_results WHERE module_test_results.module_id = ?1",
            &[bound(module_id)],
        )?
        .map(|row| {
            Ok(json!({
                "fingerprint": js(&row[0]),
                "run": json_column(&row[1], "module_test_results.result")?,
            }))
        })
        .transpose()
    })
}

/// SHA-256 of a text, in lowercase hex (`createHash("sha256").update(text).digest("hex")`).
pub fn sha256(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// `moduleTestFingerprint(module, tests)`: what a test run is taken against, as a hash of
/// `JSON.stringify({ code, manifest, tests: [[id, description, source]…] })`.
pub fn module_test_fingerprint(module: &Value, tests: &[Value]) -> String {
    let mut subject = Map::new();
    if let Some(code) = field(module, "code") {
        subject.insert("code".into(), code.clone());
    }
    if let Some(manifest) = field(module, "manifest") {
        subject.insert("manifest".into(), manifest.clone());
    }
    subject.insert(
        "tests".into(),
        Value::Array(
            tests
                .iter()
                .map(|test| {
                    Value::Array(
                        ["id", "description", "source"]
                            .iter()
                            .map(|key| field(test, key).cloned().unwrap_or(Value::Null))
                            .collect(),
                    )
                })
                .collect(),
        ),
    );
    sha256(&crate::core::memory::js::stringify(&Value::Object(subject)))
}

/// `pairedWithExisting(existing, cases)`: each given case beside the case of the module it is
/// written over, the oldest not yet taken with its description, or none.
pub fn paired_with_existing(existing: &[Value], cases: &[Value]) -> Vec<(Value, Option<Value>)> {
    let mut had: Vec<(String, Vec<Value>)> = Vec::new();
    for each in existing {
        let description = text(each, "description").unwrap_or_default().to_owned();
        match had.iter_mut().find(|(key, _)| *key == description) {
            Some((_, list)) => list.push(each.clone()),
            None => had.push((description, vec![each.clone()])),
        }
    }
    cases
        .iter()
        .map(|given| {
            let description = text(given, "description").unwrap_or_default();
            let replaces = had
                .iter_mut()
                .find(|(key, _)| key == description)
                .and_then(|(_, list)| (!list.is_empty()).then(|| list.remove(0)));
            (given.clone(), replaces)
        })
        .collect()
}
