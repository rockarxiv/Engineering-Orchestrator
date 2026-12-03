//! `supervisor/threadReuse.ts`: for this agent, on this item, in this working directory — is there
//! a thread worth resuming (EO-86)?
//!
//! Every outcome that is not a resume carries a sentence (invariant 8): `refused` when a thread
//! existed and EO chose not to carry it over (its instructions, backend, tools, the item's files
//! or its directory changed), `no-thread` when there was none to carry. The agent's attachments
//! are asked through [`Unported`](crate::core::unported::Unported)
//! (`resolveAgentAttachmentsForRun`), and so is the comparison of a run's recorded tool surface
//! with them (`toolSurfaceVerdict`, `agentAttachments/fingerprint.ts`, W7d S4's): nothing here
//! decides or widens what an agent is dispatched with (invariant 11).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::asked::{JsSet, field, same};
use super::workspace_resolution::skill_run_scope;
use crate::core::memory::js::{get, items, text, thrown};
use crate::core::roles::prompts::prompt_hash;
use crate::core::store::Outcome;
use crate::core::unported::Deps;

fn hash_ids(ids: &[String]) -> String {
    let mut sorted = ids.to_vec();
    sorted.sort_by(|a, b| crate::ported::js::utf16_cmp(a, b));
    Sha256::digest(sorted.join("\n").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `EMPTY_ITEM_FILES_HASH`: an item with no files of its own.
pub fn empty_item_files_hash() -> String {
    hash_ids(&[])
}

/// `itemFilesHash(db, itemId)`: the item's own files, as a fingerprint of their ids (EO-703).
pub fn item_files_hash(deps: Deps<'_>, item_id: &str) -> Outcome<String> {
    let listed = deps.ask("listItemAttachments", vec![json!(item_id)])?;
    let ids: Vec<String> = items(Some(&listed))
        .iter()
        .map(|file| eo_js::Js::of(&field(file, "id")).to_js_string())
        .collect();
    Ok(hash_ids(&ids))
}

fn name_of(agent: &Value) -> String {
    eo_js::Js::of(&field(agent, "name")).to_js_string()
}

fn provider_of(value: &Value) -> String {
    eo_js::Js::of(&field(value, "provider")).to_js_string()
}

fn item_files_changed(agent: &Value) -> String {
    format!(
        "The files on this item have changed since {}'s last run here. A conversation already under way is not told about the item again, so it couldn't be carried over — this run starts fresh, which is how it sees the files as they are now.",
        name_of(agent)
    )
}

fn is_history(run: &Value) -> bool {
    !field(run, "threadId").is_null() && !eo_js::Js::of(&field(run, "dryRun")).truthy()
}

fn is_guard_placeholder(run: &Value) -> bool {
    text(run, "status") == Some("awaiting_input") && field(run, "threadId").is_null()
}

/// `run.itemFilesHash ?? EMPTY_ITEM_FILES_HASH`.
fn files_of(run: &Value) -> String {
    match get(run, "itemFilesHash") {
        None | Some(Value::Null) => empty_item_files_hash(),
        Some(hash) => eo_js::Js::of(hash).to_js_string(),
    }
}

/// `notACandidate(run, agent, lostThreads)`: why no thread of the item's history sits behind this
/// run, or none where it is a candidate.
fn not_a_candidate(run: &Value, agent: &Value, lost: &JsSet) -> Option<String> {
    let name = name_of(agent);
    let thread = field(run, "threadId");
    if !thread.is_null() && lost.has(&thread) {
        return Some(format!(
            "The conversation behind {name}'s last run on this ticket was no longer on the backend when EO tried to continue it — provider sessions are stored outside EO and can be cleaned up — so there is nothing to carry over. This run assembles the full context instead."
        ));
    }
    if text(run, "status") == Some("running") {
        return Some(format!(
            "{name}'s last run on this ticket is still running, and a live run is still talking into its own conversation — a second run joining it would leave both answering half a thread. This run assembles the full context instead."
        ));
    }
    if eo_js::Js::of(&field(run, "dryRun")).truthy() {
        return Some(format!(
            "{name}'s last run on this ticket was a dry run. A dry run's conversation isn't the ticket's history, so it isn't carried over — this run assembles the full context instead."
        ));
    }
    if is_guard_placeholder(run) {
        return Some(format!(
            "{name}'s last run on this ticket was refused by the attempt-limit guard before any backend was reached, so no conversation was ever started — this run assembles the full context instead."
        ));
    }
    if text(run, "status") == Some("awaiting_input") {
        return Some(format!(
            "{name}'s last run on this ticket is parked waiting on a reply, and that conversation belongs to the reply that unparks it — a fresh dispatch doesn't join it. This run assembles the full context instead."
        ));
    }
    if thread.is_null() {
        return Some(format!(
            "{name}'s last run on this ticket never opened a provider session — it ended before a backend answered — so there is no conversation to carry over. This run assembles the full context instead."
        ));
    }
    None
}

fn never_ran(agent: &Value) -> String {
    format!(
        "{} hasn't run on this ticket before, so there is no conversation to carry over — this run assembles the full context.",
        name_of(agent)
    )
}

fn code_span(text: &str) -> Outcome<String> {
    desktop_codespan_rs::port::code_span(text.to_owned()).map_err(thrown)
}

/// What a run is weighed against: the instructions, attachments, files and directory wanted now.
struct Wanted<'a> {
    cwd: &'a str,
    hash: String,
    attachments: Value,
    files: String,
}

/// `refusalFor(run, agent, cwd, wantedHash, wantedAttachments, wantedFiles)`: why this
/// otherwise-eligible run's thread cannot be carried over, or none where it can.
fn refusal_for(
    deps: Deps<'_>,
    run: &Value,
    agent: &Value,
    wanted: &Wanted<'_>,
) -> Outcome<Option<String>> {
    let name = name_of(agent);
    let provider = provider_of(agent);
    if field(run, "provider").is_null() {
        return Ok(Some(format!(
            "EO has no record of which backend issued the thread from {name}'s last run on this ticket — that run predates EO recording it — so there is no telling whether \"{provider}\" could open it at all. The conversation couldn't be carried over; starting a fresh run instead."
        )));
    }
    if !same(&field(run, "provider"), &field(agent, "provider")) {
        return Ok(Some(format!(
            "{name}'s last run on this ticket used the \"{}\" backend, and it now uses \"{provider}\". A provider session can't be moved between backends, so the conversation couldn't be carried over — starting a fresh run instead. Nothing is lost: the new run is given the newest word from every step and everything you have said since, and can search the rest of the thread.",
            provider_of(run)
        )));
    }
    let recorded = field(run, "instructionsHash");
    if recorded.is_null() {
        return Ok(Some(format!(
            "EO has no record of the instructions {name}'s last run on this ticket was given — that run predates EO recording them — so there is no way to tell whether they still match. The conversation couldn't be carried over; this ticket starts fresh, on the instructions the agent has now."
        )));
    }
    if !same(&recorded, &json!(wanted.hash)) {
        return Ok(Some(format!(
            "{name}'s instructions have changed since its last run on this ticket. A provider session keeps the instructions it was started with, so the conversation couldn't be carried over — this ticket is starting fresh, which is how it picks the new instructions up."
        )));
    }
    let surface = deps.ask(
        "toolSurfaceVerdict",
        vec![
            field(run, "agentAttachmentsHash"),
            wanted.attachments.clone(),
        ],
    )?;
    if surface != json!("same") {
        return Ok(Some(tools_changed_refusal(agent, &surface)));
    }
    if files_of(run) != wanted.files {
        return Ok(Some(item_files_changed(agent)));
    }
    let cwd = field(run, "cwd");
    if !same(&cwd, &json!(wanted.cwd)) {
        let before = if cwd.is_null() {
            "a directory EO did not record".to_owned()
        } else {
            code_span(&eo_js::Js::of(&cwd).to_js_string())?
        };
        return Ok(Some(format!(
            "{name}'s last run on this ticket worked in {before}, and this one works in {}. A provider session only resumes in the directory it started in, so the conversation couldn't be carried over — starting a fresh run instead.",
            code_span(wanted.cwd)?
        )));
    }
    Ok(None)
}

/// `toolsChangedRefusal(agent, verdict)`: a thread whose MCP servers or CLI tools changed since
/// its last run (EO-106, EO-919); `changed-unsplit` is a row from before skills were compared
/// apart.
pub fn tools_changed_refusal(agent: &Value, verdict: &Value) -> String {
    let what = if verdict == "changed" {
        "MCP servers or command-line tools"
    } else {
        "MCP servers, command-line tools or skills"
    };
    format!(
        "The {what} attached to {} have changed since its last run on this ticket. A provider session keeps the tools it was started with, so the conversation couldn't be carried over — this ticket is starting fresh, which is how it picks the new ones up.",
        name_of(agent)
    )
}

/// `staleAttachmentsRefusal(agent)`: the same refusal for a surface that moved while the run was
/// being prepared (EO-107).
pub fn stale_attachments_refusal(agent: &Value) -> String {
    format!(
        "The MCP servers or command-line tools attached to {} changed while this run was being prepared. A provider session keeps the tools it was started with, so the conversation it was going to carry on couldn't be used — this run assembles the full context instead, which is how it picks the new ones up.",
        name_of(agent)
    )
}

/// `findReusableThread(db, { itemId, agent, cwd })`: `{ kind: "resume", run }`,
/// `{ kind: "refused", reason }` or `{ kind: "no-thread", reason }`.
pub fn find_reusable_thread(deps: Deps<'_>, query: &Value) -> Outcome<Value> {
    let item_id = eo_js::Js::of(&field(query, "itemId")).to_js_string();
    let agent = field(query, "agent");
    let cwd = eo_js::Js::of(&field(query, "cwd")).to_js_string();
    let instructions = eo_js::Js::of(&field(&agent, "instructions")).to_js_string();
    let hash = prompt_hash(&instructions);
    let item = deps.get_item(&item_id)?;
    let scope = match &item {
        Some(item) => skill_run_scope(deps, item)?,
        None => json!({ "projectId": null, "workspaceId": null }),
    };
    let attachments = deps.ask(
        "resolveAgentAttachmentsForRun",
        vec![field(&agent, "id"), scope],
    )?;
    let files = item_files_hash(deps, &item_id)?;
    let wanted = Wanted {
        cwd: &cwd,
        hash,
        attachments,
        files,
    };
    let listed = deps.ask("listRunsForItem", vec![json!(item_id)])?;
    let mine: Vec<&Value> = items(Some(&listed))
        .iter()
        .filter(|run| same(&field(run, "agentId"), &field(&agent, "id")))
        .rev()
        .collect();
    let lost: JsSet = mine
        .iter()
        .filter(|run| {
            eo_js::Js::of(&field(run, "threadLost")).truthy() && !field(run, "threadId").is_null()
        })
        .map(|run| field(run, "threadId"))
        .collect();
    let mut refusal: Option<String> = None;
    let mut absence: Option<String> = None;
    for run in mine {
        let files_changed = files_of(run) != wanted.files;
        if let Some(excluded) = not_a_candidate(run, &agent, &lost) {
            absence.get_or_insert(excluded);
            if is_history(run) && files_changed {
                let thread = field(run, "threadId");
                if !thread.is_null() && lost.has(&thread) {
                    refusal.get_or_insert_with(|| item_files_changed(&agent));
                }
                break;
            }
            continue;
        }
        match refusal_for(deps, run, &agent, &wanted)? {
            None => return Ok(json!({ "kind": "resume", "run": run })),
            Some(reason) => {
                refusal.get_or_insert(reason);
            }
        }
        if files_changed {
            break;
        }
    }
    if let Some(reason) = refusal {
        return Ok(json!({ "kind": "refused", "reason": reason }));
    }
    Ok(json!({ "kind": "no-thread", "reason": absence.unwrap_or_else(|| never_ran(&agent)) }))
}
