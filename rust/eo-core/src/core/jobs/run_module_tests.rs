//! `runModuleTests(launcher, request)` (`modules/runModuleTests.ts`, EO-352, EO-353): a module's
//! test cases, each in a module host of its own in test mode, one after another, and the line and
//! branch coverage they reached together.
//!
//! Test mode spawns nothing, posts nothing and reads no secrets: the host runs the case against a
//! scripted `ctx` with the module's time faked. So the host is started bare, as the TypeScript
//! starts it — `hostEnv` and `SystemRoot` on Windows, no `PATH`, no run scope, no reads on fd 6 —
//! in a scratch directory of its own, removed when the case ends. What it says on fd 3 (output,
//! scripted execs, a shorter time limit) is the case's output; what it signs on fd 4 is the
//! verdict, trusted only under the nonce this run gave it.

use std::ffi::OsString;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use super::run_module::{
    DEFAULT_MODULE_TIMEOUT_MS, Heard, KILL_GRACE_MS, Launcher, MAX_ATTACH_PATHS, MAX_COMMENT_CHARS,
    MAX_COMMENTS_PER_RUN, MAX_CREATIONS_PER_RUN, MAX_OPTION_CHARS, MAX_OPTIONS, drain, random_uuid,
    spawn_message, system_root_env, tail16,
};
use crate::core::channels::modules::coverage::{Function, as_coverage, module_coverage};
use crate::core::timers::{Sleep, Timers};

/// `MAX_CASE_OUTPUT_CHARS`: what a case's output keeps, its end.
const MAX_CASE_OUTPUT_CHARS: usize = 20_000;

/// `MAX_CHANNEL_CHARS`: what fd 3's unfinished line and fd 4 may hold.
const MAX_CHANNEL_CHARS: usize = 5_000_000;

/// `MAX_TIMER_MS`: `setTimeout`'s ceiling.
const MAX_TIMER_MS: f64 = 2_147_483_647.0;

/// `Date.now()`, from whichever clock the run is on.
pub type Now = Rc<dyn Fn() -> i64>;

/// `limitFailure(ms)`.
fn limit_failure(ms: f64) -> String {
    format!(
        "This case did not finish within the module's time limit of {}, so EO stopped it.",
        core_limits_rs::port::describe_duration(ms).unwrap_or_default()
    )
}

fn sleep_for(timers: &Arc<dyn Timers>, ms: f64) -> Sleep {
    timers.sleep(ms.clamp(0.0, MAX_TIMER_MS) as u64)
}

/// `signedReport()`: the first line of fd 4 framed with this run's nonce whose payload says
/// whether the case passed: `(passed, failure, coverage)`.
fn signed_report(result: &str, nonce: &str) -> Option<(bool, Option<String>, Value)> {
    for line in result.split('\n') {
        if crate::ported::js_trim(line).is_empty() {
            continue;
        }
        let Ok(framed) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if framed.get("nonce").and_then(Value::as_str) != Some(nonce) {
            continue;
        }
        let Some(payload) = framed
            .get("payload")
            .filter(|payload| payload.is_object() || payload.is_array())
        else {
            continue;
        };
        let Some(passed) = payload.get("passed").and_then(Value::as_bool) else {
            continue;
        };
        return Some((
            passed,
            payload
                .get("failure")
                .and_then(Value::as_str)
                .map(str::to_owned),
            payload.get("coverage").cloned().unwrap_or(Value::Null),
        ));
    }
    None
}

/// What fd 3 says, line by line, as the case's output.
fn heard_line(line: &str, say: &mut dyn FnMut(&str), rearm: &mut dyn FnMut(f64)) {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        say(&format!("{line}\n"));
        return;
    };
    let template = |value: Option<&Value>| crate::core::roles::template(value);
    match event.get("type").and_then(Value::as_str) {
        Some("output") => {
            if let Some(text) = event.get("text").and_then(Value::as_str) {
                say(text);
            }
        }
        Some("exec") => {
            let args = match event.get("args") {
                None | Some(Value::Null) => String::new(),
                Some(Value::Array(args)) => args
                    .iter()
                    .map(|arg| match arg {
                        Value::Null => String::new(),
                        other => template(Some(other)),
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                Some(other) => template(Some(other)),
            };
            say(&format!(
                "$ {} {args} (scripted)\n",
                template(event.get("bin"))
            ));
        }
        Some("limit") => {
            if let Some(ms) = event.get("ms").and_then(Value::as_f64)
                && ms.is_finite()
                && ms > 0.0
            {
                rearm(ms);
            }
        }
        _ => {}
    }
}

/// The Node to start a case's host with, by its path: the TypeScript starts it as
/// `process.execPath`, and a case's host has no PATH of its own to look a bare name up on, so a
/// bare `node` (the core's default where nothing names one) is found on the core's own PATH.
fn node_program(node: &std::ffi::OsStr) -> OsString {
    let named = std::path::Path::new(node);
    if named.components().count() != 1 {
        return node.to_owned();
    }
    let windows = eo_process::Platform::current() == eo_process::Platform::Win32;
    std::env::var_os("PATH")
        .and_then(|path| {
            std::env::split_paths(&path).find_map(|directory| {
                let candidate = directory.join(named);
                if candidate.is_file() {
                    return Some(candidate);
                }
                let executable = candidate.with_extension("exe");
                (windows && executable.is_file()).then_some(executable)
            })
        })
        .map_or_else(|| node.to_owned(), std::path::PathBuf::into_os_string)
}

/// `runCase(launcher, request, test)`: one case's result, and the coverage it reported.
async fn run_case(
    launcher: &Launcher,
    module: &Value,
    test: &Value,
    timeout_ms: f64,
    timers: &Arc<dyn Timers>,
    now: &Now,
) -> (Value, Option<Vec<Function>>) {
    let started = now();
    let test_id = test.get("id").cloned().unwrap_or(Value::Null);
    let description = test.get("description").cloned().unwrap_or(Value::Null);
    let mut output = String::new();
    let say = |output: &mut String, text: &str| {
        let joined = std::mem::take(output) + text;
        *output = tail16(joined, MAX_CASE_OUTPUT_CHARS);
    };
    let failure = |reason: String, output: String| {
        (
            json!({
                "testId": test_id,
                "description": description,
                "passed": false,
                "failure": reason,
                "durationMs": now() - started,
                "output": output,
            }),
            None,
        )
    };

    let nonce = match random_uuid() {
        Ok(nonce) => nonce,
        Err(error) => {
            return failure(
                format!("The module host could not be started: {error}"),
                output,
            );
        }
    };
    let directory = match super::module_host::make_temp_dir("eo-module-test-")
        .and_then(std::fs::canonicalize)
    {
        Ok(directory) => directory,
        Err(error) => {
            return failure(
                format!("The module host could not be started: {error}"),
                output,
            );
        }
    };

    // `{ ...launcher.hostEnv, ...systemRootEnv(…) }`, and nothing else.
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    let mut set = |name: &str, value: &str| {
        env.retain(|(held, _)| held.as_os_str() != std::ffi::OsStr::new(name));
        env.push((OsString::from(name), OsString::from(value)));
    };
    for (name, value) in &launcher.host_env {
        set(name, value);
    }
    if let Some((name, value)) = system_root_env() {
        set(&name, &value);
    }
    let args = vec![launcher.host_path.clone().into_os_string()];
    let program = node_program(&launcher.node);
    let spawned = eo_process::spawn_with_pipes(&eo_process::PipedCommand {
        program: &program,
        args: &args,
        env: &env,
        cwd: &directory,
        extra: 2,
        detached: false,
    });
    let mut spawned = match spawned {
        Ok(spawned) => spawned,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&directory);
            return failure(
                format!(
                    "The module host could not be started: {}",
                    spawn_message(&launcher.node, &error)
                ),
                output,
            );
        }
    };
    let pid = spawned.child.id();
    let (heard, mut hearing) = mpsc::unbounded_channel();
    let mut extra = std::mem::take(&mut spawned.extra).into_iter();
    let (Some(fd3), Some(fd4)) = (extra.next(), extra.next()) else {
        if let Some(pid) = pid {
            eo_process::kill_tree::kill_tree(pid);
        }
        let _ = std::fs::remove_dir_all(&directory);
        return failure(
            "The module host could not be started: its descriptors were not made".to_owned(),
            output,
        );
    };
    drain(spawned.stdout, heard.clone(), Some(Heard::Stdout));
    drain(spawned.stderr, heard.clone(), Some(Heard::Stderr));
    drain(fd3, heard.clone(), Some(Heard::Transcript));
    drain(fd4, heard.clone(), Some(Heard::Result));
    let mut child = spawned.child;
    let exited = heard.clone();
    tokio::task::spawn_local(async move {
        let _ = child.wait().await;
        let _ = exited.send(Heard::Exited);
    });

    let manifest = module.get("manifest").cloned().unwrap_or(Value::Null);
    let mut request = serde_json::Map::new();
    request.insert("mode".into(), json!("test"));
    request.insert("nonce".into(), json!(nonce));
    request.insert(
        "code".into(),
        module.get("code").cloned().unwrap_or(Value::Null),
    );
    if let Some(needs) = manifest.get("needs") {
        request.insert("needs".into(), needs.clone());
    }
    request.insert("watch".into(), Value::Bool(manifest["watch"] == true));
    request.insert(
        "entryCheck".into(),
        Value::Bool(manifest["entryCheck"] == true),
    );
    if let Some(inputs) = manifest.get("inputs") {
        request.insert("inputs".into(), inputs.clone());
    }
    request.insert(
        "caseSource".into(),
        test.get("source").cloned().unwrap_or(Value::Null),
    );
    request.insert(
        "comments".into(),
        json!({ "maxPerRun": MAX_COMMENTS_PER_RUN, "maxChars": MAX_COMMENT_CHARS }),
    );
    request.insert(
        "attachments".into(),
        json!({ "maxPaths": MAX_ATTACH_PATHS }),
    );
    request.insert(
        "creations".into(),
        json!({ "maxPerRun": MAX_CREATIONS_PER_RUN }),
    );
    request.insert(
        "options".into(),
        json!({ "max": MAX_OPTIONS, "maxChars": MAX_OPTION_CHARS }),
    );
    request.insert("timeoutMs".into(), crate::ported::js::number(timeout_ms));
    let mut stdin = spawned.stdin;
    let handoff = heard.clone();
    tokio::task::spawn_local(async move {
        let text = Value::Object(request).to_string();
        let written = match stdin.write_all(text.as_bytes()).await {
            Ok(()) => stdin.shutdown().await,
            Err(error) => Err(error),
        };
        if let Err(error) = written {
            let message = format!("write {}", eo_process::sys::error_code(&error));
            let _ = handoff.send(Heard::Handoff(message));
        }
    });
    drop(heard);

    // `close`: the process gone and its four descriptors at their end.
    let deadline = started as f64 + timeout_ms;
    let mut watchdog = sleep_for(timers, timeout_ms);
    let mut run_watchdog: Sleep = Box::pin(std::future::pending());
    let mut run_limit: Option<f64> = None;
    let mut stopped_at: Option<f64> = None;
    let mut transcript = String::new();
    let mut result = String::new();
    let mut handoff_failure: Option<String> = None;
    let mut ended = 0;
    let mut gone = false;
    let mut grace: Sleep = Box::pin(std::future::pending());
    let mut graced = false;
    let kill = |stopped_at: &mut Option<f64>, ms: f64, grace: &mut Sleep, graced: &mut bool| {
        stopped_at.get_or_insert(ms);
        if let Some(pid) = pid {
            eo_process::kill_tree::kill_tree(pid);
        }
        if !*graced {
            *grace = sleep_for(timers, KILL_GRACE_MS as f64);
            *graced = true;
        }
    };
    loop {
        tokio::select! {
            heard = hearing.recv() => match heard {
                None => break,
                Some(Heard::Stdout(bytes) | Heard::Stderr(bytes)) => {
                    say(&mut output, &String::from_utf8_lossy(&bytes));
                }
                Some(Heard::Result(bytes)) => {
                    let joined = std::mem::take(&mut result) + &String::from_utf8_lossy(&bytes);
                    result = tail16(joined, MAX_CHANNEL_CHARS);
                }
                Some(Heard::Transcript(bytes)) => {
                    transcript.push_str(&String::from_utf8_lossy(&bytes));
                    let mut lines: Vec<String> =
                        transcript.split('\n').map(str::to_owned).collect();
                    let rest = lines.pop().unwrap_or_default();
                    transcript = tail16(rest, MAX_CHANNEL_CHARS);
                    let mut limit: Option<f64> = None;
                    for line in lines {
                        if crate::ported::js_trim(&line).is_empty() {
                            continue;
                        }
                        heard_line(
                            &line,
                            &mut |text| say(&mut output, text),
                            &mut |ms| limit = Some(ms),
                        );
                        // `rearm(ms)`: the watchdog for the shorter limit, where it is shorter
                        // than what is left of the module's own.
                        if let Some(ms) = limit.take() {
                            run_limit = None;
                            run_watchdog = Box::pin(std::future::pending());
                            if ms < deadline - now() as f64 {
                                run_limit = Some(ms);
                                run_watchdog = sleep_for(timers, ms);
                            }
                        }
                    }
                }
                Some(Heard::Ended) => ended += 1,
                Some(Heard::Exited) => gone = true,
                Some(Heard::Handoff(message)) => {
                    handoff_failure.get_or_insert(message);
                }
                Some(Heard::Cancelled) => {}
            },
            () = &mut watchdog, if stopped_at.is_none() => {
                kill(&mut stopped_at, timeout_ms, &mut grace, &mut graced);
            },
            () = &mut run_watchdog, if run_limit.is_some() && stopped_at.is_none() => {
                let ms = run_limit.unwrap_or(timeout_ms);
                kill(&mut stopped_at, ms, &mut grace, &mut graced);
            },
            () = &mut grace, if graced => break,
        }
        if gone && ended >= 4 {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&directory);

    if let Some((passed, failure_said, coverage)) = signed_report(&result, &nonce) {
        let passed = passed && failure_said.is_none();
        let failure = if passed {
            Value::Null
        } else {
            Value::String(
                failure_said.unwrap_or_else(|| "The case failed without saying why.".to_owned()),
            )
        };
        return (
            json!({
                "testId": test_id,
                "description": description,
                "passed": passed,
                "failure": failure,
                "durationMs": now() - started,
                "output": output,
            }),
            as_coverage(&coverage),
        );
    }
    let reason = if let Some(ms) = stopped_at {
        limit_failure(ms)
    } else if let Some(failure) = handoff_failure {
        format!(
            "EO could not hand this case to the module host, which exited before reading it: {failure}"
        )
    } else {
        "The module host ended without reporting on this case.".to_owned()
    };
    failure(reason, output)
}

/// `runModuleTests(launcher, { module, tests, timeoutMs })`: `ModuleTestRun`, each case run in
/// order in a host of its own.
pub async fn run_module_tests(
    launcher: &Launcher,
    module: &Value,
    tests: &[Value],
    timeout_ms: Option<f64>,
    timers: Arc<dyn Timers>,
    now: Now,
) -> Value {
    let timeout_ms = timeout_ms.unwrap_or(DEFAULT_MODULE_TIMEOUT_MS);
    let ran_at = now();
    let mut cases = Vec::new();
    let mut reports = Vec::new();
    for test in tests {
        let (result, coverage) = run_case(launcher, module, test, timeout_ms, &timers, &now).await;
        cases.push(result);
        if let Some(coverage) = coverage {
            reports.push(coverage);
        }
    }
    let code = module
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    json!({
        "ranAt": ran_at,
        "cases": cases,
        "coverage": module_coverage(code, &reports),
    })
}
