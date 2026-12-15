//! The fence around an implementer's or a reviewer's turn, the core's own since rust/W8.md R3,
//! against what `providers/callFence.ts` answered (`ported-fence.json`, recorded by
//! apps/desktop/src/main/shell/ported.fence.test.ts): every rule over a checkout described as
//! data, with the directories git was asked about; the simple commands a line runs and the files a
//! patch names; and writes and pushes judged in a real layout of links and git checkouts, built
//! here as the recording built it.

use std::cell::RefCell;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use eo_shell::core::providers::call_fence::{
    CallFence, CheckoutState, FenceGit, ReadCheckout, fenced_call, parse_commands, patch_targets,
};
use serde_json::{Value, json};

use super::common;

/// A checkout described as the recording described it, and the directories it was asked about.
struct Scripted {
    state: Option<CheckoutState>,
    asked: RefCell<Vec<String>>,
}

impl FenceGit for Scripted {
    fn state(&self, dir: &str) -> Pin<Box<dyn Future<Output = Option<CheckoutState>> + '_>> {
        self.asked.borrow_mut().push(dir.to_owned());
        let state = self.state.clone();
        Box::pin(async move { state })
    }
}

fn described(state: &Value) -> Option<CheckoutState> {
    if state.is_null() {
        return None;
    }
    Some(CheckoutState {
        branch: state["branch"].as_str().map(str::to_owned),
        config: state["config"]
            .as_array()
            .expect("config")
            .iter()
            .map(|entry| {
                let values = entry[1].as_array().expect("values");
                (
                    entry[0].as_str().expect("key").to_owned(),
                    values
                        .iter()
                        .map(|value| value.as_str().expect("value").to_owned())
                        .collect(),
                )
            })
            .collect(),
    })
}

fn answer(refusal: Option<Value>) -> Value {
    refusal.unwrap_or(Value::Null)
}

#[tokio::test]
async fn every_rule_answers_as_the_typescript_answers_over_a_described_checkout() {
    let recorded = common::fixture("ported-fence.json");
    let cases = recorded["scripted"].as_array().expect("scripted");
    assert!(cases.len() > 900, "{} cases", cases.len());
    for case in cases {
        let git = Scripted {
            state: described(&case["state"]),
            asked: RefCell::new(Vec::new()),
        };
        let refusal = fenced_call(
            case["tool"].as_str().expect("tool"),
            &case["input"],
            &CallFence::from_json(&case["fence"]),
            case["cwd"].as_str(),
            &git,
        )
        .await;
        assert_eq!(answer(refusal), case["refusal"], "{case}");
        assert_eq!(json!(git.asked.into_inner()), case["asked"], "{case}");
    }
}

#[test]
fn a_line_is_read_into_the_commands_it_runs_as_the_typescript_reads_it() {
    let recorded = common::fixture("ported-fence.json");
    for case in recorded["parse"].as_array().expect("parse") {
        let line: Vec<char> = case["line"].as_str().expect("line").chars().collect();
        let commands: Vec<Value> = parse_commands(&line, &[], &std::cell::Cell::new(1))
            .into_iter()
            .map(|command| {
                json!({
                    "words": command.words,
                    "frame": command.frame,
                    "detached": command.detached,
                    "targets": command.targets,
                })
            })
            .collect();
        assert_eq!(json!(commands), case["commands"], "{case}");
    }
    for case in recorded["patches"].as_array().expect("patches") {
        let targets = patch_targets(case["text"].as_str().expect("text"));
        assert_eq!(json!(targets), case["targets"], "{case}");
    }
}

/// `$ROOT` in a recorded value, as the scratch directory here.
fn placed(value: &Value, root: &str) -> Value {
    serde_json::from_str(&value.to_string().replace("$ROOT", root)).expect("placed")
}

/// The scratch directory here, as `$ROOT`.
fn unplaced(value: &Value, root: &str) -> Value {
    serde_json::from_str(&value.to_string().replace(root, "$ROOT")).expect("unplaced")
}

fn build(root: &Path, layout: &[Value], git_env: &[(String, String)]) {
    for entry in layout {
        let path = root.join(entry["path"].as_str().expect("path"));
        match entry["kind"].as_str().expect("kind") {
            "dir" => std::fs::create_dir_all(&path).expect("dir"),
            "file" => std::fs::write(&path, "the other checkout's\n").expect("file"),
            "link" => {
                let target = entry["target"]
                    .as_str()
                    .expect("target")
                    .replace("$ROOT", &root.to_string_lossy());
                std::os::unix::fs::symlink(target, &path).expect("link");
            }
            _ => {
                std::fs::create_dir_all(&path).expect("repo");
                let git = |args: &[&str]| {
                    let status = std::process::Command::new("git")
                        .arg("-C")
                        .arg(&path)
                        .args(args)
                        .envs(git_env.iter().map(|(name, value)| (name, value)))
                        .stdout(std::process::Stdio::null())
                        .status()
                        .expect("git");
                    assert!(status.success(), "git {args:?}");
                };
                git(&[
                    "init",
                    "-q",
                    "-b",
                    entry["branch"].as_str().expect("branch"),
                ]);
                for pair in entry["config"].as_array().expect("config") {
                    git(&[
                        "config",
                        "--add",
                        pair[0].as_str().expect("key"),
                        pair[1].as_str().expect("value"),
                    ]);
                }
            }
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn writes_and_pushes_are_judged_where_they_really_land_as_the_typescript_judges_them() {
    let recorded = common::fixture("ported-fence.json");
    let git_env: Vec<(String, String)> = recorded["gitEnv"]
        .as_object()
        .expect("gitEnv")
        .iter()
        .map(|(name, value)| (name.clone(), value.as_str().expect("env").to_owned()))
        .collect();
    let scratch = std::env::temp_dir().join(format!("eo-ported-fence-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch");
    let scratch = std::fs::canonicalize(&scratch).expect("scratch");
    let root = scratch.to_string_lossy().into_owned();
    build(
        &scratch,
        recorded["layout"].as_array().expect("layout"),
        &git_env,
    );
    let git = ReadCheckout { env: git_env };
    let cases = recorded["onDisk"].as_array().expect("onDisk");
    assert!(cases.len() > 100, "{} cases", cases.len());
    for case in cases {
        let cwd = placed(&case["cwd"], &root);
        let refusal = fenced_call(
            case["tool"].as_str().expect("tool"),
            &placed(&case["input"], &root),
            &CallFence::from_json(&placed(&case["fence"], &root)),
            cwd.as_str(),
            &git,
        )
        .await;
        assert_eq!(unplaced(&answer(refusal), &root), case["refusal"], "{case}");
    }
    let _ = std::fs::remove_dir_all(&scratch);
}
