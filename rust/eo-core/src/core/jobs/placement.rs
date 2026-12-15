//! `jobs:placement` (rust/W8.md LC-2): `jobPlacementCommand` (`ipc/jobCommands.ts`) over
//! `placementForJob` (`jobs/placement.ts`) and `placementReason` (`packages/core/src/placement.ts`),
//! answered on the core's actor by the job scheduler.
//!
//! Where a job may run, and why the other place is greyed (EO-330, ARCHITECTURE.md, "Where a job
//! runs"): every step of the job's pipeline walked for who acts there (an agent signed in with a
//! personal login; the MCP servers it is served, this machine's own or the organisation's), what
//! it reads (a module step's declared names, the organisation's secrets before this machine's)
//! and where it works (a workspace on this machine's disk), and a watch job's intake, which runs
//! here. `machine` is this installation's device where it is signed in to an organisation
//! (`thisMachine`).
//!
//! What only this machine knows is a [`Machine`]: how each managed backend is signed in (the
//! runtimes' status with its sign-in probe, `backendAuthKinds`), which personal module secrets
//! are set (`listSecretNames`), and whether a sign-in token is readable. [`OnTheCore`] asks the
//! core's runtimes, its module host's secrets and the device record's session; the replay answers
//! what the recording kept. Registered where the core owns `core`, `jobs` and `runtimes`
//! (`run_now::register`).
//!
//! Parity: `apps/desktop/src/main/shell/ported.jobPlacement.test.ts` records
//! `ported-job-placement.json`, replayed by `apps/shell/tests/ported/job_placement.rs`.

use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::actor::Core;
use crate::core::supervisor::seams::LocalFuture;

use super::Jobs;
use super::rows::{self, Fallible, one, text};

/// The channel answered here.
pub const CHANNEL: &str = "jobs:placement";

/// `DEFAULT_JOB_RUNS_ON`.
const DEFAULT_RUNS_ON: &str = "device";
/// `ASK_YOUR_ADMIN`.
const ASK_YOUR_ADMIN: &str = "Ask your admin.";
/// `NONE_KIND` and `SCRATCH_KIND`: no disk, and a directory EO makes for the run.
const DISKLESS_KINDS: [&str; 2] = ["none", "scratch"];

/// `PlacementFacts`, gathered: how this machine is signed in to each managed backend, and the
/// personal module secrets it has set.
pub struct Facts {
    /// `backendAuthKinds`: `subscription`, `api_key` or `unknown`, by provider.
    pub auth_kinds: BTreeMap<String, String>,
    /// Whether `listSecretNames(moduleSecrets)` lists a name.
    pub personal_secret: Box<dyn Fn(&str) -> bool>,
}

/// What only this machine answers.
pub trait Machine {
    /// `context.facts()`: each managed backend asked how it is signed in.
    fn facts(&self) -> LocalFuture<Result<Facts, String>>;
    /// Whether this installation's device token is readable; `None` where there is no session
    /// at all (`context.session` undefined).
    fn token(&self) -> Option<bool>;
}

/// `placementReason(input)`: the sentence and its fix, in `PlacementReasonSchema`'s order.
fn reason(kind: &str, subject: &str, step_name: Option<&str>, detail: Option<&str>) -> Value {
    let step = step_name.map_or_else(|| "This job".to_owned(), |name| format!("\"{name}\""));
    let (line, fix) = match kind {
        "personal-login" => (
            format!(
                "{step} runs on \"{subject}\", which is signed in to {} with a personal login.",
                detail.unwrap_or("its backend")
            ),
            format!(
                "A personal login belongs to this machine and the organisation server has no copy of it. Bind \"{subject}\" to a backend your organisation allows an API key for, and this clears."
            ),
        ),
        "personal-secret" => (
            format!("{step} reads {subject}, a secret set on this machine."),
            format!(
                "The organisation server has no value for {subject}, so the step would run without it. {ASK_YOUR_ADMIN}"
            ),
        ),
        "local-workspace" => (
            format!(
                "{step} works in \"{subject}\"{}, which is a folder on this machine.",
                detail.map_or_else(String::new, |path| format!(" ({path})"))
            ),
            "The organisation server has no copy of it. Point the step at a workspace that needs no disk, or leave this job on this machine.".to_owned(),
        ),
        "local-mcp-server" => (
            format!(
                "{step} is served the \"{subject}\" MCP server, which is configured on this machine only."
            ),
            format!(
                "The organisation server has no definition of \"{subject}\" to serve. {ASK_YOUR_ADMIN}"
            ),
        ),
        "organisation-secret" => (
            format!("{step} reads {subject}, a secret your organisation set."),
            format!(
                "Your organisation's credential runs where your organisation keeps it — a module is handed its secrets as environment variables, and an agent with a shell can read them. {ASK_YOUR_ADMIN}"
            ),
        ),
        "organisation-mcp-server" => (
            format!(
                "{step} is served \"{subject}\", which your organisation publishes and this machine has not installed."
            ),
            format!("The organisation server serves it and this one does not. {ASK_YOUR_ADMIN}"),
        ),
        // "watch-intake" (EO-753).
        _ => (
            format!(
                "{step} is a watch intake: it runs \"{subject}\" on this machine to find work."
            ),
            "A watch intake runs its module on this machine, so the job stays here.".to_owned(),
        ),
    };
    json!({
        "kind": kind,
        "subject": subject,
        "stepName": step_name,
        "line": line,
        "fix": fix,
    })
}

/// The job as placement reads one (`PlacedJob`): its project, trigger, pipeline and the place it
/// asks for (`None` for a row written before there was a choice).
pub struct PlacedJob {
    pub project_id: Option<String>,
    pub trigger: Value,
    pub pipeline_id: Option<String>,
    pub runs_on: Option<String>,
}

fn sql_text(value: &Sql) -> Option<String> {
    match value {
        Sql::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// `getModule(db, id)`'s name and manifest.
fn module(connection: &Connection, id: &str) -> Fallible<Option<(String, Value)>> {
    Ok(one(
        connection,
        "SELECT name, manifest FROM modules WHERE modules.id = ?1",
        &[text(id)],
    )?
    .map(|row| {
        let manifest = sql_text(&row[1])
            .and_then(|manifest| serde_json::from_str(&manifest).ok())
            .unwrap_or(Value::Null);
        (sql_text(&row[0]).unwrap_or_default(), manifest)
    }))
}

/// `pathOf(config)`: `repoPath`, else `path`, where it is a string with something in it.
fn path_of(config: &Value) -> Option<String> {
    let candidate = match config.get("repoPath") {
        Some(Value::Null) | None => config.get("path"),
        found => found,
    }?;
    candidate
        .as_str()
        .filter(|path| !crate::ported::js_trim(path).is_empty())
        .map(str::to_owned)
}

/// `workspaceForStep(db, step, inherited)`: the disk a step would work on, where it is this
/// machine's, as its label and path.
fn workspace_for_step(
    connection: &Connection,
    step: &Value,
    inherited: &[Value],
) -> Fallible<Option<(String, Option<String>)>> {
    let choice = core_schemas_workspaces_rs::port::step_workspace_choice(
        step.get("workspaceId").cloned().unwrap_or(Value::Null),
    )
    .map_err(rows::broken)?;
    let id = match choice["pick"].as_str() {
        Some("none") => return Ok(None),
        Some("workspace") => choice["workspaceId"].as_str().map(str::to_owned),
        _ => inherited
            .first()
            .and_then(|workspace| workspace["id"].as_str())
            .map(str::to_owned),
    };
    let Some(id) = id else {
        return Ok(None);
    };
    let Some(workspace) = crate::core::repo::projects::get_workspace(connection, &id)? else {
        return Ok(None);
    };
    if DISKLESS_KINDS.contains(&workspace["kind"].as_str().unwrap_or_default()) {
        return Ok(None);
    }
    let label = crate::core::repo::projects::workspace_label(&workspace);
    let path = path_of(&workspace["config"]).filter(|path| *path != label);
    Ok(Some((label, path)))
}

/// `placementForJob(db, job, facts)`.
pub fn placement_for_job(
    connection: &Connection,
    job: &PlacedJob,
    facts: &Facts,
) -> Fallible<Value> {
    let mut machine_bound: Vec<Value> = Vec::new();
    let mut server_bound: Vec<Value> = Vec::new();
    let runs_on = job
        .runs_on
        .clone()
        .unwrap_or_else(|| DEFAULT_RUNS_ON.to_owned());
    let placement = |machine_bound: Vec<Value>, server_bound: Vec<Value>| json!({ "runsOn": runs_on, "machineBound": machine_bound, "serverBound": server_bound });
    // A watch job's intake runs its module here, while EO is open (EO-753).
    if job.trigger["kind"] == "watch" {
        let module_id = job.trigger["moduleId"].as_str().unwrap_or_default();
        let name =
            module(connection, module_id)?.map_or_else(|| module_id.to_owned(), |(name, _)| name);
        machine_bound.push(reason("watch-intake", &name, None, None));
    }
    let Some(pipeline_id) = &job.pipeline_id else {
        return Ok(placement(machine_bound, server_bound));
    };
    let policy = crate::core::record::policy::read_policy_in(connection)?;
    let organisation_secrets: Vec<&str> = policy["secretNames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let managed = |id: &Value| {
        policy["mcpServers"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|server| server["id"] == *id)
    };
    let agents = crate::core::repo::agents::list_agents(connection)?;
    let inherited = match &job.project_id {
        None => Vec::new(),
        Some(project_id) => {
            crate::core::repo::projects::project_workspace_list(connection, project_id)?
        }
    };
    let item = json!({ "previewAt": null, "projectId": job.project_id });
    for step in crate::core::repo::pipelines::list_steps_for_pipeline(connection, pipeline_id)? {
        let step_name = step["name"].as_str().unwrap_or_default().to_owned();
        let named = match (&step["type"], &step["agentId"]) {
            (Value::String(kind), Value::String(agent_id)) if kind == "agent" => agents
                .iter()
                .find(|agent| agent["id"] == *agent_id.as_str())
                .cloned(),
            _ => None,
        };
        if let Some(agent) = named.as_ref() {
            // The predicate dispatch uses (EO-875): one that cannot run is silent here.
            let runs = core_domain_rs::port::step_agent_refusal(agent.clone(), item.clone())
                .map_err(rows::broken)?
                .is_none()
                && core_domain_rs::port::is_bound_agent(agent.clone()).map_err(rows::broken)?;
            if runs {
                let provider = agent["provider"].as_str().unwrap_or_default();
                let agent_name = agent["name"].as_str().unwrap_or_default();
                if facts.auth_kinds.get(provider).map(String::as_str) == Some("subscription") {
                    let label = crate::core::runtimes::catalog::Runtime::of(provider)
                        .map_or(provider, |runtime| runtime.label());
                    machine_bound.push(reason(
                        "personal-login",
                        agent_name,
                        Some(&step_name),
                        Some(label),
                    ));
                }
                let agent_id = agent["id"].as_str().unwrap_or_default();
                let attached = crate::core::repo::agent_attachments::resolve_agent_attachments(
                    connection, agent_id,
                )?;
                for server in attached["servers"].as_array().into_iter().flatten() {
                    let name = server["name"].as_str().unwrap_or_default();
                    if managed(&server["id"]) {
                        let deliverable =
                            core_schemas_mcpservers_rs::port::is_deliverable_mcp_server(
                                server.clone(),
                            )
                            .map_err(rows::broken)?;
                        if !crate::ported::js::truthy(&deliverable) {
                            server_bound.push(reason(
                                "organisation-mcp-server",
                                name,
                                Some(&step_name),
                                None,
                            ));
                        }
                        continue;
                    }
                    machine_bound.push(reason("local-mcp-server", name, Some(&step_name), None));
                }
            }
        }
        // A module step's declared names: the organisation's list first (EO-328).
        if step["type"] == "module"
            && let Some(module_id) = step["entryAction"].as_str()
            && let Some((_, manifest)) = module(connection, module_id)?
        {
            for name in manifest["needs"]["env"].as_array().into_iter().flatten() {
                let name = name.as_str().unwrap_or_default();
                if organisation_secrets.contains(&name) {
                    server_bound.push(reason("organisation-secret", name, Some(&step_name), None));
                    continue;
                }
                if (facts.personal_secret)(name) {
                    machine_bound.push(reason("personal-secret", name, Some(&step_name), None));
                }
            }
        }
        if let Some((label, path)) = workspace_for_step(connection, &step, &inherited)? {
            machine_bound.push(reason(
                "local-workspace",
                &label,
                Some(&step_name),
                path.as_deref(),
            ));
        }
    }
    Ok(placement(machine_bound, server_bound))
}

/// `thisMachine(db, context)`: the device this installation signed in as, and when the record
/// last heard from it (now, where this replica holds no row for it).
pub fn this_machine(connection: &Connection, token: Option<bool>, now: i64) -> Fallible<Value> {
    use crate::core::record::session::{
        ADDRESS_KEY, DEVICE_ID_KEY, DEVICE_NAME_KEY, EMAIL_KEY, REVOKED_KEY,
    };
    use crate::core::repo::settings::get_setting;
    let Some(token) = token else {
        return Ok(Value::Null);
    };
    // `sessionStatus(session).state === "signed-in"`.
    let empty = json!("");
    if get_setting(connection, ADDRESS_KEY, &empty)? == empty
        || get_setting(connection, EMAIL_KEY, &empty)? == empty
        || get_setting(connection, REVOKED_KEY, &json!(false))? == json!(true)
        || !token
    {
        return Ok(Value::Null);
    }
    let device_id = get_setting(connection, DEVICE_ID_KEY, &empty)?;
    let name = get_setting(connection, DEVICE_NAME_KEY, &empty)?;
    let seen = match device_id.as_str() {
        None => None,
        Some(device_id) => one(
            connection,
            "SELECT devices.last_seen_at FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
            &[text(device_id)],
        )?
        .and_then(|row| match row[0] {
            Sql::Integer(at) => Some(json!(at)),
            Sql::Real(at) => Some(crate::ported::js::number(at)),
            _ => None,
        }),
    };
    Ok(json!({ "name": name, "lastSeenAt": seen.unwrap_or_else(|| json!(now)) }))
}

/// The job `jobPlacementCommand` reads, where the Jobs screen keeps it: not deleted, not a
/// conversation's (`keptByAPerson`).
fn kept_job(connection: &Connection, job_id: &str) -> Fallible<Option<PlacedJob>> {
    let Some(job) = rows::get_job(connection, job_id)? else {
        return Ok(None);
    };
    if job.deleted() || job.kind() == "from-discussion" {
        return Ok(None);
    }
    let runs_on = one(
        connection,
        "SELECT runs_on FROM jobs WHERE jobs.id = ?1",
        &[text(job_id)],
    )?
    .and_then(|row| sql_text(&row[0]));
    Ok(Some(PlacedJob {
        project_id: job.project_id,
        trigger: job.trigger,
        pipeline_id: job.pipeline_id,
        runs_on,
    }))
}

impl Jobs {
    /// `jobPlacementCommand(db, context, { jobId })`.
    pub async fn placement(&self, job_id: &str, machine: &dyn Machine) -> Result<Value, String> {
        let Some(job) = self.read(|c| kept_job(c, job_id))? else {
            return Ok(json!({ "placement": null, "machine": null }));
        };
        let facts = machine.facts().await?;
        let placement = self.read(|c| placement_for_job(c, &job, &facts))?;
        let now = self.deps.clock.now_ms();
        let this = if job.runs_on.as_deref() == Some("server") {
            Value::Null
        } else {
            self.read(|c| this_machine(c, machine.token(), now))?
        };
        Ok(json!({ "placement": placement, "machine": this }))
    }
}

impl Jobs {
    /// `refusePlacement(db, context, job)` (`ipc/jobCommands.ts`): why this job may not be placed
    /// where it asks to run, or `None` (`placementAllows`); the refusal is `placementRefusal`'s
    /// sentence. Asked by `jobs:create` and `jobs:update` before they write (rust/W8.md LE-1).
    pub async fn placement_refusal(
        &self,
        job: PlacedJob,
        machine: &dyn Machine,
    ) -> Result<Option<String>, String> {
        let facts = machine.facts().await?;
        let placement = self.read(|c| placement_for_job(c, &job, &facts))?;
        let place = job.runs_on.as_deref().unwrap_or(DEFAULT_RUNS_ON);
        Ok(placement_refused(&placement, place))
    }
}

/// `placementAllows(placement, where)` and `placementRefusal(placement, where)`: `None` where
/// nothing stands against the place, else the sentence (`@eo/core`'s `placement.ts`).
pub fn placement_refused(placement: &Value, place: &str) -> Option<String> {
    let against = if place == "server" {
        &placement["machineBound"]
    } else {
        &placement["serverBound"]
    };
    let reasons = against.as_array().filter(|reasons| !reasons.is_empty())?;
    let label = if place == "device" {
        "this machine"
    } else {
        "organisation server"
    };
    let said: Vec<String> = reasons
        .iter()
        .map(|reason| {
            format!(
                "{} {}",
                reason["line"].as_str().unwrap_or_default(),
                reason["fix"].as_str().unwrap_or_default()
            )
        })
        .collect();
    Some(format!(
        "This job cannot run on {label}, so nothing was saved. {}",
        said.join(" ")
    ))
}

/// The job a save would place, as `blankJob` makes one from the request (`{ projectId, trigger,
/// pipelineId, runsOn }`).
pub fn placed_job_of(args: &Value) -> PlacedJob {
    let text = |key: &str| args[key].as_str().map(str::to_owned);
    PlacedJob {
        project_id: text("projectId"),
        trigger: match &args["trigger"] {
            Value::Null => json!({ "kind": "manual" }),
            trigger => trigger.clone(),
        },
        pipeline_id: text("pipelineId"),
        runs_on: text("runsOn"),
    }
}

/// The managed backends, in `RUNTIMES`' order.
const RUNTIMES: [&str; 2] = ["claude", "codex"];

/// [`Machine`] answered by the core: its runtimes' status (the sign-in probe), its module host's
/// secrets, and the device record's session.
pub struct OnTheCore(pub Weak<Core>);

impl Machine for OnTheCore {
    fn facts(&self) -> LocalFuture<Result<Facts, String>> {
        let core = self.0.clone();
        Box::pin(async move {
            let mut auth_kinds = BTreeMap::new();
            for provider in RUNTIMES {
                let Some(core) = core.upgrade() else {
                    return Err("EO's core has stopped".into());
                };
                let asked = core.call("core.runtimes.status", json!({ "provider": provider }));
                drop(core);
                let status = asked.await?;
                let kind = status["runtime"]["auth"]["kind"]
                    .as_str()
                    .unwrap_or("unknown")
                    .to_owned();
                auth_kinds.insert(provider.to_owned(), kind);
            }
            let secrets = crate::core::supervisor::install::installed()
                .and_then(|supervisor| supervisor.seams.builtins.module_host())
                .map(|host| host.secret_files());
            Ok(Facts {
                auth_kinds,
                personal_secret: Box::new(move |name| {
                    secrets
                        .as_ref()
                        .is_some_and(|secrets| secrets.listed_secret(name))
                }),
            })
        })
    }

    fn token(&self) -> Option<bool> {
        let record = crate::core::record::device_record::installed()?;
        Some(record.session().read_token().is_some())
    }
}

/// `jobs:placement`'s answer to `payload`, in the `IpcResult` envelope.
pub async fn answer(jobs: Rc<Jobs>, payload: Option<Value>) -> Value {
    let job_id = match crate::core::channels::checks::one_string(payload.as_ref(), "jobId") {
        Ok(job_id) => job_id,
        Err(issues) => return crate::ported::refused(CHANNEL, issues),
    };
    let machine = OnTheCore(jobs.core.clone());
    match jobs.placement(&job_id, &machine).await {
        Ok(data) => crate::ported::ok(data),
        Err(error) => {
            eprintln!("[eo-core] {CHANNEL} could not be answered: {error}");
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_read_as_the_typescript_writes_them() {
        let personal = reason(
            "personal-login",
            "Implementer",
            Some("Build"),
            Some("Codex"),
        );
        assert_eq!(
            personal["line"],
            "\"Build\" runs on \"Implementer\", which is signed in to Codex with a personal login."
        );
        let workspace = reason("local-workspace", "app", Some("Build"), None);
        assert_eq!(
            workspace["line"],
            "\"Build\" works in \"app\", which is a folder on this machine."
        );
        let watch = reason("watch-intake", "Poller", None, None);
        assert_eq!(watch["stepName"], Value::Null);
        assert!(
            watch["line"]
                .as_str()
                .is_some_and(|line| line.starts_with("This job is a watch intake"))
        );
    }
}
