//! The watch intake (`jobs/watch.ts`, EO-753): each live, unpaused watch job's module run as an
//! intake check every `everyMinutes`, counted from the end of its last check, and each finding
//! whose key has not yet filed an item filed through the job's own door ([`super::fire`]).
//!
//! The decisions and their sentences are the TypeScript's, step for step. What differs is where
//! the reads that a write depends on happen: each is inside the write's own `BEGIN IMMEDIATE`
//! transaction, because the backend writes the same rows (`jobs:resume` resets a watch's state
//! and kicks this loop; a person pauses or deletes the job while a module runs).

use serde_json::Value;

use super::fire::{FireOptions, Overrides, Tx};
use super::module_host::{CheckRun, Finding, ModuleOutcome, output_tail};
use super::rows::{self, Fallible, Job, Module, WatchPatch, WatchState, source};
use super::{After, Jobs};

const MINUTE_MS: f64 = 60_000.0;

/// `WAITING_RESULT`.
pub const WAITING_RESULT: &str = "waiting";

/// `WATCH_FAILED_ANSWER`.
pub const WATCH_FAILED_ANSWER: &str = "failed";

/// `WATCH_FAILURE_LIMIT`.
const WATCH_FAILURE_LIMIT: f64 = 6.0;

/// What one sweep did (`WatchTickResult`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WatchTick {
    pub checked: Vec<String>,
    pub held: Vec<String>,
    pub filed: Vec<String>,
}

/// `unfitWatchModule`: why this module cannot be a job's intake, or `None`.
pub fn unfit_watch_module(module: Option<&Module>, module_id: &str) -> Option<String> {
    let Some(module) = module else {
        return Some(format!(
            "No module \"{module_id}\" is installed here, so there is nothing to watch with."
        ));
    };
    if module.archived {
        return Some(format!(
            "\"{}\" has been archived, so it cannot run as a watch job's intake.",
            module.name
        ));
    }
    if !module.approved {
        return Some(format!(
            "\"{}\" has not been approved. Approve it under Settings → Modules before a watch job runs it.",
            module.name
        ));
    }
    if module.manifest["watch"] != true {
        return Some(format!(
            "\"{}\" does not declare watch: true, so it cannot run as a pipeline's intake.",
            module.name
        ));
    }
    None
}

/// `answerOf`: what a check answered, as its `job_watch_checks` row says it.
fn answer_of(outcome: &ModuleOutcome, module: Option<&Module>) -> (String, String) {
    match outcome {
        ModuleOutcome::Failed { reason, .. } => (WATCH_FAILED_ANSWER.to_owned(), reason.clone()),
        ModuleOutcome::Answered { result, detail, .. }
            if result == WAITING_RESULT || module.is_some_and(|module| module.declares(result)) =>
        {
            (result.clone(), detail.clone())
        }
        ModuleOutcome::Answered { result, .. } => (
            WATCH_FAILED_ANSWER.to_owned(),
            format!(
                "\"{}\" answered \"{result}\", which is neither {WAITING_RESULT} nor one of the results it declares.",
                module.map_or("The module", |module| module.name.as_str())
            ),
        ),
    }
}

/// `isCheckable`, the replica half asked of the backend beforehand.
fn is_checkable(connection: &rusqlite::Connection, job: &Job, replica: bool) -> Fallible<bool> {
    Ok(!job.deleted()
        && job.kind() == "watch"
        && !job.paused()
        && !replica
        && !rows::adopting(connection, job)?)
}

/// `liveWatchJob`: the job as it stands now, if it may still be checked and file.
fn live_watch_job(
    connection: &rusqlite::Connection,
    id: &str,
    replica: bool,
) -> Fallible<Option<Job>> {
    let Some(job) = rows::get_job(connection, id)? else {
        return Ok(None);
    };
    Ok(is_checkable(connection, &job, replica)?.then_some(job))
}

/// `openItemFiledBy`: the newest unfinished item this job filed.
fn open_item_filed_by(connection: &rusqlite::Connection, job: &Job) -> Fallible<Option<String>> {
    for item_id in rows::item_ids_created_by_events(connection, &job.id)?
        .into_iter()
        .rev()
    {
        let Some(item) = rows::item_state(connection, &item_id)? else {
            continue;
        };
        if item.archived {
            continue;
        }
        if item.step_id.is_none() || !rows::on_terminal_step(connection, &item)? {
            return Ok(Some(item_id));
        }
    }
    Ok(None)
}

/// `watchRetryDelayMs(failures)`: 1, 2, 5, 10 and 30 minutes, then 30 again.
fn retry_delay_ms(failures: f64) -> f64 {
    watch_rs::port::watch_retry_delay_ms(failures)
        .ok()
        .and_then(|delay| delay.as_f64())
        .unwrap_or(f64::NAN)
}

impl Jobs {
    /// `runWatchTick`: every watch job that is due, checked one at a time.
    pub(super) async fn run_watch_tick(&self) -> WatchTick {
        let mut result = WatchTick::default();
        let jobs = match self.read(rows::list_all_jobs) {
            Ok(jobs) => jobs,
            Err(error) => {
                eprintln!("[eo] watch intake failed: {error}");
                return result;
            }
        };
        let mut ids = Vec::new();
        for job in jobs {
            if job.deleted() || job.kind() != "watch" || job.paused() {
                continue;
            }
            let Some(replica) = self.replica(job.project_id.as_deref()).await else {
                continue;
            };
            if !replica && !self.read(|c| rows::adopting(c, &job)).unwrap_or(true) {
                ids.push(job.id);
            }
        }
        for id in ids {
            let Some(replica) = self.replica_of_job(&id).await else {
                continue;
            };
            let decided = self.write(|tx| {
                let Some(job) = live_watch_job(tx.connection, &id, replica)? else {
                    return Ok(None);
                };
                let state = rows::watch_state(tx.connection, &id)?;
                if state
                    .as_ref()
                    .and_then(|state| state.next_check_at)
                    .unwrap_or(0.0)
                    > tx.now_f64()
                {
                    return Ok(None);
                }
                if job.trigger["waitWhileOpen"] == true
                    && let Some(open) = open_item_filed_by(tx.connection, &job)?
                {
                    if state
                        .as_ref()
                        .and_then(|state| state.waiting_for_item_id.as_deref())
                        != Some(open.as_str())
                    {
                        rows::save_watch_state(
                            tx.connection,
                            &id,
                            WatchPatch {
                                waiting_for_item_id: Some(Some(open)),
                                ..WatchPatch::default()
                            },
                        )?;
                    }
                    return Ok(Some((job, false)));
                }
                if state
                    .as_ref()
                    .is_some_and(|state| state.waiting_for_item_id.is_some())
                {
                    rows::save_watch_state(
                        tx.connection,
                        &id,
                        WatchPatch {
                            waiting_for_item_id: Some(None),
                            ..WatchPatch::default()
                        },
                    )?;
                }
                Ok(Some((job, true)))
            });
            match decided {
                Ok(None) => {}
                Ok(Some((_, false))) => result.held.push(id),
                Ok(Some((job, true))) => {
                    result.checked.push(id);
                    result.filed.extend(self.check_watch_job(&job).await);
                }
                Err(error) => {
                    eprintln!("[eo] the watch job \"{id}\" could not be checked: {error}")
                }
            }
        }
        result
    }

    /// `checkWatchJob`: runs the job's check now and acts on its answer; the ids it filed.
    pub(super) async fn check_watch_job(&self, job: &Job) -> Vec<String> {
        let module_id = job.trigger["moduleId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let module = self.read(|c| rows::module(c, &module_id)).ok().flatten();
        let unfit = unfit_watch_module(module.as_ref(), &module_id);
        #[allow(clippy::cast_precision_loss)]
        let started_at = self.deps.clock.now_ms() as f64;
        let run = match (&unfit, &module) {
            (Some(_), _) | (None, None) => CheckRun {
                outcome: ModuleOutcome::Failed {
                    reason: unfit.clone().unwrap_or_else(|| reason_for_none(&module_id)),
                    options: None,
                    timed_out: false,
                },
                output: String::new(),
            },
            (None, Some(module)) => match self
                .deps
                .check
                .check(&self.check_env(), job, module, &job.trigger)
                .await
            {
                Ok(run) => run,
                Err(error) => CheckRun {
                    outcome: ModuleOutcome::Failed {
                        reason: format!("The check crashed: {error}"),
                        options: None,
                        timed_out: false,
                    },
                    output: String::new(),
                },
            },
        };
        let output = output_tail(&run.output);
        let (answer, detail) = answer_of(&run.outcome, module.as_ref());
        let finding_count = match &run.outcome {
            ModuleOutcome::Answered { findings, .. } => findings.as_ref().map_or(0, Vec::len),
            ModuleOutcome::Failed { .. } => 0,
        };
        let record = |tx: &mut Tx<'_>, filed: &[String], ended: f64| -> Fallible<()> {
            if rows::get_job(tx.connection, &job.id)?.is_none() {
                return Ok(());
            }
            let id = tx.ids.new_id();
            rows::record_watch_check(
                tx.connection,
                &id,
                &rows::WatchCheckRow {
                    job_id: &job.id,
                    started_at,
                    ended_at: ended,
                    answer: &answer,
                    detail: &detail,
                    finding_count,
                    filed_item_ids: filed,
                    output: &output,
                },
            )
        };
        let Some(replica) = self.replica_of_job(&job.id).await else {
            return Vec::new();
        };

        // What the check's answer decides, before any finding is filed.
        enum Next {
            Done,
            File(Box<(Job, Vec<Finding>)>),
        }
        let next = self.write(|tx| {
            let ended = tx.now_f64();
            let stored = rows::get_job(tx.connection, &job.id)?;
            if stored.as_ref().is_none_or(|stored| stored.deleted()) {
                record(tx, &[], ended)?;
                return Ok(Next::Done);
            }
            let before = rows::watch_state(tx.connection, &job.id)?;
            let Some(current) = live_watch_job(tx.connection, &job.id, replica)? else {
                rows::save_watch_state(
                    tx.connection,
                    &job.id,
                    WatchPatch {
                        last_checked_at: Some(Some(ended)),
                        ..WatchPatch::default()
                    },
                )?;
                record(tx, &[], ended)?;
                return Ok(Next::Done);
            };
            match &run.outcome {
                ModuleOutcome::Failed { reason, .. } => {
                    failed(tx, &current, before.as_ref(), reason, ended)?;
                    record(tx, &[], ended)?;
                    Ok(Next::Done)
                }
                ModuleOutcome::Answered { result, findings, .. } if result == WAITING_RESULT => {
                    Ok(Next::File(Box::new((current, findings.clone().unwrap_or_default()))))
                }
                ModuleOutcome::Answered { result, detail, .. } => {
                    record(tx, &[], ended)?;
                    if let Some(module) = module.as_ref().filter(|module| module.declares(result)) {
                        rows::save_watch_state(
                            tx.connection,
                            &job.id,
                            WatchPatch {
                                last_checked_at: Some(Some(ended)),
                                last_answer: Some(Some(result.clone())),
                                consecutive_failures: Some(0.0),
                                last_error: Some(None),
                                next_check_at: Some(None),
                                ..WatchPatch::default()
                            },
                        )?;
                        #[allow(clippy::cast_possible_truncation)]
                        rows::set_job_paused(tx.connection, &job.id, ended as i64, "watch", tx.now)?;
                        let detail = crate::ported::js_trim(detail);
                        let said = if detail.is_empty() { ".".to_owned() } else { format!(": {detail}") };
                        tx.message(
                            &current,
                            &format!(
                                "\"{}\" is paused: its module \"{}\" answered \"{result}\"{said} Resume the job once that is dealt with, and it checks again at once.",
                                current.name, module.name
                            ),
                            source::WATCH,
                            None,
                            false,
                        )?;
                        return Ok(Next::Done);
                    }
                    failed(tx, &current, before.as_ref(), &detail_of_undeclared(module.as_ref(), result), ended)?;
                    Ok(Next::Done)
                }
            }
        });
        let (current, findings) = match next {
            Ok(Next::Done) => return Vec::new(),
            Ok(Next::File(filing)) => *filing,
            Err(error) => {
                eprintln!(
                    "[eo] the watch job \"{}\" could not be checked: {error}",
                    job.name
                );
                return Vec::new();
            }
        };

        let mut filed: Vec<String> = Vec::new();
        for finding in &findings {
            match self.file_finding(&current.id, finding).await {
                Finding_::Stopped => {
                    let _ = self.write(|tx| {
                        let ended = tx.now_f64();
                        if rows::get_job(tx.connection, &job.id)?.is_some() {
                            rows::save_watch_state(
                                tx.connection,
                                &job.id,
                                WatchPatch {
                                    last_checked_at: Some(Some(ended)),
                                    ..WatchPatch::default()
                                },
                            )?;
                        }
                        record(tx, &filed, ended)
                    });
                    return filed;
                }
                Finding_::Filed(item_id) => {
                    self.apply(vec![
                        After::push("items:changed", serde_json::json!({ "itemId": item_id })),
                        After::Announce(crate::core::bus::Announcement::StateChanged {
                            promptly: false,
                        }),
                    ]);
                    filed.push(item_id);
                }
                Finding_::Nothing => {}
            }
        }
        let every = current.trigger["everyMinutes"].as_f64().unwrap_or_default();
        let saved = self.write(|tx| {
            let ended = tx.now_f64();
            rows::save_watch_state(
                tx.connection,
                &job.id,
                WatchPatch {
                    last_checked_at: Some(Some(ended)),
                    last_answer: Some(Some(WAITING_RESULT.to_owned())),
                    consecutive_failures: Some(0.0),
                    last_error: Some(None),
                    next_check_at: Some(Some(ended + every * MINUTE_MS)),
                    ..WatchPatch::default()
                },
            )?;
            record(tx, &filed, ended)
        });
        if let Err(error) = saved {
            eprintln!(
                "[eo] the watch job \"{}\" could not be checked: {error}",
                job.name
            );
        }
        filed
    }

    /// `fileFinding`.
    async fn file_finding(&self, job_id: &str, finding: &Finding) -> Finding_ {
        let Some(replica) = self.replica_of_job(job_id).await else {
            return Finding_::Stopped;
        };
        // The repository a finding names, by name or by its remote's forge path
        // (`findingWorkspace`).
        let named = match &finding.repository {
            None => Ok(None),
            Some(wanted) => match self.finding_workspace(job_id, wanted).await {
                Ok(found) => found.map(Some),
                Err(error) => {
                    eprintln!("[eo] a watch finding could not be filed: {error}");
                    return Finding_::Nothing;
                }
            },
        };
        let at = self.deps.clock.now_ms();
        #[allow(clippy::cast_precision_loss)]
        let at_f64 = at as f64;
        let options = FireOptions {
            due_at: at_f64,
            fired_at: Some(at_f64),
            quiet: true,
            overrides: Overrides {
                title: Some(finding.title.clone()),
                body: finding.body.clone(),
                spec: finding.spec.clone(),
                existing_branch: finding.existing_branch.clone(),
                workspace_id: named.as_ref().ok().cloned().flatten(),
            },
            entry_verdicts: None,
        };
        // What the pipeline's module entry rules say of the item, before the transaction that
        // files it (`entryVerdictsOf(db, before, options)`).
        let before = self.read(|c| rows::get_job(c, job_id)).ok().flatten();
        let entry_verdicts = match (&before, &named) {
            (Some(before), Ok(_))
                if !self
                    .read(|c| rows::has_created_event(c, job_id, &finding.key))
                    .unwrap_or(true) =>
            {
                Some(self.job_entry_verdicts(before, &options).await)
            }
            _ => None,
        };
        let outcome = self.write(|tx| -> Fallible<FindingOutcome> {
            let Some(job) = live_watch_job(tx.connection, job_id, replica)? else {
                return Ok(FindingOutcome::Stopped);
            };
            if rows::has_created_event(tx.connection, job_id, &finding.key)? {
                return Ok(FindingOutcome::Nothing);
            }
            let workspace_id = match &named {
                Ok(workspace) => workspace.clone(),
                Err(reason) => return refuse_finding(tx, &job, finding, at_f64, reason),
            };
            tx.connection.execute_batch("SAVEPOINT eo_file_finding")?;
            let after_before = tx.after.len();
            let attempt = (|| -> Fallible<FindingOutcome> {
                let departed = match &workspace_id {
                    None => None,
                    Some(workspace) => {
                        departed_repository_problem(tx.connection, &job, finding, workspace)?
                    }
                };
                let fired = if departed.is_none() {
                    Some(super::fire::fire_job(
                        tx,
                        &job,
                        replica,
                        &FireOptions {
                            entry_verdicts: entry_verdicts.clone(),
                            ..options.clone()
                        },
                    )?)
                } else {
                    None
                };
                if let Some(item_id) = fired.as_ref().and_then(|fired| fired.item_id.clone()) {
                    record_event(tx, &job, finding, at_f64, "created", None, Some(&item_id))?;
                    return Ok(FindingOutcome::Filed(item_id));
                }
                let reason = departed
                    .or_else(|| fired.and_then(|fired| fired.problem))
                    .unwrap_or_else(|| "EO could not file it.".to_owned());
                if rows::latest_refusal_reason(tx.connection, job_id, &finding.key)?
                    .flatten()
                    .as_deref()
                    == Some(reason.as_str())
                {
                    return Ok(FindingOutcome::AlreadySaid);
                }
                record_event(tx, &job, finding, at_f64, "refused", Some(&reason), None)?;
                Ok(FindingOutcome::Refused(Box::new(job.clone()), reason))
            })();
            match attempt {
                Ok(FindingOutcome::AlreadySaid) => {
                    tx.connection
                        .execute_batch("ROLLBACK TO eo_file_finding; RELEASE eo_file_finding")?;
                    tx.after.truncate(after_before);
                    Ok(FindingOutcome::Nothing)
                }
                Ok(outcome) => {
                    tx.connection.execute_batch("RELEASE eo_file_finding")?;
                    Ok(outcome)
                }
                Err(rusqlite::Error::SqliteFailure(error, _))
                    if error.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    tx.connection
                        .execute_batch("ROLLBACK TO eo_file_finding; RELEASE eo_file_finding")?;
                    tx.after.truncate(after_before);
                    Ok(FindingOutcome::Nothing)
                }
                Err(error) => {
                    tx.connection
                        .execute_batch("ROLLBACK TO eo_file_finding; RELEASE eo_file_finding")?;
                    Err(error)
                }
            }
        });
        match outcome {
            Ok(FindingOutcome::Stopped) => Finding_::Stopped,
            Ok(FindingOutcome::Filed(item_id)) => Finding_::Filed(item_id),
            Ok(FindingOutcome::Refused(job, reason)) => {
                if let Err(error) =
                    self.write(|tx| tell_owner_of_refusal(tx, &job, finding, &reason))
                {
                    eprintln!("[eo] a watch finding's refusal could not be told: {error}");
                }
                Finding_::Nothing
            }
            Ok(FindingOutcome::Nothing | FindingOutcome::AlreadySaid) => Finding_::Nothing,
            Err(error) => {
                eprintln!("[eo] a watch finding could not be filed: {error}");
                Finding_::Nothing
            }
        }
    }

    /// `isProjectReplica` for a job's project, read afresh.
    async fn replica_of_job(&self, job_id: &str) -> Option<bool> {
        let project = self
            .read(|c| rows::get_job(c, job_id))
            .ok()
            .flatten()
            .and_then(|job| job.project_id);
        self.replica(project.as_deref()).await
    }
}

/// The module named by a job's trigger that the catalogue does not have.
fn reason_for_none(module_id: &str) -> String {
    unfit_watch_module(None, module_id).unwrap_or_default()
}

/// The detail `answerOf` gives an answer that is neither `waiting` nor declared.
fn detail_of_undeclared(module: Option<&Module>, result: &str) -> String {
    format!(
        "\"{}\" answered \"{result}\", which is neither {WAITING_RESULT} nor one of the results it declares.",
        module.map_or("The module", |module| module.name.as_str())
    )
}

/// What `fileFinding` answers its sweep.
enum Finding_ {
    Stopped,
    Filed(String),
    Nothing,
}

enum FindingOutcome {
    Stopped,
    Filed(String),
    Refused(Box<Job>, String),
    AlreadySaid,
    Nothing,
}

/// `failed`: retried on the backoff, and the sixth failure in a row pauses the job.
fn failed(
    tx: &mut Tx<'_>,
    job: &Job,
    before: Option<&WatchState>,
    reason: &str,
    ended: f64,
) -> Fallible<()> {
    let failures = before.map_or(0.0, |state| state.consecutive_failures) + 1.0;
    rows::save_watch_state(
        tx.connection,
        &job.id,
        WatchPatch {
            last_checked_at: Some(Some(ended)),
            last_answer: Some(Some(WATCH_FAILED_ANSWER.to_owned())),
            consecutive_failures: Some(failures),
            last_error: Some(Some(reason.to_owned())),
            next_check_at: Some(Some(ended + retry_delay_ms(failures))),
            ..WatchPatch::default()
        },
    )?;
    if failures < WATCH_FAILURE_LIMIT {
        return Ok(());
    }
    #[allow(clippy::cast_possible_truncation)]
    rows::set_job_paused(tx.connection, &job.id, ended as i64, "watch", tx.now)?;
    let number = |x: f64| crate::ported::js::number(x).to_string();
    tx.message(
        job,
        &format!(
            "\"{}\" is paused: its check failed {} times in a row, and after {} EO stops retrying. The last error was: {reason} Resume the job once it should try again.",
            job.name,
            number(failures),
            number(WATCH_FAILURE_LIMIT)
        ),
        source::WATCH,
        None,
        false,
    )?;
    Ok(())
}

fn record_event(
    tx: &mut Tx<'_>,
    job: &Job,
    finding: &Finding,
    at: f64,
    outcome: &str,
    reason: Option<&str>,
    item_id: Option<&str>,
) -> Fallible<()> {
    let id = tx.ids.new_id();
    rows::record_job_event(
        tx.connection,
        &id,
        &rows::NewJobEvent {
            job_id: &job.id,
            received_at: at,
            event_key: &finding.key,
            payload: "",
            outcome,
            reason,
            item_id,
        },
    )
}

/// `refuseFinding`: a `refused` row and the owner told, only the first time for this reason.
fn refuse_finding(
    tx: &mut Tx<'_>,
    job: &Job,
    finding: &Finding,
    at: f64,
    reason: &str,
) -> Fallible<FindingOutcome> {
    if rows::latest_refusal_reason(tx.connection, &job.id, &finding.key)?
        .flatten()
        .as_deref()
        == Some(reason)
    {
        return Ok(FindingOutcome::Nothing);
    }
    record_event(tx, job, finding, at, "refused", Some(reason), None)?;
    Ok(FindingOutcome::Refused(
        Box::new(job.clone()),
        reason.to_owned(),
    ))
}

/// `tellOwnerOfRefusal`.
fn tell_owner_of_refusal(
    tx: &mut Tx<'_>,
    job: &Job,
    finding: &Finding,
    reason: &str,
) -> Fallible<()> {
    tx.message(
        job,
        &format!(
            "\"{}\" could not file \"{}\" ({}), which its module found. {reason}",
            job.name, finding.title, finding.key
        ),
        source::WATCH,
        None,
        false,
    )?;
    Ok(())
}

/// `departedRepositoryProblem`: the matched repository is no longer on the job's project.
fn departed_repository_problem(
    connection: &rusqlite::Connection,
    job: &Job,
    finding: &Finding,
    workspace_id: &str,
) -> Fallible<Option<String>> {
    let project = job.project_id.as_deref();
    if let Some(project) = project
        && super::item::workspace(connection, workspace_id)?
            .is_some_and(|workspace| workspace.project_id.as_deref() == Some(project))
    {
        return Ok(None);
    }
    let members = super::item::project_workspaces(connection, project)?;
    let listed = if members.is_empty() {
        "This project has no repositories now.".to_owned()
    } else {
        let names: Vec<String> = members
            .iter()
            .map(|member| format!("\"{}\"", member.label))
            .collect();
        format!("This project's repositories are {}.", names.join(", "))
    };
    Ok(Some(format!(
        "It names the repository \"{}\", and the repository that matched it left this project before the item could be filed. {listed}",
        finding.repository.as_deref().unwrap_or_default()
    )))
}

impl Jobs {
    /// `findingWorkspace(db, job, wanted)`: the one repository of the job's project whose name,
    /// or whose forge path as its kind reads its remote, is the value, without regard to case;
    /// or the refusal naming them. A value that is one's name and another's path names two.
    async fn finding_workspace(
        &self,
        job_id: &str,
        wanted: &str,
    ) -> Result<Result<String, String>, String> {
        let members = self.read(|c| {
            let project = rows::get_job(c, job_id)?.and_then(|job| job.project_id);
            match project {
                None => Ok(Vec::new()),
                Some(project) => super::context::project_workspace_rows(c, &project),
            }
        })?;
        if members.is_empty() {
            return Ok(Err(format!(
                "It names the repository \"{wanted}\", and this job's project has no repositories to file it on."
            )));
        }
        let mut paths = Vec::with_capacity(members.len());
        for member in &members {
            paths.push(super::forge::forge_path_of(member).await);
        }
        let sought = wanted.to_lowercase();
        let matches: Vec<usize> = (0..members.len())
            .filter(|&index| {
                members[index].label().to_lowercase() == sought
                    || paths[index]
                        .as_deref()
                        .is_some_and(|path| path.to_lowercase() == sought)
            })
            .collect();
        if let [only] = matches.as_slice() {
            return Ok(Ok(members[*only].id.clone()));
        }
        let described = |index: usize| match &paths[index] {
            None => format!("\"{}\"", members[index].label()),
            Some(path) => format!("\"{}\" ({path})", members[index].label()),
        };
        let listed = format!(
            "This project's repositories are {}; a finding names one by its name or by its forge path.",
            (0..members.len())
                .map(described)
                .collect::<Vec<_>>()
                .join(", ")
        );
        Ok(Err(if matches.is_empty() {
            format!(
                "It names the repository \"{wanted}\", which is neither the name nor the forge path of any repository on this project. {listed}"
            )
        } else {
            format!(
                "It names the repository \"{wanted}\", which matches {} repositories on this project ({}), so EO cannot tell which to file it on. {listed}",
                matches.len(),
                matches
                    .iter()
                    .map(|&index| described(index))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }))
    }
}

/// A finding read from a host's JSON, for tests and the launcher.
pub fn findings_of(value: &Value) -> Option<Vec<Finding>> {
    value.as_array()?.iter().map(Finding::from_json).collect()
}
