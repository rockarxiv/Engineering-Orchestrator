//! The Rust port of `packages/core/src/placement.ts`: where a job may run, and why not.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, number_to_string};
use serde_json::{Value, json};

// recorded-literal: the constant ASK_YOUR_ADMIN from @eo/core
const ASK_YOUR_ADMIN: &str = "Ask your admin.";

const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0 * MINUTE;
const DAY: f64 = 24.0 * HOUR;

/// `${value}` in a template literal.
fn text(value: &Js<'_>) -> String {
    value.to_js_string()
}

fn label(r#where: &Js<'_>) -> String {
    if r#where.is_str("device") {
        "this machine".into()
    } else {
        "organisation server".into()
    }
}

fn against<'v>(placement: &'v Js<'_>, r#where: &Js<'_>) -> Result<Js<'v>, String> {
    if r#where.is_str("server") {
        placement.get("machineBound")
    } else {
        placement.get("serverBound")
    }
}

fn allows(placement: &Js<'_>, r#where: &Js<'_>) -> Result<bool, String> {
    let reasons = against(placement, r#where)?;
    Ok(reasons.get("length")?.strict_eq(&Js::owned(json!(0))))
}

/// `reasons.map((reason) => `${prefix}${reason.line} ${reason.fix}`)`.
fn reason_lines(reasons: &Js<'_>, prefix: &str) -> Result<Vec<String>, String> {
    reasons
        .array_for("map", "reasons")?
        .iter()
        .map(|reason| {
            let reason = Js::of(reason);
            let line = text(&reason.get("line")?);
            let fix = text(&reason.get("fix")?);
            Ok(format!("{prefix}{line} {fix}"))
        })
        .collect()
}

/// Port of `runsOnLabel` (`packages/core/src/placement.ts:76`).
pub fn runs_on_label(r#where: Value) -> Result<String, String> {
    Ok(label(&Js::of(&r#where)))
}

/// Port of `reasonsAgainst` (`packages/core/src/placement.ts:142`).
pub fn reasons_against(placement: Value, r#where: Value) -> Result<Value, String> {
    Ok(against(&Js::of(&placement), &Js::of(&r#where))?.to_value())
}

/// Port of `placementAllows` (`packages/core/src/placement.ts:147`).
pub fn placement_allows(placement: Value, r#where: Value) -> Result<bool, String> {
    allows(&Js::of(&placement), &Js::of(&r#where))
}

/// Port of `placementStranded` (`packages/core/src/placement.ts:160`).
pub fn placement_stranded(placement: Value) -> Result<bool, String> {
    let placement = Js::of(&placement);
    let device = Value::from("device");
    let server = Value::from("server");
    Ok(!allows(&placement, &Js::of(&device))? && !allows(&placement, &Js::of(&server))?)
}

/// Port of `placementReason` (`packages/core/src/placement.ts:200`).
pub fn placement_reason(input: Value) -> Result<Value, String> {
    let input = Js::of(&input);
    let step_name = input.get("stepName")?;
    let step = if step_name.is_null() {
        "This job".to_string()
    } else {
        format!("\"{}\"", text(&step_name))
    };
    let detail = input.get("detail")?;
    let r#where = if detail.is_nullish() {
        None
    } else {
        Some(text(&detail))
    };
    let kind = input.get("kind")?;
    let subject = text(&input.get("subject")?);

    let (line, fix) = match kind.as_string().as_deref() {
        Some("personal-login") => (
            format!(
                "{step} runs on \"{subject}\", which is signed in to {} with a personal login.",
                r#where.as_deref().unwrap_or("its backend")
            ),
            format!(
                "A personal login belongs to this machine and the organisation server has no copy of it. \
                 Bind \"{subject}\" to a backend your organisation allows an API key for, and this clears."
            ),
        ),
        Some("personal-secret") => (
            format!("{step} reads {subject}, a secret set on this machine."),
            format!(
                "The organisation server has no value for {subject}, so the step would run without it. {ASK_YOUR_ADMIN}"
            ),
        ),
        Some("local-workspace") => (
            format!(
                "{step} works in \"{subject}\"{}, which is a folder on this machine.",
                r#where.map_or(String::new(), |w| format!(" ({w})"))
            ),
            "The organisation server has no copy of it. Point the step at a workspace that needs no disk, \
             or leave this job on this machine."
                .to_string(),
        ),
        Some("local-mcp-server") => (
            format!(
                "{step} is served the \"{subject}\" MCP server, which is configured on this machine only."
            ),
            format!(
                "The organisation server has no definition of \"{subject}\" to serve. {ASK_YOUR_ADMIN}"
            ),
        ),
        Some("organisation-secret") => (
            format!("{step} reads {subject}, a secret your organisation set."),
            format!(
                "Your organisation's credential runs where your organisation keeps it — a module is handed its secrets as \
                 environment variables, and an agent with a shell can read them. {ASK_YOUR_ADMIN}"
            ),
        ),
        Some("organisation-mcp-server") => (
            format!(
                "{step} is served \"{subject}\", which your organisation publishes and this machine has not installed."
            ),
            format!("The organisation server serves it and this one does not. {ASK_YOUR_ADMIN}"),
        ),
        // A watch job (EO-753): its intake runs the module on this machine,
        // while EO is open, and the organisation server runs no intake check.
        Some("watch-intake") => (
            format!(
                "{step} is a watch intake: it runs \"{subject}\" on this machine to find work."
            ),
            "A watch intake runs its module on this machine, so the job stays here.".to_string(),
        ),
        _ => return Ok(eo_js::undefined_value()),
    };
    Ok(json!({
        "kind": kind.to_value(),
        "subject": input.get("subject")?.to_value(),
        "stepName": step_name.to_value(),
        "line": line,
        "fix": fix,
    }))
}

/// Port of `placementRefusal` (`packages/core/src/placement.ts:271`).
pub fn placement_refusal(placement: Value, r#where: Value) -> Result<String, String> {
    let (placement, r#where) = (Js::of(&placement), Js::of(&r#where));
    let reasons = against(&placement, &r#where)?;
    if reasons.get("length")?.strict_eq(&Js::owned(json!(0))) {
        return Ok(String::new());
    }
    Ok(format!(
        "This job cannot run on {}, so nothing was saved. {}",
        label(&r#where),
        reason_lines(&reasons, "")?.join(" ")
    ))
}

/// Port of `placementSummary` (`packages/core/src/placement.ts:290`).
pub fn placement_summary(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let placement = input.get("placement")?;
    let r#where = input.get("where")?;
    let reasons = against(&placement, &r#where)?;
    let place = label(&input.get("where")?);
    if reasons.get("length")?.strict_eq(&Js::owned(json!(0))) {
        return Ok(format!(
            "\"{}\" can run on {place}.",
            text(&input.get("jobName")?)
        ));
    }
    let head = format!(
        "\"{}\" cannot run on {place}.",
        text(&input.get("jobName")?)
    );
    let mut lines = vec![head];
    lines.extend(reason_lines(&reasons, "• ")?);
    Ok(lines.join("\n"))
}

/// Port of `jobMachineLine` (`packages/core/src/placement.ts:332`).
pub fn job_machine_line(machine: Value, now: f64) -> Result<String, String> {
    let machine = Js::of(&machine);
    let name = text(&machine.get("name")?);
    Ok(format!(
        "Runs while EO is open on {name} · {}",
        last_online(&machine.get("lastSeenAt")?, now)
    ))
}

/// `Math.max(0, x)`: NaN wins.
fn max0(x: f64) -> f64 {
    if x.is_nan() { x } else { x.max(0.0) }
}

fn last_online(last_seen_at: &Js<'_>, now: f64) -> String {
    if last_seen_at.is_null() {
        return "never online".into();
    }
    let elapsed = max0(now - last_seen_at.to_number());
    if elapsed < 5.0 * MINUTE {
        return "online now".into();
    }
    let (unit, suffix) = if elapsed < HOUR {
        (MINUTE, "m")
    } else if elapsed < DAY {
        (HOUR, "h")
    } else {
        (DAY, "d")
    };
    format!(
        "last online {}{suffix} ago",
        number_to_string((elapsed / unit).floor())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_reasons() {
        assert_eq!(runs_on_label(json!("device")).unwrap(), "this machine");
        assert_eq!(runs_on_label(json!(null)).unwrap(), "organisation server");
        let p = json!({ "runsOn": "device", "machineBound": [{ "line": "L", "fix": "F" }], "serverBound": [] });
        assert!(!placement_allows(p.clone(), json!("server")).unwrap());
        assert!(placement_allows(p.clone(), json!("device")).unwrap());
        assert!(!placement_stranded(p.clone()).unwrap());
        assert_eq!(
            placement_refusal(p.clone(), json!("server")).unwrap(),
            "This job cannot run on organisation server, so nothing was saved. L F"
        );
        assert!(placement_refusal(json!({ "machineBound": "x" }), json!("server")).is_err());
    }

    #[test]
    fn reason_words() {
        let r = placement_reason(
            json!({ "kind": "local-workspace", "subject": "w", "stepName": null, "detail": "/p" }),
        )
        .unwrap();
        assert_eq!(
            r["line"],
            json!("This job works in \"w\" (/p), which is a folder on this machine.")
        );
        assert!(eo_js::Js::of(&placement_reason(json!({ "kind": 1 })).unwrap()).is_undefined());
        assert!(placement_reason(json!(null)).is_err());
    }

    #[test]
    fn machine_lines() {
        let m = json!({ "name": "Mac", "lastSeenAt": 0 });
        assert_eq!(
            job_machine_line(m.clone(), 1000.0).unwrap(),
            "Runs while EO is open on Mac · online now"
        );
        assert_eq!(
            job_machine_line(m.clone(), 3.0 * HOUR).unwrap(),
            "Runs while EO is open on Mac · last online 3h ago"
        );
        assert_eq!(
            job_machine_line(m, f64::NAN).unwrap(),
            "Runs while EO is open on Mac · last online NaNd ago"
        );
        assert_eq!(
            job_machine_line(json!({ "name": "M", "lastSeenAt": null }), 1.0).unwrap(),
            "Runs while EO is open on M · never online"
        );
    }
}
