//! Firing a job (`jobs/fire.ts`): one occurrence, one item, and every way of not firing ending
//! in a message to the job's owner (invariant 8, EO-729).
//!
//! The TypeScript runs `fireJob` as one `db.transaction` whose refusals throw and roll back, and
//! writes the `failed` occurrence and the message after it, outside. Here the caller holds one
//! `BEGIN IMMEDIATE` transaction for the whole decision (the sweep's read of the newest
//! occurrence and every write that follows from it, rust/CORE.md §2), so the item's half runs
//! inside a savepoint that a refusal rolls back, and the failure is written after it in the same
//! transaction — the same rows, committed together.

use rusqlite::Connection;
use serde_json::Value;

use crate::core::ids::Ids;

use super::After;
use super::item::{self, Created, NewItem};
use super::rows::{self, Fallible, Job, NewOccurrence, source};

/// What a trigger puts in place of the template (`FireOverrides`).
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub title: Option<String>,
    pub body: Option<String>,
    pub spec: Option<Value>,
    /// A branch that already exists, to work on instead of cutting one (a watch finding's).
    pub existing_branch: Option<String>,
    /// The repository to file on, in place of the job's own.
    pub workspace_id: Option<String>,
}

/// `FireOptions`.
#[derive(Debug, Clone, Default)]
pub struct FireOptions {
    pub due_at: f64,
    /// When the firing happens; the transaction's `now` when absent.
    pub fired_at: Option<f64>,
    pub overrides: Overrides,
    /// Tell nobody about a refusal (the `failed` occurrence is written all the same).
    pub quiet: bool,
    /// What the pipeline's module entry rules said of this firing's item, worked out beforehand
    /// (`Jobs::job_entry_verdicts`); `None` where nobody asked, and a module rule then refuses.
    pub entry_verdicts: Option<super::entry::Verdicts>,
}

/// `FireResult`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fired {
    /// Whether an occurrence was written at all (`occurrence !== null`).
    pub recorded: bool,
    /// The occurrence written, where one was (`occurrence.id`).
    pub occurrence_id: Option<String>,
    pub item_id: Option<String>,
    pub problem: Option<String>,
    pub refused_at_entry: bool,
    pub refused_for_repository: bool,
}

/// What a firing writes with: the transaction's connection, the ids, its `now`, and where the
/// announcements its writes owe go once it commits.
pub struct Tx<'a> {
    pub connection: &'a Connection,
    pub ids: &'a dyn Ids,
    pub now: i64,
    pub after: &'a mut Vec<After>,
}

impl Tx<'_> {
    #[allow(clippy::cast_precision_loss)]
    pub fn now_f64(&self) -> f64 {
        self.now as f64
    }

    /// `messageJobOwner(db, job, body, { source, options, staysHere })`: answers the message's id.
    pub fn message(
        &mut self,
        job: &Job,
        body: &str,
        source: &str,
        options: Option<&[&str]>,
        stays_here: bool,
    ) -> Fallible<String> {
        let id = self.ids.new_id();
        rows::message_job_owner(
            self.connection,
            &id,
            self.now,
            job,
            &rows::OwnerMessage {
                body,
                source,
                options,
                stays_here,
            },
        )?;
        self.after
            .push(After::push("messages:changed", serde_json::json!({})));
        Ok(id)
    }

    /// `recordOccurrence`.
    pub fn occurrence(&mut self, input: &NewOccurrence<'_>) -> Fallible<String> {
        let id = self.ids.new_id();
        rows::record_occurrence(self.connection, &id, input)?;
        Ok(id)
    }
}

/// Carries a refusal out of the savepoint it rolls back (`Refused`).
struct Refused {
    reason: String,
    at_entry: bool,
    for_repository: bool,
}

impl Refused {
    fn because(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            at_entry: false,
            for_repository: false,
        }
    }
}

/// `fireJob(db, job, options)`. `replica` is `isProjectReplica(db, job.projectId)`, asked of the
/// backend before the transaction (it is the backend's memory, not a row).
pub fn fire_job(
    tx: &mut Tx<'_>,
    job: &Job,
    replica: bool,
    options: &FireOptions,
) -> Fallible<Fired> {
    let due_at = options.due_at;
    let project = match &job.project_id {
        None => None,
        Some(id) => rows::project(tx.connection, id)?,
    };
    let not_ours = match &project {
        Some(project) if project.adopting => Some(format!(
            "\"{}\" is being moved to your organisation's record, so nothing new is filed on it until that is done.",
            project.name
        )),
        _ if replica => Some(
            "This project is on your organisation's record now, so the record files its work rather than this machine."
                .to_owned(),
        ),
        _ => None,
    };
    if let Some(not_ours) = not_ours {
        tx.message(
            job,
            &format!("EO did not run \"{}\". {not_ours}", job.name),
            source::DECLINED,
            None,
            true,
        )?;
        return Ok(Fired {
            recorded: false,
            item_id: None,
            problem: Some(not_ours),
            ..Fired::default()
        });
    }

    tx.connection.execute_batch("SAVEPOINT eo_fire_job")?;
    let attempt = file_it(tx, job, options);
    let created = match attempt {
        Err(error) => {
            tx.connection
                .execute_batch("ROLLBACK TO eo_fire_job; RELEASE eo_fire_job")?;
            return Err(error);
        }
        Ok(Err(refused)) => {
            tx.connection
                .execute_batch("ROLLBACK TO eo_fire_job; RELEASE eo_fire_job")?;
            Err(refused)
        }
        Ok(Ok(filed)) => {
            tx.connection.execute_batch("RELEASE eo_fire_job")?;
            Ok(filed)
        }
    };
    let fired_at = options.fired_at.unwrap_or_else(|| tx.now_f64());
    match created {
        Ok((item_id, occurrence_id)) => Ok(Fired {
            recorded: true,
            occurrence_id: Some(occurrence_id),
            item_id: Some(item_id),
            ..Fired::default()
        }),
        Err(refused) => {
            let occurrence_id = tx.occurrence(&NewOccurrence {
                job_id: &job.id,
                due_at,
                status: "failed",
                fired_at: Some(fired_at),
                reason: Some(&refused.reason),
                item_id: None,
                offer_comment_id: None,
            })?;
            if !options.quiet {
                tx.message(
                    job,
                    &format!("\"{}\" could not run. {}", job.name, refused.reason),
                    source::FAILED,
                    None,
                    false,
                )?;
            }
            Ok(Fired {
                recorded: true,
                occurrence_id: Some(occurrence_id),
                item_id: None,
                problem: Some(refused.reason),
                refused_at_entry: refused.at_entry,
                refused_for_repository: refused.for_repository,
            })
        }
    }
}

/// `firingInput(job, dueAt, overrides, pipelineId, entryStepId, workspaceId)`: the template
/// with its blanks filled, on the pipeline's entry step, in the repository the firing files on.
fn firing_input(
    job: &Job,
    template: &Value,
    options: &FireOptions,
    pipeline_id: &str,
    entry_step_id: String,
    workspace_id: Option<String>,
) -> NewItem {
    let title_template = template["title"].as_str().unwrap_or_default();
    NewItem {
        type_name: template["type"].as_str().unwrap_or_default().to_owned(),
        title: options
            .overrides
            .title
            .clone()
            .unwrap_or_else(|| item::fill_template(title_template, options.due_at, &job.name)),
        body: match &options.overrides.body {
            Some(body) => Some(body.clone()),
            None => template["body"]
                .as_str()
                .map(|body| item::fill_template(body, options.due_at, &job.name)),
        },
        spec: options.overrides.spec.clone(),
        project_id: job.project_id.clone(),
        workspace_id,
        pipeline_id: pipeline_id.to_owned(),
        step_id: entry_step_id,
        created_by: job.owner_id.clone(),
        git: options
            .overrides
            .existing_branch
            .as_deref()
            .map(super::branch::story_git_state),
    }
}

/// What `jobEntryVerdicts` judges: the item this firing would file, as `createItem` would be
/// asked for it, or `None` where there is nothing to judge — no template or pipeline, no entry
/// step, a repository that cannot be answered.
pub fn input_to_judge(
    connection: &Connection,
    job: &Job,
    options: &FireOptions,
) -> Fallible<Option<NewItem>> {
    let (Some(template), Some(pipeline_id)) = (&job.template, &job.pipeline_id) else {
        return Ok(None);
    };
    let Some(pipeline) = rows::pipeline(connection, pipeline_id)? else {
        return Ok(None);
    };
    let Some(entry_step_id) = pipeline.entry_step_id.clone() else {
        return Ok(None);
    };
    let workspace_id = match &options.overrides.workspace_id {
        Some(named) => Some(named.clone()),
        None => match item::job_repository(connection, job)? {
            Ok(found) => found,
            Err(_) => return Ok(None),
        },
    };
    Ok(Some(firing_input(
        job,
        template,
        options,
        &pipeline.id,
        entry_step_id,
        workspace_id,
    )))
}

/// `existingBranchProblem(db, input, branch)`: the check `ctx.createItem`'s door makes, asked of
/// the item as it would be created; a type that does not resolve is left to `createItem`.
fn existing_branch_problem(
    connection: &rusqlite::Connection,
    input: &NewItem,
    branch: &str,
) -> Fallible<Option<String>> {
    let Ok(item_type) =
        item::resolve_item_type(connection, input.project_id.as_deref(), &input.type_name)?
    else {
        return Ok(None);
    };
    super::branch::existing_branch_refusal(
        connection,
        &input.title,
        branch,
        &super::branch::Subject {
            container: item_type.container,
            workspace_id: input.workspace_id.as_deref(),
            project_id: input.project_id.as_deref(),
            step_id: &input.step_id,
        },
    )
}

/// The transaction's half of `fireJob`: the guards, the item and the `fired` occurrence (the
/// item's id and the occurrence's).
fn file_it(
    tx: &mut Tx<'_>,
    job: &Job,
    options: &FireOptions,
) -> Fallible<Result<(String, String), Refused>> {
    if job.paused() {
        return Ok(Err(Refused::because(
            "It is paused, so it files nothing until it is resumed.",
        )));
    }
    if job.deleted() {
        return Ok(Err(Refused::because(
            "It has been deleted, so it files nothing.",
        )));
    }
    let (Some(template), Some(pipeline_id)) = (&job.template, &job.pipeline_id) else {
        return Ok(Err(Refused::because(
            "This job has no pipeline and template to file work with, so there was nothing to create.",
        )));
    };
    let Some(pipeline) = rows::pipeline(tx.connection, pipeline_id)? else {
        return Ok(Err(Refused::because(
            "The pipeline this job files work on no longer exists.",
        )));
    };
    if pipeline.archived {
        return Ok(Err(Refused::because(format!(
            "\"{}\" has been deleted, so nothing new can start on it.",
            pipeline.name
        ))));
    }
    let Some(entry_step_id) = pipeline.entry_step_id.clone() else {
        return Ok(Err(Refused::because(format!(
            "\"{}\" has no step for new work to start on, so there was nowhere to file this.",
            pipeline.name
        ))));
    };
    let workspace_id = match &options.overrides.workspace_id {
        Some(named) => Some(named.clone()),
        None => match item::job_repository(tx.connection, job)? {
            Ok(found) => found,
            Err(problem) => {
                return Ok(Err(Refused {
                    reason: problem,
                    at_entry: false,
                    for_repository: true,
                }));
            }
        },
    };
    let input = firing_input(
        job,
        template,
        options,
        &pipeline.id,
        entry_step_id,
        workspace_id,
    );
    if let Some(branch) = &options.overrides.existing_branch
        && let Some(problem) = existing_branch_problem(tx.connection, &input, branch)?
    {
        return Ok(Err(Refused::because(problem)));
    }
    match item::create_item(
        tx.connection,
        tx.ids,
        tx.now,
        &input,
        options.entry_verdicts.as_ref(),
    )? {
        Created::Refused { problem, at_entry } => Ok(Err(Refused {
            reason: problem,
            at_entry,
            for_repository: false,
        })),
        Created::Item { id } => {
            let fired_at = options.fired_at.unwrap_or_else(|| tx.now_f64());
            let occurrence_id = tx.occurrence(&NewOccurrence {
                job_id: &job.id,
                due_at: options.due_at,
                status: "fired",
                fired_at: Some(fired_at),
                reason: None,
                item_id: Some(&id),
                offer_comment_id: None,
            })?;
            Ok(Ok((id, occurrence_id)))
        }
    }
}
