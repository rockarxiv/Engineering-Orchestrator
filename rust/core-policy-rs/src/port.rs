//! The Rust port of `packages/core/src/policy.ts`: what an organisation decides for everybody,
//! and the sentences a desktop says about it.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. Money labels print numbers as JS
//! does, `toFixed(2)` included.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, lt, number_to_string, number_value};
use serde_json::{Value, json};

// recorded-literal: the constant NOT_ALLOWED_BY_YOUR_ORGANISATION from @eo/core
const NOT_ALLOWED_BY_YOUR_ORGANISATION: &str = "not allowed by your organisation";
// recorded-literal: the constant PERSON_BUDGET_REFUSAL_OPENING from @eo/core
const PERSON_BUDGET_REFUSAL_OPENING: &str = "Your organisation allows";

/// `${value}` in a template literal.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// `list.includes(item)` for an array or a string; anything else throws as JS does.
fn includes(list: &Js<'_>, item: &str, name: &str) -> Result<bool, String> {
    match list.kind() {
        Kind::Array(a) => Ok(a.iter().any(|v| Js::of(v).is_str(item))),
        Kind::String(_) => Ok(list.as_string().is_some_and(|s| s.contains(item))),
        _ => {
            list.get("includes")?;
            Err(format!("TypeError: {name}.includes is not a function"))
        }
    }
}

/// Port of `backendAllowed` (`packages/core/src/policy.ts:144`).
pub fn backend_allowed(policy: Value, provider: String) -> Result<bool, String> {
    let policy = Js::of(&policy);
    let allowed = policy.get("allowedBackends")?;
    if allowed.is_null() || provider.is_empty() {
        return Ok(true);
    }
    includes(&allowed, &provider, "policy.allowedBackends")
}

/// `input.policy.allowedBackends ?? []`.
fn allowed_backends(input: &Js<'_>) -> Result<Value, String> {
    let allowed = input.get("policy")?.get("allowedBackends")?.to_value();
    Ok(if Js::of(&allowed).is_nullish() {
        json!([])
    } else {
        allowed
    })
}

/// `allowed.length === 0`.
fn is_empty(allowed: &Value) -> Result<bool, String> {
    Ok(Js::of(allowed)
        .get("length")?
        .strict_eq(&Js::owned(json!(0))))
}

/// Port of `disallowedBackendRefusal` (`packages/core/src/policy.ts:167`).
pub fn disallowed_backend_refusal(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let allowed = allowed_backends(&input)?;
    let alternatives = if is_empty(&allowed)? {
        "Your organisation allows no backend at all, so there is nothing to move it to — ask your admin.".to_owned()
    } else {
        let list = listed(&Js::of(&allowed))?;
        let agent = tpl(&input.get("agentName")?);
        let provider = tpl(&input.get("provider")?);
        format!(
            "Your organisation allows {list}. Point \"{agent}\" at one of those, or ask your admin to allow \"{provider}\"."
        )
    };
    let agent = tpl(&input.get("agentName")?);
    let provider = tpl(&input.get("provider")?);
    Ok(format!(
        "\"{agent}\" is bound to the \"{provider}\" backend, which is {NOT_ALLOWED_BY_YOUR_ORGANISATION}. Nothing was dispatched. {alternatives}"
    ))
}

/// Port of `bindingRefusal` (`packages/core/src/policy.ts:189`).
pub fn binding_refusal(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let allowed = allowed_backends(&input)?;
    let provider = tpl(&input.get("provider")?);
    let tail = if is_empty(&allowed)? {
        "Your organisation allows no backend at all — ask your admin before staffing anything."
            .to_owned()
    } else {
        let list = listed(&Js::of(&allowed))?;
        let provider = tpl(&input.get("provider")?);
        format!("Pick {list}, or ask your admin to allow \"{provider}\".")
    };
    Ok(format!(
        "The \"{provider}\" backend is {NOT_ALLOWED_BY_YOUR_ORGANISATION}, so this agent was not bound to it and nothing was saved. {tail}"
    ))
}

/// Port of `listed` (`packages/core/src/policy.ts:201`): "a, b and c".
fn listed(names: &Js<'_>) -> Result<String, String> {
    if names.get("length")?.strict_eq(&Js::owned(json!(1))) {
        return Ok(format!("\"{}\"", tpl(&names.get("0")?)));
    }
    let quoted: Vec<String> = names
        .array_for("map", "names")?
        .iter()
        .map(|name| format!("\"{}\"", tpl(&Js::of(name))))
        .collect();
    let (last, init) = match quoted.split_last() {
        Some((last, init)) => (last.clone(), init.join(", ")),
        None => ("undefined".to_owned(), String::new()),
    };
    Ok(format!("{init} and {last}"))
}

/// `x.toFixed(2)`: the nearest multiple of 0.01, the larger on an exact tie.
fn to_fixed_2(x: f64) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return number_to_string(x);
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let exact = format!("{:.60}", x.abs());
    let point = exact.find('.').unwrap_or(exact.len());
    let tail = exact.get(point + 3..).unwrap_or("");
    let rounded = if tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0') {
        // An exact tie, which Rust rounds to even: take the larger.
        let mut digits: Vec<u8> = exact[..point + 3]
            .bytes()
            .filter(u8::is_ascii_digit)
            .collect();
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
        let digits = String::from_utf8_lossy(&digits).into_owned();
        let (int, frac) = digits.split_at(digits.len() - 2);
        format!("{int}.{frac}")
    } else {
        format!("{:.2}", x.abs())
    };
    format!("{sign}{rounded}")
}

/// Port of `moneyLabel` for any value, as `cents < 100` and `cents / 100` read it.
fn money(cents: &Js<'_>) -> String {
    if lt(cents, &Js::owned(json!(100))) {
        return format!("{}¢", tpl(cents));
    }
    let dollars = cents.to_number() / 100.0;
    if dollars.is_finite() && dollars.fract() == 0.0 {
        format!("${}", number_to_string(dollars))
    } else {
        format!("${}", to_fixed_2(dollars))
    }
}

/// Port of `moneyLabel` (`packages/core/src/policy.ts:219`).
pub fn money_label(cents: f64) -> Result<String, String> {
    Ok(money(&Js::owned(number_value(cents))))
}

/// Port of `personBudgetLine` (`packages/core/src/policy.ts:247`).
pub fn person_budget_line(budget: Value) -> Result<String, String> {
    let budget = Js::of(&budget);
    let spent = money(&budget.get("spentCents")?);
    let ceiling = money(&budget.get("budgetCents")?);
    Ok(format!("your budget: {spent} of {ceiling} today"))
}

/// JS `ToPrimitive` for the values JSON holds: objects and arrays become their string.
fn to_primitive<'v>(v: &Js<'v>) -> Js<'v> {
    match v.kind() {
        Kind::Array(_) | Kind::Object(_) => Js::owned(Value::String(v.to_js_string())),
        _ => v.clone(),
    }
}

/// JS `a >= b`: false whenever a NaN takes part.
fn ge(a: &Js<'_>, b: &Js<'_>) -> bool {
    let (pa, pb) = (to_primitive(a), to_primitive(b));
    if let (Kind::String(x), Kind::String(y)) = (pa.kind(), pb.kind()) {
        return x >= y;
    }
    pa.to_number() >= pb.to_number()
}

/// Port of `overPersonBudget` (`packages/core/src/policy.ts:252`).
pub fn over_person_budget(budget: Value) -> Result<bool, String> {
    let budget = Js::of(&budget);
    Ok(ge(&budget.get("spentCents")?, &budget.get("budgetCents")?))
}

/// `Math.max(a, b)`: NaN wins, and `+0` beats `-0`.
fn math_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else {
        a.max(b)
    }
}

/// Port of `personBudgetAcross` (`packages/core/src/policy.ts:285`).
pub fn person_budget_across(budget_cents: f64, readings: Value) -> Result<Value, String> {
    let readings = Js::of(&readings);
    let values: Vec<f64> =
        match readings.kind() {
            Kind::Array(a) => a.iter().map(|v| Js::of(v).to_number()).collect(),
            Kind::String(_) => readings
                .as_string()
                .unwrap_or_default()
                .chars()
                .map(|c| eo_js::string_to_number(&c.to_string()))
                .collect(),
            _ => return Err(
                "TypeError: Spread syntax requires ...iterable[Symbol.iterator] to be a function"
                    .into(),
            ),
        };
    let spent = values.into_iter().fold(0.0, math_max);
    Ok(json!({ "spentCents": number_value(spent), "budgetCents": number_value(budget_cents) }))
}

/// Port of `personBudgetRefusal` (`packages/core/src/policy.ts:313`).
pub fn person_budget_refusal(budget: Value) -> Result<String, String> {
    let budget = Js::of(&budget);
    let ceiling = money(&budget.get("budgetCents")?);
    let spent = money(&budget.get("spentCents")?);
    Ok(format!(
        "{PERSON_BUDGET_REFUSAL_OPENING} {ceiling} of work a day per person, and today has reached it (spent {spent}). Nothing was dispatched for this item, and nothing else of yours will start until the day turns over or your admin raises the budget."
    ))
}

/// Port of `managedServerIds` (`packages/core/src/policy.ts:350`).
pub fn managed_server_ids(policy: Value) -> Result<Value, String> {
    let policy = Js::of(&policy);
    let servers = policy.get("mcpServers")?;
    let ids = servers
        .array_for("map", "policy.mcpServers")?
        .iter()
        .map(|server| Ok(Js::of(server).get("id")?.to_value()))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Value::Array(ids))
}

/// Port of `isManagedServer` (`packages/core/src/policy.ts:383`).
pub fn is_managed_server(policy: Value, id: String) -> Result<bool, String> {
    let policy = Js::of(&policy);
    let servers = policy.get("mcpServers")?;
    servers.some("policy.mcpServers", |server| {
        Ok(server.get("id")?.is_str(&id))
    })
}

/// Port of `unavailableServerProblem` (`packages/core/src/policy.ts:402`).
pub fn unavailable_server_problem(name: String) -> Result<String, String> {
    Ok(format!(
        "Your organisation publishes an MCP server called \"{name}\" and this machine has not installed it, because a server of your own already has that name. Rename yours and it arrives on the next sync — or ask your admin to rename theirs. Until then your agents are served your version, not your organisation's."
    ))
}

/// Port of `managedServerRefusal` (`packages/core/src/policy.ts:428`).
pub fn managed_server_refusal(name: String) -> Result<String, String> {
    Ok(format!(
        "\"{name}\" was published by your organisation, so how it is reached is not editable here — a local change would be undone by the next sync, and until then this machine would be running something the name does not describe. You can still switch it off for this machine, and you can still set your own values for the variables it needs. Ask your admin to change the definition."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_prints_as_js() {
        assert_eq!(money_label(42.0).unwrap(), "42¢");
        assert_eq!(money_label(300.0).unwrap(), "$3");
        assert_eq!(money_label(1234.0).unwrap(), "$12.34");
        assert_eq!(money_label(f64::NAN).unwrap(), "$NaN");
        assert_eq!(money_label(-0.0).unwrap(), "0¢");
    }

    #[test]
    fn to_fixed_takes_the_larger_on_a_tie() {
        assert_eq!(to_fixed_2(1.125), "1.13");
        assert_eq!(to_fixed_2(1.005), "1.00");
        assert_eq!(to_fixed_2(9.995), "9.99");
        assert_eq!(to_fixed_2(99.875), "99.88");
        assert_eq!(to_fixed_2(-0.001), "-0.00");
        assert_eq!(to_fixed_2(1.0e21), "1e+21");
    }

    #[test]
    fn absent_list_allows_everything() {
        assert!(backend_allowed(json!({ "allowedBackends": null }), "codex".into()).unwrap());
        assert!(
            !backend_allowed(json!({ "allowedBackends": ["claude"] }), "codex".into()).unwrap()
        );
        assert!(backend_allowed(json!({}), "codex".into()).is_err());
    }

    #[test]
    fn lists_read_as_prose() {
        assert_eq!(
            listed(&Js::owned(json!(["a", "b", "c"]))).unwrap(),
            "\"a\", \"b\" and \"c\""
        );
        assert_eq!(listed(&Js::owned(json!(["a"]))).unwrap(), "\"a\"");
    }
}
