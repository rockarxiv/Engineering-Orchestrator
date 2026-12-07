//! What a `scenario` turn returns, read through `ScenarioOutputSchema`
//! (`packages/core/src/schemas/scenario.ts`) as zod's `safeParse` decides it (invariant 5: the
//! scenario chat posts what the schema accepted, never the raw claim): the output, or every issue
//! zod finds, in its order and its English words (rust/W8.md LF-1), which
//! `registry.validateActionResult` puts in front of the agent as a correction.
//!
//! The data is zod's: every default written in (`questions: []`, and `null` for `testId`,
//! `diagnosis`, `change` and `changeProposalId`, and for a change's `manifest`), unknown keys
//! dropped, the proposal id trimmed, a change's manifest read through
//! [`module_manifest`](super::module_manifest).
//!
//! zod 4 reads an object's shape in order and keeps going past a field it refuses. A value of the
//! wrong type *aborts* (its own checks are skipped, and so is every check of what holds it); a
//! check that fails (a length, a bound) does not. The schema's three refinements run last, each
//! regardless of the others, and only where nothing before them aborted.

use serde_json::{Map, Value, json};

use super::module_manifest;

/// One issue: where it is, and what zod says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub path: Vec<String>,
    pub message: String,
}

/// `CHANGE_TWICE` (`packages/core/src/schemas/moduleChange.ts`).
// recorded-literal: the constant CHANGE_TWICE from @eo/core
const CHANGE_TWICE: &str = "give the change either inline as `change` or by reference as `changeProposalId`, not both — set the other to null. A change prepared with module_change_freeze is named by its proposal id alone";
// recorded-literal: the message ScenarioOutputSchema's first refinement gives
const DIAGNOSIS_NAMES_ITS_CASE: &str = "a diagnosis is about a test case, so name it in `testId`";
// recorded-literal: the message ScenarioOutputSchema's third refinement gives
const ASKS_OR_PROPOSES: &str = "a turn either asks or proposes a change — a change built on unanswered questions is a guess with a button on it";

/// `Number.MAX_SAFE_INTEGER`, as zod's `int()` bounds it and words the bound.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// zod's name for what it was handed (`parsedType`).
fn received(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

/// The issues found so far, each with whether it aborts (`continue: false`).
struct Checker {
    issues: Vec<(Issue, bool)>,
}

impl Checker {
    fn push(&mut self, path: &[String], message: String, aborts: bool) {
        self.issues.push((
            Issue {
                path: path.to_vec(),
                message,
            },
            aborts,
        ));
    }

    /// `util.aborted(payload, since)`.
    fn aborted_since(&self, since: usize) -> bool {
        self.issues[since..].iter().any(|(_, aborts)| *aborts)
    }

    fn invalid_type(&mut self, path: &[String], expected: &str, value: Option<&Value>) {
        let got = received(value);
        self.push(
            path,
            format!("Invalid input: expected {expected}, received {got}"),
            true,
        );
    }

    /// `z.string().min(1)`, `.trim()` first where `trim`.
    fn filled(&mut self, path: &[String], value: Option<&Value>, trim: bool) -> Option<Value> {
        let Some(Value::String(text)) = value else {
            self.invalid_type(path, "string", value);
            return None;
        };
        let text = if trim {
            crate::ported::js_trim(text)
        } else {
            text
        };
        if text.is_empty() {
            self.push(
                path,
                "Too small: expected string to have >=1 characters".to_owned(),
                false,
            );
        }
        Some(Value::String(text.to_owned()))
    }

    /// `z.array(element).min(low).max(high)`: each element, then the length unless an element
    /// aborted.
    fn array(
        &mut self,
        path: &[String],
        value: Option<&Value>,
        low: usize,
        high: usize,
        element: impl Fn(&mut Self, &[String], &Value) -> Option<Value>,
    ) -> Option<Value> {
        let Some(Value::Array(items)) = value else {
            self.invalid_type(path, "array", value);
            return None;
        };
        let since = self.issues.len();
        let mut read = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let here = at(path, &index.to_string());
            read.push(element(self, &here, item).unwrap_or(Value::Null));
        }
        if !self.aborted_since(since) {
            if read.len() < low {
                self.push(
                    path,
                    format!("Too small: expected array to have >={low} items"),
                    false,
                );
            }
            if read.len() > high {
                self.push(
                    path,
                    format!("Too big: expected array to have <={high} items"),
                    false,
                );
            }
        }
        Some(Value::Array(read))
    }

    /// `z.number().int().min(1)`: the type, the safe integer, then the bound.
    fn line(&mut self, path: &[String], value: Option<&Value>) -> Option<Value> {
        let Some(number) = value.and_then(Value::as_f64) else {
            self.invalid_type(path, "number", value);
            return None;
        };
        if number.fract() != 0.0 {
            self.invalid_type(path, "int", value);
            return value.cloned();
        }
        if number > MAX_SAFE {
            self.push(
                path,
                format!(
                    "Too big: expected int to be <={}",
                    eo_js::number_to_string(MAX_SAFE)
                ),
                false,
            );
        } else if number < -MAX_SAFE {
            self.push(
                path,
                format!(
                    "Too small: expected int to be >={}",
                    eo_js::number_to_string(-MAX_SAFE)
                ),
                false,
            );
        }
        if number < 1.0 {
            self.push(
                path,
                "Too small: expected number to be >=1".to_owned(),
                false,
            );
        }
        value.cloned()
    }

    /// An object's shape: not an object aborts, else `fields` read in order.
    fn object(
        &mut self,
        path: &[String],
        value: Option<&Value>,
        fields: impl FnOnce(&mut Self, &Map<String, Value>) -> Map<String, Value>,
    ) -> Option<Value> {
        let Some(Value::Object(object)) = value else {
            self.invalid_type(path, "object", value);
            return None;
        };
        Some(Value::Object(fields(self, object)))
    }

    /// `DiscussionQuestionSchema`: `{ id, question, why, options }`, two to five non-empty options.
    fn question(&mut self, path: &[String], value: &Value) -> Option<Value> {
        self.object(path, Some(value), |check, object| {
            let mut read = Map::new();
            for key in ["id", "question", "why"] {
                let value = check.filled(&at(path, key), object.get(key), false);
                read.insert(key.into(), value.unwrap_or(Value::Null));
            }
            let options = check.array(
                &at(path, "options"),
                object.get("options"),
                2,
                5,
                |check, here, option| check.filled(here, Some(option), false),
            );
            read.insert("options".into(), options.unwrap_or(Value::Null));
            read
        })
    }

    /// `ScenarioDiagnosisSchema`.
    fn diagnosis(&mut self, path: &[String], value: &Value) -> Option<Value> {
        self.object(path, Some(value), |check, object| {
            let mut read = Map::new();
            for key in ["scripted", "made"] {
                let calls = check.array(
                    &at(path, key),
                    object.get(key),
                    0,
                    40,
                    |check, here, call| check.filled(here, Some(call), false),
                );
                read.insert(key.into(), calls.unwrap_or(Value::Null));
            }
            let lines = check.array(
                &at(path, "lines"),
                object.get("lines"),
                1,
                6,
                |check, here, range| {
                    check.object(here, Some(range), |check, range| {
                        let mut read = Map::new();
                        for key in ["from", "to"] {
                            let bound = check.line(&at(here, key), range.get(key));
                            read.insert(key.into(), bound.unwrap_or(Value::Null));
                        }
                        read
                    })
                },
            );
            read.insert("lines".into(), lines.unwrap_or(Value::Null));
            read
        })
    }

    /// `ModuleChangeSchema`: `{ summary, code, manifest }`, the manifest `null` where it leaves it.
    fn change(&mut self, path: &[String], value: &Value) -> Option<Value> {
        self.object(path, Some(value), |check, object| {
            let mut read = Map::new();
            for key in ["summary", "code"] {
                let value = check.filled(&at(path, key), object.get(key), false);
                read.insert(key.into(), value.unwrap_or(Value::Null));
            }
            let manifest = match object.get("manifest") {
                None | Some(Value::Null) => Value::Null,
                Some(manifest) => match module_manifest::parse(manifest) {
                    Ok(manifest) => manifest,
                    Err(issues) => {
                        let path = at(path, "manifest");
                        for issue in issues {
                            // What aborts in the manifest's schema is a value of the wrong type,
                            // option or shape; its checks (a length, a pattern, its description's
                            // own sentence) do not.
                            let aborts = issue.message.starts_with("Invalid input")
                                || issue.message.starts_with("Invalid option");
                            let mut here = path.clone();
                            here.extend(issue.path);
                            check.push(&here, issue.message, aborts);
                        }
                        Value::Null
                    }
                },
            };
            read.insert("manifest".into(), manifest);
            read
        })
    }
}

/// `path` with `key` after it.
fn at(path: &[String], key: &str) -> Vec<String> {
    let mut here = path.to_vec();
    here.push(key.to_owned());
    here
}

/// `<schema>.nullable().default(null)`: absent or `null` is `null`, unchecked.
fn nullable(
    check: &mut Checker,
    key: &str,
    value: Option<&Value>,
    read: impl FnOnce(&mut Checker, &[String], &Value) -> Option<Value>,
) -> Value {
    match value {
        None | Some(Value::Null) => Value::Null,
        Some(value) => read(check, &[key.to_owned()], value).unwrap_or(Value::Null),
    }
}

/// `ScenarioOutputSchema.safeParse(value)`: the output, or every issue zod finds, in its order.
pub fn parse(value: &Value) -> Result<Value, Vec<Issue>> {
    let mut check = Checker { issues: Vec::new() };
    let Value::Object(object) = value else {
        check.invalid_type(&[], "object", Some(value));
        return Err(check.issues.into_iter().map(|(issue, _)| issue).collect());
    };
    let message = check.filled(&["message".to_owned()], object.get("message"), false);
    let questions = match object.get("questions") {
        None => json!([]),
        Some(questions) => check
            .array(
                &["questions".to_owned()],
                Some(questions),
                0,
                6,
                |check, here, asked| check.question(here, asked),
            )
            .unwrap_or(Value::Null),
    };
    let test_id = nullable(
        &mut check,
        "testId",
        object.get("testId"),
        |check, here, id| check.filled(here, Some(id), false),
    );
    let diagnosis = nullable(
        &mut check,
        "diagnosis",
        object.get("diagnosis"),
        Checker::diagnosis,
    );
    let change = nullable(&mut check, "change", object.get("change"), Checker::change);
    let change_proposal_id = nullable(
        &mut check,
        "changeProposalId",
        object.get("changeProposalId"),
        |check, here, id| check.filled(here, Some(id), true),
    );
    // The three refinements, where nothing aborted: a diagnosis names its case; a change is given
    // one way; a turn asks or proposes, never both.
    if !check.aborted_since(0) {
        if !diagnosis.is_null() && test_id.is_null() {
            check.push(
                &["testId".to_owned()],
                DIAGNOSIS_NAMES_ITS_CASE.to_owned(),
                false,
            );
        }
        if !change.is_null() && !change_proposal_id.is_null() {
            check.push(
                &["changeProposalId".to_owned()],
                CHANGE_TWICE.to_owned(),
                false,
            );
        }
        let asks = questions.as_array().is_some_and(|asked| !asked.is_empty());
        if asks && (!change.is_null() || !change_proposal_id.is_null()) {
            check.push(&[], ASKS_OR_PROPOSES.to_owned(), false);
        }
    }
    if !check.issues.is_empty() {
        return Err(check.issues.into_iter().map(|(issue, _)| issue).collect());
    }
    let mut output = Map::new();
    output.insert("message".into(), message.unwrap_or(Value::Null));
    output.insert("questions".into(), questions);
    output.insert("testId".into(), test_id);
    output.insert("diagnosis".into(), diagnosis);
    output.insert("change".into(), change);
    output.insert("changeProposalId".into(), change_proposal_id);
    Ok(Value::Object(output))
}

/// `ScenarioOutputSchema.safeParse(value)`: the output, where it passes.
pub fn scenario_output(value: &Value) -> Option<Value> {
    parse(value).ok()
}

/// `module_change`'s reading (`ModuleChangeSchema`): `{ summary, code, manifest }`, the manifest
/// `null` where it leaves it.
pub fn module_change(value: &Value) -> Option<Value> {
    let mut check = Checker { issues: Vec::new() };
    let read = check.change(&[], value)?;
    check.issues.is_empty().then_some(read)
}
