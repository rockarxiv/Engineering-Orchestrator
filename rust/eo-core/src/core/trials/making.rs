//! Making a trial and filing its items (`trials/trials.ts`, EO-582, EO-583; W8 C8b): a hidden
//! pipeline out of a draft card, the draft's modules granted trial-only permission on it, and test
//! items filed on it with the trial mark.
//!
//! The card is read as Publish reads it (`readAssistDraftForPublish`, short of the design card's
//! own view, which only the panel's read shows), the pipeline made and marked before its graph is
//! saved through the trial's save ([`super::save`]), and a graph the save refuses takes the
//! pipeline back with it — the caller's transaction, a savepoint here.
//!
//! What is still asked by name: `heldByTheRecord`. Not ported yet, and refused as a throw naming
//! itself rather than asked of a backend that is not there (the core answers these only where no
//! backend is spawned): `forkModuleForTrial` (a module a published pipeline runs is copied for the
//! trial, `modulesRepo.ts`) and, for a draft resolving a held template update,
//! `templateStepIdsProblem`.

use serde_json::{Map, Value, json};

use super::save::{TrialSave, refusal_of, save_trial_graph};
use crate::core::repo::trials as trials_repo;
use crate::core::roles::conversation_view::{Kind, approvable_ids};
use crate::core::roles::prompts::ASSIST_STEP;
use crate::core::store::{Outcome, Store, Thrown, items};
use crate::core::unported::Deps;

/// `NONE_KIND`: a workspace with no disk behind it.
const NONE_KIND: &str = "none";
/// `USER_ATTENTION_TARGET` and `TERMINAL_TARGET`: route targets that are no step.
const USER_ATTENTION_TARGET: &str = "user_attention";
const TERMINAL_TARGET: &str = "terminal";

/// `TrialStart`: where the trial is made, who grants its modules, and the copies an earlier
/// trial of the conversation carries.
/// A question the trial's making would ask that the core does not answer yet: a throw naming it
/// (rust/W8.md, C8b), where asking would find nothing to answer it.
pub(super) fn not_ported_yet(question: &str) -> Thrown {
    Thrown(format!(
        "{question} is not ported yet: a trial that needs it cannot be made by the core (rust/W8.md, C8b)"
    ))
}

pub struct TrialStart {
    /// `place.onTheRecord`.
    pub on_the_record: bool,
    /// `grantedBy ?? "human"`.
    pub granted_by: String,
    /// `carriedCopies ?? {}`, by the module each copies.
    pub carried: Value,
}

/// `CreateTrialResult` where it is `ok`.
pub struct Created {
    /// The trial (`getTrialPipeline`).
    pub trial: Value,
    /// Which trial step each draft step became, by the draft's step id.
    pub step_ids: Map<String, Value>,
    /// Which module each module step runs on the trial, by the module the draft named.
    pub module_ids: Map<String, Value>,
}

fn s(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `refuseTrial(problem)`.
fn refuse_trial(problem: &str) -> Result<Created, String> {
    Err(format!("Nothing was made to test: {problem}"))
}

/// `db.transaction(work)` around work that spans calls: committed where it answers, rolled back
/// where it refuses or throws.
pub fn in_transaction<T>(
    store: &Store,
    work: impl FnOnce() -> Outcome<Result<T, String>>,
) -> Outcome<Result<T, String>> {
    store.begin()?;
    match work() {
        Ok(Ok(done)) => {
            store.end(true)?;
            Ok(Ok(done))
        }
        Ok(Err(refused)) => {
            store.end(false)?;
            Ok(Err(refused))
        }
        Err(thrown) => {
            let _ = store.end(false);
            Err(thrown)
        }
    }
}

// ── The card, read as Publish reads it ──────────────────────────────

/// `assistConversationForWrite(db, conversationId)`: throws where it is not an open chat.
fn conversation_for_write(store: &Store, conversation_id: &str) -> Outcome<Value> {
    let conversation = store.read(|connection| items::get_item(connection, conversation_id))?;
    let Some(conversation) = conversation else {
        return Err(Thrown("That conversation does not exist.".into()));
    };
    if conversation["stepId"] != ASSIST_STEP {
        return Err(Thrown("That is not an assist conversation.".into()));
    }
    if !conversation["archivedAt"].is_null() {
        return Err(Thrown("That conversation is closed.".into()));
    }
    Ok(conversation)
}

/// `metadataLockedReason(lock, rename, icon)`.
fn metadata_locked_reason(lock: &Value, rename: &Value, icon: &Value) -> String {
    let by = match &lock["publishedBy"] {
        Value::Null => String::new(),
        by => format!(" {} published it.", s(by)),
    };
    let what = match (rename.is_null(), icon.is_null()) {
        (false, false) => "renames the pipeline and changes its icon",
        (false, true) => "renames the pipeline",
        _ => "changes the pipeline's icon",
    };
    format!(
        "The {} section is managed by your organisation.{by} This draft {what}, which this machine cannot change, so nothing was published — not the graph either, since half of the card is not what Publish was pressed on. Ask for the draft again without the new name or icon to publish the rest.",
        s(&lock["section"])
    )
}

/// `readAssistDraftForPublish(db, { conversationId, messageId }, place)` as a trial reads it:
/// `Ok` with the read (`TrialDraft`'s fields), or the problem. The design card's view
/// (`designCardView`) is left out: a trial never reads it.
pub fn read_draft_for_trial(
    deps: Deps<'_>,
    conversation_id: &str,
    message_id: &str,
    on_the_record: bool,
) -> Outcome<Result<Value, String>> {
    let store = deps.store;
    let conversation = conversation_for_write(store, conversation_id)?;
    if !approvable_ids(deps, &conversation, Kind::Assist, None)?.contains(message_id) {
        return Ok(Err(
            "That draft has been superseded by a newer one. Read the latest and publish that instead."
                .into(),
        ));
    }
    let read = crate::core::roles::assist_drafts::assist_draft_for_publish(
        deps,
        &conversation,
        message_id,
    )?;
    if read["ok"] != Value::Bool(true) {
        return Ok(Err(s(&read["reason"])));
    }
    let pipeline_id = read["pipelineId"].clone();
    if !pipeline_id.is_null() && (!read["rename"].is_null() || !read["icon"].is_null()) {
        let lock = crate::core::door::section_lock_for(
            store,
            "pipelines:update",
            Some(&json!({ "id": pipeline_id })),
        )?;
        if !lock.is_null() {
            return Ok(Err(metadata_locked_reason(
                &lock,
                &read["rename"],
                &read["icon"],
            )));
        }
    }
    // `heldUpdateFor`: a draft resolving a held template update says which of its steps are the
    // template's (EO-534), and is believed only once `templateStepIdsProblem` says so.
    if let Some(pipeline) = pipeline_id.as_str() {
        let elsewhere = !on_the_record
            && eo_js::Js::of(&deps.ask("heldByTheRecord", vec![json!(pipeline)])?).truthy();
        if !elsewhere {
            let held = store.read(|connection| {
                crate::core::store::sql::first(
                    connection,
                    "SELECT id, pipeline_id FROM pipeline_update_conflicts WHERE (pipeline_update_conflicts.chat_id = ?1 AND pipeline_update_conflicts.resolved_at IS NULL)",
                    &[crate::core::store::sql::bound(conversation_id)],
                )
            })?;
            if let Some(held) = held
                && crate::core::store::sql::text(&held[1]).as_deref() == Some(pipeline)
            {
                return Err(not_ported_yet("templateStepIdsProblem"));
            }
        }
    }
    let mut answer = Map::new();
    for key in [
        "pipelineId",
        "newPipelineName",
        "steps",
        "routes",
        "entryStepId",
    ] {
        answer.insert(key.into(), read[key].clone());
    }
    if let Some(rules) = read.get("entryRules") {
        answer.insert("entryRules".into(), rules.clone());
    }
    for key in ["actions", "rename", "icon"] {
        answer.insert(key.into(), read[key].clone());
    }
    Ok(Ok(Value::Object(answer)))
}

// ── Making the trial ────────────────────────────────────────────────

/// `createTrialFromDraft(db, engine, { conversationId, messageId }, start)`.
pub fn create_trial_from_draft(
    deps: Deps<'_>,
    notified: &dyn Fn(),
    conversation_id: &str,
    message_id: &str,
    start: &TrialStart,
) -> Outcome<Result<Created, String>> {
    let conversation = deps
        .store
        .read(|connection| items::get_item(connection, conversation_id))?;
    let read = read_draft_for_trial(deps, conversation_id, message_id, start.on_the_record)?;
    match (read, conversation) {
        (Err(problem), _) => Ok(refuse_trial(&problem)),
        (Ok(_), None) => Ok(refuse_trial("That conversation does not exist.")),
        (Ok(read), Some(conversation)) => {
            create_trial_from_read(deps, notified, &conversation, &read, start)
        }
    }
}

/// `noWorkspaceProblem(db, projectId)`.
fn no_workspace_problem(store: &Store, project_id: &Value) -> Outcome<Option<String>> {
    let Some(project) = project_id.as_str() else {
        return Ok(Some("a trial's test items work on one of a project's workspaces, and this one would be on no project. Open the conversation on a project first.".into()));
    };
    let attached = store.read(|connection| {
        crate::core::repo::projects::project_workspace_list(connection, project)
    })?;
    if attached.is_empty() {
        return Ok(Some("a trial's test items work on one of the project's workspaces, and it has none attached. Attach a repository or a folder first.".into()));
    }
    if attached
        .iter()
        .all(|workspace| workspace["kind"] == NONE_KIND)
    {
        return Ok(Some("a trial's test items work on a real disk, and the only workspace the project has is one with no disk. Attach a repository or a folder first.".into()));
    }
    Ok(None)
}

/// `heldElsewhereProblem(db, projectId, place)`.
fn held_elsewhere_problem(
    store: &Store,
    project_id: &Value,
    on_the_record: bool,
) -> Outcome<Option<String>> {
    let Some(project) = project_id.as_str() else {
        return Ok(None);
    };
    if on_the_record
        || !store.read(|connection| {
            crate::core::record::record_role::project_moved_to_the_record(connection, project)
        })?
    {
        return Ok(None);
    }
    Ok(Some("this project is held by your organisation's record, which schedules its work, and a trial written on this desktop would never run there.".into()))
}

/// `remapStepReferences(step, mapped)`: a brief part showing a step's output names its new id.
fn remap_step_references(step: &mut Map<String, Value>, mapped: &dyn Fn(&str) -> String) {
    if let Some(Value::Array(parts)) = step.get_mut("brief") {
        for part in parts.iter_mut() {
            if part["show"] == "output"
                && let Some(Value::String(named)) = part.get("step").cloned()
            {
                part["step"] = json!(mapped(&named));
            }
        }
    }
}

/// `createTrialFromRead(db, engine, conversation, read, start)`.
pub fn create_trial_from_read(
    deps: Deps<'_>,
    notified: &dyn Fn(),
    conversation: &Value,
    read: &Value,
    start: &TrialStart,
) -> Outcome<Result<Created, String>> {
    let store = deps.store;
    let steps = read["steps"].as_array().cloned().unwrap_or_default();
    let routes = read["routes"].as_array().cloned().unwrap_or_default();
    let draft_ids: Vec<String> = steps.iter().map(|step| s(&step["id"])).collect();
    let hand_off = routes.iter().find(|route| {
        let target = s(&route["target"]);
        !draft_ids.contains(&target) && target != USER_ATTENTION_TARGET && target != TERMINAL_TARGET
    });
    if let Some(hand_off) = hand_off {
        let from = steps
            .iter()
            .find(|step| step["id"] == hand_off["fromStepId"])
            .map_or_else(|| s(&hand_off["fromStepId"]), |step| s(&step["name"]));
        return Ok(refuse_trial(&format!(
            "\"{from}\" hands work to a step of another pipeline, and a trial item following that route would land on live work."
        )));
    }
    let entry = read["entryStepId"].clone();
    if !entry
        .as_str()
        .is_some_and(|entry| draft_ids.iter().any(|id| id == entry))
    {
        return Ok(refuse_trial("this draft has no step for work to start on."));
    }

    let target = match read["pipelineId"].as_str() {
        None => None,
        Some(id) => {
            let found = store
                .read(|connection| crate::core::repo::pipelines::get_pipeline(connection, id))?;
            if found.is_none() {
                return Ok(refuse_trial(
                    "the pipeline this draft changes no longer exists.",
                ));
            }
            found
        }
    };
    let base_name = [&read["newPipelineName"], &read["rename"]]
        .into_iter()
        .find(|name| !name.is_null())
        .map(s)
        .or_else(|| target.as_ref().map(|target| s(&target["name"])))
        .unwrap_or_else(|| "Pipeline".into());
    let project_id = match &target {
        Some(target) => target["projectId"].clone(),
        None => conversation["projectId"].clone(),
    };
    let project_id = if project_id.is_null() {
        conversation["projectId"].clone()
    } else {
        project_id
    };
    if let Some(problem) = no_workspace_problem(store, &project_id)? {
        return Ok(refuse_trial(&problem));
    }
    if let Some(problem) = held_elsewhere_problem(store, &project_id, start.on_the_record)? {
        return Ok(refuse_trial(&problem));
    }

    let mut step_ids = Map::new();
    for id in &draft_ids {
        step_ids.insert(id.clone(), json!(store.new_id()));
    }
    let live_ids: Vec<String> = match &target {
        None => Vec::new(),
        Some(target) => store
            .read(|connection| {
                crate::core::repo::pipelines::list_steps_for_pipeline(connection, &s(&target["id"]))
            })?
            .iter()
            .map(|step| s(&step["id"]))
            .collect(),
    };
    let mapped = |id: &str| step_ids.get(id).map_or_else(|| id.to_owned(), s);

    in_transaction(store, || {
        let writer = std::sync::Arc::clone(store.writer());
        let icon = match (&read["icon"], &target) {
            (Value::Null, Some(target)) => target["icon"].clone(),
            (icon, _) => icon.clone(),
        };
        let now = store.now();
        let pipeline_id = store.write(|connection| {
            let id = crate::core::boot::templates::graph::create_pipeline(
                connection,
                &writer,
                &project_id,
                &json!(format!("{base_name} (trial)")),
                &icon,
                now,
            )?;
            trials_repo::mark_trial_pipeline(
                connection,
                &id,
                &conversation["id"],
                &target
                    .as_ref()
                    .map_or(Value::Null, |target| target["id"].clone()),
                store.now(),
            )?;
            let sources: Map<String, Value> = draft_ids
                .iter()
                .filter(|id| live_ids.contains(id))
                .map(|id| (mapped(id), json!(id)))
                .collect();
            trials_repo::write_trial_step_sources(connection, &id, &Value::Object(sources))?;
            let actions = read["actions"].as_array().cloned().unwrap_or_default();
            trials_repo::write_trial_actions(connection, &id, &actions, store.now())?;
            Ok(id)
        })?;
        let module_ids = grant_modules(deps, &pipeline_id, &steps, start)?;

        let mut trial_steps = Vec::with_capacity(steps.len());
        for step in &steps {
            let mut fields = step.as_object().cloned().unwrap_or_default();
            if fields.get("type") == Some(&json!("module"))
                && let Some(Value::String(named)) = fields.get("entryAction").cloned()
            {
                let runs = module_ids.get(&named).map_or(named, s);
                let version = store
                    .read(|connection| trials_repo::newest_module_version(connection, &runs))?;
                fields.insert("entryAction".into(), json!(runs));
                fields.insert("moduleVersion".into(), version);
            }
            remap_step_references(&mut fields, &mapped);
            fields.insert("id".into(), json!(mapped(&s(&step["id"]))));
            fields.insert("pipelineId".into(), json!(pipeline_id));
            trial_steps.push(Value::Object(fields));
        }
        let trial_routes: Vec<Value> = routes
            .iter()
            .map(|route| {
                let mut fields = route.as_object().cloned().unwrap_or_default();
                fields.insert("pipelineId".into(), json!(pipeline_id));
                fields.insert("fromStepId".into(), json!(mapped(&s(&route["fromStepId"]))));
                fields.insert("target".into(), json!(mapped(&s(&route["target"]))));
                Value::Object(fields)
            })
            .collect();
        let entry_rules = read
            .get("entryRules")
            .filter(|rules| !crate::core::unported::is_undefined(rules))
            .and_then(Value::as_array)
            .cloned();
        let actions = read["actions"].as_array().cloned().unwrap_or_default();
        let saved = save_trial_graph(
            deps,
            &TrialSave {
                pipeline_id: &pipeline_id,
                steps: &trial_steps,
                routes: &trial_routes,
                entry_step_id: &json!(mapped(&s(&entry))),
                entry_rules: entry_rules.as_deref(),
                actions: &actions,
            },
            notified,
        )?;
        if let Err(problems) = saved {
            return Ok(refuse_trial(&refusal_of(&problems)));
        }
        let trial = store
            .read(|connection| trials_repo::get_trial_pipeline(connection, &pipeline_id))?
            .unwrap_or(Value::Null);
        Ok(Ok(Created {
            trial,
            step_ids: step_ids.clone(),
            module_ids,
        }))
    })
}

/// `grantModules(db, trialPipelineId, steps, grantedBy, carried)`.
fn grant_modules(
    deps: Deps<'_>,
    trial_pipeline_id: &str,
    steps: &[Value],
    start: &TrialStart,
) -> Outcome<Map<String, Value>> {
    let store = deps.store;
    let mut module_ids = Map::new();
    for step in steps {
        let Some(named) = step["entryAction"].as_str() else {
            continue;
        };
        if step["type"] != "module" || module_ids.contains_key(named) {
            continue;
        }
        let module = deps.find("getModule", vec![json!(named)])?;
        let Some(module) = module.filter(|module| module["archivedAt"].is_null()) else {
            continue;
        };
        let module_id = s(&module["id"]);
        let choice = super::modules::trial_module_for(deps, &module_id, &start.carried)?;
        let runs = if choice["kind"] == "fork" {
            return Err(not_ported_yet("forkModuleForTrial"));
        } else {
            s(&choice["moduleId"])
        };
        let id = store.new_id();
        let at = store.now();
        store.write(|connection| {
            trials_repo::grant_trial(
                connection,
                &id,
                &runs,
                trial_pipeline_id,
                &start.granted_by,
                at,
            )
        })?;
        module_ids.insert(module_id, json!(runs));
    }
    Ok(module_ids)
}

// ── Filing a test item ──────────────────────────────────────────────

/// `fileTrialItem(db, engine, input, place, { wake })`: the item, or the problem.
pub fn file_trial_item(
    deps: Deps<'_>,
    notified: &dyn Fn(),
    input: &Value,
    on_the_record: bool,
    wake: bool,
) -> Outcome<Result<Value, String>> {
    let store = deps.store;
    let trial_id = s(&input["trialPipelineId"]);
    let trial = store.read(|connection| trials_repo::get_trial_pipeline(connection, &trial_id))?;
    let pipeline = match &trial {
        None => None,
        Some(_) => store
            .read(|connection| crate::core::repo::pipelines::get_pipeline(connection, &trial_id))?,
    };
    let Some(pipeline) = pipeline else {
        return Ok(Err(
            "That is not a trial pipeline, so nothing was filed on it.".into(),
        ));
    };
    if pipeline["entryStepId"].is_null() {
        return Ok(Err("That trial has no step for work to start on.".into()));
    }
    let project_id = pipeline["projectId"].clone();
    let no_disk = match no_workspace_problem(store, &project_id)? {
        Some(problem) => Some(problem),
        None => held_elsewhere_problem(store, &project_id, on_the_record)?,
    };
    if let Some(problem) = no_disk {
        return Ok(Err(format!("Nothing was filed: {problem}")));
    }
    let attached = store.read(|connection| {
        crate::core::repo::projects::project_workspace_list(connection, &s(&project_id))
    })?;
    let disks: Vec<&Value> = attached
        .iter()
        .filter(|workspace| workspace["kind"] != NONE_KIND)
        .collect();
    let workspace_id = match &input["workspaceId"] {
        Value::String(named) => {
            let Some(workspace) = attached.iter().find(|workspace| workspace["id"] == *named)
            else {
                return Ok(Err("That workspace is not on the trial's project.".into()));
            };
            if workspace["kind"] == NONE_KIND {
                return Ok(Err("Nothing was filed: that workspace has no disk behind it, and a trial's test items work on a real one. Name a repository or a folder.".into()));
            }
            workspace["id"].clone()
        }
        _ if disks.len() > 1 => {
            return Ok(Err(format!(
                "The trial's project has {} workspaces with a disk, so a test item has to say which one it works on.",
                disks.len()
            )));
        }
        _ => disks
            .first()
            .map_or(Value::Null, |workspace| workspace["id"].clone()),
    };

    let or_null = |key: &str| match input.get(key) {
        None => Value::Null,
        Some(value) if crate::core::unported::is_undefined(value) => Value::Null,
        Some(value) => value.clone(),
    };
    let created = crate::core::roles::item_create::create_item(
        store,
        &json!({
            "type": input["type"],
            "projectId": project_id,
            "workspaceId": workspace_id,
            "title": input["title"],
            "body": or_null("body"),
            "spec": or_null("spec"),
            "pipelineId": trial_id,
            "stepId": pipeline["entryStepId"],
            "trialAt": store.now(),
            "jiraSync": false,
        }),
    )?;
    let item = match created {
        Ok(item) => item,
        Err(problem) => return Ok(Err(problem)),
    };
    if wake {
        super::trial_loop::wake_on_filing(deps, &s(&item["id"]))?;
    }
    notified();
    Ok(Ok(item))
}
