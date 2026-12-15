//! `ModuleManifestSchema` (`packages/core/src/schemas/modules.ts`) as zod 4 decides it: the
//! manifest with every default written in and every unknown key dropped, or the issues it found,
//! in the order zod finds them and in zod's own English words, which is what `manifestProblems`
//! puts in front of a person.
//!
//! zod reads an object's shape in order and keeps going past a field it refuses, so every issue
//! arrives at once; a value of the wrong type stops that value's own checks (a string's length, an
//! array's size), and a `.default` stands in for an absent key without being checked itself.

use serde_json::{Map, Value, json};

/// One issue: where it is, and what zod says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub path: Vec<String>,
    pub message: String,
}

/// `MODULE_ENV_NAME_MESSAGE`.
// recorded-literal: the constant MODULE_ENV_NAME_MESSAGE from @eo/core
const ENV_NAME_MESSAGE: &str =
    "Use an environment-variable name: letters, digits and underscores, not starting with a digit.";

/// The description's own message (`z.string().min(1, …)`).
// recorded-literal: the message ModuleManifestSchema gives description's min(1)
const DESCRIPTION_MESSAGE: &str = "A module needs a description — it is how anyone finds it again.";

/// zod's name for what it was handed (`parsedType`).
fn received(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

struct Checker {
    issues: Vec<Issue>,
}

impl Checker {
    fn issue(&mut self, path: &[&str], message: String) {
        self.issues.push(Issue {
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            message,
        });
    }

    fn invalid_type(&mut self, path: &[&str], expected: &str, value: Option<&Value>) {
        let got = value.map_or("undefined", received);
        self.issue(
            path,
            format!("Invalid input: expected {expected}, received {got}"),
        );
    }

    /// `z.string().min(1, message?)`.
    fn filled(
        &mut self,
        path: &[&str],
        value: Option<&Value>,
        message: Option<&str>,
    ) -> Option<Value> {
        match value {
            Some(Value::String(text)) if !text.is_empty() => Some(Value::String(text.clone())),
            Some(Value::String(_)) => {
                self.issue(
                    path,
                    message.map_or_else(
                        || "Too small: expected string to have >=1 characters".to_owned(),
                        str::to_owned,
                    ),
                );
                None
            }
            other => {
                self.invalid_type(path, "string", other);
                None
            }
        }
    }

    /// `z.boolean().optional()`: `Some(None)` where absent.
    fn optional_flag(&mut self, path: &[&str], value: Option<&Value>) -> Option<Option<Value>> {
        match value {
            None => Some(None),
            Some(Value::Bool(flag)) => Some(Some(Value::Bool(*flag))),
            other => {
                self.invalid_type(path, "boolean", other);
                None
            }
        }
    }

    /// `z.array(element).default([])`, each element checked by `element`.
    fn strings(
        &mut self,
        path: &[&str],
        value: Option<&Value>,
        element: impl Fn(&str) -> Option<String>,
    ) -> Option<Value> {
        match value {
            None => Some(json!([])),
            Some(Value::Array(items)) => {
                let before = self.issues.len();
                for (index, item) in items.iter().enumerate() {
                    let at = index.to_string();
                    let mut here: Vec<&str> = path.to_vec();
                    here.push(&at);
                    match item {
                        Value::String(text) => {
                            if let Some(message) = element(text) {
                                self.issue(&here, message);
                            }
                        }
                        other => self.invalid_type(&here, "string", Some(other)),
                    }
                }
                (self.issues.len() == before).then(|| Value::Array(items.clone()))
            }
            other => {
                self.invalid_type(path, "array", other);
                None
            }
        }
    }

    /// `ModuleInputSchema`.
    fn input(&mut self, path: &[&str], value: &Value) -> Option<Value> {
        let Value::Object(input) = value else {
            self.invalid_type(path, "object", Some(value));
            return None;
        };
        let before = self.issues.len();
        let mut parsed = Map::new();
        let at = |key: &'static str| -> Vec<&str> {
            let mut here = path.to_vec();
            here.push(key);
            here
        };
        match input.get("type") {
            Some(Value::String(kind))
                if ["string", "number", "boolean"].contains(&kind.as_str()) =>
            {
                parsed.insert("type".into(), Value::String(kind.clone()));
            }
            _ => self.issue(
                &at("type"),
                "Invalid option: expected one of \"string\"|\"number\"|\"boolean\"".to_owned(),
            ),
        }
        match input.get("description") {
            None => {}
            Some(Value::String(text)) => {
                parsed.insert("description".into(), Value::String(text.clone()));
            }
            other => self.invalid_type(&at("description"), "string", other),
        }
        match input.get("default") {
            None => {}
            Some(scalar @ (Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null)) => {
                parsed.insert("default".into(), scalar.clone());
            }
            Some(_) => self.issue(&at("default"), "Invalid input".to_owned()),
        }
        (self.issues.len() == before).then_some(Value::Object(parsed))
    }

    /// `ModuleNeedsSchema`, each field defaulted.
    fn needs(&mut self, value: &Value) -> Option<Value> {
        let Value::Object(needs) = value else {
            self.invalid_type(&["needs"], "object", Some(value));
            return None;
        };
        let before = self.issues.len();
        let mut parsed = Map::new();
        let bin = self.strings(&["needs", "bin"], needs.get("bin"), |bin| {
            bin.is_empty()
                .then(|| "Too small: expected string to have >=1 characters".to_owned())
        });
        let env = self.strings(&["needs", "env"], needs.get("env"), |name| {
            (!env_name(name)).then(|| ENV_NAME_MESSAGE.to_owned())
        });
        if let Some(bin) = bin {
            parsed.insert("bin".into(), bin);
        }
        if let Some(env) = env {
            parsed.insert("env".into(), env);
        }
        for key in ["network", "item", "comment", "attach", "create"] {
            match needs.get(key) {
                None => {
                    parsed.insert(key.into(), Value::Bool(false));
                }
                Some(Value::Bool(flag)) => {
                    parsed.insert(key.into(), Value::Bool(*flag));
                }
                other => self.invalid_type(&["needs", key], "boolean", other),
            }
        }
        (self.issues.len() == before).then_some(Value::Object(parsed))
    }
}

/// `MODULE_ENV_NAME_PATTERN`: `^[A-Za-z_][A-Za-z0-9_]*$`.
fn env_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|it| it.is_ascii_alphanumeric() || it == '_')
}

/// `ModuleManifestSchema.safeParse(value)` where the value may be `undefined` (`None`), which is
/// not an object either.
pub fn parse_given(value: Option<&Value>) -> Result<Value, Vec<Issue>> {
    match value {
        Some(value) => parse(value),
        None => Err(vec![Issue {
            path: Vec::new(),
            message: "Invalid input: expected object, received undefined".to_owned(),
        }]),
    }
}

/// `ModuleManifestSchema.safeParse(value)`: the manifest as zod leaves it, or every issue.
pub fn parse(value: &Value) -> Result<Value, Vec<Issue>> {
    let mut check = Checker { issues: Vec::new() };
    let Value::Object(manifest) = value else {
        check.invalid_type(&[], "object", Some(value));
        return Err(check.issues);
    };
    let mut parsed = Map::new();
    if let Some(name) = check.filled(&["name"], manifest.get("name"), None) {
        parsed.insert("name".into(), name);
    }
    if let Some(description) = check.filled(
        &["description"],
        manifest.get("description"),
        Some(DESCRIPTION_MESSAGE),
    ) {
        parsed.insert("description".into(), description);
    }
    match manifest.get("inputs") {
        None => {
            parsed.insert("inputs".into(), json!({}));
        }
        Some(Value::Object(inputs)) => {
            let mut read = Map::new();
            let before = check.issues.len();
            for (name, input) in inputs {
                if let Some(input) = check.input(&["inputs", name], input) {
                    read.insert(name.clone(), input);
                }
            }
            if check.issues.len() == before {
                parsed.insert("inputs".into(), Value::Object(read));
            }
        }
        other => check.invalid_type(&["inputs"], "record", other),
    }
    match manifest.get("needs") {
        None => {
            parsed.insert(
                "needs".into(),
                json!({
                    "bin": [], "env": [], "network": false, "item": false,
                    "comment": false, "attach": false, "create": false,
                }),
            );
        }
        Some(needs) => {
            if let Some(needs) = check.needs(needs) {
                parsed.insert("needs".into(), needs);
            }
        }
    }
    match manifest.get("results") {
        Some(Value::Array(results)) => {
            let before = check.issues.len();
            for (index, result) in results.iter().enumerate() {
                let at = index.to_string();
                match result {
                    Value::String(text) if !text.is_empty() => {}
                    Value::String(_) => check.issue(
                        &["results", &at],
                        "Too small: expected string to have >=1 characters".to_owned(),
                    ),
                    other => check.invalid_type(&["results", &at], "string", Some(other)),
                }
            }
            if check.issues.len() == before {
                if results.is_empty() {
                    check.issue(
                        &["results"],
                        "Too small: expected array to have >=1 items".to_owned(),
                    );
                } else {
                    parsed.insert("results".into(), Value::Array(results.clone()));
                }
            }
        }
        other => check.invalid_type(&["results"], "array", other),
    }
    for key in ["sideEffects", "watch", "entryCheck"] {
        if let Some(Some(flag)) = check.optional_flag(&[key], manifest.get(key)) {
            parsed.insert(key.into(), flag);
        }
    }
    if check.issues.is_empty() {
        Ok(Value::Object(parsed))
    } else {
        Err(check.issues)
    }
}
