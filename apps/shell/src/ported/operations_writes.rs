//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers only write the database and emit pushes. The candidates are every
//! write channel of runs:*, jobs:*, engine:*, runtime:*, worktrees:*, canvas:*, view:*, work:*,
//! sideCalls:*, planUsage:*, repositoryIntelligence:*, costs:*.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]. A candidate that
//! reaches the engine, the supervisor, the outbox, the file system, the keychain or the network
//! stays with the backend; the reasons are recorded here, each with the backend subsystem that
//! would have to be in Rust before the channel could follow it.
//!
//! Ported:
//!
//! - `sideCalls:setSmallModel` — `chooseSmallModel` (`providers/smallModels.ts`): a backend that
//!   is not `claude` or `codex` is refused in the answer, nothing written; otherwise the
//!   `sideCalls.smallModel.<backend>` setting is written with the model trimmed, or deleted for
//!   `null`. No push. Nothing holds the choice in memory: every side call reads it from the
//!   database as it starts (`resolveSmallModel`, by way of the engine's `smallModel`), and the
//!   Codex model list `sideCalls:smallModels` keeps for a while is the default, not the choice.
//!
//! Left with the backend (`costs:*` and `planUsage:*` have no write channel; `costs:getForItem`,
//! `costs:getDaily` and `planUsage:get` are reads):
//!
//! - `runs:cancel` — `cancelRun` signals the run's subprocess through the engine
//!   (`engine.cancelRun`) and answers whether there is an engine at all. Needs: the engine and
//!   the supervisor it drives.
//! - `engine:pause`, `engine:resume` — the pause preference is a setting, but the handler also
//!   pauses or resumes the running scheduler loop (`engine.pause`, `engine.resume`, cancelling
//!   running work on request) and answers from its memory (`isPaused`, `activeRunCount`,
//!   `finishingRunCount`). Needs: the engine.
//! - `jobs:create`, `jobs:update` — a save that moves a job asks `backendAuthKinds`, which spawns
//!   each backend's CLI to learn how this machine is signed in (`jobs/placement.ts`); a watch
//!   trigger is checked against the module host (`watchTriggerProblem`); and the answer is a
//!   `jobSummary`, whose `nextRunAt` is the schedule's next occurrence in its IANA time zone,
//!   which the shell has no rules for (`runs.rs` leaves `jobs:list` for the same reason). Needs:
//!   the job scheduler's schedule module (`schedule/cron.ts`, `schedule/timeZone.ts`) and the
//!   runtime manager's sign-in probes.
//! - `jobs:pause` — one `UPDATE jobs`, but its answer is a `jobSummary` (`nextRunAt`, above).
//!   Needs: the job scheduler's schedule module.
//! - `jobs:resume` — `jobSummary` again, and resuming a watch job kicks the watch intake loop
//!   running in the backend's memory (`resumeWatch`, `kickWatchIntake`) so it is checked now
//!   rather than at the next tick. Needs: the job scheduler's schedule module and the watch
//!   intake loop.
//! - `jobs:regenerateSecret` — mints a webhook secret and saves it through `updateJob`, then
//!   answers a `jobSummary`. Needs: the job scheduler's schedule module.
//! - `jobs:delete` — `deleteJob` archives items and tombstones the job, but `markJobDeleted`
//!   drops orphaned webhook waivers through `dropWebhookWaiversWithoutEntry`, which asks
//!   `isReplica`: a predicate the device record registers in the backend's memory from whether
//!   this desktop is linked to an organisation's record (`db/recordRole.ts`, `markReplica`).
//!   Needs: the device record (organisation link).
//! - `jobs:runNow` — fires the job: the pipeline's module entry rules run in the module host
//!   (`jobEntryVerdicts`), and a filed item wakes the engine (`notifyStateChange`). Needs: the
//!   module host and the engine.
//! - `jobs:testEvent` — signs a sample delivery and hands it to `receiveWebhook`, which stores
//!   its payload as an attachment on disk and wakes the engine. Needs: the attachment storage,
//!   the webhook receiver and the engine.
//! - `runtime:install`, `runtime:remove` — download into, or delete from, EO's runtime cache on
//!   disk. Needs: the runtime manager.
//! - `runtime:setAutomaticUpdates` — the consent is a setting, but turning it on reconciles the
//!   managed runtime (a download), and the answer is `runtimeStatus`, which looks on disk for
//!   each component and reads the update state the runtime manager keeps in memory. Needs: the
//!   runtime manager.
//! - `runtime:setEnabled` — refuses while active work uses the managed copy, then answers
//!   `runtimeStatus` (the disk and memory, above) and wakes the engine, whose resolved-path cache
//!   just went stale (`notifyStateChange`). Needs: the runtime manager and the engine.
//! - `runtime:startSignIn`, `runtime:submitSignInCode`, `runtime:cancelSignIn` — a sign-in is a
//!   child process the backend holds open between the three calls. Needs: the runtime manager's
//!   sign-in sessions.
//! - `runtime:signInWithApiKey`, `runtime:removeApiKey` — the key goes to the keychain (Claude)
//!   or the Codex CLI's own store, and the backend's memory of who is signed in is invalidated
//!   (`invalidateRuntimeAuth`). Needs: the runtime manager and the keychain.
//! - `worktrees:release` — removes a git worktree (`releaseWorktree`): git and the file system.
//!   Needs: the worktree manager.
//! - `canvas:window`, `canvas:open`, `canvas:close`, `canvas:ask` — open, close and message the
//!   canvas's own window through the platform; the tabs it carries are held in memory
//!   (`canvasWindow.ts`). Nothing is written. Needs: the canvas window (the platform).
//! - `view:publish` — keeps what is on screen in the backend's memory (`currentView.ts`,
//!   `published`), for `view:current` and the system agent to read. Nothing is written. Needs:
//!   the view publisher, with `view:current` beside it.
//! - `work:submitPlan`, `work:submitItem` — check and store the named files as attachments on
//!   disk, run the pipeline's module entry rules in the module host, create the items and wake
//!   the engine. Needs: the attachment storage, the module host and the engine.
//! - `repositoryIntelligence:setConfig` — the switch and the provider are settings, but the
//!   answer is the whole status `repositoryIntelligence:getConfig` reads, whose `workspacePath`s
//!   are joined onto the backend process's home directory (`~/.eo/worktrees/<KEY>`), which is not
//!   in the database (`knowledge.rs` leaves the read for the same reason). Needs: the worktree
//!   manager's notion of where checkouts live.
//! - `repositoryIntelligence:initializeRepositoryIndex`, `…:syncRepositoryIndex`,
//!   `…:rebuildRepositoryIndex` — run the indexer's binary in an item's checkout under the item
//!   lock, and Rebuild cancels runs through the engine and deletes the index on disk. Needs: the
//!   repository intelligence service, the supervisor's item lock and the engine.

use std::sync::Arc;

use serde_json::{Value, json};

use super::store::Store;
use super::write::Writer;
use super::{expected, js_trim, object};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 1] = ["sideCalls:setSmallModel"];

/// `SMALL_MODEL_BACKENDS` (`providers/smallModels.ts`): the backends whose side calls run on a
/// model of their own.
const SMALL_MODEL_BACKENDS: [&str; 2] = ["claude", "codex"];

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let _ = store;
    router.with(
        "sideCalls:setSmallModel",
        move |request: Request| -> Answer {
            super::answer(&request, check_small_model, |(backend, model)| {
                choose_small_model(&writer, &backend, model.as_deref())
            })
        },
    )
}

/// `z.object({ backend: z.string(), model: z.string().trim().min(1).nullable() })`: the model
/// trimmed as zod trims it, before its length is checked.
fn check_small_model(payload: Option<&Value>) -> Result<(String, Option<String>), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let backend = match fields.get("backend") {
        Some(Value::String(backend)) => Some(backend.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let model = match fields.get("model") {
        Some(Value::Null) => Some(None),
        Some(Value::String(model)) => {
            let trimmed = js_trim(model);
            if trimmed.is_empty() {
                issues.push("Too small: expected string to have >=1 characters".to_owned());
                None
            } else {
                Some(Some(trimmed.to_owned()))
            }
        }
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    match (backend, model) {
        (Some(backend), Some(model)) if issues.is_empty() => Ok((backend, model)),
        _ => Err(issues),
    }
}

/// `chooseSmallModel`: refused for a backend with no small model, otherwise the choice saved
/// (trimmed again, as the TypeScript does) or, for `null`, the setting removed.
fn choose_small_model(
    writer: &Writer,
    backend: &str,
    model: Option<&str>,
) -> Result<Value, String> {
    if !SMALL_MODEL_BACKENDS.contains(&backend) {
        return Ok(json!({
            "ok": false,
            "problem": format!(
                "\"{backend}\" has no small model to choose: only Claude and Codex make side calls on a model of their own."
            ),
        }));
    }
    let key = format!("sideCalls.smallModel.{backend}");
    writer.write(|transaction| match model {
        None => transaction
            .execute("DELETE FROM app_settings WHERE key = ?1", [&key])
            .map(|_| ()),
        Some(model) => {
            writer.set_setting(transaction, &key, &Value::String(js_trim(model).to_owned()))
        }
    })?;
    Ok(json!({ "ok": true, "problem": null }))
}
