//! The request schemas of the identity and policy channels (`packages/core/src/ipc.ts`,
//! `identity.ts`, `policy.ts`), as zod parses them: unknown keys dropped, defaults filled in, each
//! refusal in zod 4's words and in the shape's order.

use serde_json::{Map, Value, json};

use super::super::checks::{Acting, Checked, acting, done, flag, string, strings_of};
use super::people::{Accept, Invite, SaveGroup, ServerSignIn, StepOwner};
use super::policy::{Save, Secret};
use crate::ported::connectors::{Fit, config_fit};
use crate::ported::{expected, object};

/// `z.string().min(min).max(max)`, its length in code points as zod 4 counts it.
pub(super) fn bounded(
    fields: &Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => {
            length_issues(text, min, max, issues);
            Some(text.clone())
        }
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

fn length_issues(text: &str, min: usize, max: usize, issues: &mut Vec<String>) {
    let length = text.chars().count();
    if length < min {
        issues.push(format!(
            "Too small: expected string to have >={min} characters"
        ));
    }
    if length > max {
        issues.push(format!(
            "Too big: expected string to have <={max} characters"
        ));
    }
}

/// `.optional()` over [`bounded`]: `Some(None)` where it is absent.
fn optional_bounded(
    fields: &Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get(key) {
        None => Some(None),
        Some(_) => bounded(fields, key, min, max, issues).map(Some),
    }
}

/// `z.string().nullable().default(null)`.
fn nullable_string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.boolean()`, required.
fn boolean(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<bool> {
    match fields.get(key) {
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    }
}

/// `z.object({ ...ACTING_DEVICE }).default({})`: `people:me` and `policy:get`.
pub fn acting_only(payload: Option<&Value>) -> Checked<Acting> {
    if payload.is_none() {
        return Ok(Acting::Absent);
    }
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let who = acting(fields, &mut issues);
    done(who, issues)
}

/// `people:invite`: `{ email: min(1).max(320), name: max(200).optional(), isAdmin: default false }`.
pub fn invite(payload: Option<&Value>) -> Checked<Invite> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let email = bounded(fields, "email", 1, 320, &mut issues);
    let name = optional_bounded(fields, "name", 0, 200, &mut issues);
    let is_admin = flag(fields, "isAdmin", &mut issues);
    let input = match (email, name, is_admin) {
        (Some(email), Some(name), Some(is_admin)) => Some(Invite {
            email,
            name,
            is_admin,
        }),
        _ => None,
    };
    done(input, issues)
}

/// `people:setAdmin`: `{ personId: string, isAdmin: boolean }`.
pub fn set_admin(payload: Option<&Value>) -> Checked<(String, bool)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let person = string(fields, "personId", &mut issues);
    let admin = boolean(fields, "isAdmin", &mut issues);
    done(person.zip(admin), issues)
}

/// `AcceptInvitationRequestSchema`: `{ code: min(1).max(200), password: PasswordSchema
/// (min(12).max(1024)), name: min(1).max(200).optional() }`.
pub fn accept(payload: Option<&Value>) -> Checked<Accept> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let code = bounded(fields, "code", 1, 200, &mut issues);
    let password = bounded(fields, "password", 12, 1024, &mut issues);
    let name = optional_bounded(fields, "name", 1, 200, &mut issues);
    let input = match (code, password, name) {
        (Some(code), Some(password), Some(name)) => Some(Accept {
            code,
            password,
            name,
        }),
        _ => None,
    };
    done(input, issues)
}

/// `SignInRequestSchema`: `{ email: min(1).max(320), password: min(1).max(1024),
/// deviceName: min(1).max(200), deviceId: max(100).optional(), runsWork: default false }`.
pub fn server_sign_in(payload: Option<&Value>) -> Checked<ServerSignIn> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let email = bounded(fields, "email", 1, 320, &mut issues);
    let password = bounded(fields, "password", 1, 1024, &mut issues);
    let device_name = bounded(fields, "deviceName", 1, 200, &mut issues);
    let device_id = optional_bounded(fields, "deviceId", 0, 100, &mut issues);
    let runs_work = flag(fields, "runsWork", &mut issues);
    let input = match (email, password, device_name, device_id, runs_work) {
        (Some(email), Some(password), Some(device_name), Some(device_id), Some(runs_work)) => {
            Some(ServerSignIn {
                email,
                password,
                device_name,
                device_id,
                runs_work,
            })
        }
        _ => None,
    };
    done(input, issues)
}

/// `{ <key>: z.string() }`: `devices:revoke` (`deviceId`) and `groups:delete` (`groupId`).
pub fn one_string(payload: Option<&Value>, key: &str) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let value = string(fields, key, &mut issues);
    done(value, issues)
}

/// `groups:save`: `{ id: string.optional(), name: min(1).max(200), memberIds: string[] default [] }`.
pub fn save_group(payload: Option<&Value>) -> Checked<SaveGroup> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = match fields.get("id") {
        None => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let name = bounded(fields, "name", 1, 200, &mut issues);
    let member_ids = match fields.get("memberIds") {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => strings_of(items, &mut issues),
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let input = match (id, name, member_ids) {
        (Some(id), Some(name), Some(member_ids)) => Some(SaveGroup {
            id,
            name,
            member_ids,
        }),
        _ => None,
    };
    done(input, issues)
}

/// `steps:setOwner`: `{ stepId, personId: nullable default null, groupId: nullable default null }`.
pub fn step_owner(payload: Option<&Value>) -> Checked<StepOwner> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let step_id = string(fields, "stepId", &mut issues);
    let person_id = nullable_string(fields, "personId", &mut issues);
    let group_id = nullable_string(fields, "groupId", &mut issues);
    let input = match (step_id, person_id, group_id) {
        (Some(step_id), Some(person_id), Some(group_id)) => Some(StepOwner {
            step_id,
            person_id,
            group_id,
        }),
        _ => None,
    };
    done(input, issues)
}

/// `items:authority`: `{ itemId: string, ...ACTING_DEVICE }`.
pub fn item_authority(payload: Option<&Value>) -> Checked<(String, Acting)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item = string(fields, "itemId", &mut issues);
    let who = acting(fields, &mut issues);
    done(item.zip(who), issues)
}

/// `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn env_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn secret_name(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<String> {
    let name = string(fields, "name", issues)?;
    if !env_name(&name) {
        issues.push("Use an environment-variable name.".into());
    }
    Some(name)
}

/// `policy:setSecret`: `{ ...ACTING_DEVICE, name: regex, value: min(1) }`.
pub fn set_secret(payload: Option<&Value>) -> Checked<Secret> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let who = acting(fields, &mut issues);
    let name = secret_name(fields, &mut issues);
    let value = bounded(fields, "value", 1, usize::MAX, &mut issues);
    let input = match (who, name, value) {
        (Some(acting), Some(name), Some(value)) => Some(Secret {
            acting,
            name,
            value: Some(value),
        }),
        _ => None,
    };
    done(input, issues)
}

/// `policy:clearSecret`: `{ ...ACTING_DEVICE, name: regex }`.
pub fn clear_secret(payload: Option<&Value>) -> Checked<Secret> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let who = acting(fields, &mut issues);
    let name = secret_name(fields, &mut issues);
    let input = who.zip(name).map(|(acting, name)| Secret {
        acting,
        name,
        value: None,
    });
    done(input, issues)
}

/// `policy:save`: `{ ...ACTING_DEVICE, allowedBackends: string[] | null default null,
/// perPersonDailyBudgetCents: int >= 0 | null default null, mcpServers: PublishedMcpServer[]
/// default [] }`.
pub fn save_policy(payload: Option<&Value>) -> Checked<Save> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let who = acting(fields, &mut issues);
    let allowed = match fields.get("allowedBackends") {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::Array(items)) => strings_of(items, &mut issues).map(|names| json!(names)),
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let budget = match fields.get("perPersonDailyBudgetCents") {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::Number(number)) => {
            let cents = number.as_f64().unwrap_or(f64::NAN);
            if cents.fract() != 0.0 || !cents.is_finite() {
                issues.push(expected("int", Some(&Value::Number(number.clone()))));
                None
            } else if cents < 0.0 {
                issues.push("Too small: expected number to be >=0".into());
                None
            } else {
                Some(Value::Number(number.clone()))
            }
        }
        other => {
            issues.push(expected("number", other));
            None
        }
    };
    let servers = match fields.get("mcpServers") {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => {
            let before = issues.len();
            let parsed: Vec<Value> = items
                .iter()
                .filter_map(|item| published_server(item, &mut issues))
                .collect();
            (issues.len() == before).then_some(parsed)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let input = match (who, allowed, budget, servers) {
        (Some(acting), Some(allowed_backends), Some(budget_cents), Some(mcp_servers)) => {
            Some(Save {
                acting,
                allowed_backends,
                budget_cents,
                mcp_servers,
            })
        }
        _ => None,
    };
    done(input, issues)
}

/// `PublishedMcpServerSchema`: `{ id, name, description: default "", config:
/// McpServerConfigSchema, envNames: string[] default [] }`, in the shape's order.
fn published_server(item: &Value, issues: &mut Vec<String>) -> Option<Value> {
    let Value::Object(fields) = item else {
        issues.push(expected("object", Some(item)));
        return None;
    };
    let before = issues.len();
    let id = string(fields, "id", issues);
    let name = string(fields, "name", issues);
    let description = super::super::checks::text_or(fields, "description", "", issues);
    let config = match fields.get("config") {
        Some(config) => match config_fit(config) {
            Fit::Fits(config) => Some(config),
            // Not known here without WHATWG's whole URL parser: kept as sent, as the record
            // will judge it again.
            Fit::Unknown => Some(config.clone()),
            Fit::Unfit => {
                issues.push("Invalid input".into());
                None
            }
        },
        None => {
            issues.push(expected("object", None));
            None
        }
    };
    let env_names = match fields.get("envNames") {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => strings_of(items, issues),
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    if issues.len() != before {
        return None;
    }
    Some(json!({
        "id": id?,
        "name": name?,
        "description": description?,
        "config": config?,
        "envNames": env_names?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_environment_variable_name_is_the_regex_s() {
        assert!(env_name("API_KEY"));
        assert!(env_name("_x1"));
        assert!(!env_name("1X"));
        assert!(!env_name(""));
        assert!(!env_name("A-B"));
    }

    #[test]
    fn a_policy_save_takes_its_defaults() {
        let saved = save_policy(Some(&json!({}))).unwrap_or_else(|_| unreachable!());
        assert_eq!(saved.acting, Acting::Absent);
        assert_eq!(saved.allowed_backends, Value::Null);
        assert_eq!(saved.budget_cents, Value::Null);
        assert!(saved.mcp_servers.is_empty());
        let Err(issues) = save_policy(Some(&json!({ "perPersonDailyBudgetCents": -1 }))) else {
            unreachable!()
        };
        assert_eq!(issues, ["Too small: expected number to be >=0"]);
    }

    #[test]
    fn a_password_shorter_than_twelve_is_refused() {
        let Err(issues) = accept(Some(&json!({ "code": "c", "password": "short" }))) else {
            unreachable!()
        };
        assert_eq!(
            issues,
            ["Too small: expected string to have >=12 characters"]
        );
    }
}
