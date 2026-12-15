//! The differential test's driver: `apps/desktop/src/main/process/processRust.test.ts` starts
//! this, hands it the same stand-in agent it starts under the TypeScript, and asks both the same
//! things — who the tree is, what ending it leaves, what was said — one JSON line at a time.
//!
//! Each request is a line `{"id": n, "cmd": "...", ...}`; each answer a line `{"id": n, ...}`, or
//! `{"id": n, "error": "..."}`. Every `[eo] …` warning the library writes is collected rather
//! than printed, and handed back by `warnings`. Trees are started the way both backends start an
//! agent's CLI (`providers/claudeProcess.ts`): a fresh mark in the environment, the launch
//! planned by `launch_tree`, the tree made the moment the root is spawned.
//!
//! At EOF on stdin it returns from `main`, and the exit backstop kills every tree not yet ended,
//! as Node's `exit` does for the TypeScript's.

use eo_process::end_process::has_exited;
use eo_process::tree::ContainWith;
use eo_process::{
    ChildProcess, EndableProcess, ExitBackstop, ProcessTree, ProcessTreeOptions, Signal,
    TREE_MARKER_VARIABLE, cgroup, end_all_process_trees, launch_tree, live_process_trees,
    read_process_table, run_scope, warn,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::sync::watch;

static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn take_warnings() -> Vec<String> {
    std::mem::take(&mut *WARNINGS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The root, with the seam `processTree.test.ts` puts on its handle: a root no signal reaches.
struct Root {
    child: Arc<ChildProcess>,
    deaf: AtomicBool,
}

impl EndableProcess for Root {
    fn pid(&self) -> Option<u32> {
        self.child.pid()
    }
    fn has_exited(&self) -> bool {
        self.child.has_exited()
    }
    fn kill(&self, signal: Signal) -> bool {
        if self.deaf.load(Ordering::SeqCst) {
            return true;
        }
        self.child.kill(signal)
    }
    fn exit_watch(&self) -> watch::Receiver<bool> {
        self.child.exit_watch()
    }
}

struct Started {
    tree: Arc<ProcessTree>,
    root: Arc<Root>,
    /// Held open, as the TypeScript's pipe to the agent is.
    _stdin: Option<tokio::process::ChildStdin>,
}

fn text(request: &Map<String, Value>, key: &str) -> Option<String> {
    request.get(key).and_then(Value::as_str).map(str::to_string)
}

fn number(request: &Map<String, Value>, key: &str) -> Option<u64> {
    request.get(key).and_then(Value::as_u64)
}

fn exit_of(root: &Root) -> Value {
    match root.child.status() {
        Some(status) => json!({ "code": status.code, "signal": status.signal }),
        None => Value::Null,
    }
}

async fn spawn(request: &Map<String, Value>) -> Result<Started, String> {
    let command = OsString::from(text(request, "command").ok_or("no command")?);
    let args: Vec<OsString> = request
        .get("args")
        .and_then(Value::as_array)
        .map(|args| {
            args.iter()
                .filter_map(Value::as_str)
                .map(OsString::from)
                .collect()
        })
        .unwrap_or_default();
    let contained = text(request, "contain").as_deref() != Some("off");
    let marker = ProcessTree::new_marker();
    let mut env: eo_process::Env = std::env::vars_os().collect();
    env.insert(
        OsString::from(TREE_MARKER_VARIABLE),
        OsString::from(&marker),
    );
    let mut launch = contained.then(|| {
        launch_tree(
            &format!("eo-tree-{marker}"),
            &command,
            &args,
            Some(&env),
            None,
            None,
        )
    });
    let (program, program_args) = match &launch {
        Some(launch) => (launch.command.clone(), launch.args.clone()),
        None => (command, args),
    };
    let mut process = tokio::process::Command::new(program);
    process
        .args(program_args)
        .env_clear()
        .envs(&env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    eo_process::sys::hide_window(&mut process);
    let spawned = process.spawn();
    let pid = spawned.as_ref().ok().and_then(tokio::process::Child::id);
    let containment = launch.as_mut().map(|launch| launch.adopt(pid));
    let mut child = spawned.map_err(|error| error.to_string())?;
    let stdin = child.stdin.take();
    let root = Arc::new(Root {
        child: ChildProcess::new(child),
        deaf: AtomicBool::new(false),
    });
    let options = ProcessTreeOptions {
        poll_ms: number(request, "pollMs"),
        contain: if contained {
            ContainWith::Default
        } else {
            ContainWith::Off
        },
        containment,
        ..ProcessTreeOptions::default()
    };
    let tree = ProcessTree::new(
        Arc::clone(&root) as Arc<dyn EndableProcess>,
        &marker,
        options,
    );
    Ok(Started {
        tree,
        root,
        _stdin: stdin,
    })
}

async fn answer(
    request: &Map<String, Value>,
    trees: &mut HashMap<u64, Started>,
    next: &mut u64,
) -> Result<Value, String> {
    let cmd = text(request, "cmd").ok_or("no cmd")?;
    let tree = || {
        number(request, "tree")
            .and_then(|id| trees.get(&id))
            .ok_or_else(|| "no such tree".to_string())
    };
    Ok(match cmd.as_str() {
        "spawn" => {
            let started = spawn(request).await?;
            let id = *next;
            *next += 1;
            let reply = json!({
                "tree": id,
                "pid": started.root.pid(),
                "marker": started.tree.marker(),
                "contained": started.tree.contained(),
            });
            trees.insert(id, started);
            reply
        }
        "members" => {
            let rows = tree()?.tree.sweep().await;
            json!({ "pids": rows.iter().map(|row| row.pid).collect::<Vec<_>>() })
        }
        "refresh" => {
            tree()?.tree.refresh().await;
            json!({})
        }
        "end" => {
            let started = tree()?;
            let grace = Duration::from_millis(number(request, "graceMs").unwrap_or(5_000));
            let survivors = started.tree.end(grace).await;
            json!({ "survivors": survivors, "exit": exit_of(&started.root), "live": live_process_trees() })
        }
        "kill" => {
            let started = tree()?;
            started.tree.kill().await;
            json!({ "exit": exit_of(&started.root), "live": live_process_trees() })
        }
        "killSync" => {
            let started = tree()?;
            started.tree.kill_sync();
            json!({ "live": live_process_trees() })
        }
        "endAll" => {
            end_all_process_trees().await;
            json!({ "live": live_process_trees() })
        }
        "deafen" => {
            tree()?.root.deaf.store(true, Ordering::SeqCst);
            json!({})
        }
        "exited" => {
            let started = tree()?;
            json!({ "exited": has_exited(started.root.as_ref()), "exit": exit_of(&started.root) })
        }
        "dispose" => {
            tree()?.tree.dispose();
            json!({ "live": live_process_trees() })
        }
        "live" => json!({ "live": live_process_trees() }),
        "rows" => {
            let marker = text(request, "marker");
            let table = read_process_table(marker.as_deref()).await;
            let mut rows = Map::new();
            for pid in request
                .get("pids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
            {
                let row = table.as_ref().and_then(|table| {
                    table.get(pid).map(|row| {
                        json!({
                            "ppid": row.ppid,
                            "start": row.start,
                            "zombie": row.zombie,
                            "marked": table.is_marked(pid),
                        })
                    })
                });
                rows.insert(pid.to_string(), row.unwrap_or(Value::Null));
            }
            json!({ "read": table.is_some(), "rows": rows })
        }
        "containedLaunch" => {
            let name = text(request, "name").ok_or("no name")?;
            let command = OsString::from(text(request, "command").ok_or("no command")?);
            let mut launch = cgroup::contained_launch(&name, &command, &[], None, None);
            let wrapped = launch.command != command;
            launch.adopt(None);
            json!({ "wrapped": wrapped, "warnings": take_warnings() })
        }
        "probe" => {
            let available = cgroup::containment_available();
            let scopes =
                run_scope::systemd_run_scopes(run_scope::SystemdRunScopesOptions::default());
            let availability = match scopes.availability() {
                run_scope::RunScopeAvailability::Applies => json!({ "applies": true }),
                run_scope::RunScopeAvailability::DoesNotApply { reason } => {
                    json!({ "applies": false, "reason": reason })
                }
            };
            json!({
                "containmentAvailable": available,
                "runScopes": availability,
                "warnings": take_warnings(),
            })
        }
        "warnings" => json!({ "warnings": take_warnings() }),
        other => return Err(format!("unknown cmd {other}")),
    })
}

fn write_line(value: &Value) {
    let mut stdout = std::io::stdout().lock();
    // A test that has stopped reading is no reason to fail.
    let _ = writeln!(stdout, "{value}");
    let _ = stdout.flush();
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    warn::set_warn_sink(Some(Arc::new(|line: &str| {
        WARNINGS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line.to_string());
    })));
    let _backstop = ExitBackstop::new();
    let mut trees: HashMap<u64, Started> = HashMap::new();
    let mut next = 1;
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(Value::Object(request)) = serde_json::from_str::<Value>(&line) else {
            write_line(&json!({ "error": "not a JSON object" }));
            continue;
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let reply = match answer(&request, &mut trees, &mut next).await {
            Ok(Value::Object(mut fields)) => {
                fields.insert("id".to_string(), id);
                Value::Object(fields)
            }
            Ok(other) => json!({ "id": id, "value": other }),
            Err(error) => json!({ "id": id, "error": error }),
        };
        write_line(&reply);
    }
}
