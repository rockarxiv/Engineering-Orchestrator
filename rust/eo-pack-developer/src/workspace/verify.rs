//! `workspace/verify.ts` (G-02, rust/W8.md P1b): the mechanical verification of what an
//! implementer claims, before the item may move to review — the branch has commits, the worktree
//! is clean, it rebases onto its target, and the repository's own test, lint and build commands
//! pass — stopped at the first step that fails, and the engine's comment that says so.
//!
//! The check commands run through `eo_process::run_command`, the port of `runCommand.ts` (a shell,
//! its own process group, the tail of its output kept).

use std::time::Duration;

use serde_json::{Map, Value, json};

use super::git;
use super::worktrees::{
    WorktreeConfig, branch_name_for, default_worktree_root, without_repository_index,
    worktree_path_for,
};

/// `DEFAULT_CHECK_TIMEOUT_MINUTES` (`@eo/core`).
pub const DEFAULT_CHECK_TIMEOUT_MINUTES: f64 = 10.0;

/// `DEFAULT_CHECK_TIMEOUT_MS`.
pub const DEFAULT_CHECK_TIMEOUT_MS: f64 = DEFAULT_CHECK_TIMEOUT_MINUTES * 60.0 * 1000.0;

/// `DEFAULT_MAX_OUTPUT_CHARS`.
pub const DEFAULT_MAX_OUTPUT_CHARS: usize = 20_000;

/// `CheckCommands`.
#[derive(Debug, Clone, Default)]
pub struct CheckCommands {
    pub test: Option<String>,
    pub lint: Option<String>,
    pub build: Option<String>,
}

/// `VerifyOptions`.
#[derive(Debug, Clone, Default)]
pub struct VerifyOptions {
    pub timeout_ms: Option<f64>,
    pub max_output_chars: Option<usize>,
    pub rebase_target: Option<String>,
    pub base_ref: Option<String>,
    pub branch: Option<String>,
    pub base_label: Option<String>,
    pub no_rebase: Option<String>,
}

/// One `VerificationStep`, in the order of its fields as the TypeScript writes them.
fn step(name: &str, ok: bool, detail: String) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("name".into(), json!(name));
    fields.insert("ok".into(), json!(ok));
    fields.insert("detail".into(), json!(detail));
    fields
}

fn with_output(mut step: Map<String, Value>, output: String) -> Map<String, Value> {
    step.insert("output".into(), json!(output));
    step
}

/// `fail(steps, step)`: `{ ok: false, steps, failedStep }`.
fn fail(mut steps: Vec<Value>, failed: Map<String, Value>) -> Value {
    let name = failed["name"].clone();
    steps.push(Value::Object(failed));
    json!({ "ok": false, "steps": steps, "failedStep": name })
}

/// `verifyImplementation(config, itemKey, commands, options)`: a `VerificationResult`.
pub async fn verify_implementation(
    config: &WorktreeConfig,
    item_key: &str,
    commands: &CheckCommands,
    options: &VerifyOptions,
) -> Value {
    let timeout_ms = options.timeout_ms.unwrap_or(DEFAULT_CHECK_TIMEOUT_MS);
    let max_output_chars = options.max_output_chars.unwrap_or(DEFAULT_MAX_OUTPUT_CHARS);
    let rebase_target = options
        .rebase_target
        .clone()
        .unwrap_or_else(|| config.base_branch.clone());
    let base_ref = options
        .base_ref
        .clone()
        .unwrap_or_else(|| config.base_branch.clone());
    let base_label = options
        .base_label
        .clone()
        .unwrap_or_else(|| base_ref.clone());
    let branch = options.branch.clone().unwrap_or_else(|| {
        branch_name_for(item_key, None, super::branch_prefix::DEFAULT_BRANCH_PREFIX)
    });
    let root = config
        .worktree_root
        .clone()
        .unwrap_or_else(default_worktree_root);
    let worktree_path = worktree_path_for(item_key, &root);
    let mut steps: Vec<Value> = Vec::new();

    // 1. The branch exists and actually contains work.
    let counted = git::run(
        &["rev-list", "--count", &format!("{base_ref}..{branch}")],
        &config.repo_path,
    )
    .await;
    let counted = match counted {
        Ok(counted) => counted,
        Err(error) => {
            return fail(
                steps,
                step(
                    "branch",
                    false,
                    format!("Branch \"{branch}\" could not be inspected: {error}"),
                ),
            );
        }
    };
    let commit_count = parse_int(&counted);
    if !commit_count.is_finite() || commit_count == 0.0 {
        return fail(
            steps,
            step(
                "branch",
                false,
                format!(
                    "Branch \"{branch}\" has no commits beyond {base_label}. The run reported success, but nothing was committed."
                ),
            ),
        );
    }
    steps.push(Value::Object(step(
        "branch",
        true,
        format!(
            "{} commit(s) on {branch} beyond {base_label}.",
            eo_js::number_to_string(commit_count)
        ),
    )));

    // 2. Nothing left uncommitted.
    let status = match git::status_porcelain(&worktree_path).await {
        Ok(status) => status,
        Err(error) => {
            return fail(
                steps,
                step(
                    "clean",
                    false,
                    format!("Could not read the worktree status: {error}"),
                ),
            );
        }
    };
    let uncommitted = without_repository_index(&status);
    if !uncommitted.is_empty() {
        return fail(
            steps,
            with_output(
                step(
                    "clean",
                    false,
                    "The worktree has uncommitted changes. Everything the run produced must be committed.".into(),
                ),
                uncommitted,
            ),
        );
    }
    steps.push(Value::Object(step(
        "clean",
        true,
        "Worktree is clean.".into(),
    )));

    // 3. Rebase onto the current target, or say why not (EO-365).
    if options.no_rebase.is_none()
        && let Err(error) = git::run(&["rebase", &rebase_target], &worktree_path).await
    {
        let conflicts = git::run(&["diff", "--name-only", "--diff-filter=U"], &worktree_path).await;
        let paths: Vec<String> = match conflicts {
            Ok(listed) if !listed.is_empty() => listed.split('\n').map(str::to_owned).collect(),
            _ => Vec::new(),
        };
        let _ = git::run(&["rebase", "--abort"], &worktree_path).await;
        let detail = if paths.is_empty() {
            format!("Rebase onto {rebase_target} failed.")
        } else {
            format!(
                "Rebase onto {rebase_target} hit conflicts in {} file(s): {}",
                paths.len(),
                paths.join(", ")
            )
        };
        let output = if paths.is_empty() {
            error
        } else {
            paths.join("\n")
        };
        return fail(steps, with_output(step("rebase", false, detail), output));
    }
    steps.push(Value::Object(step(
        "rebase",
        true,
        options
            .no_rebase
            .clone()
            .unwrap_or_else(|| format!("Rebased cleanly onto {rebase_target}.")),
    )));

    // 4. The configured checks: an unconfigured one is let through and marked not checked.
    for (name, command) in [
        ("test", &commands.test),
        ("lint", &commands.lint),
        ("build", &commands.build),
    ] {
        let Some(command) = command.as_deref().filter(|command| !command.is_empty()) else {
            let mut skipped = Map::new();
            skipped.insert("name".into(), json!(name));
            skipped.insert("ok".into(), json!(true));
            skipped.insert("skipped".into(), json!(true));
            skipped.insert(
                "detail".into(),
                json!(format!("No {name} command configured — not checked.")),
            );
            steps.push(Value::Object(skipped));
            continue;
        };
        let outcome = eo_process::run_command::run_command(
            command,
            &eo_process::run_command::RunCommandOptions {
                cwd: std::path::PathBuf::from(&worktree_path),
                timeout: Duration::from_millis(timeout_millis(timeout_ms)),
                max_output_chars,
            },
        )
        .await;
        if !outcome.ok {
            let detail = if outcome.timed_out {
                format!(
                    "`{command}` was killed after {} without finishing — the repository's check timeout, which its settings can raise.",
                    timeout_words(timeout_ms)
                )
            } else {
                format!(
                    "`{command}` exited with code {}.",
                    outcome
                        .exit_code
                        .map_or_else(|| "null".to_owned(), |code| code.to_string())
                )
            };
            let mut failed = with_output(step(name, false, detail), outcome.output);
            if outcome.timed_out {
                failed.insert("timedOut".into(), json!(true));
            }
            return fail(steps, failed);
        }
        steps.push(Value::Object(step(
            name,
            true,
            format!("`{command}` passed."),
        )));
    }

    json!({ "ok": true, "steps": steps })
}

/// `Number.parseInt(text, 10)`: the leading decimal digits after any whitespace and a sign, or
/// NaN where there are none.
pub fn parse_int(text: &str) -> f64 {
    let rest = text.trim_start_matches(eo_js::is_js_whitespace);
    let (sign, rest) = match rest.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, rest.strip_prefix('+').unwrap_or(rest)),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return f64::NAN;
    }
    sign * eo_js::string_to_number(&digits)
}

/// A timeout in whole milliseconds, as `setTimeout` takes it.
fn timeout_millis(timeout_ms: f64) -> u64 {
    if timeout_ms.is_finite() && timeout_ms > 0.0 {
        // Bounded above by any timeout a person can set; the cast keeps the whole part.
        timeout_ms.min(1e15) as u64
    } else {
        1
    }
}

/// `timeoutWords(timeoutMs)`: minutes where whole, else milliseconds.
fn timeout_words(timeout_ms: f64) -> String {
    let minutes = timeout_ms / 60_000.0;
    if minutes.fract() == 0.0 && minutes.is_finite() {
        if minutes == 1.0 {
            return "1 minute".into();
        }
        return format!("{} minutes", eo_js::number_to_string(minutes));
    }
    format!("{}ms", eo_js::number_to_string(timeout_ms))
}

/// `formatVerificationComment(itemKey, result)`: the failing step first, then its output.
pub fn format_verification_comment(item_key: &str, result: &Value) -> String {
    let steps: Vec<&Value> = result["steps"]
        .as_array()
        .map(|steps| steps.iter().collect())
        .unwrap_or_default();
    let failed = steps.iter().find(|step| step["ok"] != true);
    let mut lines = vec![
        format!("Verification failed for {item_key}, so it did not move to review."),
        String::new(),
        format!(
            "**{}** — {}",
            failed
                .and_then(|step| step["name"].as_str())
                .unwrap_or("unknown"),
            failed
                .and_then(|step| step["detail"].as_str())
                .unwrap_or("no detail")
        ),
    ];
    if let Some(output) = failed
        .and_then(|step| step["output"].as_str())
        .filter(|output| !output.is_empty())
    {
        lines.extend([String::new(), "```".into(), output.to_owned(), "```".into()]);
    }
    let passed: Vec<&str> = steps
        .iter()
        .filter(|step| step["ok"] == true && step["skipped"] != true)
        .filter_map(|step| step["name"].as_str())
        .collect();
    if !passed.is_empty() {
        lines.extend([
            String::new(),
            format!("Passed before this: {}.", passed.join(", ")),
        ]);
    }
    let not_checked = not_checked_steps(result);
    if !not_checked.is_empty() {
        lines.extend([
            String::new(),
            format!(
                "Not checked, because no command is configured: {}.",
                not_checked.join(", ")
            ),
        ]);
    }
    lines.join("\n")
}

/// `isSkippedStep(step)`: the `skipped` mark, or the detail a skipped step was written with
/// before the mark existed.
pub fn is_skipped_step(step: &Value) -> bool {
    let Value::Object(fields) = step else {
        return false;
    };
    if fields.get("skipped") == Some(&Value::Bool(true)) {
        return fields.get("name").is_some_and(Value::is_string);
    }
    let name = fields.get("name").and_then(Value::as_str);
    fields.get("ok") == Some(&Value::Bool(true))
        && matches!(name, Some("test" | "lint" | "build"))
        && fields.get("detail").and_then(Value::as_str)
            == name
                .map(|name| format!("No {name} command configured — skipped."))
                .as_deref()
}

/// `notCheckedSteps(verification)`: the checks skipped because no command is configured, by name.
pub fn not_checked_steps(verification: &Value) -> Vec<String> {
    verification
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter(|step| is_skipped_step(step))
                .filter_map(|step| step["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_are_said_as_a_person_sets_them() {
        assert_eq!(timeout_words(60_000.0), "1 minute");
        assert_eq!(timeout_words(600_000.0), "10 minutes");
        assert_eq!(timeout_words(1_500.0), "1500ms");
    }

    #[test]
    fn a_failure_is_said_with_what_passed_and_what_was_not_checked() {
        let result = json!({ "ok": false, "steps": [
            { "name": "branch", "ok": true, "detail": "1 commit(s)." },
            { "name": "clean", "ok": true, "detail": "Worktree is clean." },
            { "name": "rebase", "ok": true, "detail": "Rebased." },
            { "name": "test", "ok": false, "detail": "`false` exited with code 1.", "output": "boom" },
        ], "failedStep": "test" });
        assert_eq!(
            format_verification_comment("SC-1", &result),
            "Verification failed for SC-1, so it did not move to review.\n\n**test** — `false` exited with code 1.\n\n```\nboom\n```\n\nPassed before this: branch, clean, rebase."
        );
        let skipped = json!({ "steps": [
            { "name": "lint", "ok": true, "skipped": true, "detail": "x" },
            { "name": "build", "ok": true, "detail": "No build command configured — skipped." },
        ] });
        assert_eq!(not_checked_steps(&skipped), ["lint", "build"]);
    }
}
