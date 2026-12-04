//! An item a job files: `createItem` (`db/repos/itemsRepo.ts`) as a firing calls it, with what
//! it judges first — the item type (`resolveItemType`), the pipeline's entry rules
//! (`creationRefusal` → `newItemEntryRefusal`) — and what it writes: the key from the project's
//! counter, the version the item binds to on entry (`versionForArrival`), and the assignee a
//! human entry step gives it (`assigneeOnArrival`). Plus the two things a firing works out before
//! it: the repository (`jobRepository`, `jobs/repository.ts`) and the template's blanks
//! (`fillTemplate`, `jobs/template.ts`).
//!
//! A pipeline's `module` entry rules are judged with the verdicts the door worked out before its
//! transaction ([`super::entry`]), as the TypeScript's doors run them before theirs.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::ids::Ids;
use crate::ported::registry;

use super::rows::{
    self, Fallible, Job, LOCAL_PERSON_ID, Pipeline, all, as_text, broken, one, opt_text, text,
};
use super::versions::{entry_rules_of, json_column, stored_snapshot, version_for_arrival};

/// `DEFAULT_KEY_PREFIX` (`itemsRepo.ts`).
const DEFAULT_KEY_PREFIX: &str = "EO";

// ── Item types ──────────────────────────────────────────────────────

/// An item type as `resolveItemType` answers it.
pub struct ItemType {
    pub id: String,
    pub container: bool,
    /// `qualifiedItemType(type)`: `<pack>:<slug>`.
    pub qualified: String,
    pub declared_fields: Vec<String>,
}

/// `parseQualifiedItemType(name) ?? name`: `(packSlug, slug)`, or the bare slug.
fn qualified_parts(name: &str) -> (Option<&str>, &str) {
    match name.find(':') {
        Some(at) if at > 0 && at + 1 < name.len() => (Some(&name[..at]), &name[at + 1..]),
        _ => (None, name),
    }
}

fn in_scope(project: Option<&str>, next: usize) -> (String, Vec<Sql>) {
    match project {
        None => ("item_types.project_id IS NULL".into(), Vec::new()),
        Some(project) => (
            format!("item_types.project_id = ?{next}"),
            vec![text(project)],
        ),
    }
}

/// `resolveItemType(db, projectId, name)`: the one type, or the sentence refusing it.
pub fn resolve_item_type(
    connection: &Connection,
    project: Option<&str>,
    name: &str,
) -> Fallible<Result<ItemType, String>> {
    let (pack, slug) = qualified_parts(name);
    let (scope, mut parameters) = in_scope(project, 1);
    parameters.push(text(slug));
    let mut filter = format!("{scope} AND item_types.slug = ?{}", parameters.len());
    if let Some(pack) = pack {
        parameters.push(text(pack));
        filter.push_str(&format!(
            " AND item_types.pack_slug = ?{}",
            parameters.len()
        ));
    }
    let found = all(
        connection,
        &format!(
            "SELECT id, pack_slug, slug, spec_shape, container FROM item_types WHERE {filter} ORDER BY item_types.pack_slug ASC"
        ),
        &parameters,
    )?;
    let mut matches = Vec::with_capacity(found.len());
    for row in found {
        let shape = crate::ported::items::spec_shape_of(&json_column(&row[3])?);
        matches.push(ItemType {
            id: as_text(&row[0]).unwrap_or_default(),
            container: super::context::flag(&row[4]),
            qualified: format!(
                "{}:{}",
                as_text(&row[1]).unwrap_or_else(|| "null".into()),
                as_text(&row[2]).unwrap_or_default()
            ),
            declared_fields: shape["properties"]
                .as_object()
                .map(|properties| properties.keys().cloned().collect())
                .unwrap_or_default(),
        });
    }
    if matches.len() > 1 {
        let spellings: Vec<String> = matches
            .iter()
            .map(|found| format!("\"{}\"", found.qualified))
            .collect();
        return Ok(Err(format!(
            "More than one pack ships a \"{slug}\" item type here — {}. Say which one you mean.",
            spellings.join(" and ")
        )));
    }
    if let Some(only) = matches.pop() {
        return Ok(Ok(only));
    }
    let asked = match pack {
        None => format!("\"{slug}\""),
        Some(pack) => format!("\"{pack}:{slug}\""),
    };
    let (scope, parameters) = in_scope(project, 1);
    let known: Vec<String> = all(
        connection,
        &format!("SELECT slug FROM item_types WHERE {scope} ORDER BY item_types.created_at ASC, item_types.slug ASC"),
        &parameters,
    )?
    .into_iter()
    .filter_map(|row| as_text(&row[0]))
    .collect();
    let alternatives = if known.is_empty() {
        "this project has no item types at all.".to_owned()
    } else {
        format!("this project has {}.", known.join(", "))
    };
    Ok(Err(format!(
        "There is no {asked} item type here — {alternatives}"
    )))
}

// ── Entry rules (`entryRulesRepo.ts`) ───────────────────────────────

/// `entryRulesForArrival(db, pipelineId, stepId)`: the live rules, or, for an arrival at a
/// retired step, those of the version that still holds it.
pub(crate) fn entry_rules_for_arrival(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    pipeline_id: &str,
    step_id: &str,
) -> Fallible<Vec<Value>> {
    let live = match one(
        connection,
        "SELECT entry_rules FROM pipelines WHERE id = ?1",
        &[text(pipeline_id)],
    )? {
        None => Vec::new(),
        Some(row) => entry_rules_of(Some(&json_column(&row[0])?)).unwrap_or_default(),
    };
    let retired = one(
        connection,
        "SELECT 1 FROM pipeline_steps WHERE pipeline_id = ?1 AND id = ?2 AND retired_version IS NOT NULL",
        &[text(pipeline_id), text(step_id)],
    )?;
    if retired.is_none() {
        return Ok(live);
    }
    let Some(version) = version_for_arrival(connection, ids, now, pipeline_id, step_id)? else {
        return Ok(live);
    };
    Ok(stored_snapshot(connection, &version.id)?.map_or(live, |snapshot| snapshot.entry_rules))
}

/// `registry.entryRuleKinds`, as the evaluator reads a `Map`.
pub(crate) fn entry_rule_kinds() -> Value {
    let entries: Vec<Value> = registry::entry_rule_kinds()
        .iter()
        .map(|kind| {
            json!([kind.kind, { "kind": kind.kind, "noun": kind.noun, "extension": kind.extension, "property": kind.property }])
        })
        .collect();
    json!({ "$map": entries })
}

/// What `createItem` is asked for by a firing.
pub struct NewItem {
    /// The template's type as written: a bare slug or `<pack>:<slug>`.
    pub type_name: String,
    pub title: String,
    pub body: Option<String>,
    pub spec: Option<Value>,
    pub project_id: Option<String>,
    pub workspace_id: Option<String>,
    pub pipeline_id: String,
    pub step_id: String,
    pub created_by: String,
    /// `git`: the `git` extension it is created with (`storyGitState`), or none.
    pub git: Option<Value>,
}

/// What `createItem` answered.
pub enum Created {
    Item { id: String },
    Refused { problem: String, at_entry: bool },
}

/// What `newItemEntryRefusal` judges before the module rules: the data rules' refusal, or the
/// rules to hand the module rules, and the pipeline's name.
pub enum DataRules {
    Refused(String),
    Pass {
        rules: Vec<Value>,
        pipeline_name: String,
    },
}

/// The data rules of the pipeline this input enters.
pub fn data_rules(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    input: &NewItem,
    item_type: &ItemType,
) -> Fallible<DataRules> {
    let rules = entry_rules_for_arrival(connection, ids, now, &input.pipeline_id, &input.step_id)?;
    let pipeline_name = rows::pipeline(connection, &input.pipeline_id)?
        .map_or_else(|| "This pipeline".to_owned(), |pipeline| pipeline.name);
    if rules.is_empty() {
        return Ok(DataRules::Pass {
            rules,
            pipeline_name,
        });
    }
    let facts = json!({
        "itemType": item_type.qualified,
        "body": input.body,
        "spec": input.spec,
        "hasWorkspace": input.workspace_id.is_some(),
        "declaredFields": item_type.declared_fields,
        "extensions": { "jira": { "key": null }, "git": input.git.clone().unwrap_or_else(|| json!({})) },
    });
    let data = entryrules_rs::port::entry_refusal(
        pipeline_name.clone(),
        Value::Array(rules.clone()),
        facts,
        Some(entry_rule_kinds()),
    )
    .map_err(broken)?;
    Ok(match data {
        Value::String(refusal) => DataRules::Refused(refusal),
        _ => DataRules::Pass {
            rules,
            pipeline_name,
        },
    })
}

/// `newItemEntryRefusal(db, arrival, item)`: the data rules first, then the module rules, with
/// the verdicts the door worked out beforehand (`entry::module_verdict`).
fn creation_refusal(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    input: &NewItem,
    item_type: &ItemType,
    verdicts: Option<&super::entry::Verdicts>,
) -> Fallible<Option<String>> {
    let (rules, pipeline_name) = match data_rules(connection, ids, now, input, item_type)? {
        DataRules::Refused(refusal) => return Ok(Some(refusal)),
        DataRules::Pass {
            rules,
            pipeline_name,
        } => (rules, pipeline_name),
    };
    let Some(arrival) = super::entry::arrival(connection, input, item_type, rules, pipeline_name)?
    else {
        return Ok(None);
    };
    Ok(super::entry::module_verdict(&arrival, verdicts))
}

/// `moduleRefusalWords(rule, module, id, why)`.
pub fn module_refusal_words(
    rule: &Value,
    module: Option<&rows::Module>,
    id: &str,
    why: &str,
) -> String {
    let name = module.map_or_else(
        || {
            if id.is_empty() {
                "an entry check that names no module".to_owned()
            } else {
                id.to_owned()
            }
        },
        |module| module.name.clone(),
    );
    match rule["message"].as_str().map(crate::ported::js_trim) {
        Some(message) if !message.is_empty() => format!("{message} (\"{name}\" {why})"),
        _ => format!("a pass from \"{name}\", which {why}"),
    }
}

// ── Creating it ─────────────────────────────────────────────────────

/// `keyPrefixFor(db, workspaceId, projectId)`.
fn key_prefix_for(
    connection: &Connection,
    workspace: Option<&str>,
    project: Option<&str>,
) -> Fallible<String> {
    if let Some(project) = project
        && let Some(found) = rows::project(connection, project)?
    {
        return Ok(found.key_prefix);
    }
    if let Some(workspace) = workspace
        && let Some(row) = one(
            connection,
            "SELECT project_id FROM workspaces WHERE id = ?1",
            &[text(workspace)],
        )?
        && let Some(project) = as_text(&row[0])
        && let Some(found) = rows::project(connection, &project)?
    {
        return Ok(found.key_prefix);
    }
    Ok(DEFAULT_KEY_PREFIX.to_owned())
}

/// `mintKey(db, prefix)`: the counter moved on, whether or not the row that asked appears.
fn mint_key(connection: &Connection, prefix: &str) -> Fallible<String> {
    let next: i64 = connection.query_row(
        "INSERT INTO key_counters (prefix, next_value) VALUES (?1, 1) \
         ON CONFLICT (prefix) DO UPDATE SET next_value = key_counters.next_value + 1 RETURNING next_value",
        [prefix],
        |row| row.get(0),
    )?;
    Ok(format!("{prefix}-{next}"))
}

/// `assigneeOnArrival(db, stepFor(db, stepId))`: a human step's person, the local person on a
/// solo installation, or nobody; no say at all for any other step (written as null).
fn assignee_on_arrival(connection: &Connection, step_id: &str) -> Fallible<Option<String>> {
    let Some(step) = one(
        connection,
        "SELECT type, owner_person_id, owner_group_id FROM pipeline_steps WHERE id = ?1",
        &[text(step_id)],
    )?
    else {
        return Ok(None);
    };
    if as_text(&step[0]).as_deref() != Some("user") {
        return Ok(None);
    }
    if let Some(person) = as_text(&step[1]) {
        return Ok(Some(person));
    }
    if !matches!(step[2], Sql::Null) {
        return Ok(None);
    }
    let people: i64 = connection.query_row("SELECT count(*) FROM people", [], |row| row.get(0))?;
    Ok((people <= 1).then(|| LOCAL_PERSON_ID.to_owned()))
}

/// `createItem(db, input)` for a firing: no parent, no Jira, no git state, real work.
pub fn create_item(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    input: &NewItem,
    verdicts: Option<&super::entry::Verdicts>,
) -> Fallible<Created> {
    let item_type =
        match resolve_item_type(connection, input.project_id.as_deref(), &input.type_name)? {
            Ok(found) => found,
            Err(problem) => {
                return Ok(Created::Refused {
                    problem,
                    at_entry: false,
                });
            }
        };
    if let Some(problem) = creation_refusal(connection, ids, now, input, &item_type, verdicts)? {
        return Ok(Created::Refused {
            problem,
            at_entry: true,
        });
    }
    let prefix = key_prefix_for(
        connection,
        input.workspace_id.as_deref(),
        input.project_id.as_deref(),
    )?;
    let key = mint_key(connection, &prefix)?;
    let id = ids.new_id();
    let version = version_for_arrival(connection, ids, now, &input.pipeline_id, &input.step_id)?
        .map_or(Sql::Null, |version| version.id);
    let assignee = assignee_on_arrival(connection, &input.step_id)?;
    connection.execute(
        "INSERT INTO items (id, key, type_id, parent_id, workspace_id, project_id, title, body, spec, pipeline_id, step_id, \
         pipeline_version_id, priority, preview_at, trial_at, created_by, assignee_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, NULL, NULL, ?12, ?13, ?14, ?14)",
        rusqlite::params_from_iter([
            text(&id),
            Sql::Text(key),
            text(&item_type.id),
            opt_text(input.workspace_id.as_deref()),
            opt_text(input.project_id.as_deref()),
            text(&input.title),
            opt_text(input.body.as_deref()),
            input.spec.as_ref().map_or(Sql::Null, |spec| Sql::Text(spec.to_string())),
            text(&input.pipeline_id),
            text(&input.step_id),
            version,
            text(&input.created_by),
            opt_text(assignee.as_deref()),
            Sql::Integer(now),
        ]),
    )?;
    // `setGitState`, only where there is something to write.
    if let Some(git) = &input.git {
        connection.execute(
            "INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (?1, 'git', ?2, ?3) \
             ON CONFLICT (item_id, extension) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
            rusqlite::params_from_iter([
                text(&id),
                Sql::Text(super::branch::git_extension_row(git).to_string()),
                Sql::Integer(now),
            ]),
        )?;
    }
    Ok(Created::Item { id })
}

// ── The repository (`jobs/repository.ts`) ───────────────────────────

/// A repository on the job's project, as `projectWorkspaceList` reads it.
pub struct Workspace {
    pub id: String,
    pub kind: String,
    pub project_id: Option<String>,
    pub label: String,
}

/// `workspaceLabel`: a repository's name, a folder's path, else the kind.
fn workspace_label(kind: &str, config: &Value) -> String {
    let named = match kind {
        "git-worktree" => config["name"].as_str(),
        "folder" => config["path"].as_str(),
        _ => None,
    };
    named.unwrap_or(kind).to_owned()
}

pub fn workspace(connection: &Connection, id: &str) -> Fallible<Option<Workspace>> {
    one(
        connection,
        "SELECT id, kind, project_id, config FROM workspaces WHERE id = ?1",
        &[text(id)],
    )?
    .map(|row| {
        let kind = as_text(&row[1]).unwrap_or_default();
        let config = json_column(&row[3])?;
        Ok(Workspace {
            id: as_text(&row[0]).unwrap_or_default(),
            label: workspace_label(&kind, &config),
            kind,
            project_id: as_text(&row[2]),
        })
    })
    .transpose()
}

/// `projectWorkspaceList(db, projectId)`.
pub fn project_workspaces(
    connection: &Connection,
    project: Option<&str>,
) -> Fallible<Vec<Workspace>> {
    let Some(project) = project else {
        return Ok(Vec::new());
    };
    let mut members = Vec::new();
    for row in all(
        connection,
        "SELECT id FROM workspaces WHERE project_id = ?1 ORDER BY position ASC, id ASC",
        &[text(project)],
    )? {
        if let Some(id) = as_text(&row[0])
            && let Some(found) = workspace(connection, &id)?
        {
            members.push(found);
        }
    }
    Ok(members)
}

/// `theRepositories`.
fn the_repositories(
    connection: &Connection,
    project: Option<&str>,
    members: &[Workspace],
) -> Fallible<String> {
    let name = match project {
        None => None,
        Some(project) => rows::project(connection, project)?.map(|found| found.name),
    };
    let whose = name.map_or_else(
        || "this job's project".to_owned(),
        |name| format!("\"{name}\""),
    );
    if members.is_empty() {
        return Ok(format!("{whose} has no repositories."));
    }
    let names: Vec<String> = members
        .iter()
        .map(|member| format!("\"{}\"", member.label))
        .collect();
    Ok(format!("{whose}'s repositories are {}.", names.join(", ")))
}

/// `entryNeedsOwnRepository`: isolated mode, on a git workspace, with no workspace of its own
/// picked, asked of the item as the firing would file it.
fn entry_needs_own_repository(connection: &Connection, job: &Job) -> Fallible<bool> {
    let (Some(pipeline_id), Some(template)) = (&job.pipeline_id, &job.template) else {
        return Ok(false);
    };
    let Some(Pipeline {
        entry_step_id: Some(entry),
        ..
    }) = rows::pipeline(connection, pipeline_id)?
    else {
        return Ok(false);
    };
    let container = match resolve_item_type(
        connection,
        job.project_id.as_deref(),
        template["type"].as_str().unwrap_or_default(),
    )? {
        Ok(found) => one(
            connection,
            "SELECT container FROM item_types WHERE id = ?1",
            &[text(&found.id)],
        )?
        .is_some_and(|row| crate::ported::js::drizzle_bool((&row[0]).into())),
        Err(_) => false,
    };
    let step = one(
        connection,
        "SELECT workspace_id, workspace_mode, off_board FROM pipeline_steps WHERE id = ?1",
        &[text(&entry)],
    )?;
    let pick = step.as_ref().and_then(|step| as_text(&step[0]));
    if let Some(pick) = &pick
        && pick != "none"
        && let Some(picked) = workspace(connection, pick)?
        && picked.project_id == job.project_id
    {
        return Ok(false);
    }
    if pick.as_deref() == Some("none") {
        return Ok(false);
    }
    let first = project_workspaces(connection, job.project_id.as_deref())?
        .into_iter()
        .next();
    let off_board = step
        .as_ref()
        .is_some_and(|step| crate::ported::js::drizzle_bool((&step[2]).into()));
    let read_only = step
        .as_ref()
        .is_some_and(|step| matches!(&step[1], Sql::Text(mode) if mode == "read"));
    let isolated = !(container || off_board) && !read_only;
    Ok(first.is_some_and(|first| first.kind == "git-worktree") && isolated)
}

/// `jobRepository(db, job)`: the repository its items are filed on, or why there is none.
pub fn job_repository(
    connection: &Connection,
    job: &Job,
) -> Fallible<Result<Option<String>, String>> {
    let project = job.project_id.as_deref();
    let members = project_workspaces(connection, project)?;
    if let Some(named) = &job.workspace_id {
        if members.iter().any(|member| &member.id == named) {
            return Ok(Ok(Some(named.clone())));
        }
        let which = match workspace(connection, named)? {
            None => "The repository this job names no longer exists.".to_owned(),
            Some(found) => format!(
                "\"{}\" is not one of this job's project's repositories.",
                found.label
            ),
        };
        return Ok(Err(format!(
            "{which} {}",
            the_repositories(connection, project, &members)?
        )));
    }
    if members.len() == 1 {
        return Ok(Ok(members.first().map(|member| member.id.clone())));
    }
    if members.len() > 1 && entry_needs_own_repository(connection, job)? {
        let name = job
            .pipeline_id
            .as_deref()
            .map(|id| rows::pipeline(connection, id))
            .transpose()?
            .flatten()
            .map(|pipeline| pipeline.name)
            .unwrap_or_default();
        return Ok(Err(format!(
            "\"{name}\" starts new work on a branch of the item's own repository, and this job names none. \
             {} Name the one its items are filed on.",
            the_repositories(connection, project, &members)?
        )));
    }
    Ok(Ok(None))
}

// ── The template (`jobs/template.ts`) ───────────────────────────────

/// `fillTemplate(text, { dueAt, job })`: `{{date}}` and `{{job}}` filled, any other blank left
/// exactly as typed.
pub fn fill_template(template: &str, due_at: f64, job: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match blank_of(after) {
            Some((name, consumed)) => {
                let whole = &rest[start..start + 2 + consumed];
                match name {
                    "date" => out.push_str(&local_date_key(due_at)),
                    "job" => out.push_str(job),
                    _ => out.push_str(whole),
                }
                rest = &rest[start + 2 + consumed..];
            }
            None => {
                out.push_str("{{");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `/\{\{\s*(\w+)\s*\}\}/` after its `{{`: the word, and how much of `text` the match took.
fn blank_of(text: &str) -> Option<(&str, usize)> {
    let is_space = |c: char| c.is_whitespace() || c == '\u{feff}';
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let lead = text.len() - text.trim_start_matches(is_space).len();
    let word_start = &text[lead..];
    let word_len = word_start.len() - word_start.trim_start_matches(is_word).len();
    if word_len == 0 {
        return None;
    }
    let word = &word_start[..word_len];
    let tail = &word_start[word_len..];
    let trail = tail.len() - tail.trim_start_matches(is_space).len();
    tail[trail..]
        .starts_with("}}")
        .then_some((word, lead + word_len + trail + 2))
}

/// ICU's `isValidOlsonID`: no digit before the end (or a comma), or one of four POSIX names.
fn valid_olson_id(id: &str) -> bool {
    !id.chars().any(|c| c.is_ascii_digit() || c == ',')
        || matches!(id, "PST8PDT" | "MST7MDT" | "CST6CDT" | "EST5EDT")
}

/// ICU's `skipZoneIDPrefix`: `posix/` and `right/` dropped.
fn skip_zone_prefix(id: &str) -> &str {
    id.strip_prefix("posix/")
        .or_else(|| id.strip_prefix("right/"))
        .unwrap_or(id)
}

/// ICU's `TZZONEINFO`.
const ZONEINFO: &str = "/usr/share/zoneinfo/";

/// ICU's `searchForTZFile`: the first file under the zoneinfo directory, in the order the
/// directory lists it, with `/etc/localtime`'s bytes; `posixrules` and `localtime` skipped.
fn search_for_tz_file(directory: &std::path::Path, wanted: &[u8]) -> Option<String> {
    let entries = std::fs::read_dir(directory).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == "posixrules" || name == "localtime" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = search_for_tz_file(&path, wanted) {
                return Some(found);
            }
            continue;
        }
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() == wanted.len() as u64)
            && std::fs::read(&path).is_ok_and(|bytes| bytes == wanted)
        {
            return path
                .to_string_lossy()
                .strip_prefix(ZONEINFO)
                .map(str::to_owned);
        }
    }
    None
}

/// ICU's `uprv_tzname(0)`, as `TimeZone::detectHostTimeZone` asks it on Linux and macOS: `TZ`
/// when it has the form of a zone's name (a leading `:` and a `posix/` or `right/` dropped);
/// else what `/etc/localtime` resolves to (`realpath`) after `/zoneinfo/`; else, where it is a
/// file rather than a link, the zoneinfo file with the same bytes; else nothing.
fn host_zone_id() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ")
        && valid_olson_id(&tz)
    {
        return Some(skip_zone_prefix(tz.strip_prefix(':').unwrap_or(&tz)).to_owned());
    }
    let link = std::path::Path::new("/etc/localtime");
    match std::fs::canonicalize(link) {
        Ok(target) if target != link => {
            let target = target.to_string_lossy().into_owned();
            let tail = target
                .find("/zoneinfo/")
                .map(|at| &target[at + "/zoneinfo/".len()..])?;
            let id = skip_zone_prefix(tail);
            valid_olson_id(id).then(|| id.to_owned())
        }
        _ => {
            let wanted = std::fs::read(link).ok()?;
            let found = search_for_tz_file(std::path::Path::new(ZONEINFO), &wanted)?;
            let id = skip_zone_prefix(&found).to_owned();
            valid_olson_id(&id).then_some(id)
        }
    }
}

/// The process's local time zone, as V8 resolves it through ICU (`detectHostTimeZone`): the
/// zone [`host_zone_id`] names where ICU's database has it, else UTC — ICU's unknown zone for
/// no name at all, and for a name it does not have, a fixed zone at the C library's offset for
/// it, which is UTC for every name of that form glibc cannot find either. On Windows ICU asks
/// the system instead, which this does not: UTC there (and `jobs` is not Rust's there).
pub(crate) fn local_zone() -> String {
    if let Some(zone) = ZONE_HELD.with(|held| held.borrow().clone()) {
        return zone;
    }
    if eo_process::Platform::current() == eo_process::Platform::Win32 {
        return "UTC".to_owned();
    }
    host_zone_id()
        .filter(|zone| !zone.is_empty())
        .filter(|zone| desktop_schedule_rs::port::is_known_time_zone(zone.clone()).unwrap_or(false))
        .unwrap_or_else(|| "UTC".to_owned())
}

thread_local! {
    /// The zone [`with_local_zone`] holds this thread to.
    static ZONE_HELD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// `work` with [`local_zone`] answering `zone` on this thread: a replay's stand-in for the
/// recorder's `process.env.TZ` (W8 C2's `costs:getDaily` and `runs:summary`).
pub fn with_local_zone<T>(zone: &str, work: impl FnOnce() -> T) -> T {
    let before = ZONE_HELD.with(|held| held.replace(Some(zone.to_owned())));
    let done = work();
    ZONE_HELD.with(|held| *held.borrow_mut() = before);
    done
}

/// `formatDateKey(ms)`: the local calendar day, `YYYY-MM-DD`.
pub fn local_date_key(ms: f64) -> String {
    date_key_in(ms, &local_zone())
}

/// `YYYY-MM-DD` of `ms` in `zone`.
pub fn date_key_in(ms: f64, zone: &str) -> String {
    let parts =
        desktop_schedule_rs::port::zoned_parts_of(ms, zone.to_owned()).unwrap_or(Value::Null);
    #[allow(clippy::cast_possible_truncation)]
    let field = |name: &str| parts[name].as_f64().unwrap_or_default() as i64;
    format!(
        "{:04}-{:02}-{:02}",
        field("year"),
        field("month"),
        field("day")
    )
}

#[cfg(test)]
mod zone_tests {
    use super::*;

    #[test]
    fn a_zone_s_name_is_read_as_icu_reads_tz() {
        assert!(valid_olson_id("Europe/Berlin"));
        assert!(valid_olson_id(""));
        assert!(valid_olson_id("EST5EDT"));
        assert!(!valid_olson_id("UTC+3"));
        assert!(!valid_olson_id("CST6CDT5,J129,J131/19:30"));
        assert_eq!(skip_zone_prefix("posix/Europe/Paris"), "Europe/Paris");
        assert_eq!(skip_zone_prefix("right/UTC"), "UTC");
        assert_eq!(skip_zone_prefix("America/New_York"), "America/New_York");
    }
}
