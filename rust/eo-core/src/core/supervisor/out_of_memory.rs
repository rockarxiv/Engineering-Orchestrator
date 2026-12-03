//! `outOfMemory.ts` (EO-738, ARCHITECTURE.md, "Guardrails"): a run that ran out of memory, in
//! words, and the supervisor's half around it — whether a run that ended badly ran out
//! (`ranOutOfMemory`, `moduleRanOutOfMemory`), where its limit came from (`outOfMemoryLimit`), and
//! the stop itself (`endOutOfMemory`): `failed`, not an attempt, and the item parked asking.
//!
//! `isOutOfMemoryStop` is `run_supervisor::is_out_of_memory_stop`, which the attempt count
//! already reads.

use serde_json::{Value, json};

use super::run_supervisor::{OUT_OF_MEMORY_PREFIX, Supervisor, opt_text, text};
use crate::core::store::Outcome;

/// `value.toLocaleString("en-US")` for a number: grouped thousands, at most three fraction digits.
pub fn en_us_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "∞" } else { "-∞" }.to_owned();
    }
    let rounded = (value.abs() * 1000.0).round() / 1000.0;
    let fixed = format!("{rounded:.3}");
    let (whole, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let fraction = fraction.trim_end_matches('0');
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let sign = if value < 0.0 && rounded != 0.0 {
        "-"
    } else {
        ""
    };
    if fraction.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{fraction}")
    }
}

/// `isOutOfMemoryStop(error)`: whether a run's `error` is the out-of-memory stop — a run that is
/// not an attempt.
pub fn is_out_of_memory_stop(error: Option<&str>) -> bool {
    error.is_some_and(|error| error.starts_with(OUT_OF_MEMORY_PREFIX))
}

/// `outOfMemoryStop(report, who, limit)`: the sentence a run that ran out of memory stops with.
/// `report` is a `RunOutOfMemory`; `limit` is `{ setting, totalMb, globalConcurrency }`, `setting`
/// `null` where the limit is EO's default for this machine.
pub fn out_of_memory_stop(report: &Value, who: &str, limit: &Value) -> String {
    let mb = |value: &Value| format!("{} MB", en_us_number(value.as_f64().unwrap_or(f64::NAN)));
    let cause = match report.get("limitReached").and_then(Value::as_bool) {
        Some(true) => format!(
            "{who} reached the run's memory limit of {}",
            mb(&report["memoryMaxMb"])
        ),
        Some(false) => format!("this machine ran out of memory while {who} was running"),
        None => format!("{who} ran out of memory"),
    };
    let killed = &report["killed"];
    let pid = killed
        .get("pid")
        .map(js_text)
        .unwrap_or_else(|| "undefined".to_owned());
    let name = text(killed, "name");
    let killed_words = if killed.is_null() {
        "a process in the run that EO could not identify".to_owned()
    } else {
        match opt_text(killed, "how") {
            Some("kernel") => format!("`{name}` (process {pid})"),
            Some("ranked") => format!(
                "a process in the run — most likely `{name}` (process {pid}), the one the kernel ranked first when EO last looked"
            ),
            _ => format!(
                "a process in the run — most likely `{name}` (process {pid}), the one the run started with, since the run ended before EO could look inside it"
            ),
        }
    };
    let source = if limit["setting"].is_null() {
        format!(
            "EO's default for this machine: three quarters of its {}, shared across a concurrency of {}",
            mb(&limit["totalMb"]),
            js_text(&limit["globalConcurrency"])
        )
    } else {
        "set on the Guardrails screen".to_owned()
    };
    format!(
        "{OUT_OF_MEMORY_PREFIX} {cause}, and the kernel killed {killed_words}. Only this run's processes were stopped; EO and every other run carried on.\n\n\
         The run memory limit is {} ({source}). This was not counted as an attempt, and EO has not tried again, because the same work would run into the same limit. \
         Lower the concurrency, raise the run memory limit on the Guardrails screen, or fix what grew — then reply to try again.",
        mb(&report["memoryMaxMb"])
    )
}

/// `String(value)` for a number or a text, as a template literal prints it.
fn js_text(value: &Value) -> String {
    match value {
        Value::Number(_) => {
            crate::ported::js::number(crate::ported::js::to_number(value)).to_string()
        }
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A `RunOutOfMemory` as the TypeScript's `RunScopes` hands it over.
pub fn report_json(report: &eo_process::run_scope::RunOutOfMemory) -> Value {
    json!({
        "runId": report.run_id,
        "unit": report.unit,
        "memoryMaxMb": report.memory_max_mb,
        "limitReached": report.limit_reached,
        "killed": report.killed.as_ref().map(|killed| json!({
            "pid": killed.pid,
            "name": killed.name,
            "how": killed.how.name(),
        })),
    })
}

impl Supervisor {
    /// `ranOutOfMemory(runId)`: whether a run that ended badly ran out of memory — the provider
    /// host's scopes for an agent's run, then the core's own for a module host's. Never throws: a
    /// question nothing could answer is a run that failed the ordinary way.
    pub(crate) async fn ran_out_of_memory(&self, run_id: &str) -> Option<Value> {
        if let Ok(providers) = self.providers() {
            let report = providers.context.client.out_of_memory(run_id).await;
            if !report.is_null() {
                return Some(report);
            }
        }
        eo_process::run_scope::run_scopes()
            .out_of_memory(run_id)
            .await
            .map(|report| report_json(&report))
    }

    /// `moduleRanOutOfMemory(outcome, runId)`: asked only of a module that ran and failed.
    pub(crate) async fn module_ran_out_of_memory(
        &self,
        outcome: &Value,
        run_id: &str,
    ) -> Option<Value> {
        if outcome["ok"] == true {
            return None;
        }
        self.ran_out_of_memory(run_id).await
    }

    /// `outOfMemoryLimit()`: where the limit an out-of-memory run was held to came from.
    pub(crate) fn out_of_memory_limit(&self) -> Outcome<Value> {
        let guards = self.read_guards()?;
        let limits = self.limits()?;
        Ok(json!({
            "setting": guards.get("runMemoryMaxMb").cloned().unwrap_or(Value::Null),
            "totalMb": eo_process::run_scope::machine_memory_mb(),
            "globalConcurrency": limits["globalConcurrency"],
        }))
    }

    /// `outOfMemoryReason(report, agent, action)`: the agent by name, or the module step by its
    /// action.
    pub(crate) fn out_of_memory_reason(
        &self,
        report: &Value,
        agent: Option<&Value>,
        action: &str,
    ) -> Outcome<String> {
        let who = match agent.and_then(|agent| opt_text(agent, "name")) {
            Some(name) => name.to_owned(),
            None => format!("\"{action}\""),
        };
        Ok(out_of_memory_stop(
            report,
            &who,
            &self.out_of_memory_limit()?,
        ))
    }

    /// `endOutOfMemory(runId, item, agent, action, threadId, report)`: the run `failed` with the
    /// sentence in its error (so not an attempt), and the item parked as a guard parks it.
    pub(crate) fn end_out_of_memory(
        &self,
        run_id: &str,
        item: &Value,
        agent: Option<&Value>,
        action: &str,
        thread_id: Option<&str>,
        report: &Value,
    ) -> Outcome<()> {
        let reason = self.out_of_memory_reason(report, agent, action)?;
        let mut patch = json!({ "status": "failed", "error": reason, "endedAt": self.now() });
        if let Some(thread) = thread_id {
            patch["threadId"] = json!(thread);
        }
        self.update_run(run_id, patch)?;
        self.announce_run(run_id, text(item, "id"), "failed");
        let row = self.get_run(run_id)?;
        let initiation = match row.as_ref().and_then(|row| opt_text(row, "initiationId")) {
            Some(initiation) => initiation.to_owned(),
            None => self.workflow_initiation_id(item, action)?,
        };
        let attempt = row
            .as_ref()
            .and_then(|row| row.get("attempt"))
            .and_then(Value::as_u64)
            .unwrap_or(1);
        self.seams.guards.refuse_dispatch(json!({
            "item": item,
            "agent": agent.cloned().unwrap_or(Value::Null),
            "action": action,
            "reason": reason,
            "initiationId": initiation,
            "attempt": attempt,
        }));
        Ok(())
    }
}
