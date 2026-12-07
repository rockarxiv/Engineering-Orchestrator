//! `savePipeline(db, engine, input, undefined, { judgeActionsOnly: true })` (`ipc/configCommands.ts`)
//! as a trial's save calls it (W8 C8b): the graph a trial is materialised with, or a revised draft
//! applied to it, judged as a publish judges one and written with the version that freezes it.
//!
//! The one `savePipeline` is `pipeline:save`'s ([`crate::core::channels::pipelines::save`],
//! W8 C4a); a trial's is that function told `judgeActionsOnly` (EO-832: it judges with the
//! draft's definitions laid over the installation's, keeps them on the trial's row, and writes
//! none), with no removed step's secrets reported and nothing restored. A module entry rule is
//! judged with whether this process runs modules, as the channels beside it were told (W8 LC-1);
//! what the save still hands the backend (definitions ajv would have to vouch for) is thrown here,
//! naming it.

use serde_json::{Map, Value, json};

use crate::core::channels::pipelines::save::{SaveOptions, Saved as Answered, save_pipeline};
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

/// What a trial's save is handed: `IpcPayload<"pipeline:save">` short of what a trial never sends.
pub struct TrialSave<'a> {
    pub pipeline_id: &'a str,
    pub steps: &'a [Value],
    pub routes: &'a [Value],
    pub entry_step_id: &'a Value,
    /// `input.entryRules`, absent where the draft set none.
    pub entry_rules: Option<&'a [Value]>,
    /// `input.actions`: judged with, never written.
    pub actions: &'a [Value],
}

/// What the save answered: the version it filed, or the problems that refused it.
pub type Saved = Result<Value, Vec<Value>>;

/// `savePipeline(db, engine, input, undefined, { judgeActionsOnly: true })`, judged in the
/// person's active project. The engine is told by the caller, once the save has written
/// (`notified`).
pub fn save_trial_graph(
    deps: Deps<'_>,
    save: &TrialSave<'_>,
    notified: &dyn Fn(),
) -> Outcome<Saved> {
    let active = crate::core::roles::pipeline_judgements::active_project_id(deps)?;
    let mut input = Map::new();
    input.insert("pipelineId".into(), json!(save.pipeline_id));
    input.insert("steps".into(), Value::Array(save.steps.to_vec()));
    input.insert("routes".into(), Value::Array(save.routes.to_vec()));
    input.insert("entryStepId".into(), save.entry_step_id.clone());
    if let Some(rules) = save.entry_rules {
        input.insert("entryRules".into(), Value::Array(rules.to_vec()));
    }
    input.insert("actions".into(), Value::Array(save.actions.to_vec()));
    let options = SaveOptions {
        created_by: None,
        judge_actions_only: true,
        module_host: crate::core::channels::pipelines::save::installed_module_host(),
    };
    match save_pipeline(deps.store, &active, &Value::Object(input), &options, None)? {
        Answered::HandBack(name) => Err(Thrown(format!(
            "{name} is the backend's, and a trial's save cannot hand a call back to it"
        ))),
        Answered::Answer(answer) if answer["saved"] == Value::Bool(true) => {
            notified();
            Ok(Ok(answer["version"].clone()))
        }
        Answered::Answer(answer) => Ok(Err(answer["problems"]
            .as_array()
            .cloned()
            .unwrap_or_default())),
    }
}

/// The problems a refused save is said with: its errors' messages, joined.
pub fn refusal_of(problems: &[Value]) -> String {
    problems
        .iter()
        .filter(|problem| problem["severity"] == "error")
        .map(|problem| problem["message"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>()
        .join(" ")
}
