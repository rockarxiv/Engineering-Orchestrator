//! The contract's request schemas for `runtime:*` (`packages/core/src/ipc.ts`), checked as zod
//! checks them: each field in the schema's order, every issue in zod's words, unknown keys
//! dropped, `mode` defaulted to `browser` and `code` to `null`. Held by
//! `apps/shell/tests/fixtures/ported-runtimes.json`.

use serde_json::{Map, Value};

use crate::ported::{expected, object};

/// A request schema: the payload zod hands the handler, or its issues.
pub(crate) type Check = fn(Option<&Value>) -> Result<Value, Vec<String>>;

const MANAGED: &str = "Invalid option: expected one of \"codex\"|\"claude\"";
const MODES: &str = "Invalid option: expected one of \"browser\"|\"device\"|\"console\"";

/// The fields of one schema, checked in order into `out`.
struct Fields<'a> {
    given: &'a Map<String, Value>,
    out: Map<String, Value>,
    issues: Vec<String>,
}

impl<'a> Fields<'a> {
    fn new(payload: Option<&'a Value>) -> Result<Self, Vec<String>> {
        Ok(Self {
            given: object(payload)?,
            out: Map::new(),
            issues: Vec::new(),
        })
    }

    /// `z.string()`, with `.min(min)` when given.
    fn string(&mut self, name: &str, min: Option<usize>) {
        match self.given.get(name) {
            Some(Value::String(text)) => {
                if let Some(min) = min
                    && text.chars().count() < min
                {
                    self.issues.push(format!(
                        "Too small: expected string to have >={min} characters"
                    ));
                }
                self.out.insert(name.into(), Value::String(text.clone()));
            }
            other => self.issues.push(expected("string", other)),
        }
    }

    /// `z.string().nullable().optional()`: absent stays absent.
    fn optional_path(&mut self, name: &str) {
        match self.given.get(name) {
            None => {}
            Some(value @ (Value::String(_) | Value::Null)) => {
                self.out.insert(name.into(), value.clone());
            }
            other => self.issues.push(expected("string", other)),
        }
    }

    /// `z.string().nullable().default(null)`.
    fn nullable_default(&mut self, name: &str) {
        match self.given.get(name) {
            None | Some(Value::Null) => {
                self.out.insert(name.into(), Value::Null);
            }
            Some(value @ Value::String(_)) => {
                self.out.insert(name.into(), value.clone());
            }
            other => self.issues.push(expected("string", other)),
        }
    }

    /// `z.enum(options)`, with its default when absent.
    fn option(&mut self, name: &str, options: &[&str], message: &str, default: Option<&str>) {
        match (self.given.get(name), default) {
            (None, Some(default)) => {
                self.out.insert(name.into(), Value::String(default.into()));
            }
            (Some(Value::String(text)), _) if options.contains(&text.as_str()) => {
                self.out.insert(name.into(), Value::String(text.clone()));
            }
            _ => self.issues.push(message.to_owned()),
        }
    }

    fn boolean(&mut self, name: &str) {
        match self.given.get(name) {
            Some(Value::Bool(value)) => {
                self.out.insert(name.into(), Value::Bool(*value));
            }
            other => self.issues.push(expected("boolean", other)),
        }
    }

    fn done(self) -> Result<Value, Vec<String>> {
        if self.issues.is_empty() {
            Ok(Value::Object(self.out))
        } else {
            Err(self.issues)
        }
    }
}

/// `runtime:status`.
pub(crate) fn status(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.string("provider", None);
    fields.optional_path("executablePath");
    fields.done()
}

/// `runtime:describe`, `runtime:install`.
pub(crate) fn provider_string(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.string("provider", None);
    fields.done()
}

/// `runtime:setAutomaticUpdates`, `runtime:setEnabled`.
pub(crate) fn provider_enabled(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.option("provider", &["codex", "claude"], MANAGED, None);
    fields.boolean("enabled");
    fields.done()
}

/// `runtime:remove`, `runtime:removeApiKey`.
pub(crate) fn managed_provider(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.option("provider", &["codex", "claude"], MANAGED, None);
    fields.done()
}

/// `runtime:startSignIn`.
pub(crate) fn start_sign_in(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.option("provider", &["codex", "claude"], MANAGED, None);
    fields.optional_path("executablePath");
    fields.option(
        "mode",
        &["browser", "device", "console"],
        MODES,
        Some("browser"),
    );
    fields.done()
}

/// `runtime:submitSignInCode`.
pub(crate) fn submit_sign_in_code(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.string("sessionId", Some(1));
    fields.nullable_default("code");
    fields.done()
}

/// `runtime:cancelSignIn`.
pub(crate) fn session(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.string("sessionId", Some(1));
    fields.done()
}

/// `runtime:signInWithApiKey`.
pub(crate) fn sign_in_with_api_key(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let mut fields = Fields::new(payload)?;
    fields.option("provider", &["codex", "claude"], MANAGED, None);
    fields.optional_path("executablePath");
    fields.string("apiKey", Some(1));
    fields.done()
}
