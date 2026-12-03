//! The context a turn opens with, built by the core (rust/W8.md R2): `buildTurnContext`
//! (`supervisor/buildDispatchContext.ts`), the DB-facing half of what an agent is given, whose
//! pure half `eo_engine::context` already ports — the full assembly for a conversational action
//! or an agent that reads the whole thread, the seed for a step-owning agent, the follow-up for a
//! thread carried on (EO-89, EO-91, KAN-161, EO-298).
//!
//! **What is the pack's is asked of the pack**, through [`crate::pack::Pack`]'s methods, whose
//! defaults ask Node's pack: the section renderers (`context.sections`, each renderer's text for
//! this turn's one render input), the task framing a pack adds to an action it means something
//! by (`context.taskAppendix`: the developer pack's `reviewAppendix ?? implementAppendix`), and
//! where a stacked dependency stands (`context.dependencyNotes`, `stackedDependencyNotes`).
//!
//! **Where the core cannot vouch, Node answers the whole call.** A role's own definitions the core
//! cannot tell ajv compiles, and a trial item whose proposed actions are laid over the
//! installation's (`registryForItem`'s `withProposedActions`), are the registry R1 hands to Node
//! too; here the same `context.buildTurnContext` goes to Node with the same arguments.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::asked::JsMap;
use super::build_dispatch_context::{
    DEFAULT_CONTEXT_MAX_TOKENS, attribute_comment, follow_up_comments,
};
use super::composition::{require_agent, require_item};
use super::run_supervisor::{Supervisor, text};
use super::seams::{LocalFuture, Pack};
use super::step_attribution::{
    create_step_attribution, human_comments_since, last_run_of, latest_comment_per_step,
};
use crate::core::store::Thrown;
use crate::core::unported::Deps;
use eo_engine::context::{
    AssembleContextInput, AssembleFollowUpContextInput, AssembleSeedContextInput,
    SectionRenderInput, SectionRenderer,
};

/// `CONVERSATION_ACTIONS`: the actions whose material is the conversation.
const CONVERSATION_ACTIONS: [&str; 5] = ["intake", "refine", "assist", "scenario", "interpret"];

/// `PREVIEW_TASK_NOTE` (`preview.ts`, EO-313).
const PREVIEW_TASK_NOTE: &str = concat!(
    "**This item is a preview.** Nothing here reaches anybody: no message is sent, no file is written outside ",
    "this run's own empty directory, and nothing is charged. Answer as you would for real work — the point is to ",
    "show what the pipeline does — but treat every side effect as something you describe rather than perform."
);

const RESPOND_ACTION: &str = super::manual_dispatch::RESPOND_ACTION;
const INTERPRET_ACTION: &str = super::manual_dispatch::INTERPRET_ACTION;
const SCENARIO_ACTION: &str = crate::core::roles::prompts::SCENARIO_ACTION;

fn thrown(error: Thrown) -> String {
    error.0
}

/// `context.buildTurnContext({ itemId, agentId, action, resumingRunId })`.
pub fn build_turn_context(
    supervisor: Rc<Supervisor>,
    pack: Rc<dyn Pack>,
    args: Value,
) -> LocalFuture<Result<Value, String>> {
    Box::pin(async move {
        let item = require_item(&supervisor, &args["itemId"])?;
        let agent = require_agent(&supervisor, &args["agentId"])?;
        let Some(registry) = Registry::read(&supervisor, &item)? else {
            return pack.call("context", "buildTurnContext", args, None).await;
        };
        let action = match &args["action"] {
            Value::String(action) => action.clone(),
            other => other.to_string(),
        };
        let resuming = match args["resumingRunId"].as_str() {
            Some(id) => supervisor.get_run(id).map_err(thrown)?,
            None => None,
        };
        let turn = Turn {
            supervisor: &supervisor,
            pack: pack.as_ref(),
            registry,
            item: &item,
            agent: &agent,
            action: &action,
        };
        let text = turn.build(resuming.as_ref()).await?;
        Ok(Value::String(text))
    })
}

/// The registry one item sees, as far as a turn's context asks it: the actions roles define for
/// themselves (`registryForItem(db, item).actionDefinitions`).
struct Registry {
    definitions: Vec<(String, Vec<Value>)>,
}

impl Registry {
    /// `None` where Node answers: a definition the core cannot vouch for, or a trial's proposals.
    fn read(supervisor: &Supervisor, item: &Value) -> Result<Option<Self>, String> {
        let pipeline = item["pipelineId"].as_str().map(str::to_owned);
        let on_trial = !item["trialAt"].is_null();
        supervisor
            .store
            .read(|connection| {
                Ok((|| -> Result<Option<Self>, String> {
                    if let (Some(pipeline), true) = (&pipeline, on_trial)
                        && super::registry_answers::trial_proposes(connection, pipeline)?
                    {
                        return Ok(None);
                    }
                    Ok(crate::ported::knowledge::defined_actions(connection)?
                        .map(|definitions| Self { definitions }))
                })())
            })
            .map_err(thrown)?
    }

    /// `definedActionFor(registry, role, action)`.
    fn defined(&self, role: Option<&str>, action: &str) -> Option<&Value> {
        let role = role?;
        self.definitions
            .iter()
            .find(|(held, _)| held == role)?
            .1
            .iter()
            .find(|view| view["action"].as_str() == Some(action))
    }
}

/// One turn's context being built.
struct Turn<'t> {
    supervisor: &'t Supervisor,
    pack: &'t dyn Pack,
    registry: Registry,
    item: &'t Value,
    agent: &'t Value,
    action: &'t str,
}

impl Turn<'_> {
    fn deps(
        &self,
    ) -> (
        super::run_supervisor::Answers<'_>,
        &crate::core::store::Store,
    ) {
        self.supervisor.deps()
    }

    fn ask(&self, function: &str, args: Vec<Value>) -> Result<Value, String> {
        self.supervisor.ask(function, args).map_err(thrown)
    }

    fn list(&self, function: &str, args: Vec<Value>) -> Result<Vec<Value>, String> {
        Ok(self
            .ask(function, args)?
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    fn role(&self) -> Option<&str> {
        self.agent["role"].as_str()
    }

    /// `buildTurnContext`: the follow-up when a thread is carried on; else the full assembly for
    /// an agent that reads the whole thread or a conversational action; else the seed.
    async fn build(&self, resuming: Option<&Value>) -> Result<String, String> {
        if let Some(prior) = resuming {
            return self.follow_up(prior).await;
        }
        let whole = core_agent_capabilities_rs::port::full_thread_enabled(self.agent.clone())?
            || CONVERSATION_ACTIONS.contains(&self.action);
        if whole {
            self.dispatch().await
        } else {
            self.seed().await
        }
    }

    fn agents(&self) -> Result<Vec<Value>, String> {
        self.list("listAgents", Vec::new())
    }

    fn comments_of(&self, item_id: &Value) -> Result<Vec<Value>, String> {
        self.list("listCommentsForItem", vec![item_id.clone()])
    }

    fn sandboxed(&self) -> Result<bool, String> {
        core_domain_rs::port::agent_sandboxed(self.agent.clone())
    }

    /// `stepForItem(db, item)?.planMode ?? false`.
    fn plan_mode(&self) -> Result<bool, String> {
        Ok(self
            .supervisor
            .step_for_item(self.item)
            .map_err(thrown)?
            .and_then(|step| step["planMode"].as_bool())
            .unwrap_or(false))
    }

    /// `packMeaningInForce(db, item, role, action)`: no definition of the action by the
    /// dispatched role (a preview's agent is not its role's, EO-313).
    fn pack_action(&self) -> bool {
        let role = if self.item["previewAt"].is_null() {
            self.role()
        } else {
            None
        };
        self.registry.defined(role, self.action).is_none()
    }

    /// `outputView(db, item, agentsById)`: the item's current output, attributed, or null.
    fn current_output(&self, comments: &[Value], agents: &[Value]) -> Value {
        comments
            .iter()
            .rev()
            .find(|comment| comment["kind"] == "output")
            .map_or(Value::Null, |output| attribute_comment(output, agents))
    }

    /// `itemView(db, item)`: the item as a prompt sees it. `actionOverrides` is the type's
    /// resolved overrides as a map's entries, rebuilt as a `Map` where a renderer reads it.
    fn item_view(&self) -> Result<Value, String> {
        let item = self.item;
        let type_ = match item["typeId"].as_str() {
            Some(id) => {
                crate::core::roles::item_type_commands::get_item_type(&self.supervisor.store, id)
                    .map_err(thrown)?
            }
            None => None,
        };
        let criteria = crate::ported::registry::acceptance_criteria(
            item.get("spec"),
            type_.as_ref().and_then(|type_| type_.get("specShape")),
        );
        let workspace = {
            let (answers, store) = self.deps();
            super::workspace_resolution::resolve_item_workspace(Deps::new(store, &answers), item)
                .map_err(thrown)?
        };
        let files: Vec<Value> = self
            .list("listItemAttachments", vec![item["id"].clone()])?
            .iter()
            .map(|file| {
                json!({
                    "id": file["id"],
                    "name": file["name"],
                    "mimeType": file["mimeType"],
                    "size": file["size"],
                    "origin": if file["managed"] == true { "eo" } else { "legacy" },
                    "synchronizationState": "local",
                })
            })
            .collect();
        Ok(json!({
            "key": item["key"],
            "title": item["title"],
            "body": item["body"],
            "acceptanceCriteria": criteria,
            "actionOverrides": action_overrides_for(type_.as_ref()),
            "workspaceKind": workspace["kind"],
            "files": files,
        }))
    }

    /// The pack's section renderers, each asked for its text for this turn's one render input
    /// (`context.sections`), as renderers whose `render` answers that text.
    async fn sections(
        &self,
        input: &SectionRenderInput<'_>,
    ) -> Result<Vec<SectionRenderer<'static>>, String> {
        let rendered = self
            .pack
            .call("context", "sections", json!({ "input": input }), None)
            .await?;
        Ok(rendered
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|section| {
                let text = section["text"].as_str().map(str::to_owned);
                SectionRenderer {
                    id: section["id"].clone(),
                    after: section["after"].clone(),
                    volatile: section["volatile"].clone(),
                    render: Some(Box::new(move |_: &SectionRenderInput<'_>| Ok(text.clone()))),
                }
            })
            .collect())
    }

    /// `taskAppendixFor(db, item, action, role)`: the framing this action's task line carries,
    /// under the role's own definition of it, under a preview's note.
    async fn task_appendix(&self, role: Option<&str>) -> Result<Option<String>, String> {
        let framed = self
            .pack
            .call(
                "context",
                "taskAppendix",
                json!({ "itemId": self.item["id"], "action": self.action, "role": role }),
                None,
            )
            .await?;
        let framing = match framed {
            Value::String(framing) => Some(framing),
            _ if self.action == SCENARIO_ACTION => Some(
                crate::core::roles::scenario::scenario_task_appendix(
                    &self.supervisor.store,
                    self.item,
                )
                .map_err(thrown)?,
            ),
            _ => match self.interpret_appendix()? {
                Some(framing) => Some(framing),
                None => mention_appendix(self.action),
            },
        };
        let defining = if self.item["previewAt"].is_null() {
            role
        } else {
            None
        };
        let definition = match self.registry.defined(defining, self.action) {
            Some(defined) => Some(
                core_schemas_actiondefinition_rs::port::render_action_definition_task(
                    defined.clone(),
                )?,
            ),
            None => None,
        };
        let for_action = match (definition, framing) {
            (None, framing) => framing,
            (Some(definition), None) => Some(definition),
            (Some(definition), Some(framing)) => Some(format!("{definition}\n\n{framing}")),
        };
        if self.item["previewAt"].is_null() {
            return Ok(for_action);
        }
        Ok(Some(match for_action {
            None => PREVIEW_TASK_NOTE.to_owned(),
            Some(for_action) => format!("{PREVIEW_TASK_NOTE}\n\n{for_action}"),
        }))
    }

    /// `interpretAppendix(db, item, action)` (EO-184).
    fn interpret_appendix(&self) -> Result<Option<String>, String> {
        if self.action != INTERPRET_ACTION {
            return Ok(None);
        }
        let answer = crate::core::roles::answers::newest_answer_to_last_ask(
            &self.supervisor.store,
            text(self.item, "id"),
        )
        .map_err(thrown)?;
        let offered: Vec<String> = answer
            .as_ref()
            .and_then(|answer| answer["offered"].as_array())
            .map(|offered| {
                offered
                    .iter()
                    .map(|option| format!("\"{}\"", js_string(option)))
                    .collect()
            })
            .unwrap_or_default();
        let offered = if offered.is_empty() {
            "It offered no set answers, so there is no list to choose from.".to_owned()
        } else {
            format!(
                "It offered these answers, and any one of them is usable verbatim: {}.",
                offered.join(", ")
            )
        };
        let said = answer.as_ref().map_or_else(String::new, |answer| {
            format!(
                " What they said: \"{}\".",
                excerpt_for_task(&js_string(&answer["text"]))
            )
        });
        Ok(Some(
            [
                format!("A step here stopped and asked a question, and somebody answered it in their own words rather than by picking one of the answers on offer. {offered}{said}"),
                "The step runs EO's own code and cannot read a sentence — left alone it would ask the identical question again — so you are reading it for the step.".to_owned(),
                "Do one of three things, and the shape you return says which.".to_owned(),
                "**answered**: the reply means one of the answers the step can use, and `answer` is that answer in the step's own words, not a paraphrase of the sentence. It is posted where the step looks for it and the step is run again.".to_owned(),
                "**acted**: the reply asked for something to be done rather than answered. Do it with your tools, say what you did in `summary`, and set `retry` to whether the step should now be run again.".to_owned(),
                "**unusable**: you cannot honestly read it as either. Say what is missing in `problem`; it is quoted back and the person answers again.".to_owned(),
                "The ticket does not move and this run changes nothing about where it stands. Do not answer on the person's behalf: if two of the options fit and nothing chooses between them, that is `unusable` or a question, not a guess.".to_owned(),
            ]
            .join("\n\n"),
        ))
    }

    /// `stackedDependencyNotes(db, item)`: the pack's word on where the dependency this item's
    /// branch is built on stands, by its key.
    async fn dependency_notes(&self) -> Result<Value, String> {
        self.pack
            .call(
                "context",
                "dependencyNotes",
                json!({ "itemId": self.item["id"] }),
                None,
            )
            .await
    }

    /// `webhookPayloadForItem(db, itemId)`: the event this item was made from (EO-334).
    fn untrusted_payload(&self) -> Result<Option<String>, String> {
        use rusqlite::OptionalExtension;
        let id = text(self.item, "id").to_owned();
        self.supervisor
            .store
            .read(|connection| {
                connection
                    .query_row(
                        "SELECT payload FROM job_events WHERE (job_events.item_id = ?1 AND job_events.outcome = 'created') LIMIT 1",
                        [&id],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()
                    .map(Option::flatten)
            })
            .map_err(thrown)
    }

    /// The repositories among the project's workspaces (KAN-17, EO-299).
    fn repositories(&self) -> Result<Vec<Value>, String> {
        let Some(project) = self.item["projectId"].as_str() else {
            return Ok(Vec::new());
        };
        Ok(self
            .list("projectWorkspaceList", vec![json!(project)])?
            .into_iter()
            .filter(|workspace| workspace["kind"] == "git-worktree")
            .collect())
    }

    /// `shippedSummary(db, itemId)`: the structured result of a dependency's last succeeded run.
    fn shipped_summary(&self, item_id: &Value) -> Result<String, String> {
        let mut succeeded: Vec<Value> = self
            .list("listRunsForItem", vec![item_id.clone()])?
            .into_iter()
            .filter(|run| {
                run["status"] == "succeeded"
                    && run.get("result").is_some_and(|result| !result.is_null())
                    && !eo_js::Js::of(&run["dryRun"]).truthy()
            })
            .collect();
        let ended = |run: &Value| run["endedAt"].as_f64().unwrap_or(0.0);
        succeeded.sort_by(|a, b| {
            ended(b)
                .partial_cmp(&ended(a))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    crate::core::providers::paths::locale_compare(text(b, "id"), text(a, "id"))
                })
        });
        let Some(run) = succeeded
            .first()
            .filter(|run| eo_js::Js::of(&run["result"]).truthy())
        else {
            return Ok("(no recorded result yet)".into());
        };
        let parsed = core_execution_rs::port::parsed_result_of(run["result"].clone())?;
        Ok(crate::core::memory::js::stringify(&parsed))
    }

    /// `listDependencies(db, itemId)`, each edge's item where it is still there.
    fn dependencies(&self) -> Result<Vec<Value>, String> {
        let mut found = Vec::new();
        for edge in self.list("listDependencies", vec![self.item["id"].clone()])? {
            if let Some(dependency) = edge["dependsOnId"]
                .as_str()
                .map(|id| self.supervisor.get_item(id))
                .transpose()
                .map_err(thrown)?
                .flatten()
            {
                found.push(dependency);
            }
        }
        Ok(found)
    }

    fn render_input<'i>(
        &'i self,
        item: &'i Value,
        current_output: &'i Value,
    ) -> Result<SectionRenderInput<'i>, String> {
        Ok(SectionRenderInput {
            action: self.action,
            item,
            plan_mode: self.plan_mode()?,
            pack_action: self.pack_action(),
            sandboxed: self.sandboxed()?,
            current_output,
        })
    }

    /// `buildDispatchContext(db, item, action, sectionRenderers, maxTokens, role, sandboxed)`.
    async fn dispatch(&self) -> Result<String, String> {
        let agents = self.agents()?;
        let parent = match self.item["parentId"].as_str() {
            Some(id) => self.supervisor.get_item(id).map_err(thrown)?,
            None => None,
        };
        let parent_feature = match &parent {
            Some(parent) => Some(json!({
                "key": parent["key"],
                "title": parent["title"],
                "body": parent["body"],
                "pinnedComments": self
                    .comments_of(&parent["id"])?
                    .iter()
                    .filter(|comment| comment["pinned"] == true)
                    .map(|comment| attribute_comment(comment, &agents))
                    .collect::<Vec<_>>(),
            })),
            None => None,
        };
        let notes = self.dependency_notes().await?;
        let mut dependencies = Vec::new();
        for dependency in self.dependencies()? {
            let mut entry = json!({
                "key": dependency["key"],
                "title": dependency["title"],
                "summary": self.shipped_summary(&dependency["id"])?,
            });
            if let Some(note) = notes
                .get(text(&dependency, "key"))
                .filter(|note| eo_js::Js::of(note).truthy())
            {
                entry["note"] = note.clone();
            }
            dependencies.push(entry);
        }
        let repositories: Vec<Value> = self.repositories()?.iter().map(repository_view).collect();
        let comments = self.comments_of(&self.item["id"])?;
        let item = self.item_view()?;
        let current_output = self.current_output(&comments, &agents);
        let input = self.render_input(&item, &current_output)?;
        let section_renderers = self.sections(&input).await?;
        let task_appendix = self.task_appendix(self.role()).await?;
        let assembled = eo_engine::context::assemble_context(&AssembleContextInput {
            action: self.action.to_owned(),
            task_appendix,
            repositories: Some(repositories),
            plan_mode: Some(input.plan_mode),
            pack_action: Some(input.pack_action),
            sandboxed: Some(input.sandboxed),
            section_renderers,
            item: item.clone(),
            current_output: Some(current_output.clone()),
            untrusted_payload: self.untrusted_payload()?,
            parent_feature,
            comment_thread: comments
                .iter()
                .map(|comment| attribute_comment(comment, &agents))
                .collect(),
            dependencies,
            max_tokens: f64::from(DEFAULT_CONTEXT_MAX_TOKENS),
        })?;
        Ok(assembled.full_text)
    }

    /// `buildFollowUpContext(db, item, agent, action, priorRun, { taskAppendix, sectionRenderers })`.
    async fn follow_up(&self, prior: &Value) -> Result<String, String> {
        let task_appendix = self.task_appendix(self.role()).await?;
        let agents = self.agents()?;
        let new_comments = {
            let (answers, store) = self.deps();
            follow_up_comments(
                Deps::new(store, &answers),
                text(self.item, "id"),
                &self.agent["id"],
                prior,
            )
            .map_err(thrown)?
        };
        let comments = self.comments_of(&self.item["id"])?;
        let item = self.item_view()?;
        let current_output = self.current_output(&comments, &agents);
        let input = self.render_input(&item, &current_output)?;
        let section_renderers = self.sections(&input).await?;
        let assembled =
            eo_engine::context::assemble_follow_up_context(&AssembleFollowUpContextInput {
                action: self.action.to_owned(),
                task_appendix,
                new_comments,
                section_renderers: Some(section_renderers),
                item: item.clone(),
                plan_mode: Some(input.plan_mode),
                pack_action: Some(input.pack_action),
                sandboxed: Some(input.sandboxed),
                current_output: Some(current_output.clone()),
                max_tokens: f64::from(DEFAULT_CONTEXT_MAX_TOKENS),
            })?;
        Ok(assembled.full_text)
    }

    /// `triggerComment(db, item, agent, action, agentsById)`: the open mention aimed at this
    /// agent that woke a `respond` dispatch, the newest.
    fn trigger_comment(
        &self,
        comments: &[Value],
        agents: &[Value],
    ) -> Result<Option<Value>, String> {
        if self.action != RESPOND_ACTION {
            return Ok(None);
        }
        let mut asking = None;
        for comment in comments {
            let mentions = crate::core::store::comments::list_mentions_for_comment(
                &self.supervisor.store,
                text(comment, "id"),
            )
            .map_err(thrown)?;
            let aimed = mentions.as_array().into_iter().flatten().any(|mention| {
                mention["status"] == "open"
                    && mention["targetType"] == "agent"
                    && mention["targetId"] == self.agent["id"]
            });
            if aimed {
                asking = Some(comment);
            }
        }
        Ok(asking.map(|comment| attribute_comment(comment, agents)))
    }

    /// `buildSeedContext(db, item, agent, action, sectionRenderers)`.
    async fn seed(&self) -> Result<String, String> {
        let agents = self.agents()?;
        let item_id = self.item["id"].clone();
        let comments = self.comments_of(&item_id)?;
        let runs = self.list("listRunsForItem", vec![item_id.clone()])?;
        let transitions = self.list("listTransitionsForItem", vec![item_id.clone()])?;
        let attribution =
            create_step_attribution(self.item, &transitions, &runs).map_err(thrown)?;
        let mut step_names = JsMap::new();
        if let Some(pipeline) = self.item["pipelineId"].as_str() {
            for step in self.list("listStepsForPipeline", vec![json!(pipeline)])? {
                step_names.set(step["id"].clone(), step["name"].clone());
            }
        }
        let said: Vec<Value> = comments
            .iter()
            .filter(|comment| comment["kind"] != "output")
            .cloned()
            .collect();
        let step_comments: Vec<Value> = latest_comment_per_step(&said, &attribution)
            .map_err(thrown)?
            .iter()
            .map(|entry| {
                json!({
                    "stepName": step_names.get(&entry["stepId"]).cloned().unwrap_or_else(|| entry["stepId"].clone()),
                    "comment": attribute_comment(&entry["comment"], &agents),
                })
            })
            .collect();
        let prior = last_run_of(&runs, &self.agent["id"]).map_err(thrown)?;
        let human_comments: Vec<Value> = human_comments_since(&said, prior.as_ref())
            .map_err(thrown)?
            .iter()
            .map(|comment| attribute_comment(comment, &agents))
            .collect();
        let repositories = self.repositories()?;
        let trigger = self.trigger_comment(&comments, &agents)?;
        let current_output = self.current_output(&comments, &agents);

        let mut shown: Vec<Value> = step_comments
            .iter()
            .map(|entry| entry["comment"]["id"].clone())
            .chain(human_comments.iter().map(|comment| comment["id"].clone()))
            .collect();
        if !current_output.is_null() {
            shown.push(current_output["id"].clone());
        }
        shown.extend(
            comments
                .iter()
                .filter(|comment| comment["pinned"] == true)
                .map(|comment| comment["id"].clone()),
        );
        if let Some(trigger) = &trigger {
            shown.push(trigger["id"].clone());
        }
        let omitted: Vec<Value> = comments
            .iter()
            .filter(|comment| !shown.contains(&comment["id"]))
            .map(|comment| attribute_comment(comment, &agents))
            .collect();
        let mut tally: Vec<(String, Value, Value, u64)> = Vec::new();
        for comment in &omitted {
            let name = js_string(&comment["authorName"]);
            match tally
                .iter_mut()
                .find(|(held, _, kind, _)| *held == name && *kind == comment["kind"])
            {
                Some(held) => held.3 += 1,
                None => tally.push((
                    name,
                    comment["authorName"].clone(),
                    comment["kind"].clone(),
                    1,
                )),
            }
        }
        tally.sort_by(|a, b| {
            b.3.cmp(&a.3)
                .then_with(|| crate::core::providers::paths::locale_compare(&a.0, &b.0))
        });

        let task_appendix = self.task_appendix(self.role()).await?;
        let item = self.item_view()?;
        let input = self.render_input(&item, &current_output)?;
        let section_renderers = self.sections(&input).await?;
        let parent_key = match self.item["parentId"].as_str() {
            Some(id) => self
                .supervisor
                .get_item(id)
                .map_err(thrown)?
                .and_then(|parent| parent["key"].as_str().map(str::to_owned)),
            None => None,
        };
        let mut pinned: Vec<Value> = match self.item["parentId"].as_str() {
            Some(parent) => self
                .comments_of(&json!(parent))?
                .into_iter()
                .filter(|comment| comment["pinned"] == true)
                .collect(),
            None => Vec::new(),
        };
        pinned.extend(
            comments
                .iter()
                .filter(|comment| comment["pinned"] == true)
                .cloned(),
        );
        let dependency_keys: Vec<Value> = self
            .dependencies()?
            .iter()
            .map(|dependency| dependency["key"].clone())
            .collect();
        let dependency_notes = self.dependency_notes().await?;
        let repository_name = repositories
            .iter()
            .find(|workspace| workspace["id"] == self.item["workspaceId"])
            .and_then(|workspace| workspace["config"]["name"].as_str().map(str::to_owned));
        let assembled = eo_engine::context::assemble_seed_context(&AssembleSeedContextInput {
            action: self.action.to_owned(),
            task_appendix,
            plan_mode: Some(input.plan_mode),
            pack_action: Some(input.pack_action),
            sandboxed: Some(input.sandboxed),
            item: item.clone(),
            current_output: Some(current_output.clone()),
            section_renderers,
            untrusted_payload: self.untrusted_payload()?,
            repositories: Some(repositories.iter().map(repository_view).collect()),
            repository_name,
            parent_key,
            dependency_keys,
            dependency_notes: Some(dependency_notes),
            pinned_comments: Some(
                pinned
                    .iter()
                    .map(|comment| attribute_comment(comment, &agents))
                    .collect(),
            ),
            trigger_comment: trigger,
            step_comments,
            human_comments,
            omitted: json!({
                "total": omitted.len(),
                "byAuthorAndKind": tally
                    .into_iter()
                    .map(|(_, name, kind, count)| json!({ "authorName": name, "kind": kind, "count": count }))
                    .collect::<Vec<_>>(),
                "attachments": omitted
                    .iter()
                    .flat_map(|comment| comment["attachments"].as_array().cloned().unwrap_or_default())
                    .collect::<Vec<_>>(),
            }),
        })?;
        Ok(assembled.full_text)
    }
}

/// `{ name: workspace.config.name, description: workspace.config.description }`.
fn repository_view(workspace: &Value) -> Value {
    let mut view = Map::new();
    view.insert("name".into(), workspace["config"]["name"].clone());
    if let Some(description) = workspace["config"].get("description") {
        view.insert("description".into(), description.clone());
    }
    Value::Object(view)
}

/// `actionOverridesFor(registry, type ?? UNKNOWN_ITEM_TYPE)`, as the entries of the `Map` it
/// answers: the type's own overrides in front of the defaults the roles declared. A type nobody
/// can find is a leaf that overrides nothing.
fn action_overrides_for(type_: Option<&Value>) -> Value {
    let empty = Map::new();
    let own = type_
        .and_then(|type_| type_["actionOverrides"].as_object())
        .unwrap_or(&empty);
    let container = type_.is_some_and(|type_| type_["container"] == true);
    let mut actions: Vec<String> = Vec::new();
    for action in crate::core::memory::js::js_keys(own)
        .into_iter()
        .map(|(key, _)| key.clone())
        .chain(crate::ported::registry::roles().iter().flat_map(|role| {
            role.action_defaults
                .iter()
                .map(|defaults| defaults.action.to_owned())
        }))
    {
        if !actions.contains(&action) {
            actions.push(action);
        }
    }
    let mut entries = Vec::new();
    for action in actions {
        if let Some(override_) = own.get(&action) {
            entries.push(json!([action, override_]));
            continue;
        }
        let defaults = crate::ported::registry::roles().iter().find_map(|role| {
            role.action_defaults
                .iter()
                .find(|defaults| defaults.action == action)
        });
        if let Some(defaults) = defaults {
            let chosen = if container {
                &defaults.container
            } else {
                &defaults.leaf
            };
            entries.push(json!([
                action,
                { "schema": chosen.schema, "resultKey": chosen.result_key, "poster": chosen.poster }
            ]));
        }
    }
    Value::Array(entries)
}

/// `${value}`.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// `mentionAppendix(action)`: a `respond` dispatch told who is waiting and where its answer goes.
fn mention_appendix(action: &str) -> Option<String> {
    (action == RESPOND_ACTION).then(|| {
        [
            "Somebody `@`-mentioned you in the comment thread below. Answer the most recent thing addressed to you.",
            "Do whatever it actually asks for — this is a real request, not a status check — and then say what you did.",
            "Your `message` is posted to the thread as your own comment, and it is the only part of this run anyone sees.",
            "The ticket does not move; answering a question is not progress through the pipeline.",
        ]
        .join(" ")
    })
}

/// `excerptForTask(text)`: whitespace collapsed, at most 400 UTF-16 units.
fn excerpt_for_task(text: &str) -> String {
    let mut collapsed = String::new();
    let mut in_space = false;
    for character in text.chars() {
        if eo_js::is_js_whitespace(character) {
            in_space = true;
            continue;
        }
        if in_space && !collapsed.is_empty() {
            collapsed.push(' ');
        }
        in_space = false;
        collapsed.push(character);
    }
    let units: Vec<u16> = collapsed.encode_utf16().collect();
    if units.len() > 400 {
        format!("{}…", String::from_utf16_lossy(&units[..400]))
    } else {
        collapsed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_collapses_whitespace_and_stops_at_four_hundred() {
        assert_eq!(excerpt_for_task("  a \n\t b  "), "a b");
        let long = "x".repeat(401);
        assert_eq!(excerpt_for_task(&long), format!("{}…", "x".repeat(400)));
    }

    #[test]
    fn only_respond_is_told_about_the_mention() {
        assert!(mention_appendix("implement").is_none());
        assert!(
            mention_appendix("respond")
                .expect("an appendix")
                .starts_with("Somebody `@`-mentioned you")
        );
    }

    #[test]
    fn a_type_overriding_nothing_has_no_overrides_beyond_the_roles_defaults() {
        let type_ = json!({ "container": false, "actionOverrides": { "qa": { "schema": "qa", "resultKey": "r", "poster": "p" } } });
        let entries = action_overrides_for(Some(&type_));
        assert_eq!(
            entries[0],
            json!(["qa", { "schema": "qa", "resultKey": "r", "poster": "p" }])
        );
        let unknown = action_overrides_for(None);
        assert!(
            unknown
                .as_array()
                .is_some_and(|entries| entries.iter().all(|entry| entry[0] != "qa"))
        );
    }
}
